#!/usr/bin/env python3
"""V3-only development artifact retention. Never operates Docker resources."""
import argparse, fcntl, hashlib, json, os, pathlib, re, shutil, stat, subprocess, time
ROOT = pathlib.Path("/home/ar/webagent-dev3/build-jobs")
PIN = "4f605f3b-4444-4447-a511-3a9d4b9677df"
AGE = 7200
DONE = {"completed", "cancelled"}
# Running-job phases that only compile or test; pruning old terminal folders may overlap them.
# Any other phase (rollback capture, container swap, promotion, publication) holds pruning back.
SAFE_PHASES = {"checking_source","checking_runtime_mounts","verifying_dependency_cache","preparing_ui","checking_ui",
    "preparing_plugins","compiling_plugins","building_api","building_loop","preparing_runtime_base_api",
    "preparing_runtime_base_loop","preparing_runtime_base_voice","checking_candidate_images","frontend_tests",
    "broker_tests"}
STALL_WARN = 6*3600
CONFIG = pathlib.Path("/etc/webagent/development/build-service.json")
def closeout_grace():
    """The broker's scheduler.closeout_grace_seconds: how long a failed closeout may still be retried."""
    try:return int(load(CONFIG)["scheduler"].get("closeout_grace_seconds",604800))
    except (OSError,ValueError,KeyError,TypeError):return 604800
def cancelled_draft_keep():
    """The broker's scheduler.cancelled_draft_keep_seconds: how long a cancelled release's task can still be reopened,
    and how long a failed release's job folder is kept."""
    try:return int(load(CONFIG)["scheduler"].get("cancelled_draft_keep_seconds",691200))
    except (OSError,ValueError,KeyError,TypeError):return 691200
def closeout_holds(items, jobs, now, grace):
    """Job ids whose release completed but whose claims were never released with a commit (closeout pending),
    for at most grace: a retry needs the job's candidate.tar and base.tar and the task's tree."""
    held={}
    for t in items.values():
        j=jobs.get(t.get("job_id"),{})
        if (t.get("status")=="closed" and j.get("status")=="completed" and j.get("isolated") and not j.get("write_claim_release")
                and not t.get("closeout_waived") and now-j.get("finished_at",0)<grace):held[j["job_id"]]=t.get("task_id")
    return held
def load(path):
    return json.loads(path.read_text())
# A run starts no new deletion after this many seconds: the service unit stops it at 300 s, without a report.
RUN_SECONDS = 200
SIZE_SECONDS = 30
JOB_FIELDS = ("job_id","status","phase","active_phases","isolated","finished_at","created_at","write_claim_release",
    "operator_adopted_at","ownership_id","late_audit")
class JobRecords:
    """The decision fields of every job record. refresh() rereads only files whose identity, size or times changed: the
    records are 2.2 GB, and reading them all twice before each deletion used up the run's time (12-25)."""
    def __init__(self, root):
        self.root,self.jobs,self._seen=root,{},{}
    def refresh(self):
        """The current records by job id; raises OSError or ValueError when one cannot be read."""
        seen={}
        for path in self.root.glob("*.json"):
            # Taken before the read, so a write during it is noticed at the next refresh.
            info=path.stat();mark=(info.st_ino,info.st_size,info.st_mtime_ns,info.st_ctime_ns);seen[path.stem]=mark
            if self._seen.get(path.stem)==mark:continue
            self._seen.pop(path.stem,None)
            record=load(path)
            if not isinstance(record,dict):raise ValueError("job record is not an object: "+path.name)
            self.jobs[path.stem]={k:record[k] for k in JOB_FIELDS if k in record};self._seen[path.stem]=mark
        for gone in self.jobs.keys()-seen.keys():del self.jobs[gone];self._seen.pop(gone,None)
        return self.jobs
# Steps a running job lists in active_phases ({"id","phase",...} records, not phase strings) that only compile,
# test or package; any other step (rollback save, container swap, promotion) holds pruning back.
SAFE_STEPS = {"dependency","compile_test","compile_release","compile_linked","test","linked_smoke","live_smoke",
    "engine_metadata","plugin_compile","plugin_test","fmt","early_ui_tests","early_ui_again","packaging_api","packaging_loop",
    "packaging_browser","image_build_api","image_build_loop","image_build_browser"}
