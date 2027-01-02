"""Operator installation and lifecycle; no agent-controlled paths or commands."""
import argparse,errno,hashlib,importlib.util,json,os,pwd,shutil,subprocess,uuid,time,fcntl,re
from pathlib import Path
def module(name,path):
 spec=importlib.util.spec_from_file_location(name,path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
cfg=module("service_config",Path(__file__).with_name("config.py"))
def atomic(path,value):
 path=Path(path)
 if path.is_symlink():raise PermissionError("Protected destination replaced")
 temporary=path.with_name("."+path.name+".new")
 fd=os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
 try:
  with os.fdopen(fd,"w") as stream:stream.write(value if isinstance(value,str) else json.dumps(value,sort_keys=True)+"\n");stream.flush();os.fsync(stream.fileno())
  os.chmod(temporary,0o644);os.replace(temporary,path)
 finally:temporary.unlink(missing_ok=True)
def secure_dirs(path):
 cursor=Path("/")
 for part in Path(path).parts[1:]:
  cursor=cursor/part
  if cursor.is_symlink():raise PermissionError("Symlink protected directory")
  if not cursor.exists():cursor.mkdir(mode=0o755)
  if cursor.stat().st_uid!=0 or cursor.stat().st_mode&0o022:raise PermissionError("Protected parent writable by another identity")
def installation_entry(folder):
 """Resolve the fixed installer filename in a source tree or protected installation."""
 folder=Path(folder)
 if folder.is_symlink():raise PermissionError("Installer directory symlink")
 for name in ("install.py","bootstrap.py"):
  candidate=folder/name
  if candidate.is_symlink():raise PermissionError("Installer entry symlink")
  if candidate.is_file():return candidate
 raise FileNotFoundError("Reviewed lifecycle installer unavailable")
# Broker steward events (docs/broker-steward.md): root never opens the broker's SQLite (a root-owned journal would lock
# the broker out), so it leaves one JSON file in <state>/coordination/events-spool that the broker records each minute.
# Copied in docker_retention.py and artifact_prune.py: each runs standalone, so none imports another.
def steward_spool(state_root,kind,detail):
 """Leave one event for the broker's event log, never following a link; best effort, never raises."""
 fds=[]
 try:
  for part in (str(state_root),"coordination","events-spool"):
   fds.append(os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=fds[-1] if fds else None))
  folder=fds[-1];info=os.fstat(folder);name="%d-%s"%(time.time_ns(),os.urandom(8).hex())
  fd=os.open("."+name+".tmp",os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600,dir_fd=folder)
  try:
   if os.geteuid()==0:os.fchown(fd,info.st_uid,info.st_gid)
   os.write(fd,json.dumps({"kind":kind,"at":time.time(),"detail":detail},default=str).encode())
  finally:os.close(fd)
  os.rename("."+name+".tmp",name+".json",src_dir_fd=folder,dst_dir_fd=folder)
 except Exception:pass
 finally:
  for fd in fds:os.close(fd)
# Root path work (12-23, Night S): a folder is reached from / without following a link and a file is written through
# the folder's handle under a fresh name, so a link the broker account plants in its own folders never redirects root.
def open_folder(path,root_owned=False):
 """A handle on an absolute folder reached from / without following a link. root_owned also requires each folder on
 the way, the last included, to be owned by root and not writable by group or others. The caller closes it."""
 path=Path(path)
 if not path.is_absolute() or ".." in path.parts:raise PermissionError("Not an absolute folder path: %s"%path)
 fd=os.open("/",os.O_RDONLY|os.O_DIRECTORY|os.O_CLOEXEC)
 try:
  for part in (*path.parts[1:],None):
   info=os.fstat(fd)
   if root_owned and (info.st_uid!=0 or info.st_mode&0o022):raise PermissionError("Folder not root-only on the way to %s"%path)
   if part is None:return fd
   try:child=os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC,dir_fd=fd)
   except OSError as error:
    if error.errno in (errno.ELOOP,errno.ENOTDIR):raise PermissionError("A link or file stands for a folder on the way to %s"%path) from error
    raise
   os.close(fd);fd=child
 except BaseException:
  os.close(fd);raise
def write_in(folder,name,data,mode,uid=None,gid=None):
 """Write bytes as name in an open folder: a fresh temporary file (never a planted link), owner and mode set on its
 handle, then a rename over name, which replaces a link there instead of following it."""
 tmp=".%s.%s.tmp"%(name,os.urandom(6).hex())
 fd=os.open(tmp,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC,0o600,dir_fd=folder)
 try:
  view=memoryview(data)
  while view:view=view[os.write(fd,view):]
  if uid is not None:os.fchown(fd,uid,gid)
  os.fchmod(fd,mode);os.fsync(fd)
 except BaseException:
  os.close(fd);os.unlink(tmp,dir_fd=folder);raise
 os.close(fd)
 try:os.rename(tmp,name,src_dir_fd=folder,dst_dir_fd=folder)
 except BaseException:
  os.unlink(tmp,dir_fd=folder);raise
 os.fsync(folder)
def set_folder_owner(path,uid,gid,mode):
 """Owner and mode of a folder set on its handle, reached from / without following a link (12-23, Night S, X4): a link
 swapped in for the folder or one on its way never makes root hand another file to the service account."""
 fd=open_folder(path)
 try:os.fchown(fd,uid,gid);os.fchmod(fd,mode)
 finally:os.close(fd)
# git as root runs it or starts it as the service account (12-23, Night S): /usr/bin/git with only these variables,
# so no inherited setting or config file changes a result; merges run in a fresh root-only folder, so the host
# helper can repeat them byte for byte (merge_file).
GIT_ENV={"PATH":"/usr/bin:/bin","HOME":"/nonexistent","GIT_CONFIG_NOSYSTEM":"1","GIT_CONFIG_GLOBAL":"/dev/null","LC_ALL":"C"}
def committed_blobs(checkout,name):
 """Git blob ids build-service/<name> has had in the checkout's history up to HEAD, newest first; empty when git fails."""
 # 12-23, Night S (X2): the checkout's own .git/config ran a program as root (log.showSignature with gpg.program). Now a
 # fixed git and environment, no signatures, no pager and no safe.directory (git refuses a .git owned by anyone else);
 # as root git runs as the checkout's owner without groups, and never as root. A failure returns [], which counts more
 # files as uncommitted: more refusals, never fewer.
 try:
  owner={}
  if os.geteuid()==0:
   fd=open_folder(checkout)
   try:info=os.fstat(fd)
   finally:os.close(fd)
   if info.st_uid==0:return []
   owner=dict(user=info.st_uid,group=info.st_gid,extra_groups=[])
  out=subprocess.run(["/usr/bin/git","--no-pager","-C",str(checkout),"log","--no-show-signature","--format=","--raw","--no-abbrev",
                      "HEAD","--","build-service/"+name],capture_output=True,text=True,env=dict(GIT_ENV),cwd="/",stdin=subprocess.DEVNULL,**owner)
 except (OSError,ValueError,subprocess.SubprocessError):return []
 if out.returncode:return []
 # Each raw line is ":mode mode old new status"; keep the new blob before the old one so the list stays newest first.
 return list(dict.fromkeys(f for line in out.stdout.splitlines() for f in line.split()[3:1:-1]))
def git_blob(body):return hashlib.sha1(b"blob %d\0"%len(body)+body).hexdigest()
LINEAGE="install-lineage.json"
def record_lineage(install_root,tree,release,replaced=(),files_dir=None,merged_trees=(),previous=None):
 """Remember what an install changed against its tree's base, so a later tree that carries those changes is not
 taken for a rollback while the install's own release never committed (its finish failed or was cancelled)."""
 import tarfile
 tree=Path(tree);path=Path(install_root)/LINEAGE
 with tarfile.open(tree/"baseline.tar") as archive:
  base={m.name[len("v3/build-service/"):]:archive.extractfile(m).read() for m in archive.getmembers()
        if m.isfile() and m.name.startswith("v3/build-service/") and "/" not in m.name[len("v3/build-service/"):]}
 files={}
 for item in sorted(Path(files_dir or tree/"v3/build-service").iterdir()):
  if not item.is_file() or item.is_symlink() or base.get(item.name)==item.read_bytes():continue
  old=set(base.get(item.name,b"").decode("utf-8","replace").splitlines());body=item.read_bytes()
  added=sorted({l.strip() for l in body.decode("utf-8","replace").splitlines() if l.strip() and l not in old})[:4000]
  files[item.name]={"installed_blob":git_blob(body),"added":added}
 entries=json.loads(path.read_text()) if path.is_file() else []
 # The same release installed again (a second install to copy a module the first one's installer did not, 12-21)
 # goes over itself: keep the release the earlier install went over, so the revert chain still reaches it.
 if previous==release:
  previous=next((e.get("previous") for e in reversed(entries) if e.get("release")==release),None)
 entries=[e for e in entries if e.get("release")!=release][-19:]+[{"release":release,"at":time.time(),"tree":tree.name,"files":files,"replaced":list(replaced),"merged_trees":list(merged_trees),"previous":previous}]
 atomic(path,entries)
def read_lineage(install_root):
 path=Path(install_root)/LINEAGE
 try:return json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):return []
def task_states(state_root):
 """Each broker task's (task_id, status) by tree hash, read from the broker's task list; empty when unreadable."""
 try:items=json.loads((Path(state_root)/"coordination/items.json").read_text())
 except (OSError,ValueError):return {}
 def status(v):
  # Closed only means finish was submitted. Until its release job completed (committed), the task's installed
  # bytes are live: a release refused or still queued would otherwise lose them to the next install (12-18 outage).
  if v.get("status")!="closed":return v.get("status")
  job=str(v.get("job_id") or "")
  try:done=bool(re.fullmatch(r"[0-9a-f-]{36}",job)) and json.loads((Path(state_root)/(job+".json")).read_text()).get("status")=="completed"
  except (OSError,ValueError,AttributeError):done=False
  return "closed" if done else "releasing"
 now=time.time()
 def idle(v):
  try:return int(now-float(v["heartbeat"]))
  except (KeyError,TypeError,ValueError):return None
 return {k:(v.get("task_id"),status(v),idle(v)) for k,v in items.items() if isinstance(v,dict)} if isinstance(items,dict) else {}
def carried_holder(entry,tree,name,lineage,tasks):
 """The first tree merged into a tree's own earlier install (entry) whose task is still open or releasing and whose own
 install changed file name, or has left the lineage (unknown, so counted); else None. Its change to that file lives only
 in the running bytes; a file it never changed is the reinstalling tree's own to replace."""
 for t in entry.get("merged_trees") or ():
  if t==tree or ((tasks or {}).get(t) or (None,None))[1] not in ("open","releasing"):continue
  mine=[e for e in lineage if e.get("tree")==t]
  if not mine or any(name in (e.get("files") or {}) for e in mine):return t
 return None
def stale_tree(tree,installed,history=lambda name:set(),lineage=(),tasks=None,report=None):
 """Broker files a tree would revert: it differs from the installed release and did not start from it.

 A task tree is cut from the checkout at begin (baseline.tar). If another release
 was installed afterwards, the tree still carries the older bytes for files it never
 edited; installing it would silently drop that release's changes."""
 import tarfile
 tree,installed=Path(tree),Path(installed)
 with tarfile.open(tree/"baseline.tar") as archive:
  base={m.name[len("v3/build-service/"):]:archive.extractfile(m).read() for m in archive.getmembers()
        if m.isfile() and m.name.startswith("v3/build-service/") and "/" not in m.name[len("v3/build-service/"):]}
 stale=[]
 for path in sorted(installed.iterdir()):
  name="install.py" if path.name=="bootstrap.py" else path.name
  candidate=tree/"v3/build-service"/name
  if not path.is_file() or path.is_symlink() or not candidate.is_file():continue
  current=path.read_bytes()
  # A release can commit broker files without installing them; a tree cut after that commit
  # moves forward from the installed bytes when they are an earlier committed version.
  blob=git_blob(current);committed=list(history(name))
  # A tree whose base is an older commit than the installed bytes would put that older version back.
  older_base=name in base and blob in committed and git_blob(base[name]) in committed and committed.index(git_blob(base[name]))>committed.index(blob)
  if candidate.read_bytes()!=current and base.get(name)!=current and (blob not in committed or older_base):
   # Installed but never committed: the tree moves forward when it carries every line that install added.
   entry=next((e for e in reversed(list(lineage))if e.get("files",{}).get(name,{}).get("installed_blob")==blob),None)
   lines={l.strip() for l in candidate.read_bytes().decode("utf-8","replace").splitlines()}
   if entry is not None and all(l in lines for l in entry["files"][name]["added"]):continue
   # The same task reinstalling its own tree supersedes its earlier uncommitted install, unless that install carried a
   # change to this file of another task still open or releasing (12-23, Night S, S3-4: a second install of the same
   # tree dropped it): that task then holds the file like any holder, so its change is merged in, not dropped.
   own=entry is not None and entry.get("tree")==tree.name
   carried=carried_holder(entry,tree.name,name,list(lineage),tasks) if own else None
   if own and not carried:continue
   owner=(tasks or {}).get(entry.get("tree")) if entry else None;holder_tree=entry.get("tree") if entry else None
   if carried:owner,holder_tree=tasks[carried],carried
   # A stacked install also carries the bytes of every tree merged into it: they stay alive while one of those tasks is.
   if owner and owner[1] in ("closed","abandoned"):
    alive=next((t for t in entry.get("merged_trees") or () if ((tasks or {}).get(t) or (None,None))[1] in ("open","releasing")),None)
    if tree.name in (entry.get("merged_trees") or ()):
     # Another task's install went over this tree's own earlier one and has closed since (2027-01-01: a corrected install
     # waited behind its own task for good). Another live task's change to the file still holds it. Otherwise the
     # uncommitted bytes are this tree's to replace, once it starts from the newest commit; before that it is its own
     # holder, which the installers refuse: a merge could put lines back that the correction took out. Committed
     # bytes are never its own: the closed task that committed them stays the holder, so they merge in when clean.
     alive=carried_holder(entry,tree.name,name,list(lineage),tasks) or (tree.name if alive and not older_base else None)
     if alive==tree.name and name in base and committed[:1]==[git_blob(base[name])]:continue
    if alive:owner,holder_tree=tasks[alive],alive
   holder={"file":name,"tree":holder_tree,"task_id":owner[0] if owner else None,"status":owner[1] if owner else None}
   # Bytes a closed or abandoned task installed and never committed are dead: replace them, never block on them.
   # Committed bytes are never dead, even when the task that installed them has since closed.
   if owner and owner[1] in ("closed","abandoned") and not older_base:
    if report is not None:report.setdefault("replaced",[]).append(holder)
    continue
   if owner and len(owner)>2 and owner[2] is not None:holder["idle_seconds"]=owner[2]
   stale.append(name)
   if report is not None:report.setdefault("holders",{})[name]=holder
 return stale
def install_conflict(tree,installed,checkout,install_root,state_root):
 """What installing a task tree would do to the installed broker: files it would revert, each with its installing task, and dead uncommitted bytes it would replace."""
 report={}
 stale=stale_tree(tree,installed,lambda name:committed_blobs(checkout,name),read_lineage(install_root),task_states(state_root),report)
 sessions=task_sessions(state_root)
 for holder in [*report.get("holders",{}).values(),*report.get("replaced",[])]:
  if sessions.get(holder.get("tree")):holder["session"]=sessions[holder["tree"]]
 return {"stale":[report["holders"][n] for n in stale],"replaced":report.get("replaced",[])}
INSTALL_QUEUE="coordination/install-queue.json"
def install_turn(state_root,tree,tasks,now,front_seconds,blocked=False,peek=False,check_seconds=None):
 """The broker install queue (#312): ready installs go first come, first served.

 A task joins when its install is refused (blocked) or when another task waits ahead of it. Only the front task
 may install; a front that has not installed within front_seconds (park_after_minutes) of reaching the front
 drops to the back. Entries of tasks no longer open or releasing leave the line. Returns the queue entry ahead
 of this tree (with its position and line length) when this install must wait, else None; a None reply with
 blocked=False also takes this tree out of the line, since it is about to install. peek=True answers without
 changing the line (the install trial asks before anything drains). While the front's front check runs (checking_since,
 front_check_mark) its turn does not end, up to check_seconds (install_safety.front_check_timeout_seconds), so a
 check cut by a broker restart cannot hold the line."""
 check_seconds=install_safety()["front_check_timeout_seconds"] if check_seconds is None else check_seconds
 path=Path(state_root)/INSTALL_QUEUE
 try:line=json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):line=[]
 line=[e for e in line if isinstance(e,dict) and (tasks or {}).get(e.get("tree"),(None,None))[1] in ("open","releasing")]
 if blocked or (line and all(e.get("tree")!=tree for e in line)):
  if all(e.get("tree")!=tree for e in line):line.append({"tree":tree,"task_id":(tasks or {}).get(tree,(None,))[0],"queued_at":now})
 for _ in range(len(line)):
  front=line[0];front.setdefault("front_since",now)
  if front.get("tree")==tree or now-float(front["front_since"])<front_seconds or front_checking(front,now,check_seconds):break
  front.pop("front_since",None);line.append(line.pop(0))
 ahead=None
 if line and line[0].get("tree")!=tree:
  ahead={**line[0],"position":next((i+1 for i,e in enumerate(line) if e.get("tree")==tree),len(line)),"length":len(line),
         "turn_in":max(0,int(front_seconds-(now-float(line[0]["front_since"]))))}
 elif not blocked:
  line=[e for e in line if e.get("tree")!=tree]
  if line:line[0]["front_since"]=now
 if peek:return ahead
 write_install_queue(path,line)
 return ahead
