#!/usr/bin/python3 -I
"""Broker sidekick: runs the broker's Rust test half on a second machine (the NUC), and the
installer builds of production releases.

The broker ships this file in its installed release and pushes it to the sidekick when the
hashes differ (see sidekick_bootstrap.py, the fixed SSH forced command that runs it). The
server never gets a shell: it names one fixed verb per connection (SSH_ORIGINAL_COMMAND)
and streams data on stdin. Containers use the broker's compiler image by exact ID and the
same isolation flags as the server's phases. One job holds the sidekick at a time; the
local switch (`accepting`, set from the NUC's console dashboard) refuses new jobs while off.
`prune` runs from a timer.
The `installers` phase is the one exception to the offline phases: it builds the Linux, Windows
and Android installers of an exported production tree (public source the broker has already
checked) in the installer image, with network for Gradle and the Tauri bundlers, in its own
source folder and caches so the test half's warm cache is untouched. The `compile_release` phase (compile ahead,
VERSION 6) builds the next release's optimised binaries into OUTPUT/ahead: its own warm target, so neither the test
half's target nor its per-job outputs are touched, and the main binary keeps its own incremental history here. The server trusts passing results, rechecks binary hashes, keeps
each test binary's pass as it streams in, and confirms any failure itself.
Page tests (`ui`, VERSION 8) are apart from all of that: one run at a time in its own slot (ui.lock), own folder and
container label, beside whatever job holds the sidekick. The server keeps only a clean pass and runs the rest itself.
"""
import fcntl,hashlib,json,os,re,shutil,subprocess,sys,tarfile,time
from pathlib import Path

STATE=Path(os.environ.get("BROKER_SIDEKICK_STATE","/var/lib/broker-sidekick"))
SETTINGS=Path("/etc/broker-sidekick.json")
WORK=STATE/"work";SOURCE=WORK/"source";OUTPUT=WORK/"output";REPLAY=WORK/"replay";CARGO=STATE/"cargo"
AHEAD=OUTPUT/"ahead"  # compile ahead's own warm release target and lists (fetched as ahead/...)
# Test executables by sha256, so a replay of retained tests needs no transfer when the sidekick already ran them.
BINARIES=STATE/"binaries"
INSTALLER_SOURCE=WORK/"installer-source";INSTALLER_CACHE=STATE/"installer-cache"
LOCK=STATE/"job.lock";STATUS=STATE/"status.json";PRUNE=STATE/"prune.json";ACCEPTING=STATE/"accepting.json"
VERSION=8
UI_SOURCE=STATE/"ui"/"source";UI_RESULTS=STATE/"ui"/"results";UI_LOCK=STATE/"ui.lock"
UI_SLOTS=3;UI_TAG="broker-sidekick-ui";UI_LABEL="broker-sidekick.ui"
UI_ARGUMENT=re.compile(r"--experimental-vm-modules|--test|--test-concurrency=[1-8]|--test-name-pattern=\^.{1,2000}|/candidate/v3/(?:ui|web)/[A-Za-z0-9_./@+-]{1,400}",re.S)
READ_UI_TRACES=("const fs=require('fs');const out=[];try{for(const f of fs.readdirSync('/tmp/ui-trace'))"
    "{const p='/tmp/ui-trace/'+f,r=JSON.parse(fs.readFileSync(p,'utf8'));r.ended=fs.statSync(p).mtimeMs/1000;out.push(r)}}catch{}"
    "try{const ticks=+fs.readFileSync('/proc/1/stat','utf8').split(') ').pop().split(' ')[19];"
    "const began=+/btime (\\d+)/.exec(fs.readFileSync('/proc/stat','utf8'))[1]+ticks/100;for(const r of out)r.began=began}catch{}"
    "process.stdout.write(JSON.stringify(out))")  # host.py's own
TAG="broker-sidekick-compiler";INSTALLER_TAG="broker-sidekick-installer";LABEL="broker-sidekick.job"
JOB=re.compile(r"[a-f0-9-]{36}");IMAGE=re.compile(r"sha256:[a-f0-9]{64}");KEY=re.compile(r"[a-f0-9]{64}")
PHASES={"compile_test","test","installers","compile_release"}
DEFAULTS={"uid":1000,"gid":1000,"cargo_build_jobs":12,"memory_bytes":13*1024**3,"min_free_bytes":15*1024**3,
    "target_max_bytes":100*1024**3,"cargo_keep":3,"stale_lock_seconds":7200,"binaries_max_bytes":20*1024**3,
    "installer_cache_max_bytes":60*1024**3,"production_build_jobs":0,"production_memory_bytes":0,"pids_limit":1024}
RUSTFLAGS="-C debuginfo=0 -C link-arg=-fuse-ld=mold"


def settings():
    try:value=json.loads(SETTINGS.read_text())
    except (OSError,ValueError):value={}
    return {**DEFAULTS,**{k:v for k,v in value.items()if k in DEFAULTS}}


def container_pids(name,seen,root=Path("/sys/fs/cgroup")):
    """The running container's pids.events "max" count (forks refused at --pids-limit) and pids.peak, read from
    its cgroup v2 folder. seen carries the folder once found; the lookup is retried on each poll (at most 10
    times), since the scope may not exist yet right after the start. Empty when not readable."""
    seen=dict(seen or{})
    if not seen.get("files")and seen.get("lookups",0)<10:
        seen["lookups"]=seen.get("lookups",0)+1
        found=run(["docker","inspect","--format","{{.Id}}",name]).stdout.strip()
        seen["files"]=next((folder for folder in(root/("system.slice/docker-%s.scope"%found),root/"docker"/found)
            if found and(folder/"pids.events").is_file()),None)
    if seen["files"]:
        try:
            seen["max"]=int(dict(line.split()for line in(seen["files"]/"pids.events").read_text().splitlines()if line.strip()).get("max",0))
            if(seen["files"]/"pids.peak").is_file():seen["peak"]=int((seen["files"]/"pids.peak").read_text())
        except(OSError,ValueError):pass
    return seen