def active_steps(job):
    """Step names of a job's active_phases. Before 2026-11-27 they went into set() as dicts and the pruner crashed with
    TypeError whenever a build ran in a safe phase (35 times in 24 h); an unreadable entry counts as unsafe."""
    steps=job.get("active_phases")
    return {a.get("phase") if isinstance(a,dict) else "unreadable" for a in (steps if isinstance(steps,list) else [])}
def build_busy(jobs):
    """Reason to hold back, or None: a running job outside the compile/test phases, or awaiting a decision."""
    for j in jobs.values():
        if j.get("status")=="needs_decision":return "decision-waiting build"
        if j.get("status")=="running" and (j.get("phase") not in SAFE_PHASES or active_steps(j)-SAFE_STEPS):
            return "build in a release or rollback phase"
    return None
def status(root, reason):
    """Record the last run in operator-pruning/status.json; warn once deferring passes STALL_WARN."""
    folder=root/"operator-pruning";folder.mkdir(exist_ok=True);path=folder/"status.json"
    try:old=load(path)
    except (OSError,ValueError):old={}
    now=time.time();ok=reason is None
    since=now if ok else old.get("deferred_since") or now
    new={"checked_at":now,"last_ran_at":now if ok else old.get("last_ran_at"),"deferred_since":None if ok else since,"reason":reason}
    if not ok and now-since>=STALL_WARN:print("warning: pruning deferred for %.1f h: %s"%((now-since)/3600,reason))
    tmp=path.with_suffix(".new");tmp.write_text(json.dumps(new)+"\n");os.replace(tmp,path)
# #414: re-merge working copies (trees/<key>.remerge, .premerge) of ended tasks. Off unless --merge-folders is given
# (the service unit passes only --apply): a folder goes only when every file is generated (__pycache__) or a blob Git
# object store already holds (a blob Git knows, not necessarily reachable from a commit); anything else, a link, a
# special file or an unreadable file keeps the folder and it is listed with the reason.
MERGE_SUFFIXES = (".remerge", ".premerge")
CHECKOUT = ROOT.parent / "code"
def blob_id(data):
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
def file_blob_id(full):
    """The Git blob id of a regular file, read in chunks without following a link or blocking on a FIFO."""
    fd=os.open(full,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC)
    try:
        info=os.fstat(fd)
        if not stat.S_ISREG(info.st_mode):raise OSError("not a regular file")
        digest=hashlib.sha1(b"blob %d\0" % info.st_size)
        while chunk:=os.read(fd,1<<20):digest.update(chunk)
        return digest.hexdigest()
    finally:os.close(fd)
_REACHABLE=None
def git_reachable():
    """Every object id reachable from a ref (one `git rev-list --objects --all` per run, cached): a blob only in the
    object store and in no commit can be removed by gc, so it does not make a file regenerable. Empty when Git cannot
    be asked."""
    global _REACHABLE
    if _REACHABLE is None:
        try:out=subprocess.run(["git","-c","safe.directory=*","-C",str(CHECKOUT),"rev-list","--objects","--all"],
                                capture_output=True,text=True,timeout=120,check=True).stdout
        except (OSError,subprocess.SubprocessError):
            # Cached for the rest of the run (up to 120 s each, under the prune lock): every folder is then kept.
            _REACHABLE=frozenset();return _REACHABLE
        _REACHABLE={line.split(" ",1)[0] for line in out.splitlines() if line}
    return _REACHABLE
def git_known(ids):
    """The ids Git holds reachable from its history; empty when Git cannot be asked."""
    if not ids:return set()
    return set(ids)&git_reachable()
def merge_folder_reason(path):
    """None when every file in the folder is __pycache__ output or a blob Git holds; else why it is kept."""
    ids={}
    for top,dirs,files in os.walk(path,followlinks=False):
        if any(os.path.islink(os.path.join(top,d)) for d in dirs):return "contains a link"
        for name in files:
            full=os.path.join(top,name)
            info=os.lstat(full)
            if stat.S_ISLNK(info.st_mode):return "contains a link"
            if not stat.S_ISREG(info.st_mode):return "contains a special file "+os.path.relpath(full,path)
            # Python bytecode is build output; any other file in __pycache__ is checked like the rest.
            if "__pycache__" in pathlib.Path(full).relative_to(path).parts and name.endswith((".pyc",".pyo")):continue
            try:ids[file_blob_id(full)]=os.path.relpath(full,path)
            except OSError:return "unreadable file "+os.path.relpath(full,path)
    missing=sorted(ids[i] for i in set(ids)-git_known(set(ids)))
    if missing:return "%d file(s) in no Git history, e.g. %s"%(len(missing),", ".join(missing[:3]))
    return None