def front_checking(entry,now,check_seconds):
 """Whether a queue entry's front check is running and still inside its upper limit."""
 try:return now-float(entry["checking_since"])<check_seconds
 except (KeyError,TypeError,ValueError):return False
def front_check_mark(state_root,tree,now,checking):
 """Start (checking=True) or end a tree's front check in the install queue. Ending it moves front_since on by the check's
 length, so the front timeout counts only time outside the check. Returns False when the tree is not in the line."""
 path=Path(state_root)/INSTALL_QUEUE
 try:line=json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):return False
 entry=next((e for e in line if isinstance(e,dict) and e.get("tree")==tree),None)
 if entry is None:return False
 if checking:entry["checking_since"]=now
 elif "checking_since" in entry:
  try:paused=max(0.0,now-float(entry.pop("checking_since")))
  except (TypeError,ValueError):paused=0.0
  entry["front_since"]=float(entry.get("front_since",now))+paused
 write_install_queue(path,line);return True
def yield_turn(state_root,tree,now):
 """The front tree gives its turn to the next one and goes to the back (a same-lines conflict at the front); returns
 the new front entry, or None when no other tree waits."""
 path=Path(state_root)/INSTALL_QUEUE
 try:line=json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):return None
 if len(line)<2 or line[0].get("tree")!=tree:return None
 mine=line.pop(0);mine.pop("front_since",None);mine.pop("checking_since",None);line.append(mine);line[0]["front_since"]=now
 write_install_queue(path,line);return line[0]
def write_install_queue(path,line):
 """Replace the install queue file, owned like its folder (the state root's owner), so the broker reads it and drops an
 abandoned task's entry (leave_install_queue) although root (lifecycle.py) writes it too."""
 path=Path(path);path.parent.mkdir(parents=True,exist_ok=True)
 # 12-23, Night S (X1): a link left at the old fixed install-queue.tmp made root overwrite another file and give it to
 # the broker account. Now a fresh file goes through the folder's handle, reached from / without following a link.
 folder=open_folder(path.parent)
 try:
  info=os.fstat(folder)
  write_in(folder,path.name,json.dumps(line).encode(),0o600,*((info.st_uid,info.st_gid) if os.geteuid()==0 else ()))
 finally:os.close(folder)
def leave_install_queue(state_root,tree):
 """Take a tree out of the install queue (its task was abandoned); the next entry's turn starts now."""
 path=Path(state_root)/INSTALL_QUEUE
 try:line=json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):return False
 kept=[e for e in line if isinstance(e,dict) and e.get("tree")!=tree]
 if len(kept)==len(line):return False
 if kept and line and line[0].get("tree")==tree:kept[0]["front_since"]=time.time()
 write_install_queue(path,kept);return True
def queue_refusal(ahead):
 return ("Install queue: task %s is ahead (you are %d of %d). Its turn ends when it installs or in %d s; "
         "you get a board note when its release ends. Request the install again then."%(ahead.get("task_id"),ahead["position"],ahead["length"],ahead["turn_in"]))
def describe_holder(h):
 """One short holder entry (file, installing task, status, session) so a truncated refusal still names every holder."""
 return h["file"]+"="+("task "+str(h["task_id"])+" ("+str(h["status"])+(", session "+h["session"] if h.get("session") else "")+")"
                       if h["task_id"] else "tree "+h["tree"][:12] if h["tree"] else "unrecorded")
# Seconds an open task holding uncommitted installed bytes may go without a heartbeat before its takeover is named.
HOLDER_IDLE_SECONDS=1800
# The takeover that commits an idle open holder's install (12-18: a stopped chat's install held every later install).
def takeover_hint(h):
 if not (h.get("task_id") and h.get("status")=="open" and (h.get("idle_seconds") or 0)>=HOLDER_IDLE_SECONDS):return ""
 return " Task %s has been idle %d s: build_work take_over task_id=%s, then finish it to commit its install."%(h["task_id"],h["idle_seconds"],h["task_id"])
def stale_refusal(installed,stale):
 """The stale-tree refusal: every holder first, then what clears it."""
 return ("Tree would revert uncommitted installs: "+"; ".join(describe_holder(h) for h in stale)
         +". Each clears when its task's finish is admitted; retry then, or begin a fresh task from checkout HEAD and re-apply (release "+installed[:8]+"). --allow-stale-tree only for a deliberate rollback"
         +"".join(takeover_hint(h) for h in stale))
def task_sessions(state_root):
 """Each broker task's owning session name by tree hash, read from the broker's task list; empty when unreadable.
 Local operators' tasks carry it only in their summary's [...; session=NAME; ...] provenance."""
 try:items=json.loads((Path(state_root)/"coordination/items.json").read_text())
 except (OSError,ValueError):return {}
 if not isinstance(items,dict):return {}
 def name(v):
  given=v.get("provenance").get("session_name") if isinstance(v.get("provenance"),dict) else None
  found=re.search(r"\bsession=([^;\]=]+)",str(v.get("summary") or ""))
  return given or (found.group(1).strip()[:80] if found else None)
 return {k:name(v) for k,v in items.items() if isinstance(v,dict)}
# Another still-open task whose uncommitted install is the broker now running; an install over it stacks (merges it in).
def foreign_install(tree,lineage,tasks,sessions=None,running=None):
 entries=list(lineage or [])
 if not entries:return None
 # A reverted install is no longer the running release, so it holds nothing.
 if running is not None and entries[-1].get("release")!=running:return None
 last=entries[-1].get("tree");owner=(tasks or {}).get(last)
 if not last or last==Path(tree).name or not owner or owner[1] not in ("open","releasing"):return None
 holder={"tree":last,"task_id":owner[0],"status":owner[1],"session":(sessions or {}).get(last)}
 if len(owner)>2 and owner[2] is not None:holder["idle_seconds"]=owner[2]
 return holder
def decision_parked(job,now,hold_seconds):
 """A release paused for a decision (UI tests failed twice, or a source synchronization) before any deployment
 effect, for at least hold_seconds (install_safety.decision_hold_seconds): it gives up its queue place and no longer
 holds installs. Its receipt survives a broker restart; decided, it is requeued with its first created_at, so it
 gets its place back."""
 if job.get("status")!="needs_decision" or job.get("effects_started"):return False
 since=(job.get("ui_test_failure") or {}).get("at") or job.get("synchronization_at") or job.get("finished_at") or job.get("created_at") or 0
 try:return now-float(since)>=hold_seconds
 except (TypeError,ValueError):return True
# Whether a job receipt keeps the broker busy for an install: release work does, a running check is requeued instead,
# and a release parked on a decision (decision_parked) stops holding it once its hold time is over.
def holds_install(job,now=None,hold_seconds=None):
 status=job.get("status")
 if status=="needs_decision":
  hold=install_safety().get("decision_hold_seconds",300) if hold_seconds is None else hold_seconds
  return not decision_parked(job,time.time() if now is None else now,hold)
 if status=="running":return job.get("operation")!="check"
 return status=="queued" and bool(job.get("effects_started"))
BOOT_PIN="50-reviewed-broker-release.conf"
# System folders install writes outside the release folder; install_effects (`lifecycle.py effects`) names its paths
# from the same values (12-23, Night S).
UNIT_ROOT="/etc/systemd/system";LIB_ROOT="/var/lib/webagent"
# Root-owned tool copies: (folder, release file, unit to restart, installed name). Release keys run the operator shell
# (sudoers pins its path); webagent-dev-supply-chain-scan.timer runs the scan as ar (report-only).
TOOLS=(("/usr/local/lib/webagent-ops","operator_shell.py",None,"operator_shell.py"),("/usr/local/sbin","artifact_prune.py",None,"v3-artifact-prune"),
       ("/usr/local/sbin","supply_chain_scan.py",None,"v3-supply-chain-scan"))
def boot_pin(value,unit_root="/etc/systemd/system"):
 """Plan repointing the boot host's release drop-in at value's release: (unit, drop-in, old, new, boot host), or None when absent.

 Only a drop-in naming exactly one boot_host.py under this installation's releases is rewritten;
 any other content fails closed rather than overwriting an operator edit."""
 import re
 unit="webagent-boot-"+value["instance"]+".service";folder=Path(unit_root)/(unit+".d");path=folder/BOOT_PIN
 if folder.is_symlink() or path.is_symlink():raise PermissionError("Boot drop-in symlink")
 if not path.exists():return None
 if not path.is_file():raise PermissionError("Boot drop-in is not a regular file")
 old=path.read_text();pattern=re.compile(re.escape(str(Path(value["install_root"])/"releases"))+r"/[0-9a-f]{64}/boot_host\.py(?=\s|$)")
 if len(pattern.findall(old))!=1:raise ValueError("Boot drop-in does not pin exactly one reviewed boot host")
 host=Path(value["service_dir"])/"boot_host.py"
 return unit,path,old,pattern.sub(lambda _:str(host),old),host
def repoint_boot(plan,backup,run=subprocess.run):
 """Back up and atomically rewrite the boot pin, reload systemd and restart only the boot host (app containers untouched)."""
 unit,path,old,new,host=plan
 if old==new:return {"drop_in":str(path),"changed":False}
 if host.is_symlink() or not host.is_file():raise FileNotFoundError("Installed boot host unavailable")
 atomic(backup,old);atomic(path,new)
 run(["systemctl","daemon-reload"],check=True)
 # An operator-stopped boot host stays stopped. A running or failed one restarts on the new
 # release; a stale pin may have left it start-limited, which reset-failed clears.
 state=run(["systemctl","is-active",unit],check=False,capture_output=True,text=True).stdout.strip()
 if state=="inactive":return {"drop_in":str(path),"changed":True,"previous":str(backup),"restarted":None}
 run(["systemctl","reset-failed",unit],check=False);run(["systemctl","restart",unit],check=True)
 return {"drop_in":str(path),"changed":True,"previous":str(backup),"restarted":unit}
def install_board(value,service_dir,unit_root="/etc/systemd/system",run=subprocess.run,lib_root="/var/lib/webagent"):
 """Install the blocker board service from this release: its code at a fixed path and its unit.

 The board restarts only when its code or unit changed, so a broker install that leaves
 board_host.py alone never interrupts it (it is how sessions talk while the broker is away)."""
 source=Path(service_dir)/"board_host.py"
 if not source.is_file() or source.is_symlink():return {"board":"absent"}
 folder=Path(lib_root)/value["instance"]/"board-service"
 if folder.is_symlink():raise PermissionError("Board service directory symlink")
 folder.mkdir(mode=0o755,parents=True,exist_ok=True);os.chmod(folder,0o755)
 target=folder/"board_host.py";body=source.read_bytes()
 changed=not target.exists() or target.read_bytes()!=body
 if changed:
  copy=folder/"board_host.py.new";copy.write_bytes(body);copy.chmod(0o644);os.replace(copy,target)
 name="webagent-board-"+value["instance"]+".service";unit=Path(unit_root)/name
 if unit.is_symlink():raise PermissionError("Board unit symlink")
 text=("[Unit]\nDescription=WebAgent blocker board "+value["instance"]+"\n\n[Service]\nType=simple\n"
       "Environment=WEBAGENT_BUILD_CONFIG="+os.environ.get("WEBAGENT_BUILD_CONFIG","/etc/webagent/development/build-service.json")+"\n"
       "ExecStart=/usr/bin/python3 -I "+str(target)+"\nRestart=always\nRestartSec=2\nUMask=0077\n\n[Install]\nWantedBy=multi-user.target\n")
 if not unit.exists() or unit.read_text()!=text:
  unit.write_text(text);unit.chmod(0o644);changed=True;run(["systemctl","daemon-reload"],check=True)
 run(["systemctl","enable",name],check=False)
 state=run(["systemctl","is-active",name],check=False,capture_output=True,text=True).stdout.strip()
 if changed or state!="active":
  run(["systemctl","reset-failed",name],check=False);run(["systemctl","restart",name],check=True)
 return {"board":name,"changed":changed,"restarted":changed or state!="active"}
def install_nightly_tests(value,service_dir,owner,unit_root="/etc/systemd/system",run=subprocess.run):
 """Install the nightly opt-in test timer: buildctl nightly-tests as the checkout owner, report-only.

 It only asks the broker for listed test groups on the published source; the broker admits them
 at the lowest CPU weight and never beside a release build. Units are rewritten only when changed."""
 instance=value["instance"];base="webagent-"+("dev"if instance=="development"else instance)+"-opt-in-tests"
 config=os.environ.get("WEBAGENT_BUILD_CONFIG","/etc/webagent/development/build-service.json")
 texts={base+".service":("[Unit]\nDescription=Run the listed opt-in test groups on the published v3 source (report only)\nAfter=docker.service\n\n"
        "[Service]\nType=oneshot\nUser="+owner+"\nEnvironment=WEBAGENT_BUILD_CONFIG="+config+"\n"
        "ExecStart=/usr/bin/python3 -I "+str(Path(service_dir)/"buildctl.py")+" nightly-tests\nNice=19\nIOSchedulingClass=idle\nTimeoutStartSec=9h\n"),
        base+".timer":("[Unit]\nDescription=Run the listed opt-in test groups nightly\n\n[Timer]\nOnCalendar=*-*-* 02:40:00\nRandomizedDelaySec=15min\nPersistent=true\n\n"
        "[Install]\nWantedBy=timers.target\n")}
 changed=False
 for name,text in texts.items():
  unit=Path(unit_root)/name
  if unit.is_symlink():raise PermissionError("Opt-in test unit symlink")
  if not unit.exists() or unit.read_text()!=text:unit.write_text(text);unit.chmod(0o644);changed=True
 if changed:run(["systemctl","daemon-reload"],check=True)
 run(["systemctl","enable","--now",base+".timer"],check=False)
 # The daily docs reviewer run is retired: take away the timer an earlier install wrote.
 old=[Path(unit_root)/(base.replace("opt-in-tests","docs-review")+kind)for kind in (".timer",".service")]
 if any(unit.exists()for unit in old):
  run(["systemctl","disable","--now",old[0].name],check=False)
  for unit in old:unit.unlink(missing_ok=True)
  run(["systemctl","daemon-reload"],check=True);changed=True
 return {"timer":base+".timer","changed":changed}
# Broker install safety (build-service/README.md "Install trial, stacking and automatic rollback"): a trial run of the
# new broker before the swap, stacking over another open task's uncommitted install, and the automatic revert rules.
SAFETY_DEFAULTS={"trial_ui_fixture":"web/shell/signed-out.browser.test.mjs","trial_timeout_seconds":600,
 "rollback_window_seconds":7200,"rollback_min_tasks":2,"unreleased_limit_seconds":3600,"decision_hold_seconds":300,
 "front_check_timeout_seconds":1200}
# Reviewed defaults that changed (key: (old, new)). Installers freeze the defaults into the live config, so a live value
# still equal to the old default was not chosen by an operator: it reads as the new one, and the next install writes the
# new one (12-21: 3 h became 60 min, since an unreleased install no longer holds other releases after its grace).
SUPERSEDED_SAFETY_DEFAULTS={"unreleased_limit_seconds":(10800,3600)}
def install_safety(scheduler=None):
 """scheduler.install_safety over this release's reviewed defaults (scheduler-defaults.json -> install_safety)."""
 try:reviewed=json.loads(Path(__file__).with_name("scheduler-defaults.json").read_text()).get("install_safety",{})
 except (OSError,ValueError,AttributeError):reviewed={}
 given=scheduler.get("install_safety") if isinstance(scheduler,dict) else None
 return {**SAFETY_DEFAULTS,**(reviewed if isinstance(reviewed,dict) else {}),**current_safety(given)}
def current_safety(given):
 """The live install_safety overrides without values that are only a superseded reviewed default."""
 given=dict(given) if isinstance(given,dict) else {}
 for key,(old,new) in SUPERSEDED_SAFETY_DEFAULTS.items():
  if given.get(key)==old:given.pop(key)
 return given
