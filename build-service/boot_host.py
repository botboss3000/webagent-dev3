"""Trusted v3 boot authority: event transport, persistence, grants and Docker effects.

Only boot.plan selection is replaceable. No production/v2 names or remote HTTP
probes are accepted. Config: protected build-service.json fixes all target names;
the live file config/engine/engine-components.json owns disabled/revision. Host state owns manual
and uncertain pauses. Healthy idle has no scan timer.
"""
import ctypes,datetime,hashlib,http.client,ipaddress,json,os,re,selectors,socket,stat,struct,subprocess,threading,time
from pathlib import Path
from urllib.parse import quote
import config,engine_components,uuid,fcntl,contextlib,signal

def bounded_json(path,limit=65536):
    """Reject oversized or redirected control metadata before parsing its contract."""
    if path.is_symlink() or not path.is_file() or path.stat().st_size>limit:raise ValueError("Boot metadata bounds")
    raw=path.read_bytes()
    if len(raw)>limit:raise ValueError("Boot metadata raced bounds")
    return json.loads(raw)

LIMIT=65536
DEPLOYS={"deploy","build_deploy","ui_deploy","plugin_deploy","host_service_deploy"}
TERMINAL={"completed","failed","stale","cancelled","interrupted","uncertain","needs_decision"}

def atomic(path,value):
    """Durably replace host-owned bounded state without exposing private controls."""
    temporary=path.with_suffix(".new")
    with open(temporary,"w",encoding="utf-8") as stream:
        os.chmod(temporary,0o600);json.dump(value,stream);stream.flush();os.fsync(stream.fileno())
    os.replace(temporary,path)

def published(root,name,limit=32*1024*1024):
    """The bytes of one regular file in a publication, read once through handles that never follow a link: the caller
    checks and keeps exactly these bytes (#479: a second read by path could return another file, copied by root)."""
    flags=os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC;folder=os.open(root,flags|os.O_DIRECTORY)
    try:
        for part in name.parts[:-1]:
            child=os.open(part,flags|os.O_DIRECTORY,dir_fd=folder);os.close(folder);folder=child
        file=os.open(name.name,flags|os.O_NONBLOCK,dir_fd=folder)
        if not stat.S_ISREG(os.fstat(file).st_mode):os.close(file);raise ValueError("Boot artifact identity")
        with os.fdopen(file,"rb") as stream:body=stream.read(limit+1)
    except OSError as error:raise ValueError("Boot artifact identity: "+str(error.strerror)) from None
    finally:os.close(folder)
    if len(body)>limit:raise ValueError("Boot artifact identity")
    return body

def keep(target,body):
    """Store checked bytes as an executable: private and complete on the disk before they get the name."""
    temporary=target.with_name("."+target.name+"."+uuid.uuid4().hex)
    try:
        with os.fdopen(os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC,0o600),"wb") as stream:
            stream.write(body);stream.flush();os.fchmod(stream.fileno(),0o555);os.fsync(stream.fileno())
        os.replace(temporary,target)
    finally:temporary.unlink(missing_ok=True)

PROC=Path("/proc")
DOCKER_CHANGES={"stop","kill","restart","start","rm"}

def program(argv):
    """What a process runs, without its other arguments: they can hold private values."""
    if not argv or not argv[0]:return ""
    # A process can rewrite its title into one line of text, such as "sshd-session: name@pts/3".
    name=os.path.basename((argv[0].split() or [""])[0]).rstrip(":")
    if name=="docker":return " ".join([name,*[a for a in argv[1:] if a in DOCKER_CHANGES][:1]])[:120]
    script=next((a for a in argv[1:] if not a.startswith("-")),"")
    if not re.fullmatch(r"[\w./+-]+",script):script=""
    return ((os.path.basename(script) if name.startswith("python") and script.endswith(".py") or name in{"sh","bash"} and script.startswith("/") else "") or name)[:120]

def process(pid):
    """One process as {pid, parent, runs, user, terminal, address}; None once it is gone."""
    try:
        root=PROC/str(pid);argv=(root/"cmdline").read_bytes().decode("utf-8","replace").split("\0")
        line=(root/"stat").read_text();name=line[line.index("(")+1:line.rindex(")")];fields=line[line.rindex(")")+2:].split()
        parent,device=int(fields[1]),int(fields[4]);major,minor=device>>8&0xfff,device&0xff|device>>12&0xfff00
        terminal="tty%d"%minor if major==4 and minor<64 else "pts/%d"%((major-136)*256+minor) if 136<=major<=143 else None
        address=None
        for item in argv:
            if item.startswith("--remote-ip="):
                with contextlib.suppress(ValueError):address=str(ipaddress.ip_address(item.partition("=")[2]))
        return {"pid":int(pid),"parent":parent,"runs":program(argv) or name[:40],"user":root.stat().st_uid,"terminal":terminal,"address":address}
    except (OSError,ValueError,IndexError):return None