def plan(root, items, jobs, mounts, now, grace=604800, merge_folders=False, kept=None, draft_keep=691200):
    protected = [pathlib.Path(m).resolve() for m in mounts]
    def blocked(path):
        p=path.resolve()
        return path.is_symlink() or any(p==m or p in m.parents or m in p.parents for m in protected)
    def old(path):
        return path.exists() and now-path.stat().st_mtime >= AGE
    def terminal(t):
        j=jobs.get(t.get("job_id"), {})
        return t.get("job_id") != PIN and (t.get("status")=="abandoned" or
            t.get("status")=="closed" and j.get("status") in DONE)
    held=closeout_holds(items,jobs,now,grace)
    out=[]
    for key,t in items.items():
        if not re.fullmatch(r"[0-9a-f]{64}",key) or not terminal(t) or t.get("job_id") in held: continue
        finished = t.get("finished_at", jobs.get(t.get("job_id"), {}).get("finished_at", 0))
        if now - finished < AGE: continue
        # A cancelled release's task can be reopened, which needs its draft (#561: one was deleted after two hours).
        # Counted from the cancel, and a day longer than the broker's own seven-day archive of stale tasks (#398), which needs it.
        last=jobs.get(t.get("job_id"),{})
        reopenable=t.get("status")=="closed" and last.get("status")=="cancelled" and now-max(finished,last.get("finished_at") or 0)<draft_keep
        # A late audit still reads this release's draft (docs/build-audit/late-audit.md), at most a day and a little.
        late=last.get("late_audit") in ("waiting","running") and now-(last.get("finished_at") or 0)<26*3600
        for path in [*([] if reopenable or late else [root/"coordination/trees"/key]),root/"checks"/key]:
            if old(path) and not blocked(path):out.append(path)
        for suffix in MERGE_SUFFIXES if merge_folders and not reopenable else ():
            path=root/"coordination/trees"/(key+suffix)
            if not path.exists() and not path.is_symlink():continue
            if blocked(path) or not old(path):reason="a link, mounted or younger than the grace age"
            else:reason=merge_folder_reason(path)
            if reason is None:out.append(path)
            elif kept is not None:kept.append({"path":str(path),"task_id":t.get("task_id"),"reason":reason})
    # Keep the two newest releases the broker can use as its base (host.py _current_release_blob:
    # isolated, completed or adopted, by finish time); check jobs never count, as well as all mounted paths.
    completed=sorted((j for j in jobs.values() if j.get("isolated") and (j.get("status")=="completed" or j.get("operator_adopted_at"))),
                     key=lambda j:(j.get("finished_at",j.get("created_at",0)),j.get("job_id","")),reverse=True)
    recent={j["job_id"] for j in completed[:2]}
    for key,j in jobs.items():
        path=root/key
        if key==PIN or key in recent or key in held or j.get("status") not in DONE or now-j.get("finished_at",0)<AGE:continue
        if old(path) and not blocked(path):out.append(path)
    # A failed release's folder, once its task has ended (abandoned, completed by a later release whose closeout is
    # settled, or since forgotten by the broker) and the keep time passed. Uncertain and interrupted releases stay: their outcome is still to be settled.
    # An earlier attempt of a task still in work stays too: a retry may inherit from it.
    def ended(t):
        last=t.get("job_id")
        return t.get("status")=="abandoned" or t.get("status")=="closed" and last not in held and jobs.get(last,{}).get("status")=="completed"
    unended={k for key,t in items.items() if not ended(t) for k in (key,t.get("job_id"))}
    for key,j in jobs.items():
        path=root/key
        if key==PIN or key in unended or j.get("ownership_id") in unended or j.get("status")!="failed" or now-j.get("finished_at",now)<draft_keep:continue
        if old(path) and not blocked(path):out.append(path)
    # Preserve current UI selection and two newest immutable asset releases.
    assets=root/"ui-assets/releases"
    if assets.exists():
        folders=sorted((p for p in assets.iterdir() if p.is_dir() and not p.is_symlink()),key=lambda p:p.stat().st_mtime,reverse=True)
        for path in folders[2:]:
            j=jobs.get(path.name,{})
            if j.get("status")=="completed" and old(path) and not blocked(path):out.append(path)
    return out