def superseded_written(value):
 """The config an install writes: a frozen superseded install_safety default replaced by the new one."""
 scheduler=value.get("scheduler") if isinstance(value,dict) else None
 safety=scheduler.get("install_safety") if isinstance(scheduler,dict) else None
 if not isinstance(safety,dict):return value
 newer={k:new for k,(old,new) in SUPERSEDED_SAFETY_DEFAULTS.items() if safety.get(k)==old}
 return {**value,"scheduler":{**scheduler,"install_safety":{**safety,**newer}}} if newer else value
# The staged copy (12-23, Night S; build-service/README.md): the root helper copies a task's approved broker files once
# into install_root/staged/<request id>/<tree>/: v3/build-service (no bytecode, owner root, files 0644, folders 0755) and
# a baseline.tar of its base's v3/build-service and v3/tests members, then runs trial and install with --staged. From
# then on both read only that copy. The helper looks for this line to know this lifecycle.py can.
STAGED_INSTALL = 1
STAGED_ID=re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}")
# Folders root reads or copies (12-23, Night S): each entry is opened through its folder's handle with O_NOFOLLOW, so a
# link the broker account swaps in is refused, never followed. ROOT_UID is the owner a root-only copy has (tests set
# their own uid); COPY_LIMITS bounds a copy or a read: bytes per file, bytes in all, entries.
ROOT_UID=0
COPY_LIMITS=(16<<20,4<<30,200000)
def read_fd(fd,limit,path):
 """All bytes of an open regular file; refuses past limit (it may grow while it is read)."""
 chunks=[];total=0
 while data:=os.read(fd,1<<20):
  total+=len(data);chunks.append(data)
  if total>limit:raise PermissionError("%s is over %d bytes"%(path,limit))
 return b"".join(chunks)
def open_entry(parent,name,path,owners=None,root_only=False,folder=None):
 """(fd, stat) of name in an open folder, never following a link: only a folder or a regular file with one link (folder
 True or False asks for one of them), owned by a uid in owners (None: any) and, root_only, not writable by group or
 others. Anything else refuses, naming path."""
 import stat
 try:kind=os.stat(name,dir_fd=parent,follow_symlinks=False)
 except OSError as error:raise PermissionError("%s cannot be read (%s)"%(path,error.strerror)) from None
 is_dir=stat.S_ISDIR(kind.st_mode)
 if not (is_dir or stat.S_ISREG(kind.st_mode)) or folder not in (None,is_dir):
  raise PermissionError("%s is a link or not a %s"%(path,{True:"folder",False:"file"}.get(folder,"file or folder")))
 try:fd=os.open(name,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC|(os.O_DIRECTORY if is_dir else os.O_NONBLOCK),dir_fd=parent)
 except OSError as error:raise PermissionError("%s changed while read (%s)"%(path,error.strerror)) from None
 info=os.fstat(fd)
 why=("it changed while read" if (info.st_dev,info.st_ino,stat.S_IFMT(info.st_mode))!=(kind.st_dev,kind.st_ino,stat.S_IFMT(kind.st_mode))
      else "it has more than one link" if not is_dir and info.st_nlink!=1
      else "it is owned by uid %d"%info.st_uid if owners is not None and info.st_uid not in owners
      else "it is writable by group or others" if root_only and info.st_mode&0o022 else None)
 if why:os.close(fd);raise PermissionError("%s is refused: %s"%(path,why))
 return fd,info
def copy_folder(source,dest,owners=None,skip=lambda depth,name:name=="__pycache__",seen=None):
 """Copy a folder as root without following a link (12-23, Night S X6): every entry through open_entry, owned by a uid
 in owners (None: the source folder's own owner), within COPY_LIMITS (seen carries the counts across calls); skip(depth,
 name) leaves an entry out. dest is created (0755) in an existing folder; files are written 0644."""
 import stat
 limit,most,cap=COPY_LIMITS;seen=[0,0] if seen is None else seen;source,dest=Path(source),Path(dest)
 def copy(src,dst,path,depth):
  for name in sorted(os.listdir(src)):
   if skip(depth,name):continue
   seen[0]+=1
   if seen[0]>cap:raise PermissionError("more than %d entries under %s"%(cap,source))
   fd,info=open_entry(src,name,path/name,owners)
   try:
    if stat.S_ISDIR(info.st_mode):
     os.mkdir(name,0o700,dir_fd=dst);sub=os.open(name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC,dir_fd=dst)
     try:os.fchmod(sub,0o755);copy(fd,sub,path/name,depth+1)
     finally:os.close(sub)
     continue
    body=read_fd(fd,limit,path/name);seen[1]+=len(body)
    if seen[1]>most:raise PermissionError("more than %d bytes under %s"%(most,source))
    out=os.open(name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC,0o600,dir_fd=dst)
    try:
     view=memoryview(body)
     while view:view=view[os.write(out,view):]
     os.fchmod(out,0o644)
    finally:os.close(out)
   finally:os.close(fd)
 try:
  top=open_folder(source)
  try:
   owners={os.fstat(top).st_uid} if owners is None else set(owners)
   parent=open_folder(dest.parent)
   try:os.mkdir(dest.name,0o700,dir_fd=parent);out=os.open(dest.name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC,dir_fd=parent)
   finally:os.close(parent)
   try:os.fchmod(out,0o755);copy(top,out,source,0)
   finally:os.close(out)
  finally:os.close(top)
 except PermissionError as error:raise PermissionError("Copy refused: %s"%error) from None
def staged_tree(value,tree,staged):
 """Check the --staged copy before anything joins the queue, holds, drains or stops: DIR is exactly
 install_root/staged/<id>, and every folder from / through DIR/<tree>/v3/build-service and every entry in it (and
 DIR/<tree>/baseline.tar) is ROOT_UID's, not writable by group or others and not a link. Returns (DIR/<tree>, the copy's
 digest: sha256 over each build-service file's relative path, size and bytes in name order, bytecode left out)."""
 import stat
 where,place=Path(str(staged)),Path(value["install_root"])/"staged"
 if not re.fullmatch(r"[0-9a-f]{64}",str(tree)) or where.parent!=place or not STAGED_ID.fullmatch(where.name):
  raise PermissionError("Staged copy refused: %s is not %s/<id> for tree %s"%(where,place,str(tree)[:12]))
 digest=hashlib.sha256();seen=[0,0];limit,most,cap=COPY_LIMITS;fds=[]
 def walk(folder,path,parts):
  for name in sorted(os.listdir(folder)):
   seen[0]+=1
   if seen[0]>cap:raise PermissionError("more than %d entries under %s"%(cap,path))
   fd,info=open_entry(folder,name,path/name,{ROOT_UID},True)
   try:
    if stat.S_ISDIR(info.st_mode):walk(fd,path/name,parts+(name,));continue
    body=read_fd(fd,limit,path/name);seen[1]+=len(body)
    if seen[1]>most:raise PermissionError("more than %d bytes under %s"%(most,path))
    # Bytecode is never approved bytes: checked like the rest, left out of the digest.
    if "__pycache__" not in parts:digest.update("/".join(parts+(name,)).encode()+b"\0%d\0"%len(body)+body)
   finally:os.close(fd)
 try:
  fds.append(open_folder(where,root_owned=True));path=where
  for name in (tree,"v3","build-service"):path=path/name;fds.append(open_entry(fds[-1],name,path,{ROOT_UID},True,True)[0])
  os.close(open_entry(fds[1],"baseline.tar",where/tree/"baseline.tar",{ROOT_UID},True,False)[0])
  walk(fds[-1],path,())
 except OSError as error:
  raise PermissionError("Staged copy refused: "+(str(error) if isinstance(error,PermissionError) else "%s: %s"%(where,error))) from None
 finally:
  for fd in fds:os.close(fd)
 return where/tree,digest.hexdigest()
def is_staged(value,tree_dir):
 """Whether tree_dir is a staged copy (install_root/staged/<id>/<tree>), whose install bytes stay root's."""
 return Path(tree_dir).parent.parent==Path(value["install_root"])/"staged"
def merge_file(ours,base,theirs,folder):
 """`git merge-file -p ours base theirs` on three byte strings, written as files of those names in a fresh folder inside
 folder (git's working folder too). Returns the merged bytes, or None on a conflict or a git error."""
 import tempfile
 with tempfile.TemporaryDirectory(prefix=".merge-",dir=folder) as scratch:
  for name,body in (("ours",ours),("base",base),("theirs",theirs)):Path(scratch,name).write_bytes(body)
  out=subprocess.run(["/usr/bin/git","merge-file","-p","ours","base","theirs"],cwd=scratch,env=dict(GIT_ENV),capture_output=True,timeout=60)
 return out.stdout if out.returncode==0 else None
def release_file(folder,name):
 """name's bytes in a broker release folder (install.py is bootstrap.py there), reached from / without following a link;
 None when that release has no such file. A missing folder raises FileNotFoundError."""
 top=open_folder(folder);name="bootstrap.py" if name=="install.py" else name
 try:
  try:os.stat(name,dir_fd=top,follow_symlinks=False)
  except FileNotFoundError:return None
  fd,_=open_entry(top,name,Path(folder)/name,folder=False)
  try:return read_fd(fd,COPY_LIMITS[0],Path(folder)/name)
  finally:os.close(fd)
 finally:os.close(top)
def ancestry(install_root,running):
 """The running release, then each release an install went over (install-lineage.json "previous"), newest first. A name
 must match the same rule as host_helper.py's ancestry (12-23, Night R), so both walk the same releases."""
 entries=read_lineage(install_root);chain=[running]
 while len(chain)<=len(entries):
  previous=next((e.get("previous") for e in reversed(entries) if isinstance(e,dict) and e.get("release")==chain[-1]),None)
  if not isinstance(previous,str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}",previous) or previous in chain:break
  chain.append(previous)
 return chain
def base_refusals(value,tree_dir,installed,stale):
 """A3 (12-23, Night S): the holders whose file F has a merge base (the tree's baseline.tar) with changes no installed
 release has. The base counts when, for some release P in the running release's ancestry, merge_file(ours = the base's
 F, base = P's F, theirs = the running F) gives the running F back unchanged: the base's own changes are live already.
 Otherwise a merge on it could undo a live change: a crafted base, or a committed fix never installed. ours == base is
 never exempt (that is exactly the crafted-base drop). A member missing from the base counts as missing, not empty:
 only a release without F matches it."""
 base=tree_base(tree_dir);installed=Path(installed);releases=Path(value["install_root"])/"releases"
 folder=Path(value["install_root"])/"merged";chain=ancestry(value["install_root"],installed.name);refused=[]
 for h in stale:
  name=h["file"];ours=base.get(name);live=False
  # An unreadable or linked running release proves nothing either: the holder refuses as StackBase, with the rebase text.
  try:theirs=release_file(installed,name)
  except (FileNotFoundError,PermissionError):theirs=None
  for release in chain if theirs is not None else ():
   # A release folder that is gone, or that is not plain files (a link), proves nothing: skipped, as the host helper's
   # base_live skips it (12-23, Night R).
   try:older=release_file(installed if release==installed.name else releases/release,name)
   except (FileNotFoundError,PermissionError):continue
   if (older is None)==(ours is None) and (ours is None or merge_file(ours,older,theirs,folder)==theirs):live=True;break
  if not live:refused.append(h)
 return refused
def merge_holders(tree,installed,stale,dest):
 """Copy a tree's broker files to dest and three-way merge each holder's installed bytes into the copy; return the
 holders that did not merge cleanly. The copy never follows a link (copy_folder: the tree folder owner's files, no
 bytecode) and each merge is merge_file in a fresh folder beside dest, as the host helper repeats it (12-23, Night S)."""
 tree,installed,dest=Path(tree),Path(installed),Path(dest)
 base=tree_base(tree)
 if dest.exists():shutil.rmtree(dest)
 dest.parent.mkdir(parents=True,exist_ok=True);copy_folder(tree/"v3/build-service",dest)
 failed=[];folder=open_folder(dest)
 try:
  for h in stale:
   name=h["file"];theirs=release_file(installed,name)
   if theirs is None:raise FileNotFoundError("The running broker release has no "+name)
   out=merge_file((dest/name).read_bytes(),base.get(name,b""),theirs,dest.parent)
   if out is None:failed.append(h);continue
   write_in(folder,name,out,0o644)
 finally:os.close(folder)
 return failed
def stack(value,tree_dir,installed,stale):
 """Stacking: merge every holder's installed bytes into a copy of the tree's broker files (install_root/merged/<tree>)
 instead of refusing; a holder that changes the same lines refuses (StackConflict), and so does a merge base with
 changes no installed release has (StackBase). The copy of a task tree is owned like task trees; the copy of a staged
 copy stays root's (12-23, Night S)."""
 secure_dirs(Path(value["install_root"])/"merged");os.chmod(Path(value["install_root"])/"merged",0o755)
 merged=Path(value["install_root"])/"merged"/Path(tree_dir).name
 own=[h for h in stale if h.get("tree")==Path(tree_dir).name]
 if own:
  steward_spool(value["state_root"],"install_refused",{"tree":Path(tree_dir).name,"reason":"older than the newest commit over its own earlier install","holders":own})
  raise StackBase("Stacked install refused, nothing installed: this task's earlier version of "+", ".join(h["file"] for h in own)
   +" is still installed and other changes were committed since; apply again to rebase, then install again")
 unlive=base_refusals(value,tree_dir,installed,stale)
 if unlive:
  steward_spool(value["state_root"],"install_refused",{"tree":Path(tree_dir).name,"reason":"merge base matches no installed release","holders":unlive})
  raise StackBase("Stacked install refused, nothing installed: "+"; ".join(
   "the task's base for %s matches no installed broker release, so a merge could undo a change; apply again to rebase, or install after %s commits"
   %(h["file"],"task %s (session %s)"%(h["task_id"],h.get("session") or "unknown") if h.get("task_id") else "tree "+str(h.get("tree"))[:12]) for h in unlive))
 failed=merge_holders(tree_dir,installed,stale,merged)
 if failed:
  raise StackConflict(stale_refusal(Path(installed).name,failed),failed)
 # A staged install reads root's files only (install.py staged), and the service account can read them (0644/0755).
 if is_staged(value,tree_dir):return merged
 # The installer reads a task tree's broker files only as the service account's, so the copy gets that owner: its files
 # first, the folder last, so no entry can be swapped for a link while root still changes owners in it (review L4).
 import stat
 svc=pwd.getpwnam(value["service_account"]);fd=open_folder(merged)
 try:
  for name in os.listdir(fd):
   if stat.S_ISREG(os.stat(name,dir_fd=fd,follow_symlinks=False).st_mode):os.chown(name,svc.pw_uid,svc.pw_gid,dir_fd=fd,follow_symlinks=False)
  os.fchown(fd,svc.pw_uid,svc.pw_gid);os.fchmod(fd,0o755)
 finally:os.close(fd)
 return merged
def conflict_refused(value,tree,holders):
 """Record a same-lines conflict that ends the install. One that only waits is no refusal: the event would end the
 task's release-when-live order although the install still goes live (#611)."""
 steward_spool(value["state_root"],"install_refused",{"tree":tree,"reason":"another task's uncommitted install changes the same lines","holders":holders})
class StackConflict(RuntimeError):
 """A holder changed the same lines as the installing tree; .holders names each one."""
 def __init__(self,text,holders):super().__init__(text);self.holders=holders
class StackBase(RuntimeError):
 """A3: a merge base with changes no installed release has; the install refuses (it never waits) and the task rebases."""
# The install trial's exit status for "wait, then try again" (sysexits EX_TEMPFAIL): the host helper keeps the request.
TRIAL_WAIT=75
def stacked_trees(stale,lineage):
 """Trees whose uncommitted bytes a stacked install carries: each holder's, and those its own install carried."""
 trees={h["tree"] for h in stale if h.get("tree")}
 return sorted(trees|{t for e in lineage or () if e.get("tree") in trees for t in e.get("merged_trees") or ()})
# Broker files each trial stage runs; changed broker code outside these lists runs every stage.
TRIAL_STAGES=("startup","stage_assets","ui_mount","deploy_dry_run")
TRIAL_FILES={"stage_assets":{"release.py","host.py","engine_components.py","monitoring_component.py","config.py"},
 "ui_mount":{"release.py","host.py","ui_publication.py","ui_policy.py","ui-test.Dockerfile","config.py"},
 "deploy_dry_run":{"release.py","host.py","executor.py","deploy.py","install.py","ui_publication.py","config.py"}}
def trial_stages(changed):
 """The trial stages for a change to these broker files (names in build-service/); none for docs alone."""
 code={n for n in changed if not n.endswith(".md")}
 if not code:return []
 if code-set().union(*TRIAL_FILES.values()):return list(TRIAL_STAGES)
 # The start-up check runs for every code change; the frozen release copy is every later stage's input.
 return [s for s in TRIAL_STAGES if s in ("startup","stage_assets") or TRIAL_FILES[s]&code]
