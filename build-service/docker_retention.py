"""Protected, task-aware V3 Docker cleanup. Unknown images and shared caches are preserved."""
import io,tarfile,tempfile
import argparse,contextlib,fcntl,hashlib,importlib.util,json,os,re,shutil,sqlite3,stat,subprocess,time,uuid
from pathlib import Path
IMAGE=r"sha256:[a-f0-9]{64}"
UUID=r"[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}"
DONE={"completed","cancelled"}
TERMINAL=DONE|{"failed"}
PINNED_JOB="4f605f3b-4444-4447-a511-3a9d4b9677df"  # kept for recovery, as in host.py and artifact_prune.py
# Stopped containers deploys leave behind: the previous live set (pre-build) and failed candidates.
ROLLBACK=r"webagent-dev-v3(?:-loop|-browser|-worker)?-(?:pre|failed)-build-("+UUID+r")"
ARCHIVE_FILES={"container-config.json","manifest.json","rollback-images.tar"}
FLOORS={"compile_test":6*1024**3,"compile_linked":6*1024**3,"compile_release":6*1024**3,"package":8*1024**3}
# Root-owned exact-artifact retention and disk admission. Config: build-service/scheduler-defaults.json -> disk_min_free_bytes, disk_grace_seconds, disk_cleanup_batch, disk_image_max_age_seconds.
class Retention:
    """Delete only registered expired V3 outputs; preserve every uncertain dependency."""
    def __init__(self,config,clock=time.time,docker=None,usage=None):
        """Bind protected development paths; injected engine/clock support deterministic tests."""
        if config["instance"]!="development":raise PermissionError("V3 development only")
        self.config=config;self.clock=clock;self.docker=docker or self.command;self.usage=usage or(lambda:shutil.disk_usage("/"))
        self.folder=Path(config["install_root"]).parent/"docker-retention";self.folder.mkdir(mode=0o700,exist_ok=True)
        s=self.folder.lstat()
        if not stat.S_ISDIR(s.st_mode)or s.st_uid!=os.geteuid()or s.st_mode&0o077:raise PermissionError("Protected retention directory required")
        self.path=self.folder/"registry.json";self.receipts=None
    @staticmethod
    def command(*args):
        """Keep Docker inspect bodies private and bound engine calls."""
        # Removing a large image can take longer than a lookup.
        p=subprocess.run(["docker",*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=60 if "rm"in args[:2]else 10)
        if p.returncode:
            if b"No such image:"in p.stderr or b"No such object:"in p.stderr:raise FileNotFoundError("Artifact absent")
            raise RuntimeError("Docker retention operation failed")
        if len(p.stdout)>4*1024*1024:raise ValueError("Engine reply oversized")
        return p.stdout.decode()
    @contextlib.contextmanager
    def locked(self):
        """Serialize short registration/deletion transactions, never a build lifetime."""
        fd=os.open(self.folder/"cleanup.lock",os.O_CREAT|os.O_RDWR|os.O_NOFOLLOW,0o600)
        try:
            s=os.fstat(fd)
            if s.st_uid!=os.geteuid()or not stat.S_ISREG(s.st_mode)or s.st_nlink!=1:raise PermissionError("Protected cleanup lock required")
            deadline=time.monotonic()+4
            while True:
                try:fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB);break
                except BlockingIOError:
                    if time.monotonic()>deadline:raise TimeoutError("Cleanup busy")
                    time.sleep(.02)
            yield
        finally:os.close(fd)
    @staticmethod
    def read(path,limit):
        """Reject symlinked, oversized and nonregular persistence."""
        fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW)
        with os.fdopen(fd,"rb")as stream:
            s=os.fstat(stream.fileno())
            if not stat.S_ISREG(s.st_mode)or s.st_nlink!=1 or s.st_size>limit:raise ValueError("Retention metadata invalid")
            return json.loads(stream.read(limit+1))
    def load(self):
        """An empty first installation cannot delete discovered unregistered artifacts."""
        d=self.read(self.path,4*1024*1024)if self.path.exists()else {"version":1,"images":{},"containers":{},"phases":{}}
        if d.get("version")!=1 or any(not isinstance(d.get(k),dict)for k in ["images","containers","phases"]):raise ValueError("Retention metadata inconsistent")
        return d
    def save(self,d):
        """Persist intent before effects and fsync completion for exact restart reconciliation."""
        body=json.dumps(d,separators=(",",":")).encode()
        if len(body)>4*1024*1024:raise ValueError("Retention registry full")
        tmp=self.path.with_suffix(".new");fd=os.open(tmp,os.O_CREAT|os.O_WRONLY|os.O_TRUNC|os.O_NOFOLLOW,0o600)
        with os.fdopen(fd,"wb")as stream:stream.write(body);stream.flush();os.fsync(stream.fileno())
        os.replace(tmp,self.path);fd=os.open(self.folder,os.O_RDONLY|os.O_DIRECTORY)
        try:os.fsync(fd)
        finally:os.close(fd)
    def saved_receipts(self):
        """Finished job records read by an earlier run (#656: every run read about 1.8 GB again). Only a cache in the
        root-only folder: a missing, damaged or other version's file (keyed by this code's hash) reads every record."""
        try:
            saved=self.read(self.folder/"receipts.json",64*1024*1024)
            if saved["code"]!=self.code():return {}
            return {stem:(tuple(key),{**j,**({"_hashes":set(j["_hashes"])}if "_hashes"in j else{})})for stem,(key,j)in saved["jobs"].items()}
        except (OSError,ValueError,KeyError,TypeError,AttributeError):return {}
    @staticmethod
    def code():return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    def save_receipts(self,rows):
        """Best effort and replaced in one step; the job records stay the only truth."""
        try:
            fd,name=tempfile.mkstemp(prefix="receipts-",dir=self.folder)
            try:
                with os.fdopen(fd,"w")as stream:
                    json.dump({"code":self.code(),"jobs":rows},stream,separators=(",",":"),default=sorted)
                os.replace(name,self.folder/"receipts.json")
            except BaseException:
                with contextlib.suppress(OSError):os.unlink(name)
                raise
        except OSError:pass
    def jobs(self):
        """Reconcile bounded durable job receipts; inconsistency prevents all deletion."""
        paths=[p for p in Path(self.config["state_root"]).glob("*.json")if re.fullmatch(UUID,p.stem)]
        if len(paths)>65536:raise ValueError("Job reconciliation bound exceeded")
        # Receipts total hundreds of MiB, so keep only the fields retention reads and
        # re-parse a receipt only when it changes; later calls under the lock stay short. Finished ones are
        # remembered between runs too; the change time is part of the key, as no writer can set it back.
        first=self.receipts is None
        if first:self.receipts=self.saved_receipts()
        result={};seen={}
        for p in paths:
            s=p.lstat();key=(s.st_mtime_ns,s.st_size,s.st_ino,s.st_ctime_ns)
            cached=self.receipts.get(p.stem)
            if cached and cached[0]==key:j=cached[1]
            else:
                full=self.read(p,8*1024*1024)
                if full.get("job_id")!=p.stem or not isinstance(full.get("status"),str):raise ValueError("Job receipt inconsistent")
                j={k:full[k]for k in("job_id","status","operation","finished_at","ownership_id")if k in full}
                if full["status"]not in DONE:j["_hashes"]=self.hashes(full)
            seen[p.stem]=(key,j);result[p.stem]=dict(j)
        def finished_rows(rows):return {stem:row for stem,row in rows.items()if row[1]["status"]in TERMINAL}
        changed=finished_rows(seen)!=finished_rows(self.receipts);self.receipts=seen
        if changed:self.save_receipts(finished_rows(seen))
        ownership=Path(self.config["state_root"])/"coordination/ownership.sqlite"
        if ownership.is_symlink():raise PermissionError("Ownership database symlink")
        states={}
        if ownership.is_file():
            with contextlib.closing(sqlite3.connect(ownership.as_uri()+"?mode=ro",uri=True,timeout=.5))as db:
                db.execute("PRAGMA query_only=ON")
                states=dict(db.execute("SELECT id,state FROM tasks"))
        # The broker forgets only settled tasks without claims (scheduler.trim_registry), so a missing row means
        # finished. A registry without any complete task is not trusted for that: it may be new or damaged.
        trusted="complete"in states.values()
        def finished(owner):return states[owner]=="complete"if owner in states else trusted and isinstance(owner,str)and bool(re.fullmatch(r"[a-f0-9]{64}",owner))
        recent=sorted((j for j in result.values()if j["status"]=="completed"and j.get("operation")in {"build_deploy","ui_deploy","plugin_deploy","host_service_deploy"}),key=lambda j:j.get("finished_at",0),reverse=True)[:2]
        keep=self.config["scheduler"].get("cancelled_draft_keep_seconds",691200)
        for j in result.values():
            j["_retention_task_complete"]=finished(j.get("ownership_id"))
            # A failed release keeps its images as long as a cancelled one keeps its draft; then, its task ended, it
            # counts as finished (12-25: old failed releases held most images, so nothing could be removed).
            if j["status"]=="failed"and j["job_id"]!=PINNED_JOB and self.clock()-j.get("finished_at",self.clock())>=keep and(j["_retention_task_complete"]or states.get(j.get("ownership_id"))=="abandoned"):
                j["_retention_task_complete"]=j["_retention_expired"]=True;j.pop("_hashes",None)
            j["_retention_recent_release"]=any(j["job_id"]==r["job_id"]for r in recent)
        return result
    @staticmethod
    def hashes(value):
        """Extract only image-like digests; never expose other receipt values."""
        if isinstance(value,str):return {value}if re.fullmatch(IMAGE,value)else set()
        values=value.values()if isinstance(value,dict)else value if isinstance(value,list)else []
        result=set()
        for v in values:result.update(Retention.hashes(v))
        return result
    @staticmethod
    def output(value):
        # Reused images carry one tag per release, and Docker refuses to remove such an
        # image by ID without force; callers remove it by these checked tags instead.
        """Only exclusively canonical V3 job tags authorize image deletion."""
        tags=value.get("RepoTags")or[]
        pattern=r"(?:webagent-v3-(?:api|loop)-|webagent-dev-v3(?:-loop)?:job-)"+UUID+r"(?::latest)?"
        return bool(tags)and all(re.fullmatch(pattern,t)for t in tags)
    def pin(self,image,job_id=None,container=None):
        """Acquire exact dependency retention before use; no deletion authority comes from a caller."""
        if not isinstance(image,str)or not(re.fullmatch(IMAGE,image)or re.fullmatch(r"[a-z0-9][a-z0-9./:_-]{0,180}@sha256:[a-f0-9]{64}",image)):raise ValueError("Exact image reference required")
        if job_id is not None and(not isinstance(job_id,str)or not re.fullmatch(UUID,job_id)):raise ValueError("Exact job ID required")
        with self.locked():
            d=self.load();v=json.loads(self.docker("image","inspect",image))[0]
            if not re.fullmatch(IMAGE,v.get("Id",""))or(re.fullmatch(IMAGE,image)and v["Id"]!=image):raise ValueError("Image identity changed")
            image=v["Id"]
            row=d["images"].setdefault(image,{"created":self.clock(),"jobs":[],"permanent":False})
            row["logical_image_bytes"]=int(v.get("Size",0))
            if job_id and job_id not in row["jobs"]:row["jobs"].append(job_id)
            if job_id is None:row["permanent"]=True
            if len(row["jobs"])>8192:raise ValueError("Image dependency bound exceeded")
            if container:
                # Phase containers are removed when their phase ends; drop their rows here, or
                # the registry grows past its size bound while disk stays below the cleanup threshold.
                try:present=set(self.docker("ps","-aq","--no-trunc").split())
                except (RuntimeError,ValueError,OSError,subprocess.SubprocessError):present=None
                if present is not None:d["containers"]={i:r for i,r in d["containers"].items()if i in present}
                name=container.get("Name","").lstrip("/");labels=container.get("Config",{}).get("Labels",{})
                m=re.fullmatch(r"webagent-build-development-([a-f0-9]{32})-([a-z_]+)-([a-f0-9]{8})",name)
                if not m or labels.get("webagent.scheduler.instance")!="development"or labels.get("webagent.scheduler.job")!=m[1]or labels.get("webagent.scheduler.phase")!=m[2]or not re.fullmatch(r"[a-f0-9]{64}",container.get("Id",""))or str(uuid.UUID(m[1]))!=job_id:raise PermissionError("Container retention identity invalid")
                d["containers"].setdefault(container["Id"],{"created":self.clock(),"name":name,"job_id":job_id,"image":image})
            self.save(d);return {"retained":True,"image":image,"job_id":job_id}
    def protected(self,row,jobs,grace=None):
        """Keep missing/unresolved/pinned jobs, completed jobs inside their grace period and failed ones inside their keep time."""
        if grace is None:grace=self.config["scheduler"].get("disk_grace_seconds",7200)
        if row.get("permanent"):return True
        keys=row.get("jobs",[row.get("job_id")])
        if not keys or keys==[None]:return True
        for key in keys:
            j=jobs.get(key)
            if not j or(j["status"]not in DONE and not j.get("_retention_expired"))or not j.get("_retention_task_complete")or j.get("_retention_recent_release"):return True
            if self.clock()-j.get("finished_at",self.clock())<grace:return True
        return False
    def disk(self,name,phase,profile=None,finish=False,measured_bytes=0):
        """Reserve conservative future disk demand, retaining measured output footprints by recipe."""
        if not re.fullmatch(r"webagent-build-development-[a-f0-9]{32}-[a-z_]+-[a-f0-9]{8}",name):raise ValueError("Canonical phase required")
        if type(measured_bytes)is not int or not 0<=measured_bytes<=1024**4:raise ValueError("Invalid disk footprint")
        with self.locked():
            d=self.load();profiles=d.setdefault("disk_profiles",{})
            if finish:
                old=d["phases"].pop(name,None)
                if old and measured_bytes:profiles[old["profile"]]=max(profiles.get(old["profile"],0),measured_bytes)
                self.save(d);return {"released":True}
            if not isinstance(profile,str)or not 1<=len(profile)<=256:raise ValueError("Disk recipe required")
            free=self.usage().free;floor=self.config["scheduler"].get("disk_min_free_bytes",8*1024**3)
            # Runtime bases and retained-image packaging have distinct bounded
            # measured demand; do not reserve two cold image builds for either.
            cache_floor=(3*1024**3 if profile in {"buildkit:v0.25.1:runtime-base-v1:api","buildkit:v0.25.1:role-context-v2:api:disk-cache-v1"} else
                         512*1024**2 if profile in {"buildkit:v0.25.1:runtime-base-v1:loop","buildkit:v0.25.1:role-context-v2:loop:disk-cache-v1"} else None)
            need=max(cache_floor if cache_floor is not None else 1024**3 if profile=="resource:memory-probe-v1" else FLOORS.get(phase,1024**3),profiles.get(profile,0))
            remaining=sum(v["bytes"]for n,v in d["phases"].items()if n!=name)
            existing=d["phases"].get(name)
            if existing and(existing["profile"]!=profile or existing["phase"]!=phase or existing["bytes"]!=need):raise ValueError("Disk reservation identity changed")
            admitted=existing is not None or free-floor>=remaining+need
            if admitted:d["phases"][name]={"bytes":need,"profile":profile,"phase":phase};self.save(d)
            return {"admitted":admitted,"reason":"disk","estimate_bytes":need,"available_bytes":free,"reserve_bytes":floor,"reserved_bytes":remaining}
    def reconcile_phases(self,apply=False):
        """Release abandoned disk reservations only after durable terminal state and absent/stopped identity."""
        with self.locked():names=list(self.load()["phases"])[:32]
        recovered=[]
        for name in names:
            with self.locked():
                d=self.load();jobs=self.jobs()
                match=re.fullmatch(r"webagent-build-development-([a-f0-9]{32})-([a-z_]+)-([a-f0-9]{8})",name)
                if not match:raise ValueError("Invalid persisted disk phase")
                job=jobs.get(str(uuid.UUID(match[1])))
                if not job or job["status"]in {"queued","running"}:continue
                try:v=json.loads(self.docker("inspect",name))[0]
                except FileNotFoundError:v=None
                if v is not None:
                    labels=v.get("Config",{}).get("Labels",{})
                    if v.get("Name","").lstrip("/")!=name or labels.get("webagent.scheduler.instance")!="development"or labels.get("webagent.scheduler.job")!=match[1]or labels.get("webagent.scheduler.phase")!=match[2]or v.get("State",{}).get("Status")not in {"exited","dead"}:continue
                recovered.append(name)
                if apply:d["phases"].pop(name,None);self.save(d)
        return recovered
    def cleanup(self,apply=False,force=False):
        """Recheck each exact deletion under the retention lock; never prune shared Docker caches."""
        policy=self.config["scheduler"];grace=policy.get("disk_grace_seconds",7200);max_age=policy.get("disk_image_max_age_seconds",0)
        usage=self.usage();pct=100*(usage.total-usage.free)//usage.total;pressure=pct>=80 or force
        report={"applied":apply,"usage_percent":pct,"removed":[],"eligible":[],"protected":[],"preserved":[],"cache_cleanup":"shared builders preserved"}
        report["rollbacks"]=self.rollbacks(apply)
        if not pressure:return self.aged(report,apply,max(grace,max_age))if max_age else report
        report["reconciled_disk_phases"]=self.reconcile_phases(apply)
        with self.locked():
            d=self.load();jobs=self.jobs()
            protected=[(i,r)for i,r in d["images"].items()if self.protected(r,jobs)]
            report["protected_count"]=len(protected)
            report["protected"]=[{"image":i,"jobs":r.get("jobs",[])[:16],"job_count":len(r.get("jobs",[])),"logical_image_bytes":r.get("logical_image_bytes",0)}for i,r in protected[:64]]
            candidates=[("container",i)for i,r in d["containers"].items()if not self.protected(r,jobs)]+[("image",i)for i,r in d["images"].items()if not self.protected(r,jobs)]
        self.remove(candidates,report,apply,grace)
        report["preserved_count"]=len(report["preserved"]);report["preserved"]=report["preserved"][:64]
        usage=self.usage();report["target_reached"]=100*(usage.total-usage.free)//usage.total<70
        self.record(report)
        return report
    @staticmethod
    def building(jobs):
        """Whether any job is queued or running; a build may use an old image."""
        return any(j["status"]in {"queued","running"}for j in jobs.values())
    def aged(self,report,apply,age):
        """Below the disk trigger, remove finished tasks' images older than the configured age, also while builds run: a build reuses only its own, a retried failed release's or a container's image, and those stay."""
        with self.locked():
            d=self.load();jobs=self.jobs()
            candidates=[("image",i)for i,r in d["images"].items()if not self.protected(r,jobs,age)]
        self.remove(candidates,report,apply,age,target=False)
        report["preserved_count"]=len(report["preserved"]);report["preserved"]=report["preserved"][:64]
        # Passes that removed nothing stay out of the bounded history.
        if report["removed"]:self.record(report)
        return report
    def record(self,report):
        """Keep the last cleanup and a bounded history in protected metadata."""
        with self.locked():
            d=self.load();d["last_cleanup"]=report;d["cleanup_history"]=(d.get("cleanup_history",[])+[report])[-128:];self.save(d)
    def remove(self,candidates,report,apply,grace,target=True):
        """Remove up to one batch, rechecking each candidate under the lock; target stops once disk use is below 70 percent."""
        for kind,identity in candidates[:8192]:
            if len(report["eligible"])>=self.config["scheduler"].get("disk_cleanup_batch",4):break
            if not re.fullmatch(r"[a-f0-9]{64}"if kind=="container"else IMAGE,identity):raise ValueError("Registry identity invalid")
            # Leave the lock free long enough for a waiting build to take it (locked() polls every 20 ms).
            time.sleep(.05)
            with self.locked():
                d=self.load();jobs=self.jobs();row=d[kind+"s"].get(identity)
                if not row or self.protected(row,jobs,grace)or self.clock()-row["created"]<grace:continue
                try:v=json.loads(self.docker("image","inspect",identity)if kind=="image"else self.docker("inspect",identity))[0]
                except FileNotFoundError:
                    if apply:d[kind+"s"].pop(identity);d.pop("intent",None);self.save(d)
                    continue
                if kind=="image":
                    if any(identity in j.get("_hashes",())for j in jobs.values()):
                        report["preserved"].append({"id":identity,"reason":"durable job reference"});continue
                    if v.get("Id")!=identity or not self.output(v):
                        report["preserved"].append({"id":identity,"reason":"unknown or shared image ownership"});continue
                    if self.docker("ps","-aq","--no-trunc","--filter","ancestor="+identity).strip():
                        report["preserved"].append({"id":identity,"reason":"running or stopped container reference"});continue
                else:
                    labels=v.get("Config",{}).get("Labels",{})
                    if v.get("Id")!=identity or v.get("Name","").lstrip("/")!=row["name"]or v.get("Image")!=row["image"]or labels.get("webagent.scheduler.instance")!="development"or labels.get("webagent.scheduler.job")!=uuid.UUID(row["job_id"]).hex or v.get("State",{}).get("Status")not in {"exited","dead"}:continue
                report["eligible"].append({"kind":kind,"id":identity})
                if apply:
                    d["intent"]={"kind":kind,"id":identity,"at":self.clock()};self.save(d)
                    self.docker(*(["image","rm",*v["RepoTags"]]if kind=="image"else["rm",identity]))
                    d[kind+"s"].pop(identity);d.pop("intent",None);self.save(d);report["removed"].append({"kind":kind,"id":identity})
            usage=self.usage()
            if target and 100*(usage.total-usage.free)//usage.total<70:break
    def archive_time(self,folder):
        """When an archive's image export was made (ns), by the same rule as install.archive_rollbacks, which would copy
        again whatever this keeps differently (#652): the job's export, else the copy's manifest, else its folder's time.
        0 for a copy without a manifest (never completed) and for a time in the future."""
        at=self.export_time(folder);return at if at<=int(self.clock()*10**9)else 0
    def export_time(self,folder):
        source=Path(self.config["state_root"])/folder.name
        try:
            (source/"container-config.json").lstat();return (source/"rollback-images.tar").lstat().st_mtime_ns
        except OSError:pass
        try:return int(json.loads((folder/"manifest.json").read_text())["rollback-images.tar"]["signature"][3])
        except FileNotFoundError:return 0
        except (OSError,ValueError,TypeError,KeyError,IndexError,OverflowError):return folder.lstat().st_mtime_ns
    def rollbacks(self,apply=False):
        """Keep rollback containers of the newest releases and image archives of fewer; remove older finished ones."""
        policy=self.config["scheduler"];grace=policy.get("disk_grace_seconds",7200)
        # Stopped containers are the rollback; an archive only guards against losing Docker's image store.
        keep=policy.get("rollback_keep_releases",5);keep_archives=policy.get("rollback_keep_archives",2)
        report={"kept_releases":keep,"kept_archives":keep_archives,"removed_containers":0,"removed_images":0,"removed_archives":0,"removed_bytes":0,"pending_releases":0}
        groups={}
        for line in self.docker("ps","-a","--no-trunc","--format","{{.ID}} {{.Names}}").splitlines():
            identity,_,name=line.partition(" ");m=re.fullmatch(ROLLBACK,name)
            if m and re.fullmatch(r"[a-f0-9]{64}",identity):groups.setdefault(m[1],{"containers":[],"archive":None})["containers"].append((identity,name))
        archives=Path(self.config["state_root"]).parent/"rollback/administrator"
        if archives.is_dir()and not archives.is_symlink():
            for d in archives.iterdir():
                if re.fullmatch(UUID,d.name)and d.is_dir()and not d.is_symlink():groups.setdefault(d.name,{"containers":[],"archive":None})["archive"]=d
        jobs=self.jobs()
        def finished(key):return jobs.get(key,{}).get("finished_at",float("inf"))
        # A job without a receipt sorts newest, so it is kept and counts toward the newest set.
        order=sorted(groups,key=lambda k:(finished(k),k),reverse=True)
        def expired(keys):return [k for k in keys if jobs.get(k,{}).get("status")in TERMINAL and self.clock()-finished(k)>=grace]
        stale=expired(k for k in order[keep:]if groups[k]["containers"])
        archived=sorted((k for k in groups if groups[k]["archive"]is not None),key=lambda k:(self.archive_time(groups[k]["archive"]),k),reverse=True)
        stale_archives=expired(archived[keep_archives:])
        building=self.building(jobs)
        report["pending_releases"]=max(0,len(stale)-24)+max(0,len(stale_archives)-24)
        for key in stale[:24]:
            images=set()
            for identity,name in groups[key]["containers"]:
                try:v=json.loads(self.docker("inspect",identity))[0]
                except FileNotFoundError:continue
                if v.get("Id")!=identity or v.get("Name","").lstrip("/")!=name or v.get("State",{}).get("Status")not in {"exited","created","dead"}:continue
                images.add(v.get("Image",""))
                if apply:self.docker("rm",identity)
                report["removed_containers"]+=1
            # Image removal waits for an idle broker: a build may reuse an old release image.
            for image in sorted(images):
                if building or not re.fullmatch(IMAGE,image):continue
                with self.locked():
                    if any(image in j.get("_hashes",())for j in self.jobs().values()):continue
                    try:v=json.loads(self.docker("image","inspect",image))[0]
                    except FileNotFoundError:continue
                    if v.get("Id")!=image or not self.output(v):continue
                    if apply and self.docker("ps","-aq","--no-trunc","--filter","ancestor="+image).strip():continue
                    if apply:
                        self.docker("image","rm",*v["RepoTags"]);d=self.load()
                        if d["images"].pop(image,None)is not None:self.save(d)
                    report["removed_images"]+=1
        for key in stale_archives[:24]:
            folder=groups[key]["archive"];files=list(folder.iterdir())
            if all(f.name in ARCHIVE_FILES and f.is_file()and not f.is_symlink()for f in files):
                report["removed_bytes"]+=sum(f.lstat().st_size for f in files)
                if apply:shutil.rmtree(folder)
                report["removed_archives"]+=1
        return report
    def acceptance_probe(self):
        """Exercise real exact-ID deletion against isolated synthetic jobs, never real release metadata."""
        if os.geteuid()!=0:raise PermissionError("Root acceptance operator required")
        report={"live_docker":True,"isolated_fixture_clock":True,"production_registry_modified":False}
        with tempfile.TemporaryDirectory(prefix="acceptance-",dir=self.folder)as folder:
            base=Path(folder);jobs=base/"jobs";jobs.mkdir();(jobs/"coordination").mkdir()
            owner="a"*64;expired=str(uuid.uuid4());held=str(uuid.uuid4())
            with contextlib.closing(sqlite3.connect(jobs/"coordination/ownership.sqlite"))as db,db:
                db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY,state TEXT)")
                db.execute("INSERT INTO tasks VALUES(?,?)",(owner,"complete"))
            def receipt(key,status):
                (jobs/(key+".json")).write_text(json.dumps({"job_id":key,"ownership_id":owner,"status":status,"finished_at":1}))
            receipt(expired,"completed");receipt(held,"queued")
            clock=[100000.]
            cfg={**self.config,"state_root":str(jobs),"install_root":str(base/"install")}
            guard=Retention(cfg,clock=lambda:clock[0])
            images=[]
            try:
                for key in [expired,held]:
                    archive=io.BytesIO()
                    with tarfile.open(fileobj=archive,mode="w"):pass
                    tag="webagent-v3-api-"+key+":latest"
                    process=subprocess.run(["docker","import","--change","LABEL webagent.cleanup.acceptance="+key,"-",tag],input=archive.getvalue(),capture_output=True,timeout=20)
                    if process.returncode:raise RuntimeError("Disposable image import failed")
                    identity=process.stdout.decode().strip()
                    if not re.fullmatch(IMAGE,identity):raise ValueError("Acceptance image identity invalid")
                    images.append((identity,key));guard.pin(identity,key)
                clock[0]+=7201
                preview=guard.cleanup(force=True)
                expected=[{"kind":"image","id":images[0][0]}]
                if preview["eligible"]!=expected or preview["removed"]:raise ValueError("Acceptance preview eligibility changed")
                result=guard.cleanup(apply=True,force=True)
                if result["removed"]!=expected:raise ValueError("Expired disposable artifact was not removed")
                try:guard.docker("image","inspect",images[0][0])
                except FileNotFoundError:pass
                else:raise ValueError("Expired disposable image remains")
                retained=json.loads(guard.docker("image","inspect",images[1][0]))[0]
                if retained.get("Id")!=images[1][0]:raise ValueError("Required disposable image missing")
                report.update(preview=preview,cleanup=result,required_survived=True,expired_removed=True)
            finally:
                # Only our synthetic jobs become complete; normal eligibility performs teardown.
                for identity,key in images:receipt(key,"completed")
                clock[0]+=7201
                report["teardown"]=guard.cleanup(apply=True,force=True)
        return report

