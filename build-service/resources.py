"""Measured phase admission and safe compiler parking; never pause tests or publication.

Config: protected build-service.json -> scheduler. Estimates guide uncapped admission; explicit compiler ceilings reserve their full
approved budget. Insufficient reclaim waits for intervention.
"""
import copy,itertools,json,math,os,shutil,threading,time,re
from pathlib import Path
# Release ranks while they run (README "Release priority"): a Rust release first (merged groups are build_deploy
# too), then any other release; everything else (checks, the ahead-of-time check) last.
RELEASE_OPERATIONS=frozenset({"build_deploy","build"})
# Components whose phases of different jobs may run side by side (README "Release priority"): every Rust check compiles
# in its own output folder, so checks are bounded by the job-level pool (scheduler.max_rust_checks) and by memory and
# CPU admission, not by one phase at a time. Only the build slot and the Rust compile token serialize.
SHARED_COMPONENTS=frozenset({"engine-check"})
OTHER_RELEASE_OPERATIONS=frozenset({"ui_deploy","plugin_deploy","host_service_deploy","deploy"})
PRIORITY_OFF={"weight":1,"other_release_weight":1,"check_shares":1024,"check_floor_millis":100,"preempt_checks":False,
              "compiler_margin_percent":0}
PARKABLE={"compile_test","compile_release","compile_linked","plugin_compile"}
# How long a waiting release phase spares a check it stopped before (#422), then stops it again: it never waits out
# such a check (packaging gives up after 600 s; a phase with a short timeout spares it for a quarter of that).
SPARE_SECONDS=120
# A waiting phase looks again every half second. One not seen for this long (its thread is gone or stuck) holds no place.
WAITER_LOST_SECONDS=60
# Free memory is read twice a second. After a phase ends, no check passes an earlier waiter until it was read again, or for this long.
FRESH_ROOM_SECONDS=5
# A release that stopped checks picks no others while those still end, for this long at most (a stop takes about a second).
STOP_SECONDS=20
# Page tests run one at a time. When their slot comes free, a waiting release goes first; a check that has waited this long
# gets the next turn, then a release again.
PAGE_TESTS="ui-browser";PAGE_TEST_TURN_SECONDS=900
# (page tests at once, free bytes a further one must leave) unless the broker set the live reader: one at a time.
PAGE_TESTS_ALONE=(1,0)
ESTIMATES={"ui_test":1024**3,"index":1024**3,"engine":4*1024**3,"plugin":2*1024**3,"test":512*1024**2,"package":512*1024**2,"dependency":512*1024**2}
def host_sample():
    """Observe host headroom and pressure without reading any application state."""
    memory={}
    for line in Path("/proc/meminfo").read_text().splitlines():
        key,value=line.split(":",1);memory[key]=int(value.split()[0])*1024
    pressure={}
    for kind in ["cpu","memory","io"]:
        try:
            row=next(line for line in Path("/proc/pressure/"+kind).read_text().splitlines()if line.startswith("some "))
            pressure[kind]=float(dict(p.split("=",1)for p in row.split()[1:])["avg10"])
        except (OSError,ValueError,StopIteration):pressure[kind]=0.
    cpu=None
    try:
        # Guest time is already included in user/nice; use only the first eight counters.
        row=next(line for line in Path("/proc/stat").read_text().splitlines()if line.startswith("cpu ")).split()
        ticks=[int(value)for value in row[1:9]]
        if len(ticks)==8 and all(value>=0 for value in ticks):cpu={"count":os.cpu_count()or 1,"ticks":ticks}
    except (OSError,ValueError,StopIteration):pass
    # Root filesystem use, shown on the Builds page; build state, images and caches all live there.
    try:disk=shutil.disk_usage("/");disk_percent=round(100*(disk.total-disk.free)/disk.total)
    except (OSError,ZeroDivisionError):disk_percent=None
    return {"available":memory["MemAvailable"],"total":memory["MemTotal"],"swap_free":memory.get("SwapFree",0),"swap_total":memory.get("SwapTotal",0),"pressure":pressure,"cpu":cpu,"disk_percent":disk_percent}
# Measured admission and compiler parking. Config: build-service/scheduler-defaults.json -> reserve_bytes, reserve_percent, max_phases, max_parked, memory_pressure_percent; protected overrides.
class EarlyDeferred(Exception):
    """An early phase (work run beside the release compile) that cannot be admitted at once, or whose early
    work was stopped: it never waits for a place, and the work runs at its usual step instead."""

class AdmissionTimeout(TimeoutError):
    """A pre-effect admission wait can resume through normal host authorization."""
    recoverable_admission=True