def installer_files(text):
 """The broker files an installer's source copies into a release: those it publishes by name and its INSTALLED_MODULES
 list (installers before 12-21: the `for name in ("config.py",...)` copy loop)."""
 names=set(re.findall(r'publish\(\s*service\s*,\s*"([\w.\-]+)"',text))
 for group in re.findall(r'INSTALLED_MODULES\s*=\s*\(([^)]*)\)',text)+re.findall(r'for name in \(("config\.py"[^)]*)\)',text):
  names|=set(re.findall(r'"([\w.\-]+)"',group))
 return names
def startup_check(installer,code,scratch):
 """Would a release built from code by this installer start? (12-21: release cc2b8b55 crashed at every start for two
 minutes: the running installer did not copy the new retention.py, which scheduler.py loaded at import.) Takes the files
 the installer copies, checks every sibling module they load (sibling("x"), _broker_module_file("x.py"),
 with_name("x.py")) is among them unless the load is guarded (try: ... except FileNotFoundError), and loads
 scheduler.py from a folder holding only those files."""
 code=Path(code);folder=Path(scratch)
 source=lambda name:code/("install.py" if name=="bootstrap.py" else name)
 copied={n for n in installer_files(Path(installer).read_text()) if source(n).is_file()}
 present=copied|({"install.py"} if "bootstrap.py" in copied else set())
 refs={}
 for name in sorted(n for n in copied if n.endswith(".py")):
  text=source(name).read_text()
  wanted={m+".py" for m in re.findall(r'\bsibling\("(\w+)"\)',text)}
  wanted|=set(re.findall(r'_broker_module_file\("([\w.]+\.py)"\)',text))|set(re.findall(r'with_name\("([\w.]+\.py)"\)',text))
  for item in wanted:refs.setdefault(item,set()).add(name)
 missing={item:sorted(by) for item,by in refs.items() if item not in present and (code/item).is_file()}
 guarded=lambda item,by:re.search(r'try:\s*\w+\s*=\s*sibling\("'+re.escape(item[:-3])+r'"\)\s*\n?\s*except FileNotFoundError',source(by).read_text())
 unguarded={item:by for item,by in missing.items() if not any(guarded(item,b) for b in by)}
 remove_tree(folder);folder.mkdir(parents=True,mode=0o700)
 try:
  for name in copied:shutil.copyfile(source(name),folder/name)
  module("startup_check_scheduler",folder/"scheduler.py");load="ok"
 except Exception as error:load=type(error).__name__+": "+str(error)[:300]
 finally:remove_tree(folder)
 return {"copied":len(copied),"missing":missing,"unguarded":unguarded,"load":load}
def code_digest(folder):
 """SHA-256 over a broker code folder's file names and bytes."""
 digest=hashlib.sha256()
 for path in sorted(Path(folder).iterdir()):
  if path.is_file() and not path.is_symlink() and path.suffix!=".pyc":digest.update(path.name.encode()+b"\0"+path.read_bytes()+b"\0")
 return digest.hexdigest()
def current_release_blob(state_root):
 """The live release's source archive: the newest completed or adopted release's candidate.tar (as the broker picks it)."""
 state=Path(state_root);rows=[]
 for path in state.glob("*.json"):
  if not re.fullmatch(r"[0-9a-f-]{36}\.json",path.name):continue
  try:job=json.loads(path.read_text())
  except (OSError,ValueError):continue
  if isinstance(job,dict) and job.get("isolated") and (job.get("status")=="completed" or job.get("operator_adopted_at")):
   rows.append((job.get("finished_at") or job.get("created_at") or 0,str(job.get("job_id"))))
 for _,job in sorted(rows,reverse=True):
  if (state/job/"candidate.tar").is_file():return (state/job/"candidate.tar").read_bytes()
 raise RuntimeError("no live release source archive to try the new broker against")
def frozen(root,folders=0o555):
 """Serve modes (Runner.readable_assets): files 0444, or 0555 when executable; folders 0555 by default, the strictest
 copy a stage may meet (12-19: a UI-test mount copy wrote into 0444 files and every release's UI stage failed)."""
 for path in [Path(root),*Path(root).rglob("*")]:
  if path.is_symlink():continue
  if path.is_dir():path.chmod(folders)
  else:path.chmod(0o555 if path.stat().st_mode&0o111 else 0o444)
def remove_tree(root):
 """Remove a copy whose folders may be read-only."""
 import shutil
 root=Path(root)
 if not root.exists() or root.is_symlink():return
 for path in [root,*root.rglob("*")]:
  if path.is_dir() and not path.is_symlink():path.chmod(0o700)
 shutil.rmtree(root,ignore_errors=True)
TRIAL_TRACER="// install trial: fixture reads are not traced\n"
def run_trial(code,value,settings,stages,scratch):
 """The trial itself, as the service account: the candidate broker's release.py (from code) freezes the live release,
 prepares the UI-test mount from that read-only copy and runs one real fixture, and dry-runs a deploy's asset freeze.
 Returns seconds per stage; raises RuntimeError naming the stage that failed."""
 code,scratch=Path(code),Path(scratch);report={};stage="load"
 try:
  if "startup" in stages:
   # The running installer (this release's) is the one that will copy the files.
   stage="startup";started=time.time()
   check=startup_check(installation_entry(Path(__file__).resolve().parent),code,scratch/"startup")
   if check["unguarded"] or check["load"]!="ok":
    raise RuntimeError("the new release would not start: "+("modules the running installer does not copy: "+json.dumps(check["unguarded"])+" (add each to install.py INSTALLED_MODULES and load it guarded for this first install); " if check["unguarded"] else "")
                       +("scheduler.py does not load from the copied files: "+check["load"] if check["load"]!="ok" else ""))
   report[stage]=round(time.time()-started,1)
  stage="load"
  release=module("trial_release",code/"release.py")
  stage="stage_assets";started=time.time()
  blob=current_release_blob(value["state_root"]);assets=scratch/"assets"
  copy=release.stage_assets(assets,str(uuid.uuid4()),blob,lambda _:None)
  frozen(copy);report[stage]=round(time.time()-started,1)
  if "ui_mount" in stages:
   stage="ui_mount";started=time.time();fixture="v3/"+settings["trial_ui_fixture"]
   image=(value.get("scheduler") or {}).get("ui_test_image")
   if not isinstance(image,str) or not re.fullmatch(r"sha256:[a-f0-9]{64}",image):raise RuntimeError("no pinned UI test image (scheduler.ui_test_image)")
   mount=release.ui_test_mount(copy,scratch/"ui-test-mounts",TRIAL_TRACER)
   if not (mount/fixture).is_file():raise RuntimeError("trial fixture "+fixture+" is not in the live release (install_safety.trial_ui_fixture)")
   out=subprocess.run(release.ui_test_command(mount,image,value["app_uid"],value["app_gid"],[],[fixture]),capture_output=True,text=True,timeout=settings["trial_timeout_seconds"])
   if out.returncode:raise RuntimeError("fixture "+fixture+" failed: "+(out.stdout+out.stderr)[-1500:])
   report[stage]=round(time.time()-started,1)
  if "deploy_dry_run" in stages:
   stage="deploy_dry_run";started=time.time();job=str(uuid.uuid4())
   candidate,_=release.candidate(blob,blob,blob,lambda _:None,allow_empty=True)
   destination=release.stage_assets(assets,job,candidate,lambda _:None)
   # A retried release freezes into its existing folder again: the same bytes must be accepted.
   release.stage_assets(assets,job,candidate,lambda _:None)
   frozen(destination,0o755);release.write_source_receipt(destination,job,hashlib.sha256(candidate).hexdigest())
   report[stage]=round(time.time()-started,1)
 except Exception as error:
  raise RuntimeError(stage+": "+type(error).__name__+": "+str(error)[-1500:]) from None
 return report
def trial_receipt(install_root,tree):return Path(install_root)/"trials"/(Path(tree).name+".json")
def board_note(value,task,text,passive=False):
 """Best effort: one board note on task from the broker (the board trusts root as the broker). A passive one is
 information only and wakes no session."""
 import socket,struct
 if not task:return
 try:
  with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as connection:
   connection.settimeout(5);connection.connect(str(Path(value["runtime_root"]).parent/"board"/"board.sock"))
   # Only root is the board (#438: another account can swap the folder its socket lies in).
   if struct.unpack("3i",connection.getsockopt(socket.SOL_SOCKET,socket.SO_PEERCRED,12))[1]!=0:return
   connection.sendall(json.dumps({"action":"post","author":"broker","verified":True,"to_task":task,"text":text[:1000],**({"passive":True} if passive else {})}).encode()+b"\n")
   connection.makefile("rb").readline(65536)
 except (OSError,ValueError,KeyError):pass
def carry_live_keys(value,reviewed_config,config_path):
 """The installer runs the RUNNING release's config.py, which builds the config this install writes and the new
 release starts with. A key that copy drops (retired there, still read by the new release) was lost from that
 config, so the new release refused it and no install could ever go through (12-20: worker_control under the
 first C1 text blocked every install). The new release's own load() reads the live file, and each top-level
 key it keeps that the installer's view lacks is carried over; the installer's own values stay as they are."""
 if not config_path or not Path(config_path).exists():return dict(value)
 live=reviewed_config.load(str(config_path))
 # load() returns validate()'s output, which adds keys derived from the accounts; those are not settings, so they
 # are never carried (carrying them made every install after 283f1747 refuse the config, 12-21).
 derived=set(getattr(reviewed_config,"DERIVED_KEYS",("service_uid","service_gid","service_home","source_uid")))
 return {**{k:v for k,v in live.items() if k not in value and k not in derived},**value}
def late_changes(value,loaded,config_path,check):
 """value with the scheduler settings changed in the live file since its bytes `loaded` were read (#1066: an install
 wrote its older copy over them). Both releases must accept the result, as they did without the changes."""
 if loaded is None or Path(config_path).read_bytes()==loaded:return value
 old,new=(json.loads(body).get("scheduler")or{} for body in (loaded,Path(config_path).read_bytes()))
 changed=[k for k in {**old,**new} if (k in old,old.get(k))!=(k in new,new.get(k)) and k not in getattr(cfg,"IGNORED_SCHEDULER_KEYS",())]
 policy={k:v for k,v in value["scheduler"].items() if k not in changed};policy.update({k:new[k] for k in changed if k in new})
 value={**value,"scheduler":policy}
 try:validate_beside(check,value,cfg)
 except Exception as error:raise RuntimeError("A setting changed during the install does not fit the new release ("+", ".join(sorted(changed))+"): "+str(error)[:300]) from None
 return value
def refuse_during_install(state_root):
 """An install that fails puts the settings file back as it was before it (host_helper restore_broker), and so does a
 revert: a change made meanwhile would be gone without a word (#1066)."""
 try:state=json.loads((Path(state_root)/"coordination/maintenance.json").read_text())
 except FileNotFoundError:return
 if state.get("drained"):raise RuntimeError("Nothing was changed: the broker is drained for "+str(state.get("task_id"))+" (an install or a revert), which may put the settings file back. Try again when it has ended.")
def validate_beside(check,value,other):
 """check.validate(value), tolerating the scheduler keys only the other release knows (a newer release's keys in the
 file, or an older one's on a rollback). A release without that tolerance validates strictly, as before. Returns the
 keys tolerated; a key neither release knows is still refused."""
 import inspect
 keys=set((value.get("scheduler") or {}) if isinstance(value,dict) else ())-set(getattr(check,"SCHEDULER_KEYS",()) or ())
 tolerated=sorted(keys&set(getattr(other,"SCHEDULER_KEYS",()) or ()))
 # Inside a group ("GROUP.KEY", #1024) only when both releases know which keys their groups have.
 if hasattr(check,"newer_group_keys") and hasattr(other,"newer_group_keys") and isinstance(value,dict):
  policy=value.get("scheduler") or {};tolerated+=sorted(set(check.newer_group_keys(policy))-set(other.newer_group_keys(policy)))
 try:lenient="newer_keys" in inspect.signature(check.validate).parameters
 except (TypeError,ValueError):lenient=False
 if lenient:check.validate(dict(value),newer_keys=tolerated)
 else:check.validate(dict(value))
 return tolerated if lenient else []
def config_dry_run(config_path,code,running=None,reviewed=None):
 """The config half of an install, written nowhere (installdry, 12-21): the settings view this install builds with the
 running release's config.py, the keys the new release carries over, then the JSON it would write validated by BOTH
 releases. Refuses when either release rejects it, when derived account keys would be written (12-21: every install
 after 283f1747 refused such a file) or when a live scheduler setting would be lost. Returns counts for the report."""
 running=running or cfg;reviewed=reviewed or module("config_dry_run_reviewed",Path(code)/"config.py")
 raw=json.loads(Path(config_path).read_text());ignored=set(getattr(running,"IGNORED_SCHEDULER_KEYS",()))
 keys=set(running.defaults(Path(raw["checkout_root"])))|{"install_root"}
 value={k:v for k,v in running.load(str(config_path)).items() if k in keys};problems=[]
 if isinstance(value.get("scheduler"),dict):value["scheduler"]={k:x for k,x in value["scheduler"].items() if k not in ignored}
 value["service_dir"]=str(Path(value.get("install_root") or "/var/lib/webagent")/"releases"/("0"*64))
 try:validate_beside(running,value,reviewed);value=carry_live_keys(value,reviewed,config_path)
 except Exception as error:problems.append("building the config: "+str(error)[:200])
 written=json.loads(json.dumps(value));tolerated={}
 for name,check in (("running",running),("new",reviewed)):
  try:tolerated[name]=validate_beside(check,written,reviewed if name=="running" else running)
  except Exception as error:problems.append("the "+name+" release rejects the config it would start with: "+str(error)[:200])
 # Both releases' lists and the 12-21 four: a release whose list lost one must not let it through.
 derived=sorted(({"service_uid","service_gid","service_home","source_uid"}|set(getattr(running,"DERIVED_KEYS",()))|set(getattr(reviewed,"DERIVED_KEYS",())))&set(written))
 if derived:problems.append("derived account keys would be written: "+", ".join(derived))
 before,after=raw.get("scheduler") or {},written.get("scheduler") or {}
 lost=sorted(k for k in before if k not in after and k not in ignored)
 if lost:problems.append("live scheduler settings would be lost: "+", ".join(lost))
 if problems:raise RuntimeError("Install config dry run failed, nothing installed; the running broker is unchanged: "+"; ".join(problems))
 return {"top":[len(raw),len(written)],"scheduler":[len(before),len(after)],"added":sorted(set(after)-set(before)),
         **({"tolerated":{k:v for k,v in tolerated.items() if v}} if any(tolerated.values()) else {})}
def ensure_trial(value,code,tree_dir,settings,config_path):
 """Run the trial for this exact broker code unless a passing receipt for the same bytes is under 6 h old.
 Starts as root, runs the stages as the service account, keeps a root-owned receipt; refuses the install on failure,
 with the failure in the refusal and a board note on the installing task."""
 code,tree_dir=Path(code),Path(tree_dir);path=trial_receipt(value["install_root"],tree_dir)
 # The start-up stage judges the code against the running installer: a receipt from under another installer is not reused.
 digest=code_digest(code)+":"+hashlib.sha256(installation_entry(Path(__file__).resolve().parent).read_bytes()).hexdigest()[:16]
 try:old=json.loads(path.read_text()) if path.is_file() else {}
 except (OSError,ValueError):old={}
 if old.get("passed") and old.get("code_sha256")==digest and time.time()-float(old.get("at",0))<6*3600:return {**old,"reused":True}
 base=tree_base(tree_dir);changed=sorted(p.name for p in code.iterdir() if p.is_file() and base.get(p.name)!=p.read_bytes())
 stages=trial_stages(changed);result={"tree":tree_dir.name,"code_sha256":digest,"stages":stages,"changed":changed[:40],"at":time.time()}
 if stages:
  account=pwd.getpwnam(value["service_account"]);trials=Path(value["state_root"])/"coordination/install-trials";scratch=trials/tree_dir.name
  if trials.is_symlink():raise PermissionError("Install trial folder symlink")
  trial_folder(account,scratch,True)
  # -B and PYTHONDONTWRITEBYTECODE: the stages import the task tree's own modules and must not leave
  # __pycache__ bytecode in it (12-20: buildctl close then refused the tree as differing from the checkout).
  command=["/usr/bin/python3","-I","-B",str(Path(__file__).resolve()),"trial-run","--config",str(config_path),"--code",str(code),
           "--stages",",".join(stages),"--scratch",str(scratch)]
  try:
   out=subprocess.run(command,user=account.pw_uid,group=account.pw_gid,extra_groups=os.getgrouplist(account.pw_name,account.pw_gid),
                      capture_output=True,text=True,timeout=settings["trial_timeout_seconds"]+600,cwd="/",
                      env={"PATH":"/usr/local/bin:/usr/bin:/bin","WEBAGENT_BUILD_CONFIG":str(config_path),"HOME":account.pw_dir,
                           "PYTHONDONTWRITEBYTECODE":"1"})
   reply=json.loads(out.stdout.strip().splitlines()[-1]) if out.returncode==0 and out.stdout.strip() else None
   # The stage's own error is the traceback's last line; lead with it so a short refusal still names it.
   lines=(out.stderr or out.stdout).strip().splitlines()
   result.update(passed=reply is not None,seconds=reply,error=None if reply is not None else
                 (lines[-1][:600]+(" | "+"\n".join(lines[:-1])[-900:] if len(lines)>1 else "") if lines else "trial exited %d"%out.returncode))
  except (subprocess.TimeoutExpired,ValueError,IndexError) as error:
   result.update(passed=False,error=type(error).__name__+": "+str(error)[-300:])
  finally:trial_folder(account,scratch,False)
 else:result.update(passed=True,seconds={},skipped="no broker code changed")
 secure_dirs(path.parent);atomic(path,result)
 if not result["passed"]:
  task=(task_states(value["state_root"]).get(tree_dir.name) or (None,))[0]
  steward_spool(value["state_root"],"install_trial_failed",{"tree":tree_dir.name,"task":task,"error":result["error"][-300:]})
  board_note(value,task,"Automatic: your broker install was refused before going live: its trial run failed ("+result["error"][-700:]
             +"). Nothing changed for other sessions. Fix it, apply and request the install again.")
  raise RuntimeError("Install trial failed, nothing installed; the running broker is unchanged: "+result["error"])
 return result