# Broker steward events (docs/broker-steward.md): root never opens the broker's SQLite, so it leaves one JSON file in
# <state>/coordination/events-spool that the broker records each minute. Same helper as lifecycle.py: this script is
# copied alone to /usr/local/sbin, so it cannot import it.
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
def size_of(path):
    """Bytes on disk, or None when sizing takes too long: the size is only for the report."""
    try:return int(subprocess.check_output(["du","-sk",str(path)],text=True,timeout=SIZE_SECONDS).split()[0])*1024
    except subprocess.TimeoutExpired:return None
def main():
    started=time.monotonic()
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--apply",action="store_true")
    # #414: also the ended tasks' .remerge/.premerge folders; off unless given (the user adds it to the service unit).
    ap.add_argument("--merge-folders",action="store_true");args=ap.parse_args()
    # Every run is a heartbeat, deferred or not; the steward learns the period from the gaps between runs.
    steward_spool(ROOT,"timer_heartbeat",{"timer":"v3-artifact-prune","apply":args.apply})
    with (ROOT/".v3-prune.lock").open("a") as lock:
        try:fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        except BlockingIOError:print("deferred: another prune holds the lock");return
        records=JobRecords(ROOT)
        try:jobs=records.refresh();busy=build_busy(jobs)
        except (OSError,ValueError) as error:busy="unreadable job record: "+str(error)
        if busy:print("deferred: "+busy);status(ROOT,busy);return
        items=load(ROOT/"coordination/items.json")
        containers=json.loads(subprocess.check_output(["docker","inspect","webagent-dev-v3","webagent-dev-v3-loop","webagent-dev-v3-browser"],text=True))
        if any(c["State"].get("Health",{}).get("Status")!="healthy" for c in containers):
            print("deferred: v3 runtime not healthy");status(ROOT,"v3 runtime not healthy");return
        mounts=[m["Source"] for c in containers for m in c["Mounts"] if m["Source"].startswith(str(ROOT))]
        current=ROOT/"ui-assets/current"
        if current.exists():mounts.append(str(current.resolve()))
        # Broad /live-checkout mount is intentionally not a blanket artifact pin.
        grace=closeout_grace();keep=cancelled_draft_keep();kept=[]
        candidates=plan(ROOT,items,jobs,mounts,time.time(),grace,args.merge_folders,kept,keep)
        total=0;removed=[]
        for done,path in enumerate(candidates):
            if args.apply and time.monotonic()-started>=RUN_SECONDS:
                print("time limit: %d of %d left for the next run"%(len(candidates)-done,len(candidates)));break
            size=size_of(path)
            if args.apply:
                try:jobs=records.refresh();busy=build_busy(jobs)
                except (OSError,ValueError) as error:busy="unreadable job record: "+str(error)
                if busy:print("deferred: "+busy+"; cleanup stopped");break
                # Job and task records change during builds, so plan again from the current ones before each deletion.
                fresh=load(ROOT/"coordination/items.json")
                if path.name.endswith(MERGE_SUFFIXES):
                    # Re-check this folder only (not every merge folder again): still an ended task's, still safe.
                    key=path.name.rsplit(".",1)[0]
                    if path not in [p for p in plan(ROOT,{key:fresh[key]} if key in fresh else {},jobs,mounts,time.time(),grace,True,None,keep)]:continue
                elif path not in plan(ROOT,fresh,jobs,mounts,time.time(),grace,draft_keep=keep):continue
                shutil.rmtree(path)
            total+=size or 0;removed.append({"path":str(path),"bytes":size})
        report={"applied":args.apply,"count":len(removed),"GiB":round(total/1024**3,3),"artifacts":removed,"preserved_job":PIN,
                **({"kept_merge_folders":kept} if args.merge_folders else {}),
                "held_for_closeout":[{"job_id":k,"task_id":v} for k,v in closeout_holds(items,jobs,time.time(),grace).items()]}
        print(json.dumps({k:v for k,v in report.items() if k!="artifacts"}))
        for row in kept:print("kept %s (%s): %s"%(row["path"],row["task_id"],row["reason"]))
        if args.merge_folders and not args.apply:
            for row in removed:print("would remove "+row["path"])
        if report["held_for_closeout"]:print("held for a pending closeout: "+", ".join(h["task_id"] or h["job_id"][:8] for h in report["held_for_closeout"]))
        if args.apply:status(ROOT,None)
        if args.apply and removed:
            folder=ROOT/"operator-pruning";folder.mkdir(exist_ok=True)
            (folder/(time.strftime("%Y%m%dT%H%M%SZ",time.gmtime())+".json")).write_text(json.dumps(report,indent=2)+"\n")
if __name__=="__main__":main()