def origin(pid):
    """Who a process is, for the action log: what it and the programs above it run, its terminal, the address of its
    remote login and its systemd unit or login session."""
    chain=[];seen=set()
    while pid and pid not in seen and len(chain)<12:
        seen.add(pid);item=process(pid)
        if item is None:break
        chain.append(item);pid=item["parent"]
    if not chain:return {"text":"a process that had already ended"}
    try:unit=(PROC/str(chain[0]["pid"])/"cgroup").read_text().strip().splitlines()[-1].rpartition("/")[2][:120]
    except (OSError,IndexError):unit=""
    terminal=chain[0]["terminal"];address=next((i["address"] for i in chain if i["address"]),None)
    place=(" on the server's own screen ("+terminal+")" if terminal and terminal.startswith("tty") else
           " in a login from "+address if address else " in terminal "+terminal if terminal else " in "+unit if unit else "")
    return {"text":chain[0]["runs"]+place,"pid":chain[0]["pid"],"user":chain[0]["user"],"terminal":terminal,"address":address,
            "unit":unit,"programs":[i["runs"] for i in chain]}

def docker_client(name,identity):
    """The docker command now changing this container; it waits until Docker is done, so it still runs at the first event.
    None for a program that talks to Docker's socket itself: Docker does not say who asked."""
    for entry in PROC.iterdir():
        if not entry.name.isdigit():continue
        try:argv=(entry/"cmdline").read_bytes().decode("utf-8","replace").split("\0")
        except OSError:continue
        if os.path.basename(argv[0])!="docker" or not DOCKER_CHANGES.intersection(argv[1:]):continue
        if any(a==name or len(a)>=4 and identity.startswith(a) for a in argv[1:]):return origin(int(entry.name))
    return None

def lock_holder(path):
    """The pid that holds the effects lock, read from the kernel's list, so looking never takes the lock itself."""
    try:
        inode=str(path.stat().st_ino)
        for line in (PROC/"locks").read_text().splitlines():
            part=line.split()
            if len(part)>5 and part[1]=="FLOCK" and part[3]=="WRITE" and part[5].rpartition(":")[2]==inode:return int(part[4])
    except (OSError,ValueError):pass
    return None