# The service account's half of trial_folder: lifecycle.py's own trial_folder, loaded from this file, run as that account.
TRIAL_FOLDER=("import importlib.util,os,sys,types\n"
 "spec=importlib.util.spec_from_file_location('lifecycle_trial_folder',sys.argv[1]);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)\n"
 "m.trial_folder(types.SimpleNamespace(pw_uid=os.getuid(),pw_gid=os.getgid()),sys.argv[2],sys.argv[3]=='make')\n")
def trial_folder(account,scratch,make):
 """The install trial's scratch folder made fresh (make) or removed (best effort, as remove_tree). The stages run as
 the service account (account), so it must own both folders (12-19: a root-owned install-trials folder refused the first
 real trial with Errno 13). 12-23, Night S (X3): as root, a child running as that account does the work, so root never
 makes, chowns, chmods or removes by path in that account's folders, where a planted link would redirect root."""
 scratch=Path(scratch);trials=scratch.parent
 if os.geteuid()==0:
  if account.pw_uid==0:raise PermissionError("The install trial runs as the service account, never as root")
  try:
   out=subprocess.run([__import__("sys").executable,"-I","-B","-c",TRIAL_FOLDER,str(Path(__file__).resolve()),str(scratch),"make" if make else "remove"],
                      user=account.pw_uid,group=account.pw_gid,extra_groups=[],capture_output=True,text=True,cwd="/",env={"PATH":"/usr/bin:/bin"},timeout=600)
   failed=out.returncode and ((out.stderr or out.stdout).strip()[-300:] or "exit %d"%out.returncode)
  except (OSError,subprocess.SubprocessError) as error:failed=type(error).__name__+": "+str(error)[-200:]
  if failed and make:raise PermissionError("Install trial folder: the service account could not make it: "+failed)
  return
 if make:trials.mkdir(parents=True,mode=0o700,exist_ok=True);os.chown(trials,account.pw_uid,account.pw_gid)
 remove_tree(scratch)
 if make:scratch.mkdir(mode=0o700);os.chown(scratch,account.pw_uid,account.pw_gid)
# The front check (install queue step 1, 12-23): the broker tests run on exactly the bytes an install would put live.
# The line run_front_tests adds when the test container ended with another exit code than unittest's own.
FRONT_EXIT="front check container exit code: "
EXIT_NAMES={5:"no tests ran",137:"killed",125:"docker error",126:"command not runnable",127:"command not found",143:"stopped"}
def front_unfinished(output,limit):
 """Why a front check did not finish: its container's exit code, else the time limit."""
 found=re.findall(re.escape(FRONT_EXIT)+r"(-?\d+)",output or "")
 if not found:return "the front check passed its upper limit (%d s) and was stopped"%limit
 code=int(found[-1])
 return ("the front check's test container ended with exit code %d%s before the tests finished; request the install again"
         %(code," ("+EXIT_NAMES[code]+")" if code in EXIT_NAMES else ""))
FRONT_FAILURE=re.compile(r"^(?:FAIL|ERROR): (\S+) \(([^)]+)\)",re.M)
def front_test_names(tests,changed):
 """Only the broker test modules (tests/test_*.py) that name a changed broker module, e.g. "lifecycle.py" or "import lifecycle";
 a changed test file runs itself."""
 stems={n[:-3] for n in changed if n.endswith(".py")}
 names=[]
 for path in sorted(Path(tests).glob("test_*.py")):
  text=path.read_text(errors="replace")
  if path.stem in stems or any(re.search(r"\b"+re.escape(s)+r"\.py\b|\bimport\s+"+re.escape(s)+r"\b",text) for s in stems):names.append(path.stem)
 return names
def front_failures(output):
 """Failed test ids (module.Class.test) from `unittest -v` output; a module that failed to import is named as such."""
 return sorted({(m[2] if not m[2].startswith("unittest.") else m[1]+" (import failed)") for m in FRONT_FAILURE.finditer(output)})
# The most test output a front check keeps in root's memory: the tail, where unittest prints its failures and totals.
FRONT_OUTPUT_BYTES=4<<20
def bounded_run(command,timeout,limit=FRONT_OUTPUT_BYTES):
 """subprocess.run(command, stdout and stderr together, text) that keeps only the last limit bytes of output, so a
 test flood never grows root's memory (review 12-24). Raises subprocess.TimeoutExpired (its .stderr the tail so far)."""
 import threading
 process=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
 tail=bytearray()
 def read():
  for chunk in iter(lambda:process.stdout.read(65536),b""):
   tail.extend(chunk)
   if len(tail)>limit:del tail[:len(tail)-limit]
 reader=threading.Thread(target=read,daemon=True);reader.start()
 try:process.wait(timeout=timeout)
 except subprocess.TimeoutExpired:
  process.kill();process.wait();reader.join(5)
  raise subprocess.TimeoutExpired(command,timeout,stderr=bytes(tail))
 reader.join(5)
 return subprocess.CompletedProcess(command,process.returncode,bytes(tail).decode(errors="replace"),"")
def run_front_tests(value,tree_dir,code,names,timeout,scratch):
 """Run the named broker test modules on the tree's tests with code as its build-service, in the pinned test image:
 no network, read-only, the app user (as the broker's python checks run). Returns (output, finished). A run past
 timeout is stopped (its container removed) and reported unfinished."""
 image=(value.get("scheduler") or {}).get("ui_test_image")
 if not isinstance(image,str) or not re.fullmatch(r"sha256:[a-f0-9]{64}",image):raise RuntimeError("front check: no pinned test image (scheduler.ui_test_image)")
 scratch=Path(scratch);remove_tree(scratch);scratch.mkdir(parents=True,mode=0o755);scratch.chmod(0o755)
 # The tree's whole v3 folder, as python_test_check builds it: tests read repo files (Dockerfile, deploy.sh,
 # build.rs, docs) beside tests/ (review 12-23 M2-1). Its own build-service is replaced by the install bytes; data/
 # (private inspection snapshots) is left out, as python_test_check leaves it out.
 source=Path(tree_dir)/"v3"
 skip=lambda depth,name:name=="__pycache__" or (depth==0 and name in ("build-service","target","data"))
 # Root copies through folder handles and never follows a link (12-23, Night S X6): the tree's files only as the service
 # account's, the install bytes as root's or its; a link or anything else refuses, naming its path. Files 0644, folders 0755.
 uid=value.get("service_uid",os.getuid());seen=[0,0]
 copied=time.time();copy_folder(source,scratch/"v3",{uid},skip,seen)
 copy_folder(code,scratch/"v3/build-service",{ROOT_UID,uid},seen=seen)
 # How long the scratch took to build, kept in the receipt (front_check) to watch it against the limit.
 value.setdefault("_front_copy_seconds",[]).append(round(time.time()-copied,1))
 name="webagent-front-check-"+Path(tree_dir).name[:16]
 # Front checks never overlap (the host helper runs installs and their trials one at a time under its install.lock,
 # host_helper.py supervise), so any front-check container still here is a leftover
 # of a trial killed from outside (helper timeout or stop): remove it, whichever tree it was for (review 12-23).
 listed=subprocess.run(["docker","ps","-a","--filter","name=^/webagent-front-check-","--format","{{.Names}}"],capture_output=True,text=True)
 for old in sorted({n for n in (listed.stdout or "").split() if re.fullmatch(r"webagent-front-check-[0-9a-f]{1,16}",n)}|{name}):
  subprocess.run(["docker","rm","-f",old],capture_output=True)
 command=["docker","run","--rm","--name",name,"--network","none","--init","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges",
          "--user",str(value["app_uid"])+":"+str(value["app_gid"]),"--memory","1g","--pids-limit","256","--cpus","2",
          "--tmpfs","/tmp:rw,size=512m,mode=1777","--env","HOME=/tmp","--env","PYTHONDONTWRITEBYTECODE=1",
          "--mount","type=bind,src="+str(scratch)+",dst=/candidate,readonly","--workdir","/candidate/v3/tests",
          "--entrypoint","python3",image,"-B","-m","unittest","-v",*names]
 try:
  out=bounded_run(command,timeout)
  # unittest exits 0 or 1; anything else (137 killed, 125 docker error) is not a finished run (review 12-23).
  text=(out.stdout or "")+(out.stderr or "")
  if out.returncode not in (0,1):text+="\n"+FRONT_EXIT+str(out.returncode)+"\n"
  return text,out.returncode in (0,1)
 except subprocess.TimeoutExpired as error:
  subprocess.run(["docker","rm","-f",name],capture_output=True)
  return str(error.stderr or "")[-2000:] if not isinstance(error.stderr,bytes) else error.stderr.decode(errors="replace")[-2000:],False
 finally:remove_tree(scratch)
def front_check(value,code,tree_dir,settings,merged=(),runner=None,staged=None,source=None):
 """The broker tests on exactly these install bytes (code: the tree's own broker files, or the stacked copy carrying
 merged holders' files), before anything holds or drains. Failures the installed release has too are known, not this
 change's. A passing result is kept by code digest (install_root/front-checks/<tree>.json) and reused for the same
 bytes. Returns the result; its "passed" says whether the install may go on. With a staged copy (12-23, Night S),
 tree_dir is the copy, source the task tree whose tests and other v3 files the check reads (they only feed tests run
 as the app account), and staged the copy's digest: the receipt records it, and only a pass with it is reused."""
 code,tree_dir=Path(code),Path(tree_dir);runner=runner or run_front_tests;source=Path(source or tree_dir)
 path=Path(value["install_root"])/"front-checks"/(tree_dir.name+".json")
 if staged and not (source/"v3/tests").is_dir():raise RuntimeError("front check: the task tree has no tests folder ("+str(source)+")")
 base=tree_base(tree_dir);changed=sorted(p.name for p in code.iterdir() if p.is_file() and base.get(p.name)!=p.read_bytes())
 tests=[n for n in changed if n.endswith(".py")]
 names=front_test_names(source/"v3/tests",tests) if tests else []
 # The receipt covers the code and the test files that judge it: a later test edit never reuses an old pass.
 suite=hashlib.sha256()
 for name in names:suite.update(name.encode()+b"\0"+(source/"v3/tests"/(name+".py")).read_bytes()+b"\0")
 digest=code_digest(code)+":"+suite.hexdigest()[:32]
 try:old=json.loads(path.read_text()) if path.is_file() else {}
 except (OSError,ValueError):old={}
 if old.get("passed") and old.get("code_sha256")==digest and (staged is None or old.get("staged_sha256")==staged):
  # Same bytes, but say how they are stacked now: install-check-warning reads "merged" to find the code (review 12-24).
  if old.get("merged")!=sorted(merged)[:40]:old["merged"]=sorted(merged)[:40];secure_dirs(path.parent);atomic(path,old)
  return {**old,"reused":True}
 result={"tree":tree_dir.name,"code_sha256":digest,"changed":changed[:40],"merged":sorted(merged)[:40],"tests":names,"at":time.time(),
         **({"staged_sha256":staged} if staged else {})}
 if not names:
  result.update(passed=True,skipped="no broker test reaches a changed module")
 else:
  # Root builds and chmods the scratch, so it lives under the root-owned install_root, never in a folder another
  # account could swap for a link mid-copy (review 12-23 F2-3).
  scratch=Path(value["install_root"])/"front-check-scratch"/tree_dir.name;secure_dirs(scratch.parent);started=time.time()
  limit=settings["front_check_timeout_seconds"]
  output,finished=runner(value,source,code,names,limit,scratch)
  failed=front_failures(output);known=[]
  # Only a test module the task left as it was at its base can hold a known failure: a new or edited test fails on
  # the installed release too (the feature is not there yet), and that must refuse, not pass (review 12-23).
  same=tree_tests_unchanged(tree_dir,{f.split(".")[0] for f in failed},source)
  left=limit-(time.time()-started)
  if finished and failed and same and left>=1:
   # The same tests on the installed broker's files, inside what is left of the one limit: a failure it has too is
   # not this install's.
   live,done=runner(value,source,Path(value["service_dir"]),sorted(same),int(left),scratch)
   known=sorted(f for f in set(failed)&set(front_failures(live)) if f.split(".")[0] in same) if done else []
  new=[f for f in failed if f not in known]
  ran=re.findall(r"^Ran (\d+) tests?",output,re.M)
  result.update(copy_seconds=value.pop("_front_copy_seconds",[]),seconds=round(time.time()-started,1),failed=new[:40],known=known[:40],ran=int(ran[-1]) if ran else 0,
                passed=finished and bool(ran) and not new,
                error=None if finished else front_unfinished(output,settings["front_check_timeout_seconds"]))
  if finished and not ran and not new:result["error"]="the broker tests did not run: "+output[-600:]
 secure_dirs(path.parent);atomic(path,result)
 return result
def tree_tests_unchanged(tree_dir,modules,current=None):
 """The test modules among these that the task's tree holds exactly as at its base (baseline.tar). current: the task
 tree holding the test files when tree_dir is a staged copy, whose baseline.tar still has the base's v3/tests members."""
 import tarfile
 names={"v3/tests/"+m+".py":m for m in modules if re.fullmatch(r"\w+",m)}
 if not names:return set()
 with tarfile.open(Path(tree_dir)/"baseline.tar") as archive:
  base={m.name:archive.extractfile(m).read() for m in archive.getmembers() if m.isfile() and m.name.startswith("v3/tests/")}
 # A shared helper under tests/ (not a test_ module) that the task changed or added can break an unchanged test
 # module: then no failure is known (review 12-23).
 now=Path(current or tree_dir)
 tests=now/"v3/tests";shared={"v3/tests/"+str(p.relative_to(tests)) for p in tests.rglob("*.py") if not p.name.startswith("test_") and "__pycache__" not in p.parts}
 shared|={n for n in base if n.endswith(".py") and not n.rsplit("/",1)[1].startswith("test_")}
 if any(not (now/n).is_file() or base.get(n)!=(now/n).read_bytes() for n in shared):return set()
 return {m for n,m in names.items() if n in base and (now/n).is_file() and (now/n).read_bytes()==base[n]}
def front_turn(value,tree_dir,code,stale,states,settings,stack_again,now=time.time,staged=None,source=None):
 """The front of the install queue checks its install bytes while keeping its place (front_check_mark pauses the
 front timeout). If the bytes change during the check (another install committed or went live, so the stack differs)
 the check repeats on the new bytes, at most three times. A failure gives the turn to the next tree and leaves board
 notes. Returns (code, result)."""
 state=value["state_root"];tree=Path(tree_dir).name;task=(states.get(tree) or (None,))[0]
 merged=lambda s:sorted({h["file"] for h in s or ()})
 for _ in range(3):
  front_check_mark(state,tree,now(),True)
  try:result=front_check(value,code,tree_dir,settings,merged(stale),staged=staged,source=source)
  finally:front_check_mark(state,tree,now(),False)
  if not result["passed"]:break
  again,stale_again=stack_again()
  if code_digest(again)==result["code_sha256"].split(":")[0]:return code,result
  code,stale=again,stale_again
 else:result={**result,"passed":False,"error":"the install bytes kept changing during the front check (three tries)"}
 why=result.get("error") or "new failures: "+", ".join(result.get("failed") or [])
 leave_install_queue(state,tree)
 steward_spool(state,"install_refused",{"tree":tree,"reason":"front check failed","error":why[:300]})
 board_note(value,task,"Automatic: your broker install was refused at the front of the install queue: the broker tests on its install bytes"
            +(" (with "+", ".join(result.get("merged") or [])+" merged from other uncommitted installs)" if result.get("merged") else "")
            +" failed: "+why[:600]+". Nothing changed for other sessions; the next install's turn started. Fix it, apply and request the install again.")
 front=next_front(state)
 if front:board_note(value,front.get("task_id"),"Automatic: your broker install's turn at the front of the install queue started (task %s's front check failed)."%task,passive=True)
 raise RuntimeError("Install front check failed, nothing installed; the running broker is unchanged: "+why[:900])