# Broker steward events (docs/broker-steward.md): root never opens the broker's SQLite, so it leaves one JSON file in
# <state>/coordination/events-spool that the broker records each minute. Same helper as lifecycle.py (copied, not imported).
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
def main():
    """Run only the configured installed root-owned guard; default to a read-only deletion preview."""
    p=argparse.ArgumentParser();p.add_argument("--apply",action="store_true");p.add_argument("--force",action="store_true");p.add_argument("--acceptance-probe",action="store_true");args=p.parse_args()
    if os.geteuid()!=0:raise PermissionError("Root cleanup operator required")
    s=importlib.util.spec_from_file_location("cleanup_config",Path(__file__).with_name("config.py"));c=importlib.util.module_from_spec(s);s.loader.exec_module(c)
    config=c.load("/etc/webagent/development/build-service.json")
    if Path(__file__).resolve()!=Path(config["service_dir"])/"docker_retention.py":raise PermissionError("Installed cleanup required")
    # docker-disk-guard.timer fires every 15 minutes; the steward flags two missed periods.
    if not args.acceptance_probe:steward_spool(config["state_root"],"timer_heartbeat",{"timer":"docker-disk-guard","period_seconds":900,"apply":args.apply})
    try:
        guard=Retention(config)
        if args.acceptance_probe:
            if args.apply or args.force:raise ValueError("Acceptance has a fixed isolated recipe")
            result=guard.acceptance_probe()
        elif args.apply and not config.get("scheduler",{}).get("task_aware_cleanup",False):result={"applied":False,"deferred":"Task-aware cleanup is disabled"}
        else:result=guard.cleanup(args.apply,args.force)
    except (OSError,ValueError,RuntimeError,TimeoutError,sqlite3.Error,subprocess.SubprocessError)as error:
        # Name the failed check; messages here are fixed strings or paths, never Docker output.
        result={"applied":False,"deferred":"retention or engine reconciliation required","reason":(type(error).__name__+": "+str(error))[:200]}
    print(json.dumps(result))
if __name__=="__main__":main()