class ActionLog:
    """Every stop, start, restart and removal of an app container: one JSON line each in actions.jsonl and the journal.
    Writing it never stops or delays the action itself."""
    BYTES=4*1024*1024
    def __init__(self,home,group=None):
        self.path=home/"actions.jsonl";self.group=group;self.lock=threading.Lock()
    def write(self,**entry):
        entry={"at":datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds"),**entry}
        line=json.dumps(entry,separators=(",",":"))
        with self.lock,contextlib.suppress(OSError):
            print("container action: "+line,flush=True)
        with self.lock,contextlib.suppress(OSError):
            if self.path.exists() and self.path.stat().st_size>self.BYTES:os.replace(self.path,self.path.with_suffix(".jsonl.1"))
            fd=os.open(self.path,os.O_WRONLY|os.O_APPEND|os.O_CREAT|os.O_NOFOLLOW|os.O_CLOEXEC,0o640)
            with os.fdopen(fd,"w",encoding="utf-8") as stream:
                if self.group is not None and os.geteuid()==0:os.fchown(stream.fileno(),0,self.group)
                stream.write(line+"\n")

class Docker:
    """Fixed-target Docker Unix transport; never evaluates commands from component replies."""
    def __init__(self,names):
        self.names=tuple(names)
    def connection(self,timeout=10):
        connection=http.client.HTTPConnection("localhost",timeout=timeout)
        connection.sock=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM)
        connection.sock.settimeout(timeout);connection.sock.connect("/var/run/docker.sock")
        return connection
    def inspect(self,name):
        assert name in self.names
        connection=self.connection()
        try:
            connection.request("GET","/containers/"+quote(name,safe="")+"/json")
            response=connection.getresponse()
            if response.status==404:return {"exists":False}
            if response.status!=200:raise OSError("Docker observation unavailable")
            raw=response.read(2*1024*1024+1)
            if len(raw)>2*1024*1024:raise ValueError("Docker observation bounds")
            value=json.loads(raw);state=value["State"]
            # Docker can start a healthy process after a failed boot-time bind
            # while retaining no bridge endpoint or published port. Internal
            # HEALTHCHECK alone cannot certify the configured ingress path.
            host=value.get("HostConfig",{});network=value.get("NetworkSettings",{})
            bridge_missing=state["Running"] and host.get("NetworkMode")=="bridge" and not network.get("Networks",{}).get("bridge",{}).get("IPAddress")
            published=network.get("Ports") or {}
            port_missing=state["Running"] and any(binding not in (published.get(port) or [])
                for port,bindings in (host.get("PortBindings") or {}).items() for binding in (bindings or []))
            network_fault=bridge_missing or port_missing
            return {"exists":True,"id":value["Id"],"running":state["Running"],
                "restarting":state["Restarting"],"started":state["StartedAt"],
                "health":"unhealthy" if state["Running"] and network_fault else state.get("Health",{}).get("Status",""),
                "bridge_missing":bridge_missing,"network_fault":network_fault}
        finally:connection.close()
    def action(self,name,operation,expected):
        """Recheck container identity/start generation immediately before a permitted effect."""
        assert name in self.names and operation in {"start","stop","restart"}
        if self.inspect(name)!=expected:raise RuntimeError("Container generation changed")
        connection=self.connection(timeout=40)
        try:
            if operation in {"start","restart"} and expected.get("bridge_missing"):
                # Repair only Docker's configured default bridge, under the same
                # generation fence/effect lease. An uncertain connect is never retried.
                connection.request("POST","/networks/bridge/connect",
                    body=json.dumps({"Container":expected["id"]}),headers={"Content-Type":"application/json"})
                response=connection.getresponse();response.read(4096)
                if response.status!=200:raise RuntimeError("Docker network repair failed or uncertain")
                connection.close();connection=self.connection(timeout=40)
                repaired=self.inspect(name)
                if any(repaired.get(k)!=expected.get(k) for k in ("id","started","running","restarting")) or repaired.get("bridge_missing"):
                    raise RuntimeError("Container changed during network repair")
            connection.request("POST","/containers/"+quote(expected["id"],safe="")+"/"+operation+"?t=10")
            response=connection.getresponse();response.read(4096)
            if response.status not in {204,304}:raise RuntimeError("Docker effect failed or uncertain")
        finally:connection.close()
    def watch(self,wake,changed=None):
        """Block on lifecycle/health transitions; reconnect only after actual transport failure.
        changed(event) is told every stop, start, kill and removal, also of the worker and browser containers."""
        logged={*self.names,self.names[0]+"-worker",self.names[0]+"-browser"} if changed else set();last=0;since=None;up=False
        def tell(event):
            if changed:
                with contextlib.suppress(OSError,ValueError,KeyError,TypeError):changed(event)
        filters=json.dumps({"type":["container"],"container":sorted({*self.names,*logged}),
            "event":["start","stop","die","destroy","create","restart","health_status",*(["kill","oom"] if changed else [])]},separators=(",",":"))
        while True:
            try:
                connection=self.connection(timeout=None)
                connection.request("GET","/events?since="+str(int(time.time() if since is None else since)-2)+"&filters="+quote(filters,safe=""))
                response=connection.getresponse()
                if response.status!=200:raise OSError("Docker events unavailable")
                tell({"Action":"watching"});up=True;wake()
                while True:
                    raw=response.readline(65537)
                    if not raw or len(raw)>65536:raise OSError("Docker event stream lost")
                    event=json.loads(raw)
                    name=event.get("Actor",{}).get("Attributes",{}).get("name");action=str(event.get("Action"))
                    moment=event.get("timeNano") or 0
                    if name in logged and action in {"kill","oom","die","stop","start","restart","destroy"} and (not moment or moment>last):
                        last=moment or last;tell(event)
                    if name in self.names and action not in {"kill","oom"}:wake()
            except (OSError,ValueError,http.client.HTTPException):
                # The next connection asks from here on, so changes in between are read then.
                if up:since=time.time();up=False;tell({"Action":"not watching"})
                wake();time.sleep(30)
            finally:
                if "connection" in locals():connection.close()