def front_checked(value,tree_dir,merged):
 """Refuse a stacked install unless the root-owned front-check receipt passed on exactly these merged bytes; for a
 staged copy, a pass made from that same copy (staged_sha256, 12-23 Night S)."""
 path=Path(value["install_root"])/"front-checks"/(Path(tree_dir).name+".json")
 try:receipt=json.loads(path.read_text()) if path.is_file() and not path.is_symlink() else {}
 except (OSError,ValueError):receipt={}
 if not receipt.get("passed"):
  raise RuntimeError("Stacked install refused: a stacked install needs a front-check pass (tree "+Path(tree_dir).name[:12]
                     +" has none, e.g. its request waited from before the front check went live); nothing installed, request the install again: its trial runs the check")
 if str(receipt.get("code_sha256","")).split(":")[0]!=code_digest(merged):
  raise RuntimeError("Stacked install refused: the merged bytes differ from the front-checked bytes (another install changed them); nothing installed, request the install again")
 if is_staged(value,tree_dir) and receipt.get("staged_sha256")!=staged_tree(value,Path(tree_dir).name,Path(tree_dir).parent)[1]:
  raise RuntimeError("Stacked install refused: the front-check pass was not made on this staged copy; nothing installed, request the install again")
 return receipt
def give_up_turn(value,tree,why=None):
 """A refused install leaves the install queue so it does not hold the front for the next session; the new front
 gets a board note (review 12-23 M2-2). Does nothing for a tree not in the line. Returns whether the tree left it."""
 if not tree or not leave_install_queue(value["state_root"],tree):return False
 front=next_front(value["state_root"])
 if front:
  # Fixed wording: the refused install's error text belongs to its own session, not to the next one (N12-3).
  task=(task_states(value["state_root"]).get(tree) or (None,))[0]
  board_note(value,front.get("task_id"),"Automatic: task %s's install request failed; your broker install is now at the front of the install queue."%task,passive=True)
 return True
def next_front(state_root):
 try:line=json.loads((Path(state_root)/INSTALL_QUEUE).read_text())
 except (OSError,ValueError):return None
 return line[0] if line and isinstance(line[0],dict) else None
# The largest baseline.tar root reads (the host helper reads at most 1 GiB too).
BASELINE_LIMIT=1<<30
def tree_base(tree):
 """A task tree's broker files at its base (baseline.tar), by name."""
 import tarfile
 # Root opens it without following a link: a plain single-link file of at most BASELINE_LIMIT, read through that open
 # file, so memory holds only the members it reads (review 12-25; in the unstaged stack path it sits in the broker
 # account's task tree).
 top=open_folder(tree)
 try:fd,info=open_entry(top,"baseline.tar",Path(tree)/"baseline.tar",folder=False)
 finally:os.close(top)
 if info.st_size>BASELINE_LIMIT:os.close(fd);raise PermissionError("%s is over %d bytes"%(Path(tree)/"baseline.tar",BASELINE_LIMIT))
 with os.fdopen(fd,"rb") as file,tarfile.open(fileobj=file,mode="r:") as archive:
  return {m.name[len("v3/build-service/"):]:archive.extractfile(m).read() for m in archive.getmembers()
          if m.isfile() and m.name.startswith("v3/build-service/") and "/" not in m.name[len("v3/build-service/"):]}
def staged_trial(value,tree_dir,staged,run):
 """run() is ensure_trial. For a staged copy (12-23, Night S) a trial receipt counts only when that copy made it
 (staged_sha256): any other is dropped first, so the trial runs again on the copy, never reusing a pass on task-tree
 bytes that could change while they were tried; a fresh pass is stamped with the copy's digest."""
 if not staged:return run()
 path=trial_receipt(value["install_root"],tree_dir)
 try:old=json.loads(path.read_text()) if path.is_file() and not path.is_symlink() else {}
 except (OSError,ValueError):old={}
 if old.get("staged_sha256")!=staged:path.unlink(missing_ok=True)
 result=run()
 if not result.get("reused"):secure_dirs(path.parent);atomic(path,{**result,"staged_sha256":staged})
 return {**result,"staged_sha256":staged}
def staged_installer(source,copy):
 """The installer for a staged install: the running one (source) when it can install a staged copy, else the staged
 copy's own install.py, which holds approved bytes read from the root-only copy (12-23, Night S); neither refuses."""
 import inspect
 for name,folder in (("reviewed_service_installer",source),("staged_service_installer",copy)):
  installer=module(name,installation_entry(folder))
  if "staged" in inspect.signature(installer.install).parameters:return installer
 raise RuntimeError("Neither the running installer nor the staged copy's can install a staged copy; nothing installed")
def broker_cli(value,config_path,*words):
 """One question to the running broker through its own CLI, asked as the operator; raises subprocess.TimeoutExpired after 300 s."""
 owner=pwd.getpwuid(Path(value["checkout_root"]).stat().st_uid).pw_name
 return subprocess.run(["runuser","-u",owner,"--","env","WEBAGENT_BUILD_CONFIG="+str(config_path),"python3","-B",
                        str(Path(value["service_dir"])/"buildctl.py"),*words],capture_output=True,text=True,timeout=300)
def turn_wait(value,config_path,task):
 """Why this install must let releases go first, else None (#530; host.Broker._install_turn_wait). Asked at the end of the
 trial, before the host helper holds anything. A broker that is down, or older than the question, lets the install go on:
 it may be the repair. A busy one is asked again."""
 if not task:return None
 try:result=broker_cli(value,config_path,"maintenance","status","--task-id",task,"--install-turn")
 except subprocess.TimeoutExpired:return "the broker is too busy to say whether releases go first; it is asked again"
 except (OSError,KeyError):return None
 try:wait=json.loads(result.stdout).get("install_turn") if result.returncode==0 else None
 except (ValueError,AttributeError):wait=None
 return str(wait["reason"])[:800] if isinstance(wait,dict) and wait.get("reason") else None
def front_renew(state_root,tree,now):
 """The front tree keeps its place while it waits for the releases' turn: its front time (install_turn) starts again."""
 path=Path(state_root)/INSTALL_QUEUE
 try:line=json.loads(path.read_text()) if path.is_file() else []
 except (OSError,ValueError):return
 if line and isinstance(line[0],dict) and line[0].get("tree")==tree:line[0]["front_since"]=now;write_install_queue(path,line)
def audit_gate(value,config_path,task):
 """The running broker's pre-build audit gate for a task's install, asked through its CLI as the operator. Only a broker
 that is down (audit --install-gate says unreachable) lets it go on unjudged, or no install could repair that broker: a
 slow one is asked again, and an answered error refuses the install."""
 if not task:return {"decision":"hold","reason":"the broker's task list does not name this tree's task"}
 try:result=broker_cli(value,config_path,"audit",task,"--install-gate")
 except subprocess.TimeoutExpired:return {"decision":"hold","reason":"the broker is too busy to answer; it is asked again"}
 if result.returncode:return {"decision":"revise","reason":"the build audit could not start: "+(result.stderr or result.stdout).strip()[-600:]}
 try:gate=json.loads(result.stdout);decision=gate["decision"]
 except (ValueError,KeyError,TypeError):decision=None
 if decision=="unreachable":
  text="not audited: the broker is down"
  board_note(value,task,"Automatic: your broker install goes on "+text+", so nobody judged it before going live.",passive=True)
  return {"decision":"allow","reason":text}
 if decision in ("allow","hold","revise","cancel"):return gate
 return {"decision":"revise","reason":"the build audit gave an unreadable answer: "+result.stdout.strip()[-300:]}
def trial(args):
 """`lifecycle.py trial --install-tree HASH` (root; the host helper runs it before draining for broker_install):
 check the install queue and the holders first, then try the broker code an install of that tree would run (stacked
 over open holders as the install would) while the running broker keeps serving. Returns {"waiting": ...} when the
 install must wait: another task is ahead in the install queue, an open task's uncommitted install changes the same
 lines (the tree joins the queue behind it), or waiting releases get their turn first (turn_wait); the helper keeps the request and tries again."""
 if os.geteuid()!=0:raise PermissionError("The install trial starts as root")
 if not args.install_tree or not re.fullmatch(r"[0-9a-f]{64}",args.install_tree):raise ValueError("Exact reviewed tree hash required")
 value=cfg.load(args.config);tree_dir=Path(value["state_root"])/"coordination/trees"/args.install_tree
 # --staged DIR (12-23, Night S): the root helper's copy of the approved bytes. The conflict check, stacking, the trial
 # and the config import read only that copy; the front check's tests and other v3 files still come from the task tree
 # (source), as they only feed tests run as the app account. A copy that is not root-only refuses here, before this
 # tree joins the queue or anything holds or drains.
 source=tree_dir;staged=getattr(args,"staged",None)
 if staged:tree_dir,staged=staged_tree(value,args.install_tree,staged)
 installed=Path(value["service_dir"]);code=tree_dir/"v3/build-service"
 states=task_states(value["state_root"]);front_seconds=60*int(((value.get("scheduler")or{}).get("park_after_minutes"))or 15)
 # The audit comes first: an install that waits for it has no place in the install queue, so others go ahead.
 task=(states.get(args.install_tree) or (None,))[0];gate=audit_gate(value,args.config,task)
 if gate["decision"]=="hold":return {"waiting":"for its build audit before going live: "+str(gate.get("reason"))[:300]}
 if gate["decision"] in ("revise","cancel"):
  text="your broker install was not started: "+str(gate.get("reason"))
  board_note(value,task,"Automatic: "+text)
  raise RuntimeError(text[:1400])
 settings=install_safety(value.get("scheduler"));limit=settings["front_check_timeout_seconds"];stale=[]
 def stacked():
  """The install bytes now: the tree's broker files, merged with open holders' uncommitted installs (stacking)."""
  own=tree_dir/"v3/build-service"
  if args.allow_stale_tree:return own,[]
  # Read the running release again: a holder's install revert during the front check changes it.
  live=Path(cfg.load(args.config)["service_dir"])
  found=install_conflict(tree_dir,live,Path(value["checkout_root"]),value["install_root"],value["state_root"])["stale"]
  return (stack(value,tree_dir,live,found) if found else own),found
 try:code,stale=stacked()
 except StackBase as error:
  # A merge base no installed release had never clears by waiting: refuse, and leave the line if this tree is in it.
  give_up_turn(value,args.install_tree,error);raise
 except StackConflict as error:
  # Only open holders clear by themselves (their release commits or they are abandoned); anything else needs a rebase.
  if not all(h.get("status") in ("open","releasing") for h in error.holders):
   conflict_refused(value,args.install_tree,error.holders);raise
  ahead=install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,blocked=True,check_seconds=limit)
  # At the front a same-lines conflict gives the turn to the next install instead of holding it (12-23).
  front=None if ahead else yield_turn(value["state_root"],args.install_tree,time.time())
  if front:
   board_note(value,front.get("task_id"),"Automatic: your broker install's turn at the front of the install queue started (task %s changes the same lines as an uncommitted install)."%task,passive=True)
   ahead=install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,peek=True,check_seconds=limit)
  return {"waiting":"behind "+", ".join("task %s (session %s)"%(h["task_id"],h.get("session") or "unknown") for h in error.holders)
          +": it changes the same lines and has not committed; this install starts by itself once it commits or is abandoned",
          "holders":error.holders,"queue":ahead}
 ahead=install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,peek=True,check_seconds=limit)
 if ahead:
  install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,blocked=True,check_seconds=limit)
  return {"waiting":queue_refusal(ahead),"queue":ahead}
 # This install's turn: it joins the line at the front, so nothing else installs while the broker tests run on its
 # exact install bytes (front_turn). This runs before the host helper holds or drains anything.
 install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,blocked=True,check_seconds=limit)
 # Any refusal or error from here on gives the front to the next install at once instead of holding it (M2-2).
 try:
  code,front=front_turn(value,tree_dir,code,stale,states,settings,stacked,staged=staged,source=source)
  # Before draining: the config this install would write must suit both releases (installdry, 12-21).
  try:dry=config_dry_run(args.config,code)
  except RuntimeError as error:
   task=(task_states(value["state_root"]).get(tree_dir.name) or (None,))[0]
   steward_spool(value["state_root"],"install_trial_failed",{"tree":tree_dir.name,"task":task,"error":str(error)[-300:]})
   board_note(value,task,"Automatic: your broker install was refused before going live: "+str(error)[-700:]+". Nothing changed for other sessions.")
   raise
  result={**staged_trial(value,tree_dir,staged,lambda:ensure_trial(value,code,tree_dir,settings,args.config)),"config_dry_run":dry,"front_check":front,"audit":str(gate.get("reason"))[:300]}
  # Last, right before the helper holds the queue: the checks above ran meanwhile, and their receipts are reused next time.
  wait=turn_wait(value,args.config,task)
  if wait:
   front_renew(value["state_root"],args.install_tree,time.time());return {"waiting":wait}
  return result
 except BaseException as error:
  give_up_turn(value,args.install_tree,error);raise
ROLLBACK_REQUEST="coordination/broker-rollback.json"
# The host helper's answer to the last request (Helper.auto_revert), readable by the broker: one request per running release.
ROLLBACK_DONE="broker-rollback.done.json"
RELEASE_OPERATIONS={"build_deploy","ui_deploy","plugin_deploy","host_service_deploy","deploy"}
# Phases that are not a release stage (admission, waiting, decisions on the source): never a sign of a broken broker.
NOT_STAGES={"admission_failed","admitted","waiting","queued","checking_checkout","finished","cancelled","superseded"}
def failure_signature(reason):
 """The line of a failure that names its cause, with quoted text, paths, ids and numbers taken out, so one broker
 fault in two tasks' releases compares equal while their own test or compile errors differ."""
 lines=[l.strip() for l in str(reason or "").splitlines() if l.strip()]
 errors=[l for l in lines if re.search(r"(Error|Exception|Errno)\b",l)]
 # Else the first failing test or compiler error, else the whole text: a bare "fixed command failed:" header names nothing.
 marked=[l for l in lines if l.startswith(("\u2716","error","FAIL","not ok"))]
 line=errors[-1] if errors else marked[0] if marked else " ".join(lines)
 for pattern,mark in ((r"'[^']*'|\"[^\"]*\"|`[^`]*`","<q>"),(r"/[^\s:;,)]+","<path>"),(r"\b[0-9a-f]{8,}\b|\b[0-9a-f-]{36}\b","<id>"),(r"\d+","#")):
  line=re.sub(pattern,mark,line)
 return line[:200]
def failed_stage(job):
 """(stage, failure time) of a release that failed in a stage or paused on twice-failed UI tests, else None."""
 if job.get("operation") not in RELEASE_OPERATIONS:return None
 if job.get("status")=="needs_decision" and job.get("phase")=="awaiting_ui_test_decision":
  return "frontend_tests",float((job.get("ui_test_failure") or {}).get("at") or job.get("finished_at") or 0)
 if job.get("status")=="failed" and job.get("phase") not in NOT_STAGES:return job.get("phase"),float(job.get("finished_at") or 0)
 return None
def install_chain(lineage,running,tasks):
 """The running broker's uncommitted installs, oldest first, as (lineage entry, task state) pairs: the entry whose
 release is the running broker, then each install it went over (its "previous" release; older entries without it,
 the entry before), back to the first whose task committed (closed) or is unknown. Entries after the running one
 were reverted. Every install carries the bytes of those below it (stacked or not), so undoing one means reverting
 each install above it first; once one above has committed, nothing below it can be reverted any more."""
 entries=list(lineage or [])
 index=next((i for i in range(len(entries)-1,-1,-1) if entries[i].get("release")==running),None)
 chain=[]
 while index is not None:
  entry=entries[index];owner=(tasks or {}).get(entry.get("tree"))
  if not owner or owner[1]=="closed" or len(chain)>=len(entries):break
  chain.append((entry,owner))
  previous=entry.get("previous")
  index=(next((i for i in range(index-1,-1,-1) if entries[i].get("release")==previous),None) if previous
         else index-1 if index>0 else None)
 return chain[::-1]