def pids_limit(cfg):
    """Task (process and thread) cap of the compile and test containers. 256 failed the suite at 8 test threads
    with os error 11 on the server (2026-11-27); 1024 matches the server's phase_pids_limit default. An
    /etc/broker-sidekick.json value outside 256-16384 falls back to the default."""
    value=cfg.get("pids_limit")
    return value if type(value)is int and 256<=value<=16384 else DEFAULTS["pids_limit"]


def replace_with(path,write):
    """Write a temporary file beside path, unique to this writer (pid and random suffix), then rename it over
    path. Writers run at once (the suite and the core-features check are separate sidekick processes that both
    write status.json and refresh job.lock): a shared temporary name let one rename the other's half-written
    file and the other's rename fail (job 2833a950 fell back to the server)."""
    temporary=path.with_name(".%s.%d.%s.new"%(path.name,os.getpid(),os.urandom(4).hex()))
    try:
        write(temporary);os.replace(temporary,path)
    except BaseException:
        temporary.unlink(missing_ok=True);raise


def write_json(path,value):
    path.parent.mkdir(parents=True,exist_ok=True)
    replace_with(path,lambda temporary:temporary.write_text(json.dumps(value,sort_keys=True)))


def status(**value):
    write_json(STATUS,{"updated_at":time.time(),**value})


def fail(message,code=2):
    sys.stderr.write(message[:2000]+"\n");sys.exit(code)


def run(argv,timeout=60,**kwargs):
    return subprocess.run(argv,capture_output=True,text=True,timeout=timeout,**kwargs)


def tree_digest(root):
    """sha256 over (path, executable bit, content sha256) of every regular file; the server computes the same."""
    rows=[]
    for path in sorted(root.rglob("*")):
        if path.is_symlink():rows.append((path.relative_to(root).as_posix(),"link",os.readlink(path)));continue
        if not path.is_file():continue
        with path.open("rb")as stream:sha=hashlib.file_digest(stream,"sha256").hexdigest()
        rows.append((path.relative_to(root).as_posix(),"x"if path.stat().st_mode&0o111 else"f",sha))
    return hashlib.sha256(json.dumps(rows).encode()).hexdigest()


def safe_member(member,root):
    name=Path(member.name)
    if name.is_absolute()or".."in name.parts or not(member.isfile()or member.isdir()or member.issym()):fail("unsafe archive member")
    if member.issym()and(Path(member.linkname).is_absolute()or".."in Path(member.linkname).parts):fail("unsafe archive link")
    return root/name


def sync_source(stream,root):
    """Mirror the streamed tree into root, rewriting only changed files so unchanged ones keep
    their mtimes and Cargo rebuilds only what changed; files absent from the stream are removed."""
    root.mkdir(parents=True,exist_ok=True);seen=set();changed=0
    with tarfile.open(fileobj=stream,mode="r|")as archive:
        for member in archive:
            target=safe_member(member,root);seen.add(target)
            if member.isdir():target.mkdir(parents=True,exist_ok=True);continue
            target.parent.mkdir(parents=True,exist_ok=True)
            if member.issym():
                if target.is_symlink()and os.readlink(target)==member.linkname:continue
                if target.exists()or target.is_symlink():shutil.rmtree(target)if target.is_dir()and not target.is_symlink()else target.unlink()
                os.symlink(member.linkname,target);changed+=1;continue
            body=archive.extractfile(member).read();mode=0o755 if member.mode&0o111 else 0o644
            if target.is_file()and not target.is_symlink()and target.read_bytes()==body:
                if target.stat().st_mode&0o777!=mode:target.chmod(mode)
                continue
            if target.is_symlink()or target.is_dir():shutil.rmtree(target)if target.is_dir()and not target.is_symlink()else target.unlink()
            temporary=target.with_name(target.name+".sidekick-new");temporary.write_bytes(body);temporary.chmod(mode);os.replace(temporary,target);changed+=1
    removed=0
    for path in sorted(root.rglob("*"),reverse=True):
        if path in seen:continue
        if path.is_dir()and not path.is_symlink():
            if not any(path.iterdir()):path.rmdir()
            continue
        path.unlink();removed+=1
    return {"changed":changed,"removed":removed,"sha256":tree_digest(root)}


def held(job):
    try:value=json.loads(LOCK.read_text())
    except (OSError,ValueError):return None
    return value if value.get("job_id")==job else None


def free_bytes():
    return shutil.disk_usage(STATE).free


def accepting():
    """The NUC-side switch; absent means on."""
    try:return json.loads(ACCEPTING.read_text()).get("accepting",True)is not False
    except (OSError,ValueError):return True


def code_sha256():
    return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()


def cmd_status(args):
    lock=None
    try:lock=json.loads(LOCK.read_text())
    except (OSError,ValueError):pass
    images=run(["docker","image","ls","--no-trunc","--format","{{.ID}}"]).stdout.split()
    print(json.dumps({"version":VERSION,"code_sha256":code_sha256(),"accepting":accepting(),"busy":lock,"free_bytes":free_bytes(),"cpus":os.cpu_count(),"images":images,
        "cargo_keys":sorted(p.name for p in CARGO.iterdir())if CARGO.is_dir()else[]}))