class History:
    """Host readings for the Builds page graphs (README "Resource history"). The last half hour stays in memory, one
    reading every STEP seconds; one line a minute (average, lowest and highest of each measure) goes to
    scheduler/history/<UTC day>.jsonl, kept for KEEP_DAYS days. Best effort: a failure here never reaches the controller."""
    STEP=15;COUNT=120;KEEP_DAYS=30;STEPS=288;KEYS=("cpu","available","memory","disk");DAY=86400
    def __init__(self,folder,clock=time.time):
        self.folder=Path(folder)/"history";self.clock=clock;self.lock=threading.Lock()
        self.slot=None;self.rows=[];self.minute=None;self.minute_rows=[];self.ticks=None;self.cpu_percent=None
        try:
            # After a restart the half hour starts from the saved minutes: each one stands for its readings.
            now=int(clock());first=(now//self.STEP-self.COUNT+1)*self.STEP
            saved={row[0]:row[1::3]for row in self._saved(first-60,now)}
            if saved:
                self.slot=now//self.STEP
                for at in range(first,self.slot*self.STEP+1,self.STEP):self.rows.append(list(saved.get(at//60*60)or[None]*len(self.KEYS)))
                while self.rows and self.rows[0]==[None]*len(self.KEYS):self.rows.pop(0)
        except (OSError,ValueError,TypeError,IndexError):self.slot=None;self.rows=[]
    def record(self,sample):
        """Keep one reading per STEP of the wall clock; every other call returns at once. Never raises."""
        try:
            now=self.clock();slot=int(now//self.STEP)
            if self.ticks is None or slot<self.slot-1:
                # The first call only starts the CPU counters; so does a clock set back, which also starts the half hour again.
                with self.lock:
                    if self.slot is None or slot<self.slot:self.slot=slot;self.rows=[]
                self.ticks=copy.deepcopy(sample.get("cpu"))or{};return
            if slot<=self.slot:return
            interval=Resources.cpu_interval(self.ticks,sample.get("cpu"));self.ticks=copy.deepcopy(sample.get("cpu"))or{}
            cpu=None if interval is None else round(min(100,100*interval["execution_cores"]/interval["logical_cpus"]),1)
            row=[cpu,sample.get("available"),(sample.get("pressure")or{}).get("memory"),sample.get("disk_percent")]
            with self.lock:
                self.cpu_percent=cpu
                missed=min(slot-self.slot-1,self.COUNT)if self.rows else 0
                self.rows=(self.rows+[[None]*len(self.KEYS)]*missed+[row])[-self.COUNT:]
                self.slot=slot
            minute=int(now//60)*60
            if self.minute is not None and minute!=self.minute:self._save(self.minute,self.minute_rows);self.minute_rows=[]
            self.minute=minute;self.minute_rows.append(row)
        except (OSError,ValueError,KeyError,TypeError):pass
    def recent(self):
        """The last half hour, oldest first; null where a reading was missed. None before the first reading."""
        with self.lock:
            if not self.rows:return None
            return {"step_seconds":self.STEP,"until":self.slot*self.STEP,**{key:[row[n]for row in self.rows]for n,key in enumerate(self.KEYS)}}
    def _line(self,minute,rows):
        line=[minute]
        for n in range(len(self.KEYS)):
            values=[row[n]for row in rows if row[n]is not None]
            line+=[round(sum(values)/len(values),1),min(values),max(values)]if values else[None]*3
        return line
    def _save(self,minute,rows):
        self.folder.mkdir(mode=0o700,exist_ok=True)
        path=self._path(minute);new=not path.exists()
        # A line cut off by a stop never swallows the next one.
        with path.open("a+b")as stream:
            cut=stream.tell()and(stream.seek(-1,os.SEEK_END),stream.read(1))[1]!=b"\n"
            stream.write((("\n"if cut else"")+json.dumps(self._line(minute,rows),separators=(",",":"))+"\n").encode())
        if new:
            oldest=self._path(minute-self.KEEP_DAYS*self.DAY).name
            for old in self.folder.glob("????-??-??.jsonl"):
                if old.name<oldest:old.unlink(missing_ok=True)
    def _path(self,at):return self.folder/time.strftime("%Y-%m-%d.jsonl",time.gmtime(at))
    def _lines(self,path):
        try:text=path.read_text()
        except FileNotFoundError:return
        for line in text.splitlines():
            try:row=json.loads(line)
            except ValueError:continue
            if isinstance(row,list)and len(row)==1+3*len(self.KEYS)and type(row[0])is int:yield row
    def _saved(self,start,end):
        for day in range(int(start)//self.DAY,int(end)//self.DAY+1):
            for row in self._lines(self._path(day*self.DAY)):
                if start<=row[0]<=end:yield row
    def earliest(self):
        """The time of the oldest saved reading, or None."""
        for path in sorted(self.folder.glob("????-??-??.jsonl")):
            row=next(self._lines(path),None)
            if row:return row[0]
        return None
    def read(self,start,end):
        """The saved minutes from start to end joined into at most about STEPS steps, each with its average, lowest and
        highest reading; null for a step nothing was saved in."""
        if type(start)is not int or type(end)is not int or not 0<start<end:raise ValueError("resource_history takes from and to in whole epoch seconds, from before to")
        end=min(end,int(self.clock()));start=max(start,end-(self.KEEP_DAYS+1)*self.DAY)
        if start>=end:raise ValueError("resource_history starts in the past")
        step=max(60,-(-(end-start)//(self.STEPS*60))*60);first=start//step*step;count=(end-first)//step+1
        steps=[[]for _ in range(count)]
        for row in self._saved(first,first+count*step-1):steps[(row[0]-first)//step].append(row)
        # The minute under way is not saved yet.
        minute,rows=self.minute,list(self.minute_rows)
        if rows and first<=minute<=end:steps[(minute-first)//step].append(self._line(minute,rows))
        value={"from":first,"step_seconds":step,"earliest":self.earliest()}
        for n,key in enumerate(self.KEYS):
            part=value[key]={"avg":[],"low":[],"high":[]}
            for rows in steps:
                known=[row[1+3*n:4+3*n]for row in rows if row[1+3*n]is not None]
                part["avg"].append(round(sum(r[0]for r in known)/len(known),1)if known else None)
                part["low"].append(min(r[1]for r in known)if known else None)
                part["high"].append(max(r[2]for r in known)if known else None)
        return value

class Resources:
    EarlyDeferred=EarlyDeferred
    AdmissionTimeout=AdmissionTimeout
    """Control only broker-created container identities; ownership and execution authority remain separate."""
    def __init__(self,state,runner,policy=None,clock=time.monotonic,sampler=host_sample):
        """Restore measured history and fence unfinished phases for explicit recovery."""
        self.runner=runner;self.policy=policy or{};self.enabled=self.policy.get("mode")=="enforce"
        self.clock=clock;self.sampler=sampler;self.lock=threading.RLock();self.condition=threading.Condition(self.lock)
        self.stop=threading.Event();self.waiters={};self.freed_at=None;self.check_had_turn=False;self.controller_stop=(None,None);self.rows={};self.profiles={};self.controls={};self.profile_migrations={};self.host=sampler()
        self.folder=Path(state)/"scheduler";self.folder.mkdir(mode=0o700,exist_ok=True)
        self.path=self.folder/"resources.json"
        if self.path.is_symlink():raise PermissionError("Resource metadata symlink")
        if self.path.exists():
            value=json.loads(self.path.read_bytes());self.profiles=value.get("profiles",{});self.controls=value.get("controls",{});self.profile_migrations=value.get("profile_migrations",{})
            # Recovery never automatically thaws or reruns an unclassified process.
            for name,row in value.get("phases",{}).items():
                if row["state"]not in {"finished","failed"}:
                    row["state"]="recovery_required";row["revision"]=row.get("revision",0)+1
                    row["paused_at"]=None;row["pause_timing_unconfirmed"]=True
                self.rows[name]=row
        self.migrate_test_profiles()
        self.restore_diagnostic_profiles(state)
        self.initialized=False;self.last_save=0.;self.pressure_since=None;self.stable_since=None;self.cpu_budget=self.cpu_capacity()/1000;self.last_cpu_adjust=0.;self.last_cpu_recovery=0.
        self.previous_cpu=copy.deepcopy(self.host.get("cpu"));self.cpu_decision=None
        self.thread=None;self.history=History(self.folder)
    def migrate_test_profiles(self):
        """Split old mixed test history by actual terminal phase, preserving original samples and rows."""
        if self.profile_migrations.get("test-phase-split-v1"):return
        old=self.profiles.get("engine:rust1.90:test",[])
        if old:self.profiles["legacy:engine:rust1.90:test:mixed"]=list(old)
        runtime=[];compilation=list(self.profiles.get("engine:rust1.90:compile_test",[]))
        for row in self.rows.values():
            if row.get("profile")!="engine:rust1.90:test":continue
            if row.get("phase")=="compile_test":
                row["original_profile"]=row["profile"];row["profile"]="engine:rust1.90:compile_test"
                if row.get("state")=="finished"and row.get("metrics",{}).get("peak_memory",0)>0:compilation.append(row["metrics"]["peak_memory"])
            elif row.get("phase")=="test"and row.get("state")=="finished"and row.get("metrics",{}).get("peak_memory",0)>0:runtime.append(row["metrics"]["peak_memory"])
        self.profiles["engine:rust1.90:test"]=runtime[-20:]
        self.profiles["engine:rust1.90:compile_test"]=compilation[-20:]
        self.profile_migrations["test-phase-split-v1"]=True

    @staticmethod
    def diagnostic_check(text):
        """Recognize completed Rust diagnostics, never killed, OOM, timeout or interrupted phases."""
        lowered=text.lower()
        return "could not compile"in lowered and ("error["in lowered or "error:"in lowered)and not any(word in lowered for word in ("sigkill","signal: 9","killed","out of memory","oom","timed out","timeout","cancelled","interrupted"))
    def restore_diagnostic_profiles(self,state):
        """Recover matching measured check peaks from durable failed-check receipts without changing claims."""
        for row in self.rows.values():
            if row.get("state")!="failed"or row.get("phase")!="compile_test"or row.get("profile")!="engine:rust1.90:check"or not re.fullmatch(r"[a-f0-9-]{36}",row.get("job_id","")):continue
            path=Path(state)/(row["job_id"]+".json")
            if path.is_symlink()or not path.is_file()or path.stat().st_size>2*1024*1024:continue
            value=json.loads(path.read_bytes());peak=row.get("metrics",{}).get("peak_memory",0)
            if value.get("status")=="failed"and self.diagnostic_check(value.get("log",""))and peak>0:
                values=self.profiles.setdefault(row["profile"],[])
                if peak not in values:values.append(peak)

    def start(self):
        """Run monitoring independently of broker request locks and frozen compiler groups."""
        if self.thread is None:
            self.thread=threading.Thread(target=self.loop,name="build-resource-monitor",daemon=True);self.thread.start()
    def close(self):
        """Stop admission and leave recoverable phase metadata; never silently thaw parked work."""
        self.stop.set()
        with self.condition:self.condition.notify_all();self.persist()
        if self.thread is not None:self.thread.join(timeout=2)
    def persist(self):
        """Atomically retain bounded resource profiles and phase identities outside application storage."""
        # After close() a sampling round still under way saves nothing more: the folder may be gone or the next broker's.
        if self.stop.is_set() and threading.current_thread() is self.thread:return
        value={"version":1,"profiles":self.profiles,"phases":self.rows,"controls":self.controls,"profile_migrations":self.profile_migrations,"cpu_decision":self.cpu_decision}
        temporary=self.path.with_suffix(".new")
        if temporary.is_symlink():raise PermissionError("Resource metadata replaced")
        fd=os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_TRUNC|os.O_NOFOLLOW,0o600)
        with os.fdopen(fd,"w")as stream:json.dump(value,stream,separators=(",",":"));stream.flush();os.fsync(stream.fileno())
        os.replace(temporary,self.path)
    def estimate(self,profile,kind):
        """Use an observed conservative peak with margin, retaining cold fallback estimates."""
        values=self.profiles.get(profile,[])
        if not values:return ESTIMATES[kind]
        return max(64*1024**2,math.ceil(max(values)*1.2))
    def reserve(self):
        """Keep configurable host headroom, independent of a build's claimed requirements."""
        return max(self.policy.get("reserve_bytes",768*1024**2),int(self.host["total"]*max(15 if self.enabled else 0,self.policy.get("reserve_percent",10))/100))
    def can_admit(self,estimate):
        """Account for resident RAM and remaining admitted peak demand before starting another phase."""
        active=[r for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention"}]
        if len(active)>=self.policy.get("max_phases",4):return False
        remaining=sum(max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))for r in active if r["state"]in {"admitted","running","parked"})
        return self.host["available"]-self.reserve()>=estimate+remaining and not any(r["state"]in {"recovery_required","waiting_intervention","memory_recovery_required"}for r in self.rows.values())
    def measured_need(self,profile,estimate):
        """What a phase really takes: the second largest of its profile's last 12 measured peaks (one outlier does not
        count), without the margin; its booked estimate with fewer than 5 peaks, and never more than that. A RAM scratch
        cannot be reclaimed, so its whole booking counts."""
        peaks=sorted(self.profiles.get(profile,[])[-12:])
        if len(peaks)<5 or str(profile).endswith(":ram-v1"):return estimate
        return min(estimate,max(64*1024**2,int(peaks[-2])))
    def release_room(self,job,need):
        """Whether a release phase fits by measured needs beside what runs (README "Release priority"), so no check is
        stopped for booked memory nobody uses. Places and unresolved phases count as in can_admit."""
        if job.get("operation")not in RELEASE_OPERATIONS or not self.release_first().get("preempt_checks"):return False
        active=[r for r in self.rows.values()if r["state"]in {"admitted","running","parked"}]
        if not self.by_need(active):return False
        if any(r["state"]in {"recovery_required","waiting_intervention","memory_recovery_required"}for r in self.rows.values()):return False
        return self.host["available"]-self.reserve()>=need+self.unused_need(active)
    def by_need(self,active):
        """Whether a release is judged by measured needs beside these phases: a place is free and a check runs in a phase
        the controller can stop (tick: PARKABLE), so if the needs are outgrown that check goes, not the release."""
        return len(active)<self.policy.get("max_phases",4)and any(r.get("check")and r["state"]=="running"and r["phase"]in PARKABLE for r in active)
    def unused_need(self,rows):
        """Memory these phases may still take, by their measured needs."""
        return sum(max(0,self.measured_need(r.get("profile"),r["estimate"])-r.get("metrics",{}).get("memory",0))for r in rows)
    @staticmethod
    def cpu_interval(previous,current):
        """Require measured execution headroom; PSI alone does not show CPU use."""
        for sample in (previous,current):
            if not isinstance(sample,dict)or type(sample.get("count"))is not int or sample["count"]<=0:return None
            ticks=sample.get("ticks")
            if not isinstance(ticks,list)or len(ticks)!=8 or any(type(value)is not int or value<0 for value in ticks):return None
        if previous["count"]!=current["count"]:return None
        delta=[b-a for a,b in zip(previous["ticks"],current["ticks"])]
        total=sum(delta)
        if any(value<0 for value in delta)or total<=0:return None
        count=current["count"];execution=sum(delta[index]for index in (0,1,2,5,6));steal=delta[7]
        capacity=max(1,count-1)
        return {"logical_cpus":count,"execution_cores":execution*count/total,"steal_cores":steal*count/total,
                "available_cores":(delta[3]+delta[4])*count/total,"iowait_cores":delta[4]*count/total,
                "spare":(execution+steal)*count<=capacity*total}

    def cpu_floor(self,phase):
        """Reserve a floor per phase (cpu_floor_millis): a core for deadline-sensitive tests, a small share otherwise."""
        floors=self.policy.get("cpu_floor_millis")or{"test":1000,"ui_test":1000,"plugin_test":1000,"default":100}
        return floors.get(phase,floors.get("default",100))
    def cpu_capacity(self):
        return min(max(1,(os.cpu_count()or 1)-1)*1000,self.policy.get("cpu_budget_millis",0)or max(1,(os.cpu_count()or 1)-1)*1000)
    def cpu_fits(self,phase):
        return self.cpu_floor(phase)+sum(self.cpu_floor(r["phase"])for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"})<=self.cpu_capacity()
    def allocate_cpu(self,name,millis):
        """Record exact helper effects, retaining bounded allocation history separately from counters."""
        row=self.rows[name]
        result=self.runner.resource_request({"operation":"cpu","container":name,"cpu_millis":millis})
        if result.get("container_id")!=row["container_id"]:raise ValueError("CPU allocation container identity changed")
        if row.get("cpu_millis")!=millis:
            row.setdefault("cpu_history",[]).append({"at":time.time(),"millis":millis,"pressure_percent":self.host["pressure"]["cpu"]})
            row["cpu_history"]=row["cpu_history"][-128:]
        row["cpu_millis"]=millis;row["cpu_floor_millis"]=self.cpu_floor(row["phase"])

    def release_first(self):
        """scheduler.release_priority values (README "Release priority"); off unless the broker set a live reader."""
        reader=getattr(self,"release_priority",None)
        try:return reader()if callable(reader)else dict(PRIORITY_OFF)
        except Exception:return dict(PRIORITY_OFF)  # an unreadable setting never stops a rebalance

    def compiler_estimate(self,profile,cap):
        """Admission estimate of a capped compiler or disk-cache packaging phase: the largest of its last 12 measured peaks times
        (1 + release_priority.compiler_margin_percent/100), never above the cap; the cap itself with fewer than 5
        measured peaks or the margin at 0 (off)."""
        margin=self.release_first().get("compiler_margin_percent",0)
        peaks=self.profiles.get(profile,[])[-12:]
        if not margin or len(peaks)<5:return cap
        return min(cap,max(64*1024**2,math.ceil(max(peaks)*(100+margin)/100)))

    def preempt_victims(self,job,estimate,asked=(),slice_refused=False,profile=None,waited=0,timeout=None):
        """Check jobs whose running phases, stopped, leave room for a release phase that waits for memory: of all that
        make enough room, those that lose least (work_lost); none when stopping all would still not make room. A stopped check
        frees what it holds and what it may still take: max(its need, its measured use). Needs are measured where
        release_room judges by them (by_need), else the booked estimates, as can_admit does. A check this release
        stopped before is spared for the first SPARE_SECONDS of a wait (#422). When the build slice itself refused the
        release (slice_refused), the check compile that loses least goes, one per wait round."""
        if job.get("operation")not in RELEASE_OPERATIONS or not self.release_first().get("preempt_checks"):return[]
        if waited<min(SPARE_SECONDS,(timeout or math.inf)/4):asked=set(asked)|self.stopped_before(job)
        active=[r for r in self.rows.values()if r["state"]in {"admitted","running","parked"}]
        checks={}
        for r in active:
            if r.get("check")and r["job_id"]!=job["job_id"]and r["job_id"]not in asked:checks.setdefault(r["job_id"],[]).append(r)
        lost={job_id:self.work_lost(rows)for job_id,rows in checks.items()};order=sorted(checks,key=lost.get)
        if slice_refused:return order[:1]
        need=self.measured_need if self.by_need(active)else lambda _profile,booked:booked
        remaining=sum(max(0,need(r.get("profile"),r["estimate"])-r.get("metrics",{}).get("memory",0))for r in active)
        deficit=need(profile,estimate)+remaining-(self.host["available"]-self.reserve())
        if deficit<=0:return[]
        def fits_after(stopped):
            """With the last stoppable check gone the booked estimates count again: they must fit too, or it stops for nothing."""
            left=[r for r in active if r["job_id"]not in stopped]
            if self.by_need(left):return True
            free=self.host["available"]-self.reserve()+sum(r.get("metrics",{}).get("memory",0)for r in active if r["job_id"]in stopped)
            return free>=estimate+sum(max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))for r in left)
        frees={job_id:sum(max(need(r.get("profile"),r["estimate"]),r.get("metrics",{}).get("memory",0))for r in rows)for job_id,rows in checks.items()}
        enough=[chosen for size in range(1,len(order)+1)for chosen in itertools.combinations(order,size)
                if sum(frees[job_id]for job_id in chosen)>=deficit and fits_after(chosen)]
        return list(min(enough,key=lambda chosen:(sum(lost[job_id][0]for job_id in chosen),sum(lost[job_id][1]for job_id in chosen))))if enough else[]

    def work_lost(self,rows):
        """What stopping a check costs: how often releases stopped it already, then the seconds of its phases since it last
        started over (`work_before`: those that ended; waiting is no work)."""
        now=self.clock()
        return(max(r.get("stops",0)for r in rows),max(r.get("work_before",0)for r in rows)+max(now-r["started"]for r in rows))

    @staticmethod
    def work_before(job):
        """An estimate: the seconds in which phases of this check ran since it last started over (a stop for a release or a
        broker restart), side-by-side phases once. Phases that keep no execution record (page tests, the sidekick's) are missing."""
        since=max([s.get("at")or 0 for s in job.get("preemptions")or[]]+[job.get("requeued_at")or 0]);total=end=0
        for began,ended in sorted((e["heartbeat_at"]-(e.get("elapsed_seconds")or 0),e["heartbeat_at"])for e in job.get("execution_history")or[]
                                  if(e.get("heartbeat_at")or 0)>since and e.get("outcome")!="cancelled"):
            total+=max(0,ended-max(began,end));end=max(end,ended)
        return total

    def stop_under_way(self,asked,asked_at):
        """Whether checks this wait asked to stop still run, or their memory is in no reading yet: until then the need looks
        unmet, and a second check was stopped for nothing (12-24: 516e379f stopped 0906c12f and 0.6 s later cb365f98)."""
        now=time.monotonic();by_controller,controller_at=self.controller_stop  # memory pressure stops one too (tick)
        asked=set(asked)if asked_at is not None and now-asked_at<STOP_SECONDS else set()
        if controller_at is not None and now-controller_at<STOP_SECONDS:asked.add(by_controller)
        if not asked:return False
        return(any(r["job_id"]in asked and r["state"]in {"admitted","running","parked"}for r in self.rows.values())
               or self.freed_at is not None and now-self.freed_at<FRESH_ROOM_SECONDS)

    def stopped_before(self,job):
        """Checks whose latest stop was for this release (a live reader set by the broker); none without a reader."""
        reader=getattr(self,"stopped_checks",None)
        if not callable(reader):return set()
        try:return set(reader(job["job_id"]))
        except Exception:return set()  # an unreadable answer never holds a release

    def release_compile_ahead(self,job):
        """Whether a running release still has its release compile ahead of it (a live reader set by the broker);
        false with release priority off or no reader."""
        reader=getattr(self,"release_compile_pending",None)
        if not callable(reader)or self.release_first()==dict(PRIORITY_OFF):return False
        try:return bool(reader())
        except Exception:return False  # an unreadable answer never holds a check

    def rebalance_cpu(self,own=None):
        """Apply allocations under the admission lock, reserving floors for not-yet-running phases.

        While any release phase runs, releases come first (README "Release priority"): a Rust release's phases
        weigh release_priority.weight, other releases' phases other_release_weight, both keep the age bonus;
        checks keep their plain weight without the age bonus and get at least check_floor_millis. With no
        release running, or the setting off, the split is as before."""
        active={n:r for n,r in self.rows.items()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}}
        running={n:r for n,r in active.items()if r["state"]=="running"}
        first=self.release_first()if any(r.get("release")or r.get("other_release")for r in running.values())else None
        if first and first["weight"]==first["other_release_weight"]==1 and first["check_floor_millis"]<=100:first=None  # off
        def check(row):
            return first is not None and(row.get("beside")or not row.get("release")and not row.get("other_release"))
        def floor(row):
            return max(self.cpu_floor(row["phase"]),first["check_floor_millis"])if check(row)else self.cpu_floor(row["phase"])
        reserved=sum(floor(r)for r in active.values())
        extra=max(0,min(self.cpu_capacity(),max(reserved,int(self.cpu_budget*1000)))-reserved)
        # cpu_phase_weights multiplies a phase's share of the spare budget (unlisted phases weigh 1).
        phase_weights=self.policy.get("cpu_phase_weights")or{}
        def yields(row):
            """Plugins built early leave the processor to their own release's compile, and get a release's share after it."""
            return bool(row.get("early"))and any(r["job_id"]==row["job_id"]and r["phase"]=="compile_release"for r in running.values())
        def weight(row):
            if yields(row):return .25
            age=min(2,int((self.clock()-row["started"])/900))
            if check(row):return(1+max(0,row["priority"]))*phase_weights.get(row["phase"],1)
            rank=(first["weight"]if row.get("release")else first["other_release_weight"])if first else 1
            return(1+max(0,row["priority"])+age)*phase_weights.get(row["phase"],1)*rank
        weights={n:weight(r)for n,r in running.items()}
        for name,row in running.items():
            millis=floor(row)+int(extra*weights[name]/sum(weights.values()))
            for attempt in (1,2):
                try:
                    self.allocate_cpu(name,millis);break
                except RuntimeError as error:
                    # A short phase can exit before its row leaves "running"; its own completion
                    # cleans up. Any other failure still stops the caller.
                    if "Build container not running" in str(error):break
                    # Another phase's container that exits between the helper's lookup and its cpu.max write leaves no
                    # cgroup (FileNotFoundError) or no container: that phase is over, so it is no error for the caller
                    # (12-20: release aba506b0 failed after 23 min over a finished check's container).
                    vanished="Scheduler container unavailable" in str(error)or "FileNotFoundError" in str(error)
                    if vanished and name!=own:break
                    # The caller's own container must exist: a vanished-looking error is retried once, then raised.
                    if vanished and attempt==1:
                        time.sleep(.2);continue
                    raise

    @staticmethod
    def for_release(job):
        """A release's own phase, or the early check job its running release waits for."""
        return job.get("operation")in RELEASE_OPERATIONS|OTHER_RELEASE_OPERATIONS or job.get("check_task")=="early_release"
    def delays(self,phase,waiter,held=False):
        """Whether a phase (its estimate and component), admitted now, could make the waiter start later. Its room comes
        from the phases that run now, ending in an order nobody knows: for every set of them whose end lets the waiter
        in, it must still get in beside the new phase. held: the waiter itself lets an earlier one go first, so as long
        as nothing ends it does not start anyway."""
        if phase["component"]not in SHARED_COMPONENTS and phase["component"]==waiter["component"]:return True
        active=[r for r in self.rows.values()if r["state"]in {"admitted","running","parked"}]
        if waiter["slice_refused"]:return bool(active)  # how much the build slice lacks is unknown: it waits for an end
        # An ended phase's memory is in no reading yet: what the waiter can get is unknown for that moment.
        if self.freed_at is not None and time.monotonic()-self.freed_at<FRESH_ROOM_SECONDS:return True
        places=self.policy.get("max_phases",4)-len(active)
        room=self.host["available"]-self.reserve()-sum(max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))for r in active)
        ends={(0,0)}
        for row in active:
            memory=max(row["estimate"],row.get("metrics",{}).get("memory",0))
            ends|={(freed+memory,ended+1)for freed,ended in ends}
        return any(room+freed>=waiter["estimate"]and places+ended>=1 and not(held and not ended)and
                   (room+freed-phase["estimate"]<waiter["estimate"]or places+ended<2)for freed,ended in ends)
    @staticmethod
    def check_place(job,since):
        """A check's place in the queue, which is also its place in the line for memory: a shared run has its first member's
        (line_place), a job without a record of its order counts from when it began to wait."""
        return next((job[key]for key in("line_place","queue_key","created_at")if type(job.get(key))in(int,float)),since)
    def stopped_need(self,job_id):
        """What the compile of a check that is being stopped was booked at, for its place in the line until it compiles again."""
        with self.lock:
            rows=[r for r in self.rows.values()if r["job_id"]==job_id and r["phase"]in PARKABLE and r["state"]in {"admitted","running","parked"}]
            row=max(rows,key=lambda r:r["estimate"],default=None)
            return {key:row[key]for key in("phase","estimate","component")}if row else None
    def stopped_line(self):
        """Waiters for the checks the broker stopped that do not wait for memory themselves yet (Broker._stopped_checks_line)."""
        hook=getattr(self,"stopped_checks_line",None)
        try:rows=hook()if callable(hook)else[]
        except Exception:return[]  # an unreadable answer never holds a check
        waiting={w["job_id"]for w in self.waiters.values()};now=time.monotonic()
        return[{"task_id":None,"for_memory":True,"for_slot":False,"slice_refused":False,"check":True,"release":False,"seen":now,**row}
               for row in rows if row["job_id"]not in waiting]
    def waiting_ahead(self,job,place):
        """The phases that wait for memory and go before a check at this place: a release's first, then the checks ordered
        before it, among them those the broker stopped that are still on their way back. Not its own job's; not one that waits for something
        else, or whose thread is gone."""
        now=time.monotonic()
        return sorted((w for w in[*self.waiters.values(),*self.stopped_line()]if w["job_id"]!=job["job_id"]and w["for_memory"]
                       and now-w["seen"]<WAITER_LOST_SECONDS and(w["release"]or w["check"]and w["place"]<place)),
                      key=lambda w:(not w["release"],w["place"]))
    def page_test_beside(self,job,estimate):
        """Whether a page test may start beside the one that runs (README "Release priority"): below the limit, with room
        left for a full compile above the reserve and above all that runs or waits for memory, and no release about to compile."""
        reader=getattr(self,"page_tests",None)
        try:most,room=reader()if callable(reader)else PAGE_TESTS_ALONE
        except Exception:return False  # an unreadable setting: one at a time
        active=[r for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}]
        pages=[r for r in active if r.get("component")==PAGE_TESTS]
        if len(pages)>=most or any(r["state"]!="running"for r in pages)or self.release_compile_ahead(job):return False
        now=time.monotonic()
        if any(w["for_memory"]and w["job_id"]!=job["job_id"]and now-w["seen"]<WAITER_LOST_SECONDS for w in self.waiters.values()):return False
        remaining=sum(max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))for r in active)
        return self.host["available"]-self.reserve()-remaining>=estimate+room
    def page_test_rank(self,waiter):
        """The order for the page test slot: a check whose turn it is, releases, other checks; releases by their wait, checks by their place."""
        turn=waiter["check"]and not self.check_had_turn and time.time()-waiter["since"]>=PAGE_TEST_TURN_SECONDS
        return(0 if turn else 1 if waiter["release"]else 2,waiter["place"])
    def page_tests_ahead(self,job,me):
        """Other jobs' page tests that wait for the slot itself (not for memory, a CPU floor or disk) and go before this one."""
        now=time.monotonic();mine=self.page_test_rank(me)
        return sorted((w for w in self.waiters.values()if w["job_id"]!=job["job_id"]and w["for_slot"]and now-w["seen"]<WAITER_LOST_SECONDS
                       and self.page_test_rank(w)<mine),key=self.page_test_rank)
    def let_first(self,job,phase,place):
        """Those of waiting_ahead that this check phase would delay, so it lets them go first."""
        ahead=self.waiting_ahead(job,place);held=[]
        for n,waiter in enumerate(ahead):
            held.append(not waiter["release"]and any(self.delays(waiter,earlier,held[k])for k,earlier in enumerate(ahead[:n])))
        return[w for w,behind in zip(ahead,held)if self.delays(phase,w,behind)]
    def enter(self,name,job,phase,profile,kind,timeout=None,hard_cap=None,early=False):
        """_enter, with the phase's place in the line of waiters given up however the wait ends."""
        try:return self._enter(name,job,phase,profile,kind,timeout,hard_cap,early)
        finally:
            with self.condition:
                if self.waiters.pop(name,None)is not None:self.condition.notify_all()
    def _enter(self,name,job,phase,profile,kind,timeout,hard_cap,early):
        """Wait for measured admission outside the broker lock; revocation still interrupts waiting."""
        ram_packaging=phase=="package"and kind=="package"and profile.endswith(":ram-v1")and bool(self.policy.get("package_tmpfs_bytes",0))
        cache_preparation=phase=="package"and kind=="package"and profile.startswith("buildkit:v0.25.1:runtime-base-v1:")
        cache_packaging=phase=="package"and kind=="package"and profile.endswith(":disk-cache-v1")
        compiler=phase in {"compile_test","compile_release","compile_linked","plugin_compile","plugin_test"}and kind in {"engine","plugin"}
        allowed_cap=(self.policy.get("package_cache_prepare_memory_bytes") if cache_preparation else
                     self.policy.get("package_ram_bytes") if ram_packaging or cache_packaging else 4026531840)
        if hard_cap is not None and(type(hard_cap)is not int or hard_cap%os.sysconf("SC_PAGE_SIZE")or not((compiler and 1024**3<=hard_cap<=16*1024**3)or(phase=="package"and kind=="package"and hard_cap==allowed_cap))):raise ValueError("Unsupported enforced phase memory cap")
        if ram_packaging and(hard_cap is None or self.policy.get("reserve_percent",10)<15):raise ValueError("RAM packaging requires full budget and host reserve")
        # tmpfs is unreclaimable without swap: reserve its full process/cache/scratch ceiling, even after small successful samples.
        estimate=hard_cap if hard_cap is not None else self.estimate(profile,kind);deadline=time.monotonic()+timeout if timeout is not None else None
        # A capped compiler phase is admitted at its measured peak plus a margin, not at its cap (README "Release
        # priority"); the container's memory.max stays at the cap and the slice check below still counts caps.
        # So is image packaging on the disk cache (#484): 2 to 5.5 GB measured, booked at its 10 GB cap before.
        if(compiler or cache_packaging)and hard_cap is not None:estimate=self.compiler_estimate(profile,hard_cap)
        deadline_at=time.time()+timeout if timeout is not None else None
        fixed=getattr(getattr(self.runner,"job_context",None),"phase_deadline",None)is not None  # its wait ends on time, whoever holds the component, and it stops no check
        progress=getattr(self.runner,"resource_progress",lambda _:None)
        disk_wait=None;cpu_wait=False;wait_started=time.monotonic();wait_since=time.time();asked=set();asked_at=None;slice_refused=False;release_ahead=False
        # A check keeps to the line of phases waiting for memory (README "Release priority"): in queue order.
        # A check queued again after a wait that timed out keeps the time it first waited since (line_since).
        in_line=job.get("operation")=="check"and not self.for_release(job);line=[];ahead={};other_wait=False;slot_line=[];for_slot=beside=False
        line_since=min(wait_since,(job.get("line_since")or{}).get(profile,wait_since))if in_line else wait_since
        me={"check":in_line,"release":self.for_release(job),"since":line_since,"place":self.check_place(job,line_since)if in_line else line_since}
        cancel_event=getattr(getattr(self.runner,"job_context",None),"event",None)
        def cancelled():return self.stop.is_set()or(cancel_event is not None and cancel_event.is_set())or job.get("revoked")or job.get("lease_until",float("inf"))<=time.time()
        with self.condition:
            def report():
                """Persist progress outside the resource lock to preserve broker/resource lock ordering."""
                self.condition.release()
                try:progress(job)
                finally:self.condition.acquire()
            if job.get("revoked")or job.get("lease_until",float("inf"))<=time.time():raise PermissionError("Build authority expired")
            # Waiting in line does not use up the lease: keep the time left at entry until admission, unless revoked.
            lease_left=job["lease_until"]-time.time()if "lease_until"in job else None
            def keep_lease():
                if lease_left is not None and not job.get("revoked"):job["lease_until"]=max(job["lease_until"],time.time()+lease_left)
            component="ui-browser"if kind=="ui_test"else"index:"+job["job_id"]if kind=="index"else job.get("artifact_component","engine"if kind=="engine"else profile)
            def eligible():
                """Require an available component and sufficient measured global headroom."""
                # Phases of one job may overlap deliberately; other jobs still serialize per component.
                conflict=component not in SHARED_COMPONENTS and any(r.get("component")==component and r["job_id"]!=job["job_id"]and r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}for r in self.rows.values())
                nonlocal beside
                beside=bool(conflict and component==PAGE_TESTS and self.page_test_beside(job,estimate))
                if beside:conflict=False
                task_id=job.get("task_id")
                task_conflict=any(r.get("task_id")==task_id and task_id is not None and(ram_packaging or r.get("ram_packaging"))and r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}for r in self.rows.values())
                nonlocal disk_wait,cpu_wait,slice_refused,release_ahead,line,other_wait,slot_line,for_slot
                slot_line=self.page_tests_ahead(job,me)if component==PAGE_TESTS and not conflict else[]
                for_slot=component==PAGE_TESTS and bool(conflict or slot_line)
                slice_refused=False;line=[];other_wait=bool(conflict or task_conflict or slot_line)
                # A check compile does not take the server while a running release still has its compile ahead
                # of it (README "Release priority"): it waits for that compile to be admitted (or for the sidekick).
                # Not an early release job: the running release is waiting for exactly that compile.
                release_ahead=compiler and job.get("operation")=="check"and job.get("check_task")!="early_release"and self.release_compile_ahead(job)
                if release_ahead:disk_wait=None;return False
                cpu_wait=not self.cpu_fits(phase)
                if cpu_wait:disk_wait=None;return False
                measured=not early and self.release_room(job,self.measured_need(profile,estimate))
                if other_wait or not(measured or self.can_admit(estimate)):disk_wait=None;return False
                if in_line:
                    line=self.let_first(job,{"estimate":estimate,"component":component},me["place"])
                    if line:disk_wait=None;return False
                if not self.initialized or hard_cap is not None:
                    # The protected ancestor must fit the complete admitted ceilings too.
                    # Measured needs, not caps (12-21: a check compile and a release compile at 12 GiB caps each
                    # exceeded the 23.56 GB build slice although both used under 9 GiB); each container keeps its
                    # cap as memory.max, and the memory controller stops or parks a check first if usage grows.
                    # A release phase that fits beside a check by measured needs asks the slice for the same needs.
                    need=self.measured_need if measured else lambda _profile,booked:booked
                    required=need(profile,estimate)+sum(max(need(r.get("profile"),r["estimate"]),r.get("metrics",{}).get("memory",0))for r in self.rows.values()if r["state"]in {"admitted","running","parked"})
                    reply=self.runner.resource_request({"operation":"initialize","required_bytes":required})
                    if reply.get("admitted")is False:
                        slice_refused=True;return False
                    self.initialized=True
                check=getattr(self.runner,"disk_admission",None)
                disk_wait=check(name,job,phase,profile)if callable(check)else None
                return disk_wait is None or disk_wait.get("admitted")is True
            if early and self.enabled:
                # An early phase takes a place only when one is free now and two stay free for the critical path.
                busy=sum(1 for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"})
                if busy+1>self.policy.get("max_phases",4)-2 or not eligible():raise EarlyDeferred("Early phase deferred to its usual step")
            while self.enabled and not eligible():
                # A running job on the same component will free it, so a job queued for that component keeps its place; any other wait times out on its own deadline.
                if deadline is not None and not fixed and component not in SHARED_COMPONENTS and any(r.get("component")==component and r["job_id"]!=job["job_id"]and r["state"]=="running"for r in self.rows.values()):
                    deadline=time.monotonic()+timeout;deadline_at=time.time()+timeout
                if deadline is not None and time.monotonic()>=deadline:
                    value=job.pop("resource_waiting",None)
                    if value:job["last_resource_wait"]={**value,"state":"timed_out","elapsed_seconds":round(time.monotonic()-wait_started,3)}
                    if in_line:job["line_since"]={**(job.get("line_since")or{}),profile:line_since}
                    report();raise AdmissionTimeout("Resource admission timed out: "+str((value or{}).get("reason","headroom")))
                keep_lease()
                if cancelled():
                    value=job.pop("resource_waiting",None)
                    if value:job["last_resource_wait"]={**value,"state":"cancelled","elapsed_seconds":round(time.monotonic()-wait_started,3)}
                    report();raise PermissionError("Build admission cancelled or authorization expired")
                blockers=[]if component in SHARED_COMPONENTS else[{"job_id":r["job_id"],"task_id":r.get("task_id"),"phase":r["phase"],"state":r["state"]}for r in self.rows.values()if r.get("component")==component and r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}][:16]
                waiting={"phase":phase,"resource":component if blockers else"host_headroom","reason":"component_busy"if blockers else"headroom","owners":blockers,"since":wait_since,"elapsed_seconds":round(time.monotonic()-wait_started,1),"estimate_bytes":estimate,"available_bytes":self.host["available"],"reserve_bytes":self.reserve(),"deadline_at":deadline_at,"state":"waiting"}
                # Unresolved records block every admission (can_admit); name them instead of a bare headroom wait.
                stuck=[{"job_id":r["job_id"],"phase":r["phase"],"state":r["state"]}for r in self.rows.values()if r["state"]in {"recovery_required","waiting_intervention","memory_recovery_required"}][:16]
                # Whose booked memory fills the room (can_admit), largest first, so a wait for it never looks stale (#483).
                if not blockers:waiting["owners"]=sorted(({"job_id":r["job_id"],"phase":r["phase"],"state":r["state"],"estimate_bytes":r["estimate"],"unused_bytes":max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))}
                    for r in self.rows.values()if r["state"]in {"admitted","running","parked"}),key=lambda o:-o["unused_bytes"])[:16]
                if stuck and not blockers:waiting.update(resource="phase_recovery",reason="unresolved_phase",owners=stuck)
                if cpu_wait:
                    waiting.update(resource="host_cpu",reason="deadline_test_cpu_budget",required_cpu_millis=self.cpu_floor(phase),capacity_cpu_millis=self.cpu_capacity(),owners=[{"job_id":r["job_id"],"phase":r["phase"],"state":r["state"]}for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"}][:16])
                if kind=="ui_test":job["phase"]="waiting_frontend_admission"
                if disk_wait and not disk_wait.get("admitted"):waiting.update(disk_wait);waiting.pop("admitted",None)
                # A release never waits for a check's memory (README "Release priority"): stop the checks that
                # make room and queue them again behind it, each check once per wait.
                if release_ahead:waiting.update(resource="release_compile",reason="release_compile_ahead")
                for_memory=not(other_wait or stuck or cpu_wait or release_ahead or(disk_wait and not disk_wait.get("admitted")))
                self.waiters[name]={"job_id":job["job_id"],"task_id":job.get("task_id"),"phase":phase,"estimate":estimate,"component":component,
                                    "seen":time.monotonic(),"for_memory":for_memory,"for_slot":for_slot,"slice_refused":slice_refused,**me}
                # Who waits before it, for the receipt, the monitor and the Builds page.
                who=lambda w:{"job_id":w["job_id"],"task_id":w["task_id"],"phase":w["phase"],"state":"waiting","since":w["since"],
                               "first_because":"release"if w["release"]else"ordered earlier"}
                if slot_line:waiting.update(resource=component,reason="waiting_in_line",owners=[who(w)for w in slot_line[:16]])
                if in_line and for_memory:
                    # `owners` name who it lets pass; `ahead` keeps everyone who was before it during this wait, also once admitted.
                    if line:waiting.update(reason="waiting_in_line",owners=[who(w)for w in line[:16]])
                    for w in self.waiting_ahead(job,me["place"]):
                        if len(ahead)<16:ahead.setdefault((w["job_id"],w["phase"]),who(w))
                    if ahead:waiting["ahead"]=list(ahead.values())
                victims=[] if fixed or self.stop_under_way(asked,asked_at)or blockers or slot_line or cpu_wait or stuck or disk_wait else self.preempt_victims(job,estimate,asked,slice_refused,profile,time.monotonic()-wait_started,timeout)
                hook=getattr(self,"preempt_checks",None)
                if victims and callable(hook):
                    asked.update(victims);asked_at=time.monotonic();waiting.update(reason="preempting_checks",preempted=sorted(victims))
                    # Why, on the stopped check's receipt and in broker-error.log (README "Release priority").
                    trigger={"rule":"slice_refused"if slice_refused else"admission_headroom","phase":phase,"estimate_bytes":estimate,
                             "available_bytes":self.host["available"],"reserve_bytes":self.reserve(),"sampled_at":time.time(),
                             "need_bytes":self.measured_need(profile,estimate),
                             "running":[{"job_id":r["job_id"],"phase":r["phase"],"need_bytes":self.measured_need(r.get("profile"),r["estimate"]),
                                         "used_bytes":r.get("metrics",{}).get("memory",0)}for r in self.rows.values()if r["state"]in {"admitted","running","parked"}][:16]}
                    self.condition.release()
                    try:hook(sorted(victims),job,trigger)
                    except Exception:pass  # a failed pre-emption only leaves the release waiting as before
                    finally:self.condition.acquire()
                if job.get("resource_waiting")!=waiting:job["resource_waiting"]=waiting;report()
                self.condition.wait(min(.5,max(0,deadline-time.monotonic()))if deadline is not None else .5)
            keep_lease()
            if cancelled():
                finish=getattr(self.runner,"disk_finish",None)
                if callable(finish):finish(name)
                raise PermissionError("Scheduler stopping")
            value=job.pop("resource_waiting",None)
            if value:job["last_resource_wait"]={**value,"state":"admitted","elapsed_seconds":round(time.monotonic()-wait_started,3)}
            if kind=="ui_test":job["phase"]="frontend_tests"
            if beside:job["page_test_beside"]=True
            if in_line and profile in(job.get("line_since")or{}):
                job["line_since"].pop(profile)
                if not job["line_since"]:job.pop("line_since")
            self.waiters.pop(name,None)  # from here on it counts as running
            if compiler:job.pop("stopped_need",None)  # a check the broker stopped has its memory again
            if component==PAGE_TESTS:
                if me["release"]:self.check_had_turn=False
                elif self.page_test_rank(me)[0]==0:self.check_had_turn=True
            now=self.clock()
            stops=job.get("preemptions")or[]
            self.rows[name]={"stops":len(stops),"work_before":self.work_before(job),"job_id":job["job_id"],"task_id":job.get("task_id"),"ram_packaging":ram_packaging,"phase":phase,"profile":profile,"kind":kind,"component":component,"estimate":estimate,"hard_cap":hard_cap,"priority":job.get("priority",0)-(1 if early else 0),"early":early,"beside":beside,"release":job.get("operation")in RELEASE_OPERATIONS,"other_release":job.get("operation")in OTHER_RELEASE_OPERATIONS,"check":job.get("operation")=="check","state":"admitted","revision":0,"started_at":time.time(),"started":now,"paused_seconds":0.,"paused_at":None,"metrics":{},"container_id":None}
            if kind=="index"and job.get("internal_index"):
                self.rows[name].update(internal_index=True,owner_user=job["user_id"],owner_workspace=job["workspace"])
            try:self.persist();report()
            except BaseException:
                self.rows[name].update(state="failed",finished=self.clock())
                finish=getattr(self.runner,"disk_finish",None)
                try:
                    if callable(finish):finish(name)
                finally:self.condition.notify_all()
                try:self.persist()
                except Exception:pass
                raise
    def attached(self,name,identity):
        """Bind the new phase to its exact container identity before the monitor controls it."""
        with self.condition:
            row=self.rows[name];row["container_id"]=identity
            if self.enabled:
                self.allocate_cpu(name,self.cpu_floor(row["phase"]))
                # Lower existing allocations before the new workload begins.
                self.rebalance_cpu(own=name)
            row["state"]="running";self.persist();self.condition.notify_all()
    def elapsed_pause(self,name):
        """Adjust execution timers by confirmed frozen intervals, not queue or reclaim guesses."""
        with self.lock:
            row=self.rows.get(name,{})
            return row.get("paused_seconds",0.)+(self.clock()-row["paused_at"]if row.get("paused_at")is not None else 0.)
    def finish(self,name,success,diagnostic_complete=False):
        """Retain a measured phase peak and wake eligible unrelated work."""
        with self.condition:
            row=self.rows[name]
            finish=getattr(self.runner,"disk_finish",None)
            if callable(finish):finish(name)
            if row.get("paused_at")is not None:row["paused_seconds"]+=self.clock()-row["paused_at"];row["paused_at"]=None
            if row.get("memory_change",{}).get("state")in {"intent","uncertain"}:
                success=False
            row["state"]="finished"if success else"failed";row["finished"]=self.clock();self.freed_at=time.monotonic()
            peak=row.get("metrics",{}).get("peak_memory",0)
            row["diagnostic_complete"]=diagnostic_complete
            if peak>0 and (success or diagnostic_complete):self.profiles[row["profile"]]=(self.profiles.get(row["profile"],[])+[peak])[-20:]
            completed=sorted((n for n,r in self.rows.items()if r["state"]in {"finished","failed"}),key=lambda n:self.rows[n].get("started_at",0))
            # Wall clock: "finished" is monotonic and restarts at a reboot, which kept old rows and dropped new ones.
            for old in completed[:-64]:del self.rows[old]
            if len(self.profiles)>512:self.profiles={k:self.profiles[k]for k in sorted(self.profiles)[-512:]}
            self.persist();self.condition.notify_all()
    def act(self,name,operation):
        """Freeze only eligible compilation, retaining task ownership and measurable pause intervals."""
        with self.condition:
            row=self.rows[name]
            if operation=="freeze"and(row["phase"]not in PARKABLE or row["state"]!="running"):raise ValueError("Phase cannot be parked")
            if operation=="thaw"and row["state"]not in {"parked","waiting_intervention"}:raise ValueError("Phase not parked")
            result=self.runner.resource_request({"operation":operation,"container":name})
            if result["container_id"]!=row["container_id"]:raise ValueError("Container identity changed")
            if operation=="freeze":
                if not result["frozen"]:raise ValueError("Freeze not acknowledged")
                row["state"]="parked";row["paused_at"]=self.clock()
            else:
                if result["frozen"]:raise ValueError("Thaw not acknowledged")
                row["paused_seconds"]+=self.clock()-row["paused_at"];row["paused_at"]=None;row["state"]="running"
            row["metrics"]=result;row["revision"]=row.get("revision",0)+1;self.persist();self.condition.notify_all()
    def intervention(self,name,reason):
        """Insufficient reclaim never restarts work or releases its source reservations."""
        with self.condition:
            self.rows[name]["state"]="waiting_intervention";self.rows[name]["reason"]=reason;self.rows[name]["revision"]=self.rows[name].get("revision",0)+1;self.persist()
    def reconcile_stopped(self,job):
        """After a stopped job without effects, clean its own unconfirmed phases as an explicit reconcile would.

        A phase whose container identity cannot be confirmed stays recovery_required for an operator."""
        if job.get("status")in {"queued","running"}or job.get("effects_started"):return []
        with self.lock:names=[n for n,r in self.rows.items()if r["job_id"]==job["job_id"]and r["state"]=="recovery_required"]
        cleaned=[]
        for name in names:
            try:
                self.runner.cleanup_phase(name)
                finish=getattr(self.runner,"disk_finish",None)
                if callable(finish):finish(name)
            except Exception:continue
            with self.condition:
                row=self.rows[name]
                self.freed_at=time.monotonic();row.update(state="failed",reason="Automatic orphan cleanup after the job stopped",finished=self.clock(),paused_at=None,revision=row.get("revision",0)+1)
                self.persist();self.condition.notify_all()
            cleaned.append(name)
        return cleaned
    def release_dead(self,job_id,reason):
        """Retire a job's recovery_required rows once the caller confirmed its containers are gone.

        A restarted check is queued again under the same job id; its old row would otherwise block
        its own admission (and every other one, see can_admit) until the deadline."""
        with self.condition:
            names=[n for n,r in self.rows.items()if r["job_id"]==job_id and r["state"]=="recovery_required"]
            for name in names:
                finish=getattr(self.runner,"disk_finish",None)
                if callable(finish):
                    try:finish(name)
                    except Exception:pass
                row=self.rows[name]
                self.freed_at=time.monotonic();row.update(state="failed",reason=reason,finished=self.clock(),paused_at=None,revision=row.get("revision",0)+1)
            if names:self.persist();self.condition.notify_all()
        return names
    def control(self,job,args):
        """Apply a bounded phase control with live owner authority, CAS and durable retry receipts."""
        import hashlib,re
        if args["action"]=="increase_memory":return self.increase_memory(job,args)
        action=args["action"];request=args.get("request_id")
        if not isinstance(request,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request):raise ValueError("Stable resource request ID required")
        phase_id=args.get("phase_id")
        if not isinstance(phase_id,str)or not re.fullmatch(r"[a-f0-9]{64}",phase_id):raise ValueError("Opaque phase ID required")
        revision=args.get("expected_revision")
        if type(revision)is not int:raise ValueError("Expected resource revision required")
        normalized=json.dumps([job["job_id"],args],sort_keys=True,separators=(",",":"))
        digest=hashlib.sha256(normalized.encode()).hexdigest()
        token=hashlib.sha256((job["job_id"]+request).encode()).hexdigest()
        with self.condition:
            receipt=self.controls.get(token)
            if receipt:
                if receipt["digest"]!=digest:raise ValueError("Resource request ID reused")
                return copy.deepcopy(receipt["result"])
            name=next((n for n,r in self.rows.items()if r["job_id"]==job["job_id"]and hashlib.sha256(n.encode()).hexdigest()==phase_id),None)
            if name is None:raise ValueError("Phase unavailable")
            row=self.rows[name]
            if row.get("revision",0)!=revision:raise ValueError("Resource phase changed")
            if action=="reconcile":
                if row["state"]!="recovery_required"or job["status"]in {"queued","running"}or job.get("effects_started"):
                    raise ValueError("Only stopped pre-publication phases may be reconciled")
                self.runner.cleanup_phase(name)
                finish=getattr(self.runner,"disk_finish",None)
                if callable(finish):finish(name)
                self.freed_at=time.monotonic();row.update(state="failed",reason="Explicit orphan phase cleanup; no automatic restart",finished=self.clock(),paused_at=None)
            else:
                if job["status"]!="running"or job.get("revoked")or job.get("lease_until",0)<=time.time():raise PermissionError("Live executing owner authority required")
                if action=="pause":
                    self.act(name,"freeze");row["manual_pause"]=True
                elif action=="resume":
                    if self.host["available"]-self.reserve()<max(0,row["estimate"]-row["metrics"].get("memory",0)):
                        raise ValueError("Insufficient measured headroom for resume")
                    self.act(name,"thaw");row["manual_pause"]=False;row.pop("reason",None);row.pop("unconfirmed_thaw",None)
                elif action=="priority":
                    priority=args.get("priority")
                    if type(priority)is not int or not -2<=priority<=2:raise ValueError("Priority must be between -2 and 2")
                    if row["state"]not in {"running","parked","waiting_intervention"}:raise ValueError("Active phase required")
                    row["priority"]=priority
                else:raise ValueError("Unsupported resource action")
            row["revision"]=row.get("revision",0)+1
            result={"phase_id":phase_id,"job_id":job["job_id"],"state":row["state"],"revision":row["revision"]}
            self.controls[token]={"digest":digest,"result":result}
            self.bound_controls()
            self.persist();self.condition.notify_all();return result


    # Protected compiler ceilings and live growth. Config: build-service/scheduler-defaults.json -> compiler_memory_default_bytes, compiler_memory_min_bytes, compiler_memory_max_bytes, allow_live_memory_increase; installation JSON overrides.
    def memory_policy(self):
        """Expose only protected scalar bounds and their canonical broker/helper binding."""
        import hashlib
        keys={"compiler_memory_default_bytes":12*1024**3,"compiler_memory_min_bytes":1024**3,"compiler_memory_max_bytes":16*1024**3,"allow_live_memory_increase":False}
        values={k:self.policy.get(k,v)for k,v in sorted(keys.items())}
        return {"values":values,"sha256":hashlib.sha256(json.dumps(values,sort_keys=True,separators=(",",":")).encode()).hexdigest()}

    def adopt_memory_policy(self,policy,expected):
        """Adopt validated root-owned bounds without changing already admitted job ceilings."""
        with self.condition:
            previous=self.memory_policy()
            values={k:policy[k]for k in previous["values"]}
            if previous["sha256"]!=expected and values!=previous["values"]:raise ValueError("Resource policy revision changed")
            self.policy.update(values);self.persist();self.condition.notify_all()
            return self.memory_policy()

    def resource_policy(self):
        import hashlib
        values={**self.memory_policy()["values"],"cpu_budget_millis":self.policy.get("cpu_budget_millis",0),"cpu_priority":self.policy.get("cpu_priority","balanced")}
        return {"values":values,"sha256":hashlib.sha256(json.dumps(values,sort_keys=True,separators=(",",":")).encode()).hexdigest(),"effective_cpu_budget_millis":int(self.cpu_budget*1000),"cpu_capacity_millis":self.cpu_capacity(),"cpu_decision":self.cpu_decision}

    def floors_fit(self,floors):
        """Whether the steps admitted now keep their CPU floor under other cpu_floor_millis values."""
        with self.condition:
            reserved=sum(floors.get(r["phase"],floors.get("default",100))for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"})
            return reserved<=self.cpu_capacity()
    def adopt_tuning(self,values):
        """Take over live settings (Broker.adopt_settings) and let every waiting step look again."""
        with self.condition:
            self.policy.update(values);self.condition.notify_all()
    def adopt_resource_policy(self,policy,expected):
        """Reconcile desired policy and exact container allocations under the admission lock."""
        with self.condition:
            previous=self.resource_policy();values={k:policy[k]for k in previous["values"]}
            if previous["sha256"]!=expected and values!=previous["values"]:raise ValueError("Resource policy revision changed")
            capacity=min(max(1,(os.cpu_count()or 1)-1)*1000,values["cpu_budget_millis"]or max(1,(os.cpu_count()or 1)-1)*1000)
            reserved=sum(self.cpu_floor(r["phase"])for r in self.rows.values()if r["state"]in {"admitted","running","parked","waiting_intervention","recovery_required"})
            if reserved>capacity:raise ValueError("CPU budget below admitted phase floors")
            self.policy.update(values);self.cpu_budget=capacity/1000
            self.cpu_decision={"at":time.time(),"reason":"policy_reload","budget_after":self.cpu_budget}
            self.persist()
            # A partial helper failure keeps desired policy visible; repeating reconciles exact identities.
            self.rebalance_cpu();self.condition.notify_all()
            return self.resource_policy()

    def reconcile_memory(self,name,observed):
        """Classify an uncertain increase from exact kernel evidence; never repeat the effect."""
        row=self.rows[name];change=row["memory_change"];actual=observed.get("memory_max")
        if observed.get("container_id")!=row["container_id"]or observed.get("swap_max")!=0:raise ValueError("Memory identity or swap binding changed")
        if actual==change["new_cap"]:
            row["hard_cap"]=actual;row["estimate"]=actual;outcome="applied"
        elif actual==change["old_cap"]:
            row["hard_cap"]=actual;row["estimate"]=change["old_estimate"];outcome="not_applied"
        else:raise ValueError("Memory increase requires reconciliation")
        change["state"]=outcome
        if row["state"]=="memory_recovery_required":row["state"]=change["previous_state"];row.pop("reason",None)
        row["revision"]=row.get("revision",0)+1
        evidence={"request_id":change["request_id"],"old_bytes":change["old_cap"],"requested_bytes":change["new_cap"],"observed_memory_max":actual,"observed_swap_max":0,"outcome":outcome,"at":time.time()}
        row.setdefault("memory_history",[]).append(evidence)
        result={"job_id":row["job_id"],"phase_id":change["phase_id"],"revision":row["revision"],"state":outcome,"memory_bytes":actual}
        self.controls[change["token"]]["result"]=result
        self.persist();self.condition.notify_all()
        return copy.deepcopy(result)

    def bound_controls(self):
        """Keep retry storage bounded while retaining every unresolved memory intent."""
        while len(self.controls)>1024:
            removable=next((k for k,v in self.controls.items()if v["result"].get("state")!="uncertain"),None)
            if removable is None:raise ValueError("Unresolved resource control bound reached")
            del self.controls[removable]

    def increase_memory(self,job,args):
        """Reserve full growth before a root-authorized increase; uncertainty keeps that reservation."""
        import hashlib
        request=args.get("request_id");phase_id=args.get("phase_id");revision=args.get("expected_revision")
        if not isinstance(request,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request):raise ValueError("Stable resource request ID required")
        if not isinstance(phase_id,str)or not re.fullmatch(r"[a-f0-9]{64}",phase_id)or type(revision)is not int:raise ValueError("Opaque phase ID and revision required")
        cap=args.get("memory_bytes");policy=self.memory_policy();limits=policy["values"]
        if not self.enabled or not limits["allow_live_memory_increase"]:raise PermissionError("Live memory increases disabled")
        if type(cap)is not int or not limits["compiler_memory_min_bytes"]<=cap<=limits["compiler_memory_max_bytes"]or cap%os.sysconf("SC_PAGE_SIZE"):raise ValueError("Compiler memory request outside policy")
        token=hashlib.sha256((job["job_id"]+request).encode()).hexdigest();digest=hashlib.sha256(json.dumps([job["job_id"],args],sort_keys=True,separators=(",",":")).encode()).hexdigest()
        with self.condition:
            receipt=self.controls.get(token)
            if receipt and receipt["digest"]!=digest:raise ValueError("Resource request ID reused")
            if receipt and receipt["result"]["state"]!="uncertain":return copy.deepcopy(receipt["result"])
            name=next((n for n,r in self.rows.items()if r["job_id"]==job["job_id"]and hashlib.sha256(n.encode()).hexdigest()==phase_id),None)
            if name is None:raise ValueError("Phase unavailable")
            row=self.rows[name]
            if job["status"]!="running"or job.get("revoked")or job.get("lease_until",0)<=time.time():raise PermissionError("Live executing owner authority required")
            if receipt:
                result=self.runner.resource_request({"operation":"stats","container":name})
                return self.reconcile_memory(name,result)
            if row.get("revision",0)!=revision:raise ValueError("Resource phase changed")
            if row["state"]not in {"running","parked"}or row["phase"]not in PARKABLE or row["kind"]not in {"engine","plugin"}or not row.get("hard_cap"):raise ValueError("Capped compiler phase required")
            if cap<=row["hard_cap"]:raise ValueError("Only increasing a running compiler ceiling is supported")
            if len(row.get("memory_history",[]))>=32:raise ValueError("Phase memory change bound reached")
            self.host=self.sampler()
            remaining=sum(max(0,r["estimate"]-r.get("metrics",{}).get("memory",0))for r in self.rows.values()if r["state"]in {"admitted","running","parked"})
            available=self.host["available"]-self.reserve()-remaining
            delta=cap-row["estimate"]
            if available<delta or any(r["state"]in {"recovery_required","waiting_intervention","memory_recovery_required"}for r in self.rows.values()):
                result={"job_id":job["job_id"],"phase_id":phase_id,"revision":revision,"state":"waiting_headroom","memory_bytes":row["hard_cap"],"requested_bytes":cap,"available_growth_bytes":max(0,available)}
                self.controls[token]={"digest":digest,"result":result};self.bound_controls();self.persist()
                return copy.deepcopy(result)
            change={"request_id":request,"phase_id":phase_id,"token":token,"state":"intent","old_cap":row["hard_cap"],"old_estimate":row["estimate"],"new_cap":cap,"previous_state":row["state"],"at":time.time()}
            row["memory_change"]=change;row["estimate"]=cap
            self.controls[token]={"digest":digest,"result":{"job_id":job["job_id"],"phase_id":phase_id,"state":"uncertain","revision":revision}}
            self.bound_controls();self.persist()
            required=sum(max(r["estimate"],r.get("metrics",{}).get("memory",0))for r in self.rows.values()if r["state"]in {"admitted","running","parked"})
            try:
                observed=self.runner.resource_request({"operation":"memory","container":name,"memory_bytes":cap,"previous_bytes":change["old_cap"],"reserved_bytes":required,"policy_sha256":policy["sha256"],"lease_until":job["lease_until"]})
                return self.reconcile_memory(name,observed)
            except (OSError,ValueError,RuntimeError,TimeoutError):
                try:return self.reconcile_memory(name,self.runner.resource_request({"operation":"stats","container":name}))
                except (OSError,ValueError,RuntimeError,TimeoutError):
                    change["state"]="uncertain";row.update(state="memory_recovery_required",reason="Memory effect outcome requires exact kernel reconciliation",revision=row.get("revision",0)+1)
                    self.controls[token]["result"]["revision"]=row["revision"]
                    self.persist();self.condition.notify_all()
                    return copy.deepcopy(self.controls[token]["result"])

    def pressure_counts(self,sample):
        """Memory pressure (PSI some avg10 over memory_pressure_percent) counts only while free memory is under
        memory_pressure_headroom_factor times the reserve (default 0: at any free memory, as before; 2 is proposed and
        is the user's decision, since it relaxes a guard that protects the running app). 12-21 sampling: during
        release image builds PSI reached 8.7 % (some and full alike) with 21-23 GB free, 4.5 times the reserve;
        stopping or freezing a compile frees memory, which was not short. Below the reserve always counts."""
        factor=self.policy.get("memory_pressure_headroom_factor",0)
        return(sample["pressure"]["memory"]>self.policy.get("memory_pressure_percent",5)
               and(not factor or sample["available"]<factor*self.reserve()))

    def load_snapshot(self,sample=None):
        """What else the server was doing: PSI some avg10, the 1 minute load average, free memory and every running
        step with its processor limit in thousandths of a CPU. Timing data only; {} when unreadable."""
        try:
            sample=sample or self.sampler();pressure=sample.get("pressure")or{}
            with self.lock:phases=sorted("%s:%s:%s"%(r["job_id"][:8],r["phase"],r.get("cpu_millis"))for r in self.rows.values()if r["state"]in {"running","parked"})
            return {"cpu_psi":pressure.get("cpu"),"io_psi":pressure.get("io"),"memory_psi":pressure.get("memory"),
                    "load1":round(os.getloadavg()[0],2),"available":sample.get("available"),"phases":phases[:16]}
        except (OSError,ValueError,KeyError,TypeError,AttributeError):return {}
    def cpu_limits(self,job_id,phase,since):
        """[seconds after since, thousandths of a CPU] for each processor limit this job's step was given from since
        on: a step starts at its floor and is raised by a later rebalance."""
        with self.lock:
            return [[round(max(0,h["at"]-since),1),h["millis"]]for r in self.rows.values()
                    if r.get("job_id")==job_id and r.get("phase")==phase
                    for h in r.get("cpu_history")or[]if h["at"]>=since-1][-128:]
    def cpu_used(self,job_id,phase,since):
        """Processor seconds this job's step containers started from since on had used at their last reading."""
        with self.lock:
            used=sum((r.get("metrics")or{}).get("cpu_usec",0)for r in self.rows.values()
                     if r.get("job_id")==job_id and r.get("phase")==phase and r.get("started_at",0)>=since-1)
        return round(used/1000000,1)
    def pressure_log(self,sample,now):
        """Keep memory history in scheduler/pressure.jsonl (this module's own folder): one line per tick while PSI is
        over 1 % or free memory under three times the reserve, otherwise one a minute; rotated at 8 MB to
        pressure.jsonl.1. Never raises."""
        try:
            notable=sample["pressure"]["memory"]>1 or sample["available"]<3*self.reserve()
            if not notable and now-getattr(self,"last_pressure_line",-60)<60:return
            self.last_pressure_line=now
            path=self.folder/"pressure.jsonl"
            if path.exists()and path.stat().st_size>8*1024*1024:path.replace(self.folder/"pressure.jsonl.1")
            with self.lock:phases=sorted(r["job_id"][:8]+":"+r["phase"]for r in self.rows.values()if r["state"]in {"running","parked"})
            line={"at":round(time.time(),1),"psi_some_avg10":sample["pressure"]["memory"],"available":sample["available"],
                  "reserve":self.reserve(),"counts":self.pressure_counts(sample),"phases":phases,"load":self.load_snapshot(sample)}
            with path.open("a")as stream:stream.write(json.dumps(line,separators=(",",":"))+"\n")
        except (OSError,ValueError,KeyError,TypeError):pass

    def pressure_recheck(self):
        """Read memory again just before a pressure stop takes effect, under the broker lock (12-21: 9d24ed16 was
        stopped on a reading up to 6 s old; the stop had waited 6.3 s for the broker lock). Returns the fresh
        trigger, or None when memory is no longer low and the check keeps running."""
        sample=self.sampler();reserve=self.reserve();threshold=self.policy.get("memory_pressure_percent",5)
        cause="available_below_reserve"if sample["available"]<reserve else"memory_pressure"if self.pressure_counts(sample)else None
        if cause is None:return None
        return {"rule":"pressure_controller","cause":cause,"available_bytes":sample["available"],"reserve_bytes":reserve,
                "psi_some_avg10":sample["pressure"]["memory"],"psi_threshold_percent":threshold,"sampled_at":time.time(),"rechecked":True}

    def tick(self):
        """Sample real containers, reduce contention, and park/resume with hysteresis."""
        reading=time.monotonic();sample=self.sampler();sampled_at=time.time()
        status=getattr(self.runner,"cleanup_status",None)
        if callable(status)and self.clock()-getattr(self,"last_disk_sample",-10)>=10:
            try:self.disk_status=status()
            except (OSError,ValueError,RuntimeError,TimeoutError):self.disk_status={"deferred":"Cleanup telemetry unavailable"}
            self.last_disk_sample=self.clock()
        if getattr(self,"disk_status",None)is not None:sample["disk"]=self.disk_status
        self.history.record(sample);sample["cpu_percent"]=self.history.cpu_percent
        with self.condition:
            self.host=sample;names=[n for n,r in self.rows.items()if r["state"]in {"running","parked","waiting_intervention"}]
            if self.freed_at is not None and self.freed_at<=reading:self.freed_at=None
        for name in names:
            try:
                result=self.runner.resource_request({"operation":"stats","container":name})
                with self.lock:
                    row=self.rows.get(name)
                    if row and result["container_id"]==row["container_id"]:
                        previous=row.get("last_sample")
                        sampled=self.clock()
                        if previous and sampled>previous["at"]:
                            result["cpu_percent"]=round(max(0,result["cpu_usec"]-previous["cpu_usec"])/(sampled-previous["at"])/10000,1)
                        result["sampled_at"]=time.time()
                        result["sample_interval_seconds"]=round(sampled-previous["at"],3)if previous and sampled>previous["at"]else None
                        row["last_sample"]={"at":sampled,"cpu_usec":result["cpu_usec"]};row["metrics"]=result
                        if result["frozen"]and row["state"]=="running":
                            row.update(state="waiting_intervention",paused_at=sampled,reason="Unconfirmed control outcome; explicit resume or cancellation required",revision=row.get("revision",0)+1)
                            self.persist()
                        elif not result["frozen"] and row["state"] in {"parked","waiting_intervention"} and not row.get("unconfirmed_thaw"):
                            row.update(state="waiting_intervention",manual_pause=True,unconfirmed_thaw=True,
                                reason="Unconfirmed thaw outcome; explicit resume or cancellation required",revision=row.get("revision",0)+1)
                            self.persist()
            except (OSError,ValueError,RuntimeError,TimeoutError):continue
        if not self.enabled:return
        now=self.clock()
        with self.condition:
            if now-self.last_cpu_adjust>=5:
                interval=self.cpu_interval(self.previous_cpu,sample.get("cpu"))
                self.previous_cpu=copy.deepcopy(sample.get("cpu"))
                decision={"at":time.time(),"pressure_percent":sample["pressure"]["cpu"],"budget_before":self.cpu_budget,
                          "reason":"counters_unavailable",**(interval or{})}
                if self.policy.get("cpu_priority","balanced")=="broker":
                    self.cpu_budget=self.cpu_capacity()/1000;decision["reason"]="broker_priority"
                elif interval is not None:
                    if sample["pressure"]["cpu"]>20 and not interval["spare"]:
                        self.cpu_budget=max(.5,self.cpu_budget-.5);self.last_cpu_recovery=now
                        decision["reason"]="execution_pressure"
                    elif interval["spare"] and now-self.last_cpu_recovery>=20:
                        self.cpu_budget=min(self.cpu_capacity()/1000,self.cpu_budget+.5);self.last_cpu_recovery=now
                        decision["reason"]="spare_cpu_recovery"
                    else:decision["reason"]="recovery_wait"if interval["spare"]else"execution_busy"
                decision["budget_after"]=self.cpu_budget;self.cpu_decision=decision
                with self.condition:
                    self.rebalance_cpu();self.persist();self.condition.notify_all()
                self.last_cpu_adjust=now
        pressure=self.pressure_counts(sample)
        self.pressure_log(sample,now)
        if pressure:
            if self.pressure_since is None:self.pressure_since=now
        else:self.pressure_since=None
        low=sample["available"]<self.reserve()or(pressure and now-self.pressure_since>=5)
        with self.lock:
            parked=[n for n,r in self.rows.items()if r["state"]in {"parked","waiting_intervention"}]
            candidates=sorted((n for n,r in self.rows.items()if r["state"]=="running"and r["phase"]in PARKABLE),key=lambda n:(self.rows[n]["priority"],-self.rows[n]["metrics"].get("memory",0),-self.rows[n]["started"]))
        if low:
            self.stable_since=None
            # Release priority (README "Release priority"): while a release runs, only a check is parked or
            # stopped, never the release; with preempt_checks the check is stopped and queued again (a frozen
            # check keeps its memory unless swap takes it), else frozen as before.
            with self.lock:
                releases=[r for r in self.rows.values()if r.get("release")and r["state"]=="running"]
                checks=[r for r in self.rows.values()if r.get("check")and r["state"]in {"admitted","running","parked","waiting_intervention"}]
            first=self.release_first()if releases else None
            if first and first==dict(PRIORITY_OFF):first=None
            if first and checks:
                candidates=[n for n in candidates if self.rows[n].get("check")]
                hook=getattr(self,"preempt_checks",None)
                if candidates and first.get("preempt_checks")and callable(hook):
                    trigger={"rule":"pressure_controller","cause":"available_below_reserve"if sample["available"]<self.reserve()else"memory_pressure",
                             "available_bytes":sample["available"],"reserve_bytes":self.reserve(),
                             "psi_some_avg10":sample["pressure"]["memory"],"psi_threshold_percent":self.policy.get("memory_pressure_percent",5),
                             "psi_seconds":round(now-self.pressure_since,1)if self.pressure_since is not None else None,"sampled_at":sampled_at}
                    try:
                        if hook([self.rows[candidates[0]]["job_id"]],{"job_id":releases[0]["job_id"],"task_id":releases[0].get("task_id")},trigger,
                             self.pressure_recheck):self.controller_stop=(self.rows[candidates[0]]["job_id"],time.monotonic())
                    except Exception:pass  # the controller keeps running; the next tick tries again
                    candidates=[]
            if candidates and len(parked)<self.policy.get("max_parked",2):
                name=candidates[0]
                try:
                    self.act(name,"freeze");before=self.rows[name]["metrics"].get("memory",0)
                    budget=min(before,max(0,sample["swap_free"]-1024**3),sample["swap_total"]//2)
                    attempts=0
                    while budget>0 and attempts<16 and self.sampler()["available"]<self.reserve():
                        amount=min(budget,256*1024**2)
                        self.runner.resource_request({"operation":"reclaim","container":name,"bytes":amount})
                        budget-=amount;attempts+=1
                    after=self.runner.resource_request({"operation":"stats","container":name})
                    with self.lock:self.rows[name]["metrics"]=after
                    if self.sampler()["available"]<self.reserve():self.intervention(name,"Insufficient reclaimed headroom; owner or administrator action required")
                except (OSError,ValueError,RuntimeError,TimeoutError):
                    if self.rows[name]["state"]=="parked":self.intervention(name,"Reclaim unavailable or outcome needs inspection")
        elif sample["available"]>self.reserve()+256*1024**2 and not pressure:
            if self.stable_since is None:self.stable_since=now
            if now-self.stable_since>=20:
                with self.lock:
                    eligible=sorted((n for n,r in self.rows.items()if r["state"]=="parked"and not r.get("manual_pause")),key=lambda n:self.rows[n]["started"])
                for name in eligible:
                    with self.lock:r=self.rows[name];needed=max(0,r["estimate"]-r["metrics"].get("memory",0))
                    if sample["available"]-self.reserve()>=needed:
                        self.act(name,"thaw");self.stable_since=now;break
        with self.condition:
            if now-self.last_save>=10:self.persist();self.last_save=now
            self.condition.notify_all()
    def loop(self):
        """Keep helper failures observable without terminating the protected broker."""
        while not self.stop.wait(.5):
            try:self.tick()
            except (OSError,ValueError,RuntimeError,TimeoutError):
                with self.lock:self.host["controller_error"]="Resource sampling unavailable"
    def snapshot(self,job_id=None):
        """Return only content-free telemetry; frozen processes never hide unfinished ownership."""
        with self.lock:
            import hashlib
            rows={hashlib.sha256(n.encode()).hexdigest():{k:v for k,v in r.items()if k not in {"container_id","last_sample","paused_at","started","finished"}}|{"phase_id":hashlib.sha256(n.encode()).hexdigest(),"paused_seconds":self.elapsed_pause(n)}
                for n,r in self.rows.items()if job_id is None or r["job_id"]==job_id}
            return copy.deepcopy({"enabled":self.enabled,"host":self.host,"reserve":self.reserve(),"memory_policy":self.memory_policy(),"resource_policy":self.resource_policy(),"phases":rows,"profiles":self.profiles if job_id is None else{}})