def broken_release(job):
 """A failed or cancelled release that judged the installed bytes: it started effects, or its broker test gate
 failed. One that ended before any effect for another reason (admission, a parallel release, its owner's cancel)
 proves nothing about the install: the task may release again within unreleased_limit_seconds."""
 return job.get("status") in ("failed","cancelled") and (bool(job.get("effects_started")) or (job.get("python_test_result") or {}).get("status")=="failed")
def own_release_due(entry,owner,releases,now,settings):
 """Why one uncommitted install must go: its task's release after it broke it (broken_release), its task was abandoned
 (its bytes are dead), or nothing released it within unreleased_limit_seconds; else None."""
 at=float(entry.get("at") or 0)
 own=sorted((j for j in releases if j.get("task_id")==owner[0] and float(j.get("created_at") or 0)>=at),key=lambda j:float(j.get("created_at") or 0))
 last=own[-1] if own else None
 if owner[1]=="abandoned":return "its task was abandoned, so nothing will commit its bytes"
 if last and broken_release(last):return "its own release "+str(last.get("job_id"))[:8]+" "+last["status"]
 if not any(j.get("status") in ("queued","running","completed","parked","needs_decision") for j in own) and now-at>=settings["unreleased_limit_seconds"]:
  return "no release of its task within %d min of the install"%(settings["unreleased_limit_seconds"]//60)
 return None
def rollback_due(jobs,lineage,running,now,settings,tasks=None):
 """Why the running broker install must be reverted, or None. Every uncommitted install in the running broker's chain
 (install_chain) is watched; a revert always undoes the running (newest) install, so one due further down is undone
 one install per request, each running install being reverted in turn until it is gone. An install whose task
 committed is never reverted, and nothing below it either.

 own_release: an install in the chain is due (own_release_due); the oldest such one is named as the cause.
 cross_task: the newest install is uncommitted and, within rollback_window_seconds of it, releases of
 rollback_min_tasks different tasks failed in the same stage with the same failure signature, no release failed that
 way in the window before it, and the newest release of the same operation that ran that stage before it passed it."""
 chain=install_chain(lineage,running,tasks)
 if not chain:return None
 top,owner=chain[-1];at=float(top.get("at") or 0)
 base={"release":running,"tree":top.get("tree"),"task":owner[0],"installed_at":at}
 releases=[j for j in jobs if isinstance(j,dict) and j.get("operation") in RELEASE_OPERATIONS]
 for entry,cause in chain:
  why=own_release_due(entry,cause,releases,now,settings)
  if not why:continue
  if entry is top:
   return {**base,"kind":"own_release","cause_task":owner[0],"why":why,
           "advice":{owner[0]:"Fix it, apply, and install again."}}
  return {**base,"kind":"own_release","cause_task":cause[0],"cause_tree":entry.get("tree"),
          "why":"the install it went over (task %s) must be undone: %s"%(cause[0],why),
          "advice":{owner[0]:"Your bytes went with it because they were installed over that task's; install again (rebased) once it is undone.",
                    cause[0]:"Your install is reverted next (each install above it first). Fix it, apply, and install again."}}
 window=settings["rollback_window_seconds"];groups={};before=set()
 for job in releases:
  found=failed_stage(job)
  if not found:continue
  key=(found[0],failure_signature(job.get("reason") or (job.get("ui_test_failure") or {}).get("output_tail")))
  if at-window<=found[1]<at:before.add(key)
  if at<=found[1]<=at+window and float(job.get("started_at") or job.get("created_at") or 0)>=at-60:groups.setdefault(key,[]).append(job)
 for (stage,signature),group in sorted(groups.items()):
  task_ids=sorted({str(j.get("task_id")) for j in group})
  if len(task_ids)<settings["rollback_min_tasks"] or (stage,signature) in before or not signature:continue
  ran=[j for j in releases if j.get("operation") in {g.get("operation") for g in group} and float(j.get("finished_at") or 0)<at
       and (j.get("status")=="completed" or failed_stage(j)) and any(p.get("phase")==stage for p in j.get("phase_history") or ())]
  newest=max(ran,key=lambda j:float(j.get("finished_at") or 0),default=None)
  if newest and newest.get("status")=="completed":
   return {**base,"kind":"cross_task","stage":stage,"signature":signature,"tasks":task_ids,"jobs":[j.get("job_id") for j in group][:10],
           "passed_before":newest.get("job_id"),"why":"releases of %d tasks failed in %s the same way (%s); it passed under the previous broker"%(len(task_ids),stage,signature[:120]),
           "advice":{owner[0]:"Fix it, apply, and install again.",**{t:"Retry your release once the revert is done." for t in task_ids if t!=owner[0]}}}
 return None
def install(args):
 if os.geteuid()!=0:raise PermissionError("Installation requires root")
 source=Path(__file__).resolve().parent;checkout=Path(args.checkout_root or source.parent)
 owner=pwd.getpwuid(checkout.stat().st_uid).pw_name
 try:pwd.getpwnam(args.service_account)
 except KeyError:
  if args.service_account!="webagent-build":raise
  subprocess.run(["useradd","--system","--create-home","--shell","/usr/sbin/nologin","--groups","docker",args.service_account],check=True)
 value=cfg.defaults(checkout)
 value.update(instance=args.instance,service_account=args.service_account,source_owner=owner,api_container=args.api_container or ("webagent-dev-v3" if args.instance=="development" else args.instance+"-api"),loop_container=args.loop_container or ("webagent-dev-v3-loop" if args.instance=="development" else args.instance+"-loop"),bind_address=args.bind_address,port=args.port,public_origin=args.public_origin)
 install_root=Path("/var/lib/webagent")/args.instance/"build-service";value["install_root"]=str(install_root)
 loaded=None
 if args.config and Path(args.config).exists():
  loaded=Path(args.config).read_bytes()
  value={k:v for k,v in cfg.load(args.config).items() if k in value}
  # Retired scheduler keys (config.IGNORED_SCHEDULER_KEYS) are left out of the config this install writes, like
  # top-level keys the defaults no longer carry, so the next broker can stop accepting them.
  raw=json.loads(Path(args.config).read_text())
  dropped=sorted(k for k in raw if k not in value)
  if isinstance(value.get("scheduler"),dict):
   dropped+=["scheduler."+k for k in sorted(raw.get("scheduler") or {}) if k in getattr(cfg,"IGNORED_SCHEDULER_KEYS",())]
   value["scheduler"]={k:x for k,x in value["scheduler"].items() if k not in getattr(cfg,"IGNORED_SCHEDULER_KEYS",())}
  if dropped:
   # Dated copy beside the live config before it is rewritten without them, and say which keys left.
   backup=Path(args.config).with_name(Path(args.config).name+".before-drop-"+time.strftime("%Y%m%d-%H%M%S"))
   backup.write_bytes(Path(args.config).read_bytes());backup.chmod(0o600)
   print(json.dumps({"config_keys_dropped":dropped,"backup":str(backup)}),flush=True)
  checkout=Path(value["checkout_root"]);install_root=Path(value["install_root"])
 # --staged DIR (12-23, Night S): install the root helper's copy of the approved bytes. The conflict check, stacking,
 # both config imports, the release digest, the lineage and the installer read only that copy; one that is not
 # root-only refuses before the install starts: nothing requested, queued, held, drained or stopped.
 staged=getattr(args,"staged",None)
 if staged:
  if not args.install_tree:raise ValueError("--staged needs --install-tree")
  staged_dir,staged=staged_tree(value,args.install_tree,staged)
 unit_name="webagent-build-"+value["instance"]+".service"
 steward_spool(value["state_root"],"install_requested",{"tree":args.install_tree})
 if subprocess.run(["systemctl","is-active","--quiet",unit_name]).returncode==0:raise RuntimeError("Drain and stop the service before installing reviewed code")
 for receipt in Path(value["state_root"]).glob("*.json"):
  if receipt.name=="maintenance.json":continue
  job=json.loads(receipt.read_text())
  # Jobs queued behind the drain have not started, and a running check is requeued after the restart.
  if holds_install(job,time.time(),install_safety(value.get("scheduler"))["decision_hold_seconds"]):
   steward_spool(value["state_root"],"install_refused",{"tree":args.install_tree,"reason":"build queue not idle","job":job.get("job_id"),"status":job.get("status")})
   give_up_turn(value,args.install_tree,"the build queue was not idle")
   raise RuntimeError("Build queue must be idle before installation")
 if args.install_tree and (len(args.install_tree)!=64 or any(c not in "0123456789abcdef" for c in args.install_tree)):raise ValueError("Exact reviewed tree hash required")
 reviewed=Path(value["state_root"])/"coordination/trees"/args.install_tree/"v3/build-service" if args.install_tree else source
 if staged:reviewed=staged_dir/"v3/build-service"
 replaced=[];tree_dir=reviewed.parent.parent;merged=None;stacked=[];running_before=None
 if args.install_tree and args.config and Path(args.config).exists():
  installed=Path(json.loads(Path(args.config).read_text()).get("service_dir",""))
  # The release this install goes over: the lineage chain follows it (install_chain), past reverted installs.
  running_before=installed.name or None
  if installed.is_dir():
   live=cfg.load(args.config).get("scheduler")or{};front_seconds=60*int(live.get("park_after_minutes")or 15)
   # The live front-check limit, as the trial uses, not the built-in default (review 12-24).
   check_seconds=install_safety(live)["front_check_timeout_seconds"]
   states=task_states(value["state_root"])
   conflict=install_conflict(reviewed.parent.parent,installed,checkout,value["install_root"],value["state_root"]);replaced=conflict["replaced"]
   if conflict["stale"] and not args.allow_stale_tree:
    # Stacking: another open task's uncommitted install is merged into a copy instead of refusing; only a text conflict refuses.
    try:merged=stack(value,tree_dir,installed,conflict["stale"])
    except StackConflict as error:
     conflict_refused(value,args.install_tree,error.holders)
     install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,blocked=True,check_seconds=check_seconds);raise
    except StackBase as error:give_up_turn(value,args.install_tree,error);raise
    # Merged bytes have no approver's digest of their own: they install only with a passed front check on exactly
    # these bytes (the helper's check_installed ties the rest to the approved files and the running release).
    try:front_checked(value,tree_dir,merged)
    except RuntimeError as error:give_up_turn(value,args.install_tree,error);raise
    reviewed=merged;replaced=replaced+[dict(h,merged=True) for h in conflict["stale"]]
    stacked=stacked_trees(conflict["stale"],read_lineage(value["install_root"]))
    steward_spool(value["state_root"],"install_merged",{"tree":args.install_tree,"holders":conflict["stale"]})
   ahead=install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,check_seconds=check_seconds)
   if ahead:
    steward_spool(value["state_root"],"install_refused",{"tree":args.install_tree,"reason":"install queue","holder_task":ahead.get("task_id")})
    raise RuntimeError(queue_refusal(ahead))
   # Trial before the swap: reuses the host helper's passing receipt for these exact bytes, else runs it now.
   staged_trial(value,tree_dir,staged,lambda:ensure_trial(value,reviewed,tree_dir,install_safety(value.get("scheduler")),args.config))
   # Again here, before the config is written: the live file may have changed since the trial.
   config_dry_run(args.config,reviewed)
 digest=hashlib.sha256()
 for p in sorted(reviewed.glob("*.py")):
  if p.is_symlink():raise PermissionError("Reviewed source symlink")
  digest.update(p.name.encode()+b"\0"+p.read_bytes())
 digest.update(b"scheduler-defaults.json\0"+(reviewed/"scheduler-defaults.json").read_bytes())
 digest.update(b"ui-test.Dockerfile\0"+(reviewed/"ui-test.Dockerfile").read_bytes())
 digest.update(b"compiler.Dockerfile\0"+(reviewed/"compiler.Dockerfile").read_bytes())
 release=digest.hexdigest();value["service_dir"]=str(install_root/"releases"/release);cfg.validate(value,newer_keys=True)
 # The new release must accept the live config it will start with: refuse now instead of crash-looping the broker.
 reviewed_config=module("reviewed_config",reviewed/"config.py")
 try:
  value=superseded_written(carry_live_keys(value,reviewed_config,args.config));validate_beside(reviewed_config,value,cfg)
 except Exception as error:raise RuntimeError("The new release rejects the live broker config (remove or rename the setting first): "+str(error)[:300]) from None
 boot=boot_pin(value,UNIT_ROOT);boot_home=Path(value["install_root"]).parent/"boot-supervisor"
 if boot:secure_dirs(boot_home)
 config_path=Path(args.config or "/etc/webagent/"+args.instance+"/build-service.json")
 secure_dirs(config_path.parent);secure_dirs(Path(value["service_dir"]).parent)
 secure_dirs(Path(value["install_root"]).parent)
 account=pwd.getpwnam(value["service_account"])
 if account.pw_uid!=pwd.getpwnam(value["source_owner"]).pw_uid:
  import shutil
  if not shutil.which("setfacl"):raise RuntimeError("Install the Linux acl package before using a separate service account")
  # 12-23, Night S (R6): setfacl -P never follows a link (a link argument is skipped, a link met in the walk is not
  # entered), and each top folder is first reached from / without following one. Left open: a folder on the way
  # swapped for a link between that check and setfacl's own path walk.
  os.close(open_folder(checkout));subprocess.run(["setfacl","-P","-m","u:"+account.pw_name+":rwx",str(checkout)],check=True)
  for relative in ("src","ui","web","tools","brand","build-service","abilities","plugins/gates","tests","docs","config"):
   path=checkout/relative
   if path.is_symlink():raise PermissionError("Source ACL path is a symlink")
   if not path.exists():continue
   os.close(open_folder(path));subprocess.run(["setfacl","-R","-P","-m","u:"+account.pw_name+":rwX",str(path)],check=True)
   for directory in [path,*[p for p in path.rglob("*") if p.is_dir() and not p.is_symlink()]]:
    if directory.is_dir():subprocess.run(["setfacl","-P","-m","d:u:"+account.pw_name+":rwX,d:u:"+value["source_owner"]+":rwX",str(directory)],check=True)
  for relative in ("Cargo.toml","Cargo.lock","build.rs","Dockerfile",".gitignore","README.md","deploy.sh","sandbox.py","live-files.json","rustfmt.toml"):
   file=checkout/relative
   if file.is_symlink():raise PermissionError("Source ACL file is a symlink")
   if file.is_file():subprocess.run(["setfacl","-P","-m","u:"+account.pw_name+":rw",str(file)],check=True)
 for key in ("state_root","workspace_root"):
  p=Path(value[key]);p.mkdir(parents=True,exist_ok=True)
  if key=="state_root":set_folder_owner(p,account.pw_uid,account.pw_gid,0o700)
 runtime=Path(value["runtime_root"]);runtime.parent.mkdir(parents=True,exist_ok=True)
 if not runtime.exists():runtime.mkdir(mode=0o751)
 if runtime.is_symlink():raise PermissionError("Runtime symlink")
 set_folder_owner(runtime,0,account.pw_gid,0o751)
 previous=config_path.read_bytes() if config_path.exists() else None
 if previous:
  history=config_path.parent/"history";secure_dirs(history)
  archived=history/(hashlib.sha256(previous).hexdigest()+".json")
  if not archived.exists():atomic(archived,json.loads(previous))
  atomic(config_path.with_name("build-service.previous.json"),json.loads(previous))
 # The installer reads its target from a config of its own. The live one names the new release folder only once every
 # file is in it: each operator command looks the folder up there and runs from it at once (#1048: a monitor started in
 # the 5 s of copying ended on a missing scheduler-defaults.json, and its session took that for a failed check).
 installing=config_path.with_name(config_path.name+".installing")
 atomic(installing,value);os.environ["WEBAGENT_BUILD_CONFIG"]=str(installing);os.environ["WEBAGENT_BUILD_MODULE_ROOT"]=str(source)
 try:
  installer=staged_installer(source,staged_dir/"v3/build-service") if staged else module("reviewed_service_installer",installation_entry(source))
  if staged:installer.install(args.install_tree,staged=str(reviewed))
  elif merged is None:installer.install(args.install_tree)
  elif "merged" in __import__("inspect").signature(installer.install).parameters:installer.install(args.install_tree,merged=str(merged))
  else:raise RuntimeError("The running installer cannot install a merged copy; install a tree that carries the holder's change")
 finally:
  installing.unlink(missing_ok=True);os.environ["WEBAGENT_BUILD_CONFIG"]=str(config_path)
 value=late_changes(value,loaded,config_path,reviewed_config);atomic(config_path,value)
 # Best effort: a missing record only means a later tree may need --allow-stale-tree, never a failed install.
 if args.install_tree:
  try:record_lineage(value["install_root"],tree_dir,release,replaced,reviewed if merged else None,stacked,running_before)
  except (OSError,ValueError,__import__("tarfile").TarError):pass
 unit_name="webagent-build-"+value["instance"]+".service"
 text="[Unit]\nDescription=WebAgent build service "+value["instance"]+"\nAfter=docker.service\nRequires=docker.service\n\n[Service]\nType=simple\nEnvironment=WEBAGENT_BUILD_CONFIG="+str(config_path)+"\nExecStart=/usr/bin/python3 -I "+value["service_dir"]+"/bootstrap.py --foreground\nRestart=on-failure\nTimeoutStopSec=90\nUMask=0077\n\n[Install]\nWantedBy=multi-user.target\n"
 unit=Path(UNIT_ROOT)/unit_name
 if unit.is_symlink():raise PermissionError("Unit symlink")
 unit.write_text(text);unit.chmod(0o644);subprocess.run(["systemctl","daemon-reload"],check=True)
 # Keep the root-owned tool copies current (TOOLS). The root host helper is not copied here: its supervisor_update
 # action replaces it after approval.
 for folder,name,unit,installed in TOOLS:
  folder=Path(folder)
  if not folder.is_dir() or folder.is_symlink():continue
  body=(Path(value["service_dir"])/name).read_bytes();target=folder/installed
  if target.exists() and target.read_bytes()==body:continue
  copy=folder/(installed+".new");copy.write_bytes(body);copy.chmod(0o755 if folder.name=="sbin" else 0o644);os.replace(copy,target)
  if unit:subprocess.run(["systemctl","try-restart",unit],check=False)
 boot_host=repoint_boot(boot,boot_home/(BOOT_PIN+".previous"),subprocess.run) if boot else {"drop_in":"absent","changed":False,"note":"no "+BOOT_PIN+" drop-in; boot host left unchanged"}
 board=install_board(value,value["service_dir"],UNIT_ROOT,subprocess.run,LIB_ROOT)
 nightly=install_nightly_tests(value,value["service_dir"],value.get("source_owner")or owner,UNIT_ROOT,subprocess.run)
 print(json.dumps({"installed":True,"version":release,"config":str(config_path),"unit":unit_name,"boot_host":boot_host,"board":board,"nightly_tests":nightly}))
 steward_spool(value["state_root"],"install_done",{"tree":args.install_tree,"version":release})