def cmd_begin(args):
    job,=args
    if not JOB.fullmatch(job):fail("job id")
    cfg=settings();STATE.mkdir(parents=True,exist_ok=True)
    with open(STATE/".lock","a")as guard:
        fcntl.flock(guard,fcntl.LOCK_EX)
        try:current=json.loads(LOCK.read_text())
        except (OSError,ValueError):current=None
        if not accepting():
            print(json.dumps({"decision":"disabled","reason":"switched off on the sidekick"}));return
        if current and current.get("job_id")!=job and time.time()-current.get("at",0)<cfg["stale_lock_seconds"]:
            print(json.dumps({"decision":"busy","job_id":current.get("job_id")}));return
        if free_bytes()<cfg["min_free_bytes"]:
            cmd_prune([])
            if free_bytes()<cfg["min_free_bytes"]:
                status(state="refusing",reason="disk below %dG free"%(cfg["min_free_bytes"]//2**30))
                print(json.dumps({"decision":"refused","reason":"disk_below_floor","free_bytes":free_bytes()}));return
        # A stale holder of another job: its transfers end before this job starts writing.
        if current and current.get("job_id")!=job:end_inflight(str(current.get("job_id")))
        kill_containers()
        write_json(LOCK,{"job_id":job,"at":time.time()})
    # Per-job outputs never carry over; the warm compile cache (target/) does.
    for name in ("artifacts","stable","test-artifacts.json","installers"):
        path=OUTPUT/name
        if path.is_dir():shutil.rmtree(path)
        elif path.exists():path.unlink()
    OUTPUT.mkdir(parents=True,exist_ok=True)
    shutil.rmtree(REPLAY,ignore_errors=True)
    status(state="running",job_id=job,stage="preparing",started_at=time.time())
    print(json.dumps({"decision":"accepted","cpus":os.cpu_count()}))


def cmd_end(args):
    job,result=args
    # Only the job holding the sidekick may free it or report its result.
    if held(job):
        LOCK.unlink();shutil.rmtree(INFLIGHT/job,ignore_errors=True)
        status(state="idle",last_job=job,last_result=result if result in {"passed","failed","fallback","cancelled"}else"ended")
    print("{}")


INFLIGHT=STATE/"inflight"


def process_start(pid):
    """A process's start time (clock ticks since boot), so a reused process id never matches a recorded one."""
    try:return (Path("/proc")/str(pid)/"stat").read_text().rsplit(")",1)[1].split()[19]
    except (OSError,IndexError):return None


def require(job):
    """The job must hold the sidekick. Checked under the hold lock (shared), which also records this process as
    in flight for the job, so a pre-emption (cancel) or a stale takeover (begin) ends it before the next holder
    starts: a transfer still writing source or crates can never overlap the next job's (K1, 12-20)."""
    if not JOB.fullmatch(job):fail("job does not hold the sidekick")
    STATE.mkdir(parents=True,exist_ok=True)
    with open(STATE/".lock","a")as guard:
        fcntl.flock(guard,fcntl.LOCK_SH)
        if not held(job):fail("job does not hold the sidekick")
        folder=INFLIGHT/job;folder.mkdir(parents=True,exist_ok=True)
        mark=folder/str(os.getpid());mark.write_text(process_start(os.getpid())or"")
    import atexit
    atexit.register(lambda:mark.unlink(missing_ok=True))


def descendants(pid):
    """Every process started under pid (children, grandchildren ...), from /proc."""
    found=[];todo=[pid]
    while todo:
        parent=todo.pop()
        for task in (Path("/proc")/str(parent)/"task").glob("*"):
            try:children=[int(c)for c in (task/"children").read_text().split()]
            except (OSError,ValueError):continue
            for child in children:
                if child not in found:found.append(child);todo.append(child)
    return found


def end_inflight(job,wait=10.0):
    """Kill every process recorded in flight for a job that no longer holds the sidekick, with every process it
    started (docker load, a phase's docker client: K10), and wait until they are gone (caller holds the hold lock
    exclusively). Returns how many recorded processes it ended."""
    folder=INFLIGHT/job;ended=[];victims=[]
    if not JOB.fullmatch(job)or not folder.is_dir():return 0
    for mark in folder.iterdir():
        if not mark.name.isdigit():continue
        pid=int(mark.name)
        if pid!=os.getpid()and process_start(pid)==mark.read_text().strip()and mark.read_text().strip():
            # Children first is not needed: SIGKILL stops each at once; collect the tree before the parent goes.
            tree=descendants(pid)
            for victim in[pid,*tree]:
                try:os.kill(victim,9);victims.append(victim)
                except ProcessLookupError:pass
            ended.append(pid)
        mark.unlink(missing_ok=True)
    deadline=time.monotonic()+wait
    while any(process_start(pid)is not None for pid in victims)and time.monotonic()<deadline:time.sleep(.05)
    shutil.rmtree(folder,ignore_errors=True)
    return len(ended)


def cmd_sync_source(args):
    job,=args;require(job)
    status(state="running",job_id=job,stage="receiving source",started_at=json.loads(LOCK.read_text())["at"])
    result=sync_source(sys.stdin.buffer,SOURCE/"v3")
    if not held(job):fail("job no longer holds the sidekick")
    print(json.dumps(result))


def cmd_sync_installer_source(args):
    job,=args;require(job)
    status(state="running",job_id=job,stage="receiving installer source",started_at=json.loads(LOCK.read_text())["at"])
    print(json.dumps(sync_source(sys.stdin.buffer,INSTALLER_SOURCE)))


def cmd_has_cargo(args):
    key,=args
    if not KEY.fullmatch(key):fail("cargo key")
    print(json.dumps({"present":(CARGO/key/"complete").is_file()}))
    if (CARGO/key).is_dir():os.utime(CARGO/key)


def cmd_put_cargo(args):
    job,key=args;require(job)
    if not KEY.fullmatch(key):fail("cargo key")
    temporary=CARGO/(key+".receiving");shutil.rmtree(temporary,ignore_errors=True);temporary.mkdir(parents=True)
    with tarfile.open(fileobj=sys.stdin.buffer,mode="r|")as archive:
        for member in archive:
            target=safe_member(member,temporary)
            if not member.name.startswith("registry"):fail("cargo archive outside registry")
            archive.extract(member,temporary,filter="data")
    (temporary/"complete").write_text(key)
    if not held(job):shutil.rmtree(temporary,ignore_errors=True);fail("job no longer holds the sidekick")
    shutil.rmtree(CARGO/key,ignore_errors=True);os.replace(temporary,CARGO/key)
    print(json.dumps({"stored":key}))


def cmd_load_image(args):
    job,image,*kind=args;require(job)
    if not IMAGE.fullmatch(image)or kind not in ([],["installer"]):fail("image id")
    loaded=subprocess.run(["docker","load"],stdin=sys.stdin.buffer,capture_output=True,text=True,timeout=1800)
    if loaded.returncode:fail("docker load failed: "+loaded.stderr)
    keep_image(image,INSTALLER_TAG if kind else TAG)
    print(json.dumps({"present":image_present(image)}))


def keep_image(image,tag=TAG):
    """An image saved by ID loads untagged, and Docker prunes untagged images as dangling; tag it
    and note its last use so cleanup keeps the most recent (two compiler images, one installer image)."""
    run(["docker","image","tag",image,tag+":"+image[7:19]])
    mark=STATE/"images"/image[7:19];mark.parent.mkdir(parents=True,exist_ok=True);mark.touch()


def image_present(image):
    found=run(["docker","image","inspect","--format","{{.Id}}",image])
    return found.returncode==0 and found.stdout.strip()==image


def kill_containers():
    names=run(["docker","ps","-aq","--filter","label="+LABEL]).stdout.split()
    if names:run(["docker","rm","-f",*names],timeout=120)


def cmd_run(args):
    """One phase container. stdin: {"argv": [...], "image": ID, "cargo_key": KEY or null, "incremental": "0"|"1",
    "output": "compile" (the warm target), "replay" (a per-job folder: retained tests never touch that target) or
    "ahead" (compile ahead's own warm release target)}."""
    job,phase,timeout=args;require(job)
    if phase not in PHASES or not timeout.isdigit():fail("phase")
    request=json.loads(sys.stdin.buffer.read(1024*1024))
    argv,image,key,incremental=request["argv"],request["image"],request.get("cargo_key"),request["incremental"]
    folder={"replay":REPLAY,"ahead":AHEAD}.get(request.get("output"),OUTPUT)
    if not(isinstance(argv,list)and argv and all(isinstance(a,str)for a in argv))or not IMAGE.fullmatch(image)or(key is not None and not KEY.fullmatch(key))or incremental not in {"0","1"}:fail("request")
    if not image_present(image):fail("compiler image missing",3)
    if phase=="installers":return run_installers(job,request,int(timeout))
    # The test step's own programs (name -> sha256), held beside the test executables.
    tools=request.get("tools")or{}
    if not isinstance(tools,dict)or not all(re.fullmatch(r"[a-z]{1,20}",n)and KEY.fullmatch(str(sha))for n,sha in tools.items()):fail("test tools")
    for sha in tools.values():
        held=BINARIES/sha
        if not held.is_file():fail("test tool not held: "+sha[:12],3)
        if hashlib.sha256(held.read_bytes()).hexdigest()!=sha:held.unlink();fail("test tool changed: "+sha[:12],3)
        os.utime(held)
    keep_image(image)
    if key is not None and not (CARGO/key/"complete").is_file():fail("cargo registry missing",3)
    cfg=settings();name="broker-sidekick-"+job.replace("-","")+"-"+phase+"-"+os.urandom(4).hex()
    status(state="running",job_id=job,stage=phase.replace("_"," "),started_at=json.loads(LOCK.read_text())["at"])
    (folder/"target").mkdir(parents=True,exist_ok=True)
    create=["docker","create","--ulimit","core=0",*(["--ulimit","nofile=4096:4096"]if phase=="test"else[]),"--name",name,"--label",LABEL+"="+job,"--cap-drop","ALL","--security-opt","no-new-privileges",
        "--pids-limit",str(pids_limit(cfg)),"--user","%d:%d"%(cfg["uid"],cfg["gid"]),"--network","none","--memory",str(cfg["memory_bytes"]),"--memory-swap",str(cfg["memory_bytes"]),
        "--mount","type=bind,src=%s,dst=/build%s"%(SOURCE/"v3",""if phase=="test"else",readonly"),
        "--mount","type=bind,src=%s,dst=/output"%folder,*(["--mount","type=bind,src=%s,dst=/output/cargo"%(CARGO/key)]if key else[]),
        *[part for name,sha in tools.items()for part in("--mount","type=bind,src=%s,dst=/usr/local/bin/%s,readonly"%(BINARIES/sha,name))],"-w","/build",
        "-e","CARGO_HOME=/output/cargo","-e","CARGO_TARGET_DIR=/output/target","-e","CARGO_BUILD_JOBS=%d"%cfg["cargo_build_jobs"],
        "-e","CARGO_INCREMENTAL="+incremental,"--env","RUSTFLAGS="+RUSTFLAGS,"-e","CARGO_PROFILE_DEV_DEBUG=0","-e","CARGO_PROFILE_TEST_DEBUG=0","-e","CARGO_PROFILE_RELEASE_DEBUG=0",
        *(["-e","RUST_MIN_STACK=33554432","--tmpfs","/tmp:rw,exec,nosuid,nodev,size=2g,mode=1777"]if phase=="test"else[]),
        image,*argv]
    created=run(create)
    if created.returncode:fail("container create failed: "+created.stderr)
    deadline=time.monotonic()+int(timeout);parent=os.getppid();pids=None
    try:
        logs=subprocess.Popen(["docker","start","-a",name],stdout=sys.stdout.buffer,stderr=subprocess.STDOUT)
        while logs.poll()is None:
            if phase=="test":pids=container_pids(name,pids)
            # The server ended the connection (job cancelled or timed out): stop at once.
            if os.getppid()!=parent or time.monotonic()>deadline:
                run(["docker","kill",name]);logs.wait(30);fail("phase stopped: "+("deadline"if time.monotonic()>deadline else"server disconnected"),124)
            time.sleep(0.5)
        code=int(run(["docker","inspect","--format","{{.State.ExitCode}}",name]).stdout.strip()or 1)
        # The cgroup is gone once the container exits, so the last values read while it ran are reported.
        if pids and pids.get("files"):
            sys.stdout.flush();print("sidekick container pids: limit hits %s, peak %s"%(pids.get("max","?"),pids.get("peak","?")),flush=True)
    finally:run(["docker","rm","-f",name],timeout=120)
    sys.stdout.flush();sys.exit(code)


def run_installers(job,request,timeout):
    """The installers phase (production releases: the stable build and the installers): the exported
    tree read-write (the bundlers write into it), its own caches, network on, every CPU and no memory
    cap unless production_build_jobs or production_memory_bytes is set (production releases are rare
    and get the whole sidekick), results in /output
    (OUTPUT/installers, fetched as installers/...)."""
    argv,image=request["argv"],request["image"]
    keep_image(image,INSTALLER_TAG)
    cfg=settings();name="broker-sidekick-"+job.replace("-","")+"-installers-"+os.urandom(4).hex()
    status(state="running",job_id=job,stage="installers",started_at=json.loads(LOCK.read_text())["at"])
    output=OUTPUT/"installers";output.mkdir(parents=True,exist_ok=True);INSTALLER_CACHE.mkdir(parents=True,exist_ok=True)
    if not INSTALLER_SOURCE.is_dir():fail("installer source missing",3)
    create=["docker","create","--ulimit","core=0","--name",name,"--label",LABEL+"="+job,"--cap-drop","ALL","--security-opt","no-new-privileges",
        "--pids-limit","4096","--user","%d:%d"%(cfg["uid"],cfg["gid"]),
        *(["--memory",str(cfg["production_memory_bytes"]),"--memory-swap",str(cfg["production_memory_bytes"])]if cfg["production_memory_bytes"]else[]),
        "--mount","type=bind,src=%s,dst=/src"%INSTALLER_SOURCE,"--mount","type=bind,src=%s,dst=/output"%output,
        "--mount","type=bind,src=%s,dst=/cache"%INSTALLER_CACHE,"-w","/src","--tmpfs","/tmp:rw,exec,nosuid,nodev,size=4g,mode=1777",
        "-e","HOME=/tmp","-e","CARGO_HOME=/cache/cargo-home","-e","CARGO_TARGET_DIR=/cache/target","-e","GRADLE_USER_HOME=/cache/gradle",
        "-e","CARGO_BUILD_JOBS=%d"%(cfg["production_build_jobs"]or os.cpu_count()),image,*argv]
    created=run(create)
    if created.returncode:fail("container create failed: "+created.stderr)
    deadline=time.monotonic()+timeout;parent=os.getppid();refreshed=0
    try:
        logs=subprocess.Popen(["docker","start","-a",name],stdout=sys.stdout.buffer,stderr=subprocess.STDOUT)
        while logs.poll()is None:
            # A long release holds the sidekick past the stale-lock age: keep its claim fresh.
            if time.monotonic()-refreshed>60:write_json(LOCK,{"job_id":job,"at":time.time()});refreshed=time.monotonic()
            if os.getppid()!=parent or time.monotonic()>deadline:
                run(["docker","kill",name]);logs.wait(30);fail("phase stopped: "+("deadline"if time.monotonic()>deadline else"server disconnected"),124)
            time.sleep(0.5)
        code=int(run(["docker","inspect","--format","{{.State.ExitCode}}",name]).stdout.strip()or 1)
    finally:run(["docker","rm","-f",name],timeout=120)
    sys.stdout.flush();sys.exit(code)


def ui_slot(count=1):
    """A free page test slot of `count`, held until this process ends: (its lock, its number, its source folder). Exit 4:
    all taken (or the disk is low), so the server runs these tests itself. A container left in this slot by a run that
    was killed is removed first."""
    STATE.mkdir(parents=True,exist_ok=True)
    for slot in range(count):
        guard=open(UI_LOCK if slot==0 else UI_LOCK.with_name("ui-%d.lock"%slot),"a")
        try:fcntl.flock(guard,fcntl.LOCK_EX|fcntl.LOCK_NB);break
        except BlockingIOError:guard.close()
    else:fail("page test slot busy",4)
    if not accepting():fail("switched off on the sidekick",4)
    if free_bytes()<settings()["min_free_bytes"]:fail("disk below the free space floor",4)
    names=run(["docker","ps","-aq","--filter","label=%s.slot=%d"%(UI_LABEL,slot)]).stdout.split()
    if names:run(["docker","rm","-f",*names],timeout=120)
    return guard,slot,UI_SOURCE if slot==0 else UI_SOURCE.with_name("source-%d"%slot)


def cmd_load_ui_image(args):
    image,=args
    if not IMAGE.fullmatch(image):fail("image id")
    guard,_,_=ui_slot(UI_SLOTS)
    loaded=subprocess.run(["docker","load"],stdin=sys.stdin.buffer,capture_output=True,text=True,timeout=1800)
    if loaded.returncode:fail("docker load failed: "+loaded.stderr)
    if image_present(image):keep_image(image,UI_TAG)
    print(json.dumps({"present":image_present(image)}));guard.close()


def ui_create(name,job,image,user,files,slot,source):
    """The server's page test container (release.ui_test_command), kept open so its traces can be read after the run."""
    return ["docker","create","--name",name,"--label",UI_LABEL+"="+job,"--label","%s.slot=%d"%(UI_LABEL,slot),"--cpu-shares","4096","--memory-swap","%dg"%files,
        "--network","none","--init","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--user",user,
        "--memory","%dg"%files,"--pids-limit",str(256*files),"--cpus",str(files),"--shm-size","%dm"%(256*files),
        "--tmpfs","/tmp:rw,size=%dm,mode=1777"%(512*files),"--env","HOME=/tmp","--env","NODE_PATH=/opt/ui-tests/node_modules",
        "--env","PLAYWRIGHT_MODULE=/opt/ui-tests/playwright-entry.cjs","--env","CHROMIUM_PATH=/opt/ui-tests/chromium",
        "--env","BROWSER_EXECUTABLE=/opt/ui-tests/chromium","--env","NODE_OPTIONS=--require=/candidate/.ui-trace.cjs",
        "--mount","type=bind,src=%s,dst=/candidate,readonly"%source,"--workdir","/candidate/v3","--entrypoint","sleep",image,"infinity"]


def ui_counters(name,root=Path("/sys/fs/cgroup")):
    """Processor seconds and out-of-memory kills of the still open container, from its cgroup; None when unreadable."""
    found=run(["docker","inspect","--format","{{.Id}}",name]).stdout.strip()
    for folder in(root/("system.slice/docker-%s.scope"%found),root/"docker"/found):
        try:
            values=[dict(line.split()for line in(folder/file).read_text().splitlines()if line.strip())for file in("cpu.stat","memory.events")]
            return {"cpu_seconds":round(int(values[0]["usage_usec"])/1000000,1),"oom":int(values[1]["oom_kill"])>0}
        except(OSError,ValueError,KeyError):continue
    return None


def cmd_ui(args):
    """One page test run, args JOB RUN TIMEOUT. stdin: a JSON line {"image", "user", "files_at_once", "arguments" (node's),
    "sha256" (of the tree), "slots" (runs at once, 1 when absent)}, then a tar of the UI trees. stdout: node's output. Exit 0 passed, 1 tests failed, 4 slot
    taken, anything else a fault of this machine. After a pass or failing tests, `ui-result RUN` has the traces."""
    job,name_part,timeout=args
    if not JOB.fullmatch(job)or not re.fullmatch(r"[a-f0-9]{32}",name_part)or not timeout.isdigit():fail("ui run")
    request=json.loads(sys.stdin.buffer.readline(1024*1024));slots=request.get("slots",1)
    if type(slots)is not int or not 1<=slots<=UI_SLOTS:fail("ui request")
    guard,slot,source=ui_slot(slots)
    image,user,files,arguments=(request.get(k)for k in("image","user","files_at_once","arguments"))
    if(not isinstance(image,str)or not IMAGE.fullmatch(image)or not isinstance(user,str)or not re.fullmatch(r"[1-9][0-9]{2,5}:[1-9][0-9]{2,5}",user)
       or type(files)is not int or not 1<=files<=8 or not isinstance(arguments,list)or not arguments
       or not all(isinstance(a,str)and UI_ARGUMENT.fullmatch(a)and(".."not in a.split("/")or a.startswith("--"))for a in arguments)):fail("ui request")
    if not image_present(image):fail("page test image missing",3)
    keep_image(image,UI_TAG)
    if sync_source(sys.stdin.buffer,source)["sha256"]!=request.get("sha256"):fail("page test tree differs from the server's",3)
    for folder in(source,*source.rglob("*")):
        if folder.is_dir()and not folder.is_symlink():folder.chmod(0o755)
    UI_RESULTS.mkdir(parents=True,exist_ok=True)
    for old in UI_RESULTS.iterdir():
        if time.time()-old.stat().st_mtime>3600:old.unlink(missing_ok=True)
    name="broker-sidekick-ui-"+name_part
    deadline=time.monotonic()+int(timeout);parent=os.getppid()
    try:
        created=run(ui_create(name,job,image,user,files,slot,source))
        if created.returncode or run(["docker","start",name]).returncode:fail("container start failed: "+created.stderr,3)
        tests=subprocess.Popen(["docker","exec",name,"node",*arguments],stdin=subprocess.DEVNULL,stdout=sys.stdout.buffer,stderr=subprocess.STDOUT)
        while tests.poll()is None:
            # The server ended the connection (job cancelled or timed out): stop at once.
            if os.getppid()!=parent or time.monotonic()>deadline:
                run(["docker","kill",name]);tests.wait(30);fail("page tests stopped: "+("deadline"if time.monotonic()>deadline else"server disconnected"),124)
            time.sleep(0.2)
        counters=ui_counters(name)
        if counters is None:fail("container counters unreadable",3)
        if counters["oom"]:fail("page tests ran out of memory",3)
        if tests.returncode not in(0,1):sys.exit(3)
        traces=run(["docker","exec",name,"node","-e",READ_UI_TRACES],timeout=30)
        write_json(UI_RESULTS/name_part,{"traces":traces.stdout if traces.returncode==0 else None,"cpu_seconds":counters["cpu_seconds"]})
        if tests.returncode:sys.exit(1)
    finally:run(["docker","rm","-f",name],timeout=120)
    guard.close()


def page_test_verb(verb):
    """An unexpected error ends a page test verb with 3 (a fault), never Python's 1, which means tests failed."""
    def checked(args):
        try:verb(args)
        except Exception as error:fail("%s: %s"%(type(error).__name__,error),3)
    return checked


def cmd_ui_result(args):
    name_part,=args
    if not re.fullmatch(r"[a-f0-9]{32}",name_part)or not(UI_RESULTS/name_part).is_file():fail("no such page test run",3)
    print((UI_RESULTS/name_part).read_text());(UI_RESULTS/name_part).unlink()


def output_path(relative):
    path=Path(relative)
    if path.is_absolute()or".."in path.parts or not relative or not re.fullmatch(r"[A-Za-z0-9_./+-]+",relative):fail("path")
    full=OUTPUT/path
    if full.is_symlink()or not full.is_file():fail("missing output: "+relative)
    return full


def cmd_fetch(args):
    """stdout: tar of the named output files (stdin: JSON list of paths relative to /output)."""
    job,=args;require(job)
    names=json.loads(sys.stdin.buffer.read(4*1024*1024))
    if not isinstance(names,list)or len(names)>4096:fail("names")
    with tarfile.open(fileobj=sys.stdout.buffer,mode="w|")as archive:
        for name in names:archive.add(output_path(name),arcname=name,recursive=False)


def cmd_stage(args):
    """Copy test executables to the paths the suite script names; return their sha256 for the server to compare."""
    job,=args;require(job)
    pairs=json.loads(sys.stdin.buffer.read(4*1024*1024));hashes={}
    for source,destination in pairs:
        if not re.fullmatch(r"(tests|test-support/debug)/[A-Za-z0-9_-]+",destination):fail("stage destination")
        origin=output_path(source);target=OUTPUT/"artifacts"/destination
        target.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(origin,target);target.chmod(0o555)
        with target.open("rb")as stream:hashes[destination]=hashlib.file_digest(stream,"sha256").hexdigest()
        store(target,hashes[destination])
    print(json.dumps(hashes))


def store(path,sha):
    BINARIES.mkdir(parents=True,exist_ok=True);kept=BINARIES/sha
    if not kept.exists():
        replace_with(kept,lambda temporary:(shutil.copyfile(path,temporary),temporary.chmod(0o555)))
    os.utime(kept)


def cmd_have(args):
    """stdin: JSON list of sha256; stdout: the ones this sidekick does not hold."""
    shas=json.loads(sys.stdin.buffer.read(1024*1024))
    if not isinstance(shas,list)or not all(isinstance(x,str)and re.fullmatch(r"[a-f0-9]{64}",x)for x in shas):fail("shas")
    print(json.dumps([x for x in shas if not (BINARIES/x).is_file()]))


def cmd_put_binaries(args):
    """stdin: tar of files named by their sha256; each is checked before it is kept."""
    job,=args;require(job);BINARIES.mkdir(parents=True,exist_ok=True);kept=[]
    with tarfile.open(fileobj=sys.stdin.buffer,mode="r|")as archive:
        for member in archive:
            if not member.isfile()or not re.fullmatch(r"[a-f0-9]{64}",member.name):fail("binary archive member")
            body=archive.extractfile(member).read()
            if hashlib.sha256(body).hexdigest()!=member.name:fail("binary content does not match its sha256")
            replace_with(BINARIES/member.name,lambda temporary:(temporary.write_bytes(body),temporary.chmod(0o555)));kept.append(member.name)
    print(json.dumps({"stored":len(kept)}))


def cmd_stage_replay(args):
    """stdin: [[sha256, destination], ...]; places stored executables in the job's replay folder
    (artifacts/tests/<name> or target/debug/<helper program>) and returns each one's sha256 as read back."""
    job,=args;require(job)
    pairs=json.loads(sys.stdin.buffer.read(4*1024*1024));hashes={}
    for sha,destination in pairs:
        if not re.fullmatch(r"[a-f0-9]{64}",sha)or not re.fullmatch(r"(artifacts/tests|target/debug)/[A-Za-z0-9_-]+",destination):fail("replay stage")
        origin=BINARIES/sha
        if not origin.is_file():fail("binary not held: "+sha[:12],3)
        target=REPLAY/destination;target.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(origin,target);target.chmod(0o555)
        with target.open("rb")as stream:hashes[destination]=hashlib.file_digest(stream,"sha256").hexdigest()
        os.utime(origin)
    print(json.dumps(hashes))


def cmd_cancel(args):
    """Free a job's hold at once (pre-emption or the job's own stop): under the hold lock, end its in-flight
    transfers and containers, then remove the hold; nothing of that job writes afterwards."""
    job,=args;ended=0
    if JOB.fullmatch(job):
        STATE.mkdir(parents=True,exist_ok=True)
        with open(STATE/".lock","a")as guard:
            fcntl.flock(guard,fcntl.LOCK_EX)
            if held(job):
                ended=end_inflight(job);kill_containers();LOCK.unlink(missing_ok=True)
                status(state="idle",last_job=job,last_result="cancelled")
    print(json.dumps({"ended_transfers":ended}))


def size(path):
    """Bytes of the files under path; one that a compiler deletes meanwhile counts 0 (#614: a job may start during the walk)."""
    total=0
    for p in path.rglob("*")if path.is_dir()else():
        try:total+=p.lstat().st_size if p.is_file()and not p.is_symlink()else 0
        except FileNotFoundError:continue
    return total


def cmd_prune(args):
    """Timer cleanup: never while a job holds the sidekick. Removes the compile cache when over its cap,
    old crate stores, stopped sidekick containers and unused images; records what it freed."""
    cfg=settings()
    try:current=json.loads(LOCK.read_text())
    except (OSError,ValueError):current=None
    if current and time.time()-current.get("at",0)<cfg["stale_lock_seconds"]:return
    before=free_bytes();removed=[]
    kill_containers()
    if size(OUTPUT/"target")>cfg["target_max_bytes"]:shutil.rmtree(OUTPUT/"target");removed.append("target")
    if size(AHEAD/"target")>cfg["target_max_bytes"]:shutil.rmtree(AHEAD/"target");removed.append("ahead-target")
    if size(INSTALLER_CACHE)>cfg["installer_cache_max_bytes"]:shutil.rmtree(INSTALLER_CACHE);removed.append("installer-cache")
    if BINARIES.is_dir():
        held=sorted((p for p in BINARIES.iterdir()if p.is_file()),key=lambda p:p.stat().st_mtime)
        total=sum(p.stat().st_size for p in held)
        while held and total>cfg["binaries_max_bytes"]:
            oldest=held.pop(0);total-=oldest.stat().st_size;oldest.unlink()
            removed.append("binary:"+oldest.name[:12])
    if CARGO.is_dir():
        stores=sorted((p for p in CARGO.iterdir()if p.is_dir()),key=lambda p:p.stat().st_mtime,reverse=True)
        for store in stores[cfg["cargo_keep"]:]:shutil.rmtree(store);removed.append("cargo:"+store.name[:12])
    # Keep the two most recently used compiler images (current and previous recipe); drop older ones.
    tags=run(["docker","image","ls",TAG,"--format","{{.Tag}}"]).stdout.split()
    used=sorted(tags,key=lambda tag:(STATE/"images"/tag).stat().st_mtime if (STATE/"images"/tag).exists()else 0,reverse=True)
    for tag in used[2:]:
        if run(["docker","image","rm",TAG+":"+tag]).returncode==0:removed.append("image:"+tag)
    tags=run(["docker","image","ls",INSTALLER_TAG,"--format","{{.Tag}}"]).stdout.split()
    used=sorted(tags,key=lambda tag:(STATE/"images"/tag).stat().st_mtime if (STATE/"images"/tag).exists()else 0,reverse=True)
    for tag in used[1:]:
        if run(["docker","image","rm",INSTALLER_TAG+":"+tag]).returncode==0:removed.append("installer-image:"+tag)
    tags=run(["docker","image","ls",UI_TAG,"--format","{{.Tag}}"]).stdout.split()
    used=sorted(tags,key=lambda tag:(STATE/"images"/tag).stat().st_mtime if (STATE/"images"/tag).exists()else 0,reverse=True)
    for tag in used[1:]:
        if run(["docker","image","rm",UI_TAG+":"+tag]).returncode==0:removed.append("ui-image:"+tag)
    run(["docker","image","prune","-f"],timeout=300)
    freed=max(0,free_bytes()-before)
    if removed or not PRUNE.exists():write_json(PRUNE,{"at":time.time(),"freed_bytes":freed,"removed":removed})
    if not args:return
    print(json.dumps({"freed_bytes":freed,"removed":removed}))


VERBS={"status":cmd_status,"begin":cmd_begin,"end":cmd_end,"sync-source":cmd_sync_source,"sync-installer-source":cmd_sync_installer_source,"has-cargo":cmd_has_cargo,
    "put-cargo":cmd_put_cargo,"have":cmd_have,"put-binaries":cmd_put_binaries,"stage-replay":cmd_stage_replay,"load-image":cmd_load_image,"run":cmd_run,"fetch":cmd_fetch,"stage":cmd_stage,"cancel":cmd_cancel,
    "load-ui-image":page_test_verb(cmd_load_ui_image),"ui":page_test_verb(cmd_ui),"ui-result":page_test_verb(cmd_ui_result)}


def main():
    if sys.argv[1:]==["prune"]:cmd_prune(["timer"]);return
    if sys.argv[1:]!=["serve"]:fail("usage: sidekick.py serve|prune")
    words=os.environ.get("SSH_ORIGINAL_COMMAND","").split()
    if not words or words[0]not in VERBS or len(words)>4:fail("unknown verb")
    VERBS[words[0]](words[1:])


if __name__=="__main__":main()