class Engine:
    """Validate sealed publications and retire old confined processes before adopting new bytes."""
    def __init__(self,cfg,home):
        self.cfg=cfg;self.home=home;self.process=None;self.identity=None;self.revision=None;self.control_revision=None;self.required=False
    def retire(self):
        if self.process:
            self.process.stdin.close()
            try:self.process.wait(timeout=.2)
            except subprocess.TimeoutExpired:os.killpg(self.process.pid,signal.SIGKILL);self.process.wait()
            self.process=None
    def adopt(self):
        """Invalid/disabled/withdrawn packages pause live effects; no linked fallback."""
        root=(Path(self.cfg["state_root"])/"ui-assets/current/v3").resolve(strict=True)
        namespace=bounded_json(root/"plugins/engine/catalog.json")
        if namespace.get("schema_version")!=1 or len(namespace.get("components",[]))>256 or len(namespace.get("withdrawn",[]))>256:raise ValueError("Boot membership bounds")
        uuid.UUID(namespace["revision"])
        ids=[item["id"] for item in namespace["components"]]
        if ids!=sorted(set(ids)) or "boot-supervisor" in ids and "boot-supervisor" in namespace["withdrawn"]:raise ValueError("Boot membership conflict")
        # Live settings moved to config/ (2026-11-20); the old place stays a fallback.
        checkout=Path(self.cfg["checkout_root"])
        controls_path=next((p for p in (checkout/"config/engine/engine-components.json",checkout/"crates/modules/engine/engine-components.json") if p.exists()),checkout/"config/engine/engine-components.json")
        controls=bounded_json(controls_path,32768)
        if type(controls.get("revision"))is not int or not isinstance(controls.get("disabled"),list) or len(controls["disabled"])>256:raise ValueError("Boot control bounds")
        if namespace["revision"]!=root.parent.name:raise ValueError("Boot publication revision mismatch")
        revision=namespace["revision"];control_revision=controls["revision"]
        members=[x for x in namespace["components"] if x["id"]=="boot-supervisor"]
        if not members:
            self.required=False
            if (root/"plugins/engine/boot-supervisor").exists():raise ValueError("Unregistered boot package")
            self.retire();self.identity=None;self.revision=revision;self.control_revision=control_revision;return False
        path=root/"plugins/engine/boot-supervisor/component.json"
        descriptor=engine_components.descriptor(path);member=members[0]
        binary=path.parent/descriptor["executable"]
        body=published(root,binary.relative_to(root));digest=hashlib.sha256(body).hexdigest()
        if member["descriptor_sha256"]!=hashlib.sha256(path.read_bytes()).hexdigest() or member["artifact_sha256"]!=digest or descriptor.get("artifact_sha256")!=digest:
            raise ValueError("Boot publication changed")
        self.revision=revision;self.control_revision=control_revision
        if "boot-supervisor" in controls["disabled"]:
            self.required=False
            self.retire();self.identity=None;return False
        self.required=True
        identity=(digest,descriptor["implementation_version"])
        if self.identity!=identity:self.retire();self.identity=identity
        if self.process is None:
            # Root installs verified bytes in a protected traversable directory;
            # the child then drops every group/UID and receives no ambient environment.
            target=self.home/("artifact-"+digest)
            if target.is_symlink() or not target.is_file() or target.stat().st_mode&0o777!=0o555 or hashlib.sha256(target.read_bytes()).hexdigest()!=digest:
                keep(target,body)
            launcher=self.home/"launcher"
            receipt=bounded_json(self.home/"launcher.json")
            if launcher.is_symlink() or launcher.stat().st_uid!=0 or launcher.stat().st_mode&0o022 or hashlib.sha256(launcher.read_bytes()).hexdigest()!=receipt["sha256"]:
                raise ValueError("Boot host launcher identity")
            self.process=subprocess.Popen([str(launcher),str(target)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,env={},close_fds=True,group=self.cfg["app_gid"],
                user=self.cfg["app_uid"],extra_groups=[],start_new_session=True)
        return True
    def plan(self,request):
        """Bound private-pipe request/reply and identity; deadline failure retires the child."""
        raw=json.dumps({"version":1,"id":"boot","run_key":"host","operation":"prepare","input":request}).encode()+b"\n"
        if len(raw)>LIMIT:raise ValueError("Boot input bounds")
        try:
            self.process.stdin.write(raw);self.process.stdin.flush()
            reply=b"";deadline=time.monotonic()+1
            with selectors.DefaultSelector() as selector:
                selector.register(self.process.stdout,selectors.EVENT_READ)
                while not reply.endswith(b"\n"):
                    if not selector.select(max(0,deadline-time.monotonic())):raise TimeoutError("Boot planner deadline")
                    chunk=os.read(self.process.stdout.fileno(),min(4096,LIMIT+1-len(reply)))
                    if not chunk:raise ValueError("Boot service exited")
                    reply+=chunk
                    if len(reply)>LIMIT:raise ValueError("Boot reply bounds")
            if len(reply)>LIMIT or not reply.endswith(b"\n"):raise ValueError("Boot reply bounds")
            value=json.loads(reply)
            if value["version"]!=1 or value["id"]!="boot" or value["result"]["implementation_version"]!=self.identity[1]:raise ValueError("Boot reply identity")
            return value["result"]["plan"]
        except BaseException:self.retire();raise

class Host:
    """Own recovery inputs, retry/crash deadlines, selective restoration and manual authority."""
    def __init__(self,cfg,home,docker=None,engine=None):
        self.cfg=cfg;self.home=home;home.mkdir(parents=True,exist_ok=True);home.chmod(0o755)
        self.names=tuple(cfg[k] for k in ("api_container","loop_container"))
        self.docker=docker or Docker(self.names);self.engine=engine or Engine(cfg,home)
        self.path=home/"state.json";self.log=ActionLog(home,cfg.get("source_uid"))
        self.lock_path=home/"effects.lock";self.receipt_cache={}
        fd=os.open(self.lock_path,os.O_RDONLY|os.O_CREAT|os.O_NOFOLLOW,0o644)
        os.close(fd)
        self.state=bounded_json(self.path) if self.path.exists() else {"version":1,"services":{},"pending":True}
        if self.state.get("version")!=1:raise ValueError("Boot host state version")
        for name in self.names:self.state["services"].setdefault(name,{"desired":True,"uncertain":False,"attempts":[],"after":0,"unhealthy_since":None,"healthy_since":None})
        self.observations={};self.paused=True;self.deadline=None;self.waiting=None
        self.host_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    @contextlib.contextmanager
    def effect_lease(self):
        """Serialize Docker effects against the broker's publication/deployment lease."""
        fd=os.open(self.lock_path,os.O_RDONLY|os.O_NOFOLLOW)
        try:
            fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
            yield
        finally:os.close(fd)
    def recover(self,name,operation,observation,wall,generation):
        """Revalidate authority under the shared lease before durably admitting a recovery."""
        try:
            with self.effect_lease():
                # Fenced by the lease alone, like manual actions: every broker path that changes the
                # app containers holds it (tests/test_boot_supervisor.py LeaseHoldersTests).
                if not self.engine.adopt() or self.engine.identity!=generation:return
                rt=self.state["services"][name]
                if not rt["desired"]:return  # a Stop landed after the plan: nothing to recover
                rt["attempts"].append(wall);rt["after"]=wall+30000;rt["uncertain"]=True
                atomic(self.path,self.state)
                try:self.docker.action(name,operation,observation);rt["uncertain"]=False
                except (OSError,RuntimeError,http.client.HTTPException):pass
                self.log.write(kind="recovery",container=name,action=operation,result="uncertain" if rt["uncertain"] else "done",
                    was={k:observation.get(k) for k in ("running","health","network_fault")})
        except BlockingIOError:
            # A real fault was ready while deployment held its lease: one bounded retry.
            self.waiting=self.deploying()
            self.deadline=min(self.deadline or time.monotonic()*1000+1000,time.monotonic()*1000+1000)
    def loaded(self):
        """A job is running (a compile or release loads the server): health checks may be slow.
        An unreadable receipt counts as running, so it lengthens the grace instead of blocking."""
        return any(job is None or job[0] and job[1]=="running" for job in self.receipts())
    def receipts(self):
        """(job_id, status, operation) of every job receipt, newest first; None for an unreadable one.

        This thread also answers the broker's 2 s status read. Parsing every receipt on each container event (6,900
        files, 1.9 GB, 5 s on 12-22) timed that read out and ended a healthy release uncertain, so a receipt is
        parsed again only when its file changed, and a running job, written last, is found first."""
        found=[]
        with os.scandir(self.cfg["state_root"]) as entries:
            for entry in entries:
                if not entry.name.endswith(".json") or entry.name=="maintenance.json":continue
                try:s=entry.stat()
                except OSError:continue  # removed meanwhile
                found.append((s.st_mtime_ns,s.st_size,s.st_ino,entry.name))
        found.sort(reverse=True);names={item[3] for item in found}
        for name in [n for n in self.receipt_cache if n not in names]:del self.receipt_cache[name]
        for mtime,size,inode,name in found:
            kept=self.receipt_cache.get(name)
            if kept is None or kept[0]!=(mtime,size,inode):
                try:
                    job=json.loads((Path(self.cfg["state_root"])/name).read_bytes())
                    kept=((mtime,size,inode),(job.get("job_id"),job.get("status"),job.get("operation")))
                    self.receipt_cache[name]=kept
                except (OSError,ValueError):kept=(None,None)  # never kept: read again next time
            yield kept[1]
    def recovery(self):
        """Why automatic recovery would or would not act now, for Host Admin."""
        def one(rt,o,wall):
            if not rt["desired"]:
                last=rt.get("last_control") or {}
                return "off","stopped by an administrator"+(" at "+last["at"]+", from "+last["from"] if last.get("action")=="stop" else "")
            if self.paused:return "paused","boot planner unavailable"
            if rt["uncertain"]:return "guarded","last action uncertain: use Start or Restart"
            if len([t for t in rt["attempts"] if wall-t<3600000])>=3:return "guarded","3 recoveries in the last hour: use Start or Restart"
            if self.waiting:return "waiting","a release is replacing containers ("+self.waiting+")"
            return "on",""
        wall=time.time()*1000;services={}
        for name in self.names:
            state,reason=one(self.state["services"][name],self.observations.get(name,{}),wall)
            services[name]={"state":state,"reason":reason}
        order=["paused","waiting","guarded","off","on"]
        overall=min((v for v in services.values()),key=lambda v:order.index(v["state"])) if services else {"state":"unknown","reason":""}
        return {"state":overall["state"],"reason":overall["reason"],"services":services}
    def snapshot(self):
        return {"version":1,"mode":"live","revision":self.engine.revision,
            "host_sha256":self.host_sha256,"required":self.engine.required,
            "controls_revision":self.engine.control_revision,"component_paused":self.paused,
            "pending":self.state["pending"],"services":{name:{**self.state["services"][name],
            "observation":self.observations.get(name,{})} for name in self.names},
            "artifact_sha256":self.engine.identity[0] if self.engine.identity else None,
            "recovery":self.recovery()}
    def started_again(self,name,rt,o):
        """A stopped container that runs again, by a release or a docker command, is wanted again: its recovery comes back
        on (#1090: it stayed off, so nothing would have repaired the app after the release)."""
        if rt["desired"] or o.get("unknown") or not o.get("running"):return
        last=rt.get("last_control") or {}
        # The very run that was to be stopped: the stop failed or is still on its way. Without a record, only a finished stop counts.
        if (o.get("id"),o.get("started"))==(last.get("id"),last.get("started")) or not last.get("started") and rt["uncertain"]:return
        rt.update(desired=True,uncertain=False,attempts=[],after=0)
        self.log.write(kind="recovery",container=name,action="switched on",result="the stopped container was started again")
    def reconcile(self,now=None):
        """Retain pending input while unavailable; fresh host predicates fence restored effects."""
        now=time.monotonic()*1000 if now is None else now
        wall=time.time()*1000;self.deadline=None;self.state["pending"]=True;self.waiting=None
        available=False
        try:available=self.engine.adopt()
        except (OSError,ValueError,KeyError):self.engine.retire();self.deadline=now+30000
        self.paused=not available
        grace=None  # read only for an unhealthy service: a healthy event must answer status callers at once
        projection=[]
        for name in self.names:
            rt=self.state["services"][name]
            try:o=self.docker.inspect(name)
            except (OSError,ValueError,http.client.HTTPException):o={"unknown":True}
            self.observations[name]=o
            self.started_again(name,rt,o)
            health=o.get("health");unhealthy=health=="unhealthy"
            if health=="healthy" and rt["attempts"]:
                if rt.get("healthy_since") is None:rt["healthy_since"]=wall
                reset=rt["healthy_since"]+120000
                if wall>=reset:rt["attempts"]=[];rt["healthy_since"]=None
                else:self.deadline=min(self.deadline or now+120000,now+reset-wall)
            else:rt["healthy_since"]=None
            if unhealthy:
                if rt["unhealthy_since"] is None:rt["unhealthy_since"]=wall
            else:rt["unhealthy_since"]=None
            if unhealthy and grace is None:grace=180000 if self.loaded() else 45000
            # Wall-clock deadlines survive host restarts; projection uses monotonic time.
            due=max(rt["after"],(rt["unhealthy_since"] or 0)+grace if unhealthy else 0)
            recent=[t for t in rt["attempts"] if wall-t<3600000]
            state="unknown" if o.get("unknown") else "missing" if not o.get("exists") else "restarting" if o.get("restarting") else "running" if o.get("running") else "stopped"
            projection.append({"state":state,"unhealthy":unhealthy,
                "eligible":rt["desired"] and not rt["uncertain"] and len(recent)<3,
                "dependency_ready":True,"safe_after_ms":int(now+max(0,due-wall))})
        if available:
            try:
                request={"version":1,"now_ms":int(now),"services":projection}
                plan=self.engine.plan(request)
                if set(plan)!={"version","actions","next_deadline_ms"} or type(plan["version"])is not int or plan["version"]!=1:raise ValueError("Boot plan contract")
                seen=set()
                for action in plan["actions"]:
                    index=action["index"];operation=action["operation"]
                    if type(index)is not int or index in seen or not 0<=index<len(self.names):raise ValueError("Boot action position")
                    seen.add(index);p=projection[index]
                    expected="start" if p["state"]=="stopped" else "restart" if p["state"]=="running" and p["unhealthy"] else None
                    if operation!=expected or not p["eligible"] or not p["dependency_ready"] or p["safe_after_ms"]>now:raise ValueError("Boot effect denied")
                t=plan["next_deadline_ms"]
                if t is not None and (type(t)is not int or t<=now or not any(p["eligible"] and p["safe_after_ms"]==t and (p["state"]=="stopped" or p["state"]=="running" and p["unhealthy"]) for p in projection)):raise ValueError("Boot deadline denied")
                if t is not None:self.deadline=min(self.deadline or t,t)
                for action in plan["actions"]:
                    name=self.names[action["index"]];rt=self.state["services"][name]
                    self.recover(name,action["operation"],self.observations[name],wall,self.engine.identity)
                # Retain real faults even when an active release fences their eligibility.
                faults=any(self.state["services"][name]["desired"] and not self.state["services"][name]["uncertain"]
                    and len([t for t in self.state["services"][name]["attempts"] if wall-t<3600000])<3
                    and (p["state"] in {"unknown","stopped"} or p["state"]=="running" and p["unhealthy"])
                    for name,p in zip(self.names,projection))
                self.state["pending"]=bool(plan["actions"] or t is not None or faults)
            except (OSError,ValueError,KeyError,TypeError,TimeoutError,BrokenPipeError):
                self.paused=True;self.engine.retire();self.deadline=now+30000
        # Actual Docker unavailability needs retry; healthy and deliberate withdrawal do not.
        if any(o.get("unknown") for o in self.observations.values()):self.deadline=now+30000
        atomic(self.path,self.state);atomic(self.home/"adoption.json",self.snapshot())
    def needs_job_refresh(self):
        """Job writes matter only for retained faults; healthy idle ignores compiler log churn."""
        return self.state["pending"] and not self.paused
    def container_changed(self,event):
        """Log one Docker event with the docker command behind it and who holds the effects lock (a release, for one)."""
        if "Actor" not in event:return self.log.write(kind="docker",event=event["Action"])
        actor=event.get("Actor") or {};attributes=actor.get("Attributes") or {};name=attributes["name"];action=event["Action"]
        entry={"kind":"docker","container":name,"event":action,"id":str(actor.get("ID"))[:12]}
        for key in ("signal","exitCode"):
            if attributes.get(key) is not None:entry[key]=str(attributes[key])[:20]
        old=False
        if type(event.get("timeNano")) is int:
            happened=datetime.datetime.fromtimestamp(event["timeNano"]/1e9,datetime.timezone.utc)
            entry["happened"]=happened.isoformat(timespec="milliseconds")
            old=(datetime.datetime.now(datetime.timezone.utc)-happened).total_seconds()>5
        if old:return self.log.write(**entry)  # read after a loss: what runs now says nothing about who did it then
        entry["command"]=docker_client(name,str(actor.get("ID")));holder=lock_holder(self.lock_path)
        if holder:entry["lock_held_by"]="this boot host" if holder==os.getpid() else origin(holder)["text"]
        self.log.write(**entry)
    def manual(self,name,operation,source=None):
        """One Start, Stop or Restart, logged with who asked and how it ended."""
        source=source or {"text":"an unnamed caller"};result="failed"
        try:self.control(name,operation,source);result="done"
        except (OSError,ValueError,RuntimeError,http.client.HTTPException) as error:result=("refused: " if isinstance(error,ValueError) else "failed: ")+str(error)[:200];raise
        finally:self.log.write(kind="control",container=str(name)[:80],action=str(operation)[:20],result=result,**{"from":source})
    def control(self,name,operation,source):
        """Authenticated host UI control never accepts names outside protected v3 configuration."""
        if name not in self.names or operation not in {"start","stop","restart"}:raise ValueError("Boot control denied")
        # Only the effects lease fences a manual action: the broker holds it from deploy admission through its
        # health checks (host.py boot_effect_lease), so queued jobs, checks and builds before deploy never block
        # Start/Stop/Restart, fenced by the same lease as automatic recovery.
        try:lease=self.effect_lease();lease.__enter__()
        except BlockingIOError:raise ValueError("A release is deploying ("+self.deploying()+"); try again when it ends") from None
        try:
            rt=self.state["services"][name];rt.update(desired=operation!="stop",uncertain=True,attempts=[],after=0,
                last_control={"action":operation,"at":time.strftime("%Y-%m-%d %H:%M:%S %Z"),"from":source["text"][:100]})
            atomic(self.path,self.state);expected=self.docker.inspect(name)
            rt["last_control"].update(id=expected.get("id"),started=expected.get("started"));atomic(self.path,self.state)
            self.docker.action(name,operation,expected);rt["uncertain"]=False;atomic(self.path,self.state)
        finally:lease.__exit__(None,None,None)
    def deploying(self):
        """Which release holds the lease, read only when a manual action is refused."""
        for job in self.receipts():
            if job and job[1]=="running" and job[2] in DEPLOYS:return "job "+str(job[0])[:8]
        return "job unknown"

def serve(cfg):
    """Block on Docker events, protected catalog/control changes or authenticated local UI."""
    home=Path(cfg["install_root"]).parent/"boot-supervisor";host=Host(cfg,home)
    wake_read,wake_write=socket.socketpair();wake_read.setblocking(False);wake_write.setblocking(False)
    def wake():
        try:wake_write.send(b"x")
        except BlockingIOError:pass
    threading.Thread(target=host.docker.watch,args=(wake,host.container_changed),daemon=True).start()
    libc=ctypes.CDLL(None,use_errno=True);fd=libc.inotify_init1(os.O_NONBLOCK|os.O_CLOEXEC)
    if fd<0:raise OSError("Boot event watch unavailable")
    watches={}
    # Controls are the live engine-components.json beside its code; state/ holds no configuration.
    for kind,path in [("publication",Path(cfg["state_root"])/"ui-assets"),("controls",Path(cfg["checkout_root"])/"crates/modules/engine"),("jobs",Path(cfg["state_root"]))]:
        watch=libc.inotify_add_watch(fd,os.fsencode(path),0x00000008|0x00000080|0x00000100|0x00000200)
        if watch<0:raise OSError("Boot watch registration failed")
        watches[watch]=kind
    path=home/"ui.sock";path.unlink(missing_ok=True)
    listener=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM);listener.bind(str(path));listener.listen(4)
    os.chown(path,0,cfg["source_uid"]);os.chmod(path,0o660)
    with selectors.DefaultSelector() as selector:
        for stream in (wake_read,fd,listener):selector.register(stream,selectors.EVENT_READ)
        host.reconcile()
        while True:
            timeout=None if host.deadline is None else max(0,(host.deadline-time.monotonic()*1000)/1000)
            events=selector.select(timeout);changed=not events
            for key,_ in events:
                if key.fileobj is listener:
                    connection,_=listener.accept();connection.settimeout(1)
                    try:
                        pid,uid,_=struct.unpack("3i",connection.getsockopt(socket.SOL_SOCKET,socket.SO_PEERCRED,12))
                        if uid not in {0,cfg["source_uid"],cfg["service_uid"]}:raise PermissionError("Boot peer denied")
                        raw=connection.makefile("rb").readline(LIMIT+1)
                        if len(raw)>LIMIT or not raw.endswith(b"\n"):raise ValueError("Boot UI bounds")
                        request=json.loads(raw)
                        if request.get("operation")=="manual":
                            if uid not in {0,cfg["source_uid"]}:raise PermissionError("Boot control peer denied")
                            host.manual(request["name"],request["action"],origin(pid));changed=True
                        elif request.get("operation")!="status":raise ValueError("Boot operation denied")
                        connection.sendall(json.dumps({"status":"success","output":host.snapshot()}).encode()+b"\n")
                    except (OSError,ValueError,KeyError,PermissionError,RuntimeError) as error:
                        try:connection.sendall(json.dumps({"status":"error","error":str(error)[:300]}).encode()+b"\n")
                        except OSError:pass
                    finally:connection.close()
                else:
                    if key.fileobj is wake_read:
                        try:os.read(key.fd,65536)
                        except BlockingIOError:pass
                        changed=True
                    else:
                        try:data=os.read(key.fd,65536)
                        except BlockingIOError:data=b""
                        offset=0
                        while offset+16<=len(data):
                            watch,mask,cookie,length=struct.unpack_from("iIII",data,offset);offset+=16+length
                            if watches.get(watch)!="jobs" or host.needs_job_refresh():changed=True
            if changed:host.reconcile()

if __name__=="__main__":serve(config.load())