def install_effects(value,config_path):
 """Every path install writes outside the new release folder (`lifecycle.py effects`, 12-23, Night S, A7), each with
 "restored": whether the host helper's restore puts it back (it saves those before the stop) or the install keeps it.
 A * stands for names chosen at install time. tests/test_install_root_paths.py runs install under fake roots and checks
 that this lists every path it writes."""
 instance=value["instance"];config=Path(config_path);units=Path(UNIT_ROOT);install_root=Path(value["install_root"])
 state=Path(value["state_root"]);board="webagent-board-"+instance+".service"
 nightly="webagent-"+("dev"if instance=="development"else instance);timers=(nightly+"-opt-in-tests.timer",)
 restored=[(config,"broker config"),(config.with_name("build-service.previous.json"),"the config before this install"),
  (units/("webagent-build-"+instance+".service"),"broker unit"),
  (units/("webagent-boot-"+instance+".service.d")/BOOT_PIN,"boot host release pin, when present"),
  (install_root.parent/"boot-supervisor"/(BOOT_PIN+".previous"),"the boot pin before this install"),
  (Path(LIB_ROOT)/instance/"board-service/board_host.py","board service code"),(units/board,"board unit"),
  (units/"multi-user.target.wants"/board,"board unit enablement"),
  *[(units/(t[:-len(".timer")]+kind),"nightly unit") for t in timers for kind in (".service",".timer")],
  *[(units/"timers.target.wants"/t,"nightly timer enablement") for t in timers],
  *[(Path(folder)/installed,"root-owned tool copy") for folder,_,_,installed in TOOLS],
  (install_root/LINEAGE,"install lineage")]
 # history/*.json and before-drop-* only grow and also hold resource-policy receipts: kept, so a snapshot does not copy
 # hundreds of files and a revert never deletes later receipts (12-23, Night R, B2-1).
 kept=[(config.parent/"history/*.json","each config this install replaced, named by its sha256"),
  (config.with_name(config.name+".before-drop-*"),"dated copy when the install drops retired keys"),
  (config.with_name(config.name+".installing"),"the installer's own config while it copies, removed when it ends"),
  (state/INSTALL_QUEUE,"install queue"),(state/"coordination/events-spool/*.json","steward events"),
  (units/(nightly+"-docs-review.*"),"retired nightly unit, removed when an earlier install left one"),
  (install_root/"merged","stacked copies folder (0755)"),(install_root/"merged/*","a tree's stacked copy"),
  (install_root/"trials/*.json","trial receipt"),(state/"coordination/install-trials/*","trial scratch, made and removed by the service account"),
  (state,"state folder: owner the service account, 0700"),(Path(value["workspace_root"]),"workspace folder, made when missing"),
  (Path(value["runtime_root"]),"runtime folder: owner root, the service account's group, 0751"),
  (Path(LIB_ROOT)/instance/"board-service","board service folder (0755)"),
  (Path(value["checkout_root"]),"ACLs for the service account on the checkout and its source folders, when it is not the source owner"),
  (Path("/etc/passwd"),"the service account, added when missing (useradd)")]
 return [{"path":str(p),"restored":True,"what":w} for p,w in restored]+[{"path":str(p),"restored":False,"what":w} for p,w in kept]
def resource_policy(config_path,candidate_path,task_id,dry_run=False):
 """Atomically change only protected CPU/memory policy; reload broker/helper without a restart."""
 if os.geteuid()!=0:raise PermissionError("Memory policy installation requires root")
 previous=cfg.load(config_path);candidate=cfg.load(candidate_path)
 if {k:v for k,v in previous.items()if k!="scheduler"}!={k:v for k,v in candidate.items()if k!="scheduler"}or {k:v for k,v in previous["scheduler"].items()if k not in cfg.RESOURCE_KEYS}!={k:v for k,v in candidate["scheduler"].items()if k not in cfg.RESOURCE_KEYS}:raise ValueError("Only CPU and memory policy may change live")
 desired=cfg.resource_policy_digest(candidate["scheduler"])
 if dry_run:return {"validated":True,"policy_sha256":desired,"restart_required":False}
 if not isinstance(task_id,str)or not __import__("re").fullmatch(r"[A-Za-z0-9_-]{8,80}",task_id):raise ValueError("Bounded operator task ID required")
 folder=Path(config_path).parent;secure_dirs(folder)
 lockpath=folder/"resource-policy.lock"
 fd=os.open(lockpath,os.O_CREAT|os.O_RDWR|os.O_NOFOLLOW,0o600)
 with os.fdopen(fd,"a")as lock:
  info=os.fstat(lock.fileno())
  if info.st_uid!=0 or info.st_nlink!=1 or info.st_mode&0o022:raise PermissionError("Protected memory-policy lock required")
  fcntl.flock(lock,fcntl.LOCK_EX)
  refuse_during_install(previous["state_root"])
  # Catch a concurrent configuration writer rather than overwrite its topology.
  if cfg.load(config_path)!=previous:raise ValueError("Installation configuration changed")
  def call(args):
   command=["sudo","-n","-u",previous["service_account"],"env","WEBAGENT_BUILD_CONFIG="+str(config_path),"python3","-B",str(Path(previous["service_dir"])/"buildctl.py"),"schedule","--input","-"]
   return json.loads(subprocess.check_output(command,input=json.dumps(args).encode(),timeout=30))
  active=call({"action":"resources"})["resource_policy"]
  request={"action":"reload_resource_policy","expected_policy_sha256":active["sha256"],"policy_sha256":desired}
  history=folder/"resource-policy";secure_dirs(history)
  unresolved=[]
  for path in sorted(history.glob("*.json")):
   old=json.loads(path.read_bytes())
   if old.get("status")in {"prepared","needs_reconciliation"}:
    if old.get("policy_sha256")!=desired:raise ValueError("Reconcile prior memory policy before changing its target")
    unresolved.append((path,old))
  receipt_id=str(uuid.uuid4());receipt=history/(receipt_id+".json")
  raw={k:v for k,v in candidate.items()if k in cfg.defaults().keys()}
  record={"id":receipt_id,"task_id":task_id,"status":"prepared","request":request,"before_sha256":active["sha256"],"policy_sha256":desired,"at":time.time()}
  atomic(receipt,record);atomic(config_path,raw)
  try:
   result=call(request)
   if result["sha256"]!=desired:raise ValueError("Memory reload acknowledgment changed")
   record.update(status="completed",result=result);atomic(receipt,record)
   for path,old in unresolved:
    old.update(status="reconciled",reconciled_by=receipt_id,result=result);atomic(path,old)
  except BaseException:
   # The protected desired JSON remains authoritative. Never overwrite a newer writer
   # or replay a runtime memory effect; repeat this policy command to reconcile adoption.
   record.update(status="needs_reconciliation");atomic(receipt,record);raise
  return {"status":"completed","receipt_id":receipt_id,"policy_sha256":desired,"restart_required":False}

SETTINGS_HISTORY=50  # copies of the settings file `buildctl settings --set` keeps in history/
def change_settings(config_path,changes):
 """`buildctl settings --set`: change scheduler settings a running broker takes over, in one validated, atomic write.
 changes are KEY=VALUE (VALUE is JSON, or `default` to drop the installation's own value); GROUP.KEY=VALUE changes one
 value of a group such as release_priority or sidekick. A setting that needs a restart is refused. The file before the
 change is kept in history/. The broker takes the change over when asked (buildctl) or within a minute."""
 if os.geteuid()!=0:raise PermissionError("Changing the broker settings requires root")
 folder=Path(config_path).parent;secure_dirs(folder)
 fd=os.open(folder/"resource-policy.lock",os.O_CREAT|os.O_RDWR|os.O_NOFOLLOW,0o600)
 with os.fdopen(fd,"a")as lock:
  info=os.fstat(lock.fileno())
  if info.st_uid!=0 or info.st_nlink!=1 or info.st_mode&0o022:raise PermissionError("Protected settings lock required")
  fcntl.flock(lock,fcntl.LOCK_EX)
  previous=cfg.load(config_path);refuse_during_install(previous["state_root"]);body=Path(config_path).read_text();raw=json.loads(body);policy=raw.setdefault("scheduler",{});done={}
  for change in changes:
   name,separator,text=change.partition("=");key,dot,part=name.partition(".")
   if not separator or not name:raise ValueError("A change is KEY=VALUE, not "+change[:80])
   if key not in cfg.SCHEDULER_KEYS:raise ValueError("Unknown setting: "+key[:80])
   if cfg.how_applied(key)=="restart":raise ValueError(key+" needs a broker restart: change it as build-service/README.md \"Tuning settings\" says")
   if text=="default":
    if dot:raise ValueError("default resets a whole setting, not one value of it: "+name)
    if key=="sidekick":raise ValueError("sidekick names the machine and its key: change its values one by one")
    policy.pop(key,None);done[name]="default";continue
   try:value=json.loads(text)
   except ValueError:value=text  # a bare word such as broker or stacked
   if dot:
    group=previous["scheduler"].get(key)if key not in policy else policy[key]
    if not isinstance(group,dict):raise ValueError(key+" is not a group of settings")
    policy[key]={**group,part:value}
   else:policy[key]=value
   done[name]=value
  there=json.loads(body).get("scheduler")or{};known=(set(there)-cfg.SCHEDULER_KEYS)|set(cfg.newer_group_keys(there))
  fresh=cfg.validate(raw,newer_keys=known);plan=cfg.adoption(previous,fresh)
  if plan["restart"]:raise ValueError("Needs a broker restart: "+", ".join(plan["restart"]))
  if len((json.dumps(raw,sort_keys=True)+"\n").encode())>16384:raise ValueError("The settings file would be too large")
  if Path(config_path).read_text()!=body:raise ValueError("The settings file changed meanwhile; try again")
  history=folder/"history";secure_dirs(history);kept=history/("settings-"+hashlib.sha256(body.encode()).hexdigest()+".json")
  atomic(kept,body);atomic(config_path,raw)
  # Only this command's own copies are pruned; an install's receipts in the same folder stay.
  for old in sorted(history.glob("settings-*.json"),key=lambda path:path.stat().st_mtime_ns,reverse=True)[SETTINGS_HISTORY:]:old.unlink(missing_ok=True)
  return {"changed":done,"previous":str(kept)}
def main():
 parser=argparse.ArgumentParser();parser.add_argument("action",choices=("settings","install","trial","trial-run","validate","status","start","stop","drain","resume","reconfigure","resource-policy","leave-queue","effects"))
 parser.add_argument("--config",default=os.environ.get("WEBAGENT_BUILD_CONFIG"));parser.add_argument("--instance",default="development")
 parser.add_argument("--checkout-root");parser.add_argument("--service-account",default="webagent-build")
 parser.add_argument("--api-container");parser.add_argument("--loop-container")
 parser.add_argument("--bind-address",default="127.0.0.1");parser.add_argument("--port",type=int,default=8081);parser.add_argument("--public-origin",default="http://127.0.0.1:8081")
 parser.add_argument("--install-tree");parser.add_argument("--task-id");parser.add_argument("--candidate-config");parser.add_argument("--dry-run",action="store_true")
 parser.add_argument("--code");parser.add_argument("--stages",default="");parser.add_argument("--set",action="append",default=[],metavar="KEY=VALUE");parser.add_argument("--scratch")
 parser.add_argument("--staged",help="trial/install: the root helper's root-only copy of the approved tree, install_root/staged/<id>")
 parser.add_argument("--allow-stale-tree",action="store_true",help="install even if the tree lacks changes in the installed release");args=parser.parse_args()
 if args.action=="install":install(args);return
 if args.action=="settings":
  if not args.config or not args.set:parser.error("--config and at least one --set KEY=VALUE are required")
  print(json.dumps(change_settings(args.config,args.set)));return
 if args.action=="trial":
  result=trial(args);print(json.dumps(result))
  if "waiting" in result:raise SystemExit(TRIAL_WAIT)
  return
 if args.action=="trial-run":
  # The unprivileged half of ensure_trial: never root, never the installed code folder.
  if os.geteuid()==0:raise PermissionError("The trial stages run as the service account")
  value=cfg.load(args.config)
  print(json.dumps(run_trial(args.code,value,install_safety(value.get("scheduler")),[s for s in args.stages.split(",") if s],args.scratch)));return
 if args.action=="resource-policy":
  if not args.config or not args.candidate_config or not args.task_id:parser.error("Exact current/candidate protected configs and task ID required")
  print(json.dumps(resource_policy(args.config,args.candidate_config,args.task_id,args.dry_run)));return
 if args.action=="reconfigure":
  if not args.config or not args.candidate_config or not args.task_id:parser.error("Exact current/candidate protected configs and task ID required")
  operation=module("scoped_reconfiguration",Path(__file__).with_name("reconfigure.py"))
  print(json.dumps(operation.apply(args.config,args.candidate_config,args.task_id,args.dry_run)));return
 if not args.config:parser.error("--config is required")
 config=cfg.load(args.config);os.environ["WEBAGENT_BUILD_CONFIG"]=args.config
 # 12-23, Night S (A7): what an install writes outside its release folder, for the host helper's snapshot and restore.
 if args.action=="effects":print(json.dumps({"effects":install_effects(config,args.config)}));return
 if args.action=="leave-queue":
  # 12-23, Night S (A6): the host helper calls this after any refusal that follows a passed trial, so a refused install
  # never holds the front of the install queue; the next front gets its board note (give_up_turn). Like trial and
  # install, the queue's other root writers, it runs under the helper's install.lock, which the helper holds: taking
  # it here would wait on the helper itself.
  if not args.install_tree or not re.fullmatch(r"[0-9a-f]{64}",args.install_tree):raise ValueError("Exact reviewed tree hash required")
  print(json.dumps({"left":give_up_turn(config,args.install_tree)}));return
 if args.action=="validate":
  # Strict: the check for a hand edit of the settings file before a restart refuses any unknown key (a typo), while
  # the broker's own start tolerates a newer release's keys (config.load).
  config=cfg.load(args.config,newer_keys=());print(json.dumps({"valid":True,"instance":config["instance"]}));return
 if args.action in {"start","stop"}:
  if os.geteuid()!=0:raise PermissionError("Lifecycle requires root")
  subprocess.run(["systemctl",args.action,"webagent-build-"+config["instance"]+".service"],check=True);return
 if os.geteuid()==0:
  account=pwd.getpwnam(config["service_account"]);os.initgroups(account.pw_name,account.pw_gid);os.setgid(account.pw_gid);os.setuid(account.pw_uid)
 client=module("build_service_client",Path(config["service_dir"])/"buildctl.py")
 print(json.dumps(client.call("build_service_maintenance",{"action":"status" if args.action=="status" else args.action,**({"task_id":args.task_id} if args.task_id else {})}),sort_keys=True))
if __name__=="__main__":main()
