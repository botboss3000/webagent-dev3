"""Attributable compilation/testing and artifact-fed packaging in the pinned toolchain."""
import ast,base64,concurrent.futures,contextlib,ctypes,difflib,fcntl,gzip,hashlib,io,json,os,posixpath,re,shlex,shutil,stat,subprocess,sys,tarfile,tempfile,threading,time,types,uuid,tomllib
from pathlib import Path
import importlib.util
# The broker's one credential-masking function (board_host.mask_credentials), applied to each piece of a cut log.
_mask_spec=importlib.util.spec_from_file_location("v3_board_masking_executor",Path(__file__).with_name("board_host.py"))
_masking=importlib.util.module_from_spec(_mask_spec);_mask_spec.loader.exec_module(_masking)
# core: the release compile_test core-features check (no administrator, no local worker), so a check catches
# unguarded optional-crate uses before the release does (#264).
# The Cargo profile of a fast release: the app's own code unoptimised, libraries at the dev profile's level, no debug
# checks (the live app never runs with them). Given on the command line, so the app's Cargo.toml needs no change; its own
# name gives it its own target/light folder, apart from the test build's target/debug.
LIGHT_PROFILE_ARGS=("--profile","light","--config",'profile.light.inherits="dev"',"--config","profile.light.debug-assertions=false",
                    "--config","profile.light.overflow-checks=false")
FEATURE_PROFILES={"default":(),"live":("--no-default-features","--features","live-context"),
                  "core":("-p","webagent-v3","--bin","webagent-v3","--no-default-features","--features","linked-context,stable-abilities"),
                  # stable: what `rebuild --mode stable` compiles (live_recipe(stable=True): ability crates linked, no
                  # dev-boundaries), type-checked in the dev profile, so without its optimization and thin LTO.
                  "stable":("--workspace","--no-default-features","--features","webagent-v3/live-context,webagent-v3/stable-abilities"),
                  # light: the live app as a fast release builds it (live_recipe(light=True), README "Fast releases"). It
                  # times and proves that build; it is no release evidence.
                  "light":("--workspace",*LIGHT_PROFILE_ARGS,"--no-default-features","--features","webagent-v3/live-context,webagent-v3/dev-boundaries")}
BUILD_PROFILES=("light",)  # profiles that generate the programs; the others only type-check
def check_profile(value=None):
    """Only fixed feature sets may select a compiler recipe; arbitrary Cargo arguments are forbidden."""
    if value is None:return "default"
    if not isinstance(value,str)or value not in FEATURE_PROFILES:raise ValueError("Unsupported compile-check feature profile")
    return value

LINT_TASKS={"fmt","clippy","crate"}
def crate_packages(application,paths,unowned=None):
    """The Cargo package owning each changed Rust file: the nearest manifest above it with a package name.

    A package under the workspace's exclude list is refused up front with a named next step;
    files no package owns are appended to `unowned` when given, so the check can name what it skipped."""
    root_manifest=application/"Cargo.toml"
    excluded=[]
    if root_manifest.is_file():
        try:excluded=tomllib.loads(root_manifest.read_text()).get("workspace",{}).get("exclude",[])or[]
        except (OSError,ValueError,tomllib.TOMLDecodeError):excluded=[]
    names=[]
    for path in paths:
        folder=(application/path).parent
        while folder!=application.parent:
            manifest=folder/"Cargo.toml"
            name=tomllib.loads(manifest.read_text()).get("package",{}).get("name")if manifest.is_file()else None
            if name:
                try:relative=folder.relative_to(application).as_posix()
                except ValueError:relative=""
                # #417: an ability with its own Cargo workspace is no workspace member; name the check that builds it.
                # Its native/, tools/ and tests/ files are compiled into the engine instead (host.py
                # build_ability_artifacts skips them), so those keep the advice below.
                inside=Path(path).relative_to(relative).parts[:1]if relative and str(path).startswith(relative+"/")else()
                if relative and (folder/"plugin.json").is_file() and inside in (("native",),("tools",),("tests",)):
                    raise ValueError(relative+"/"+inside[0]+" is compiled into the engine, not the ability's own build: use check=check and check=test")
                if relative and (folder/"plugin.json").is_file():
                    raise ValueError(relative+" is an ability with its own Cargo workspace (package "+name+"): use check=plugin to compile and test it")
                if relative and any(relative==item.rstrip("/")or relative.startswith(item.rstrip("/")+"/")for item in excluded if isinstance(item,str)):
                    raise ValueError(relative+" is outside the workspace; use check=check and check=test")
                if name not in names:names.append(name)
                break
            folder=folder.parent
        else:
            if unowned is not None:unowned.append(path)
    return names
ENGINE_PACKAGE="webagent-engine"
def reaches_package(application,names,target):
    """Whether a package named here depends on target, directly or through others, by the workspace's path dependencies."""
    found={}
    for manifest in [application/"Cargo.toml",*(p for top in("crates","src","abilities")for p in(application/top).rglob("Cargo.toml"))]:
        try:value=tomllib.loads(manifest.read_text())
        except (OSError,ValueError):continue
        tables=[value,*(t for t in value.get("target",{}).values()if isinstance(t,dict))]
        found[value.get("package",{}).get("name")]={spec.get("package",key)if isinstance(spec,dict)else key
            for table in tables for kind in("dependencies","dev-dependencies")for key,spec in table.get(kind,{}).items()}
    seen=set();todo=list(names)
    while todo:
        name=todo.pop()
        if name==target:return True
        if name not in seen:seen.add(name);todo+=found.get(name,())
    return False
def test_summary(output,limit=10):
    """One closing line for a test check: run, passed and failed counts and the tests that ran.

    Notices keep only the end of the log, so this line is what shows a filtered test passed."""
    rows=re.findall(r"^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)\s*$",output,re.M)
    ran=[(name,result)for name,result in rows if result!="ignored"]
    passed=sum(result=="ok"for _,result in ran);count=len(ran)
    names=[name for name,_ in ran]
    # A test that prints (eprintln, or a panic in its own thread) puts that text between its name and its "ok", so its
    # line is not read above (#572, #621). libtest's own totals count it; its name is the line without a verdict.
    totals=re.findall(r"^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; \d+ ignored; \d+ measured; \d+ filtered out",output,re.M)
    if sum(int(a)+int(b)for a,b in totals)>count:
        passed=sum(int(a)for a,_ in totals);count=sum(int(a)+int(b)for a,b in totals)
        names+=[name for name in re.findall(r"^test (\S+)(?: - should panic)? \.\.\. (?!(?:ok|FAILED)\s*$|ignored)",output,re.M)if name not in names]
    if not count:return "Tests: 0 run; the filter matched no test.\n"
    shown=", ".join(names[:limit])+(" (+%d more)"%(len(names)-limit)if len(names)>limit else"")
    return "Tests: %d run, %d passed, %d failed: %s\n"%(count,passed,count-passed,shown)
def check_argv(task,profile=None):
    """Preserve default check/test commands and expose live compilation as a standalone check.

    A default or live compile check also type-checks test targets (--tests, about +55 s on the server): test code that
    does not compile fails the release anyway, and such a check is what admits a release to the lighter merge route
    (FIRST MERGE 1148968f, 12-20: a compile check passed while a #[cfg(test)] module did not compile). The core check
    stays the release's own core-features command."""
    selected=check_profile(profile)
    if task not in {"check","test"}or(selected!="default"and task!="check"):
        raise ValueError("Feature profiles apply only to compile checks")
    if task=="test":return["cargo","test","--locked","--offline","--no-run"]
    if selected in BUILD_PROFILES:return["cargo","build","--locked","--offline",*FEATURE_PROFILES[selected]]
    return["cargo","check","--locked","--offline",*(["--tests"]if selected in CHECK_TESTS_PROFILES else[]),*FEATURE_PROFILES[selected]]
CHECK_TESTS_PROFILES=("default","live")  # compile checks that build test targets; their checks record tests_compiled

COMBINED_PARTS_LIMIT=16
COMPILE_PARTS=tuple("compile:"+profile for profile in FEATURE_PROFILES if profile not in BUILD_PROFILES)
PARTS_TEXT=", ".join(("dependencies",*COMPILE_PARTS))+" or test:<filter>"
COMBINED_COVERED="compile:default covered by the combined check's whole-workspace test build"
def check_parts(value):
    """A combined check's parts (README "Combined checks"): dependencies, compile:<profile> and test:<filter>
    (a bounded filter as check=test takes it), 1-16, each once, in the caller's order. An unfiltered suite stays its own
    check=test: release-grade evidence, run the way a release runs it."""
    if not isinstance(value,list)or not 1<=len(value)<=COMBINED_PARTS_LIMIT or not all(isinstance(part,str)for part in value):
        raise ValueError("parts is a list of 1-16 parts: "+PARTS_TEXT)
    seen=[]
    for part in value:
        kind,_,arg=part.partition(":")
        if part in("dependencies",*COMPILE_PARTS):pass
        elif kind=="test"and arg:test_filter(arg)
        else:raise ValueError("Unknown check part "+part[:80]+": parts are "+PARTS_TEXT)
        if part in seen:raise ValueError("Check part listed twice: "+part[:80])
        seen.append(part)
    return seen
def test_build_covers_default(argv):
    """Whether one test build type-checks every target a default compile check does: only the whole-workspace,
    default-features `cargo test --no-run` (the same targets as `cargo check --tests`), never one narrowed by package,
    feature or target. A narrowed build leaves compile:default to its own check_argv command."""
    return list(argv)==check_argv("test")

RUST="rust:1.99-bookworm@sha256:e9da6f6c3ed5095fd5d33bf7cdf309830a178a8147888f1b2f76d5769bd9306c"
# Native ability plugins never compile incrementally: their receipts keep the shared recipe,
# and their cache key does not include it, so it must not change with dev-only settings.
PLUGIN_COMPILER_RECIPE=RUST+":jobs3:debug0:mold1.10.1:complete-tests-v8"
# incremental-dev-v1: dev engine compiles run CARGO_INCREMENTAL=1 (stable and every shared or
# component build stay 0). Bumping it once invalidates the old non-incremental caches and seeds.
COMPILER_RECIPE=PLUGIN_COMPILER_RECIPE+":incremental-dev-v1"
RUSTFLAGS="-C debuginfo=0 -C link-arg=-fuse-ld=mold"
# Rust test harness threads need explicit stack headroom: an overflow aborts the
# whole binary (853 tests) and costs a retry, while the extra stack is virtual.
TEST_STACK_BYTES=32*1024*1024
LIGHT_STACK_ENV="ENV RUST_MIN_STACK="+str(TEST_STACK_BYTES)
# Files one test process may hold open: the app's suite runs in one process and held 775 to 872 at the default 1024 (12-24).
TEST_OPEN_FILES=4096
# Suite and retained-binary replays run the whole workspace harness; parallel
# test threads must stay a pinned recipe value so test_proof stays deterministic.
# How a check that found no verified offline downloads begins its error; the broker rewrites it.
DEPENDENCY_MISS="Offline dependency cache miss"
def retry_first_tests(job):
    """The Rust tests the previous failed release of this task failed (job["retry_failed_first"], set by the broker),
    as cargo test paths, bounded: a retry runs them first (suite_script)."""
    names=(job.get("retry_failed_first")or{}).get("rust")or[]
    return [name for name in names if isinstance(name,str)and re.fullmatch(r"[A-Za-z0-9_:]{1,200}",name)][:20]
def always_tests(job):
    """Parts of the test names a release that goes live before its last tests runs first and never goes live without
    (job["tests_ahead"], set by the broker); none for any release that waits for the whole suite."""
    return list((job.get("tests_ahead")or{}).get("always_tests")or[])
class SuiteWatch:
    """What a running suite has shown so far, read from its output (README "Live before the last tests"). Anything not
    seen counts as not passed, so a run nobody could follow never lets a release go ahead of it."""
    def __init__(self):
        self.started=None;self.needed=None;self.passed=set();self.failed=[];self.important=0;self.core=False;self.ended=False;self.pending=b""
    def feed(self,data):
        if self.started is None:self.started=time.monotonic()
        *lines,self.pending=(self.pending+data).split(b"\n")
        self.pending=self.pending[-65536:]
        for line in lines:self.line(line.decode("utf-8","replace").rstrip("\r"))
    def line(self,text):
        if text.startswith(SUITE_MARK):self.passed.add(text[len(SUITE_MARK):]);return
        first=re.match(re.escape(LANE_MARK)+r"result: ok\. (\d+) passed",text)
        if first:self.important=self.important or int(first[1]);return
        failed=re.match(re.escape(LANE_MARK)+r"failed (.+)$|test (.+) \.\.\. FAILED$",text)
        if failed:self.failed.append(failed[1]or failed[2])
    def possible(self):
        """Whether waiting longer may still let the release go ahead."""
        return not self.failed and not self.ended
    def ready(self,seconds):
        """No failure, the important tests and every other test program passed, and the suite ran this long."""
        return bool(self.possible()and self.important and self.core and self.needed is not None and self.needed<=self.passed
            and self.started is not None and time.monotonic()-self.started>=seconds)
def fetch_allowed(job):
    """A check whose caller may run the locked download step (the local operator, enforced resources: the broker sets
    dependency_fetch_allowed) runs it on a cache miss and continues; any other check stops with DEPENDENCY_MISS."""
    return job.get("dependency_fetch_allowed")is True
# Single named tests (focused checks) keep one thread: parallelism is meaningless
# there. Evidence: identical pass/fail/ignored counts at 1 vs 4 threads.
# Sized for the 6-core/12-thread host (2026-11-01) with a 10-CPU budget. On the
# earlier 3-CPU slice, eight threads starved wall-clock leases and timeouts
# (2026-10-28: 15+ different flaky tests); lower these again on a smaller host.
TEST_THREADS=8
CARGO_BUILD_JOBS="10"
SIDEKICK_PROTOCOL=8  # sidekick.py VERSION this broker requires
SUITE_MARK="@@sidekick-step-passed "
# What the suite's lane reports before its output is printed whole at the end (sidekick_suite_argv, SuiteWatch).
LANE_MARK="@@suite-lane "
# Suite lanes (B2): the top-level package's test executable alone takes about 145 s of a 222 s suite and is not
# CPU-bound (147 s on the server beside a full release compile). It runs in its own lane from the start with the
# usual test_threads, while the doctests and every other executable (about 31 s of tests plus 46 s of doctest
# passes) run one after another beside it with suite_side_threads (0 runs the suite in one lane, as before).
# Its step is the script's last, so the pass markers and the one-rerun rule keep naming the right executable.
SUITE_LANE_STEMS=("webagent_v3",)
# Files every package is built from: a change to one can affect any test (affected_tests).
SHARED_BUILD_FILES=("Cargo.toml","Cargo.lock","build.rs","Dockerfile","rust-toolchain","rust-toolchain.toml",".cargo/")
SUITE_SIDE_THREADS=3
# Test-skip shadow mode (README "Test-skip shadow mode"): the suite records, per test executable, which
# workspace files it opened, checked or listed, with this LD_PRELOAD shim compiled in the test container (the
# compiler image has gcc but no strace, and adding strace would change its ID and every compile key). The
# broker then records what a narrower pass key would have skipped; nothing is skipped by it.
TRACE_SHIM=r"""/* Test file-access trace (test-skip shadow): records workspace paths a test opens, checks or lists.
   Loaded with LD_PRELOAD into each test executable; writes "<kind> <path>" lines to $WT_LOG.
   r = opened, s = stat/access (existence), d = listed. Only paths under $WT_ROOT (default /build) are kept. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>
static int wt_fd=-1;static char wt_root[PATH_MAX]="/build";static size_t wt_len=6;
__attribute__((constructor)) static void wt_init(void){const char*r=getenv("WT_ROOT");if(r&&*r&&strlen(r)<sizeof wt_root){strcpy(wt_root,r);wt_len=strlen(r);}
 const char*p=getenv("WT_LOG");if(p&&*p)wt_fd=(int)syscall(SYS_openat,AT_FDCWD,p,O_WRONLY|O_APPEND|O_CREAT|O_CLOEXEC,0600);}
/* Each distinct line is written once per process (a lock-free set of 64-bit FNV-1a hashes): tests that open or
   poll the same file thousands of times otherwise wrote it thousands of times (proof run aba506b0: +26-34 s). */
#define WT_SLOTS 65536
static unsigned long long wt_seen[WT_SLOTS];
static int wt_first(const char*line,int n){
 unsigned long long h=1469598103934665603ULL;for(int k=0;k<n;k++)h=(h^(unsigned char)line[k])*1099511628211ULL;
 if(!h)h=1;
 unsigned long i=(unsigned long)(h&(WT_SLOTS-1));
 for(int probe=0;probe<64;probe++,i=(i+1)&(WT_SLOTS-1)){
  unsigned long long seen=__atomic_load_n(&wt_seen[i],__ATOMIC_RELAXED);
  if(seen==h)return 0;
  if(!seen){unsigned long long empty=0;if(__atomic_compare_exchange_n(&wt_seen[i],&empty,h,0,__ATOMIC_RELAXED,__ATOMIC_RELAXED))return 1;if(empty==h)return 0;}}
 return 1;}
static int wt_inside(const char*p){return strncmp(p,wt_root,wt_len)==0&&(p[wt_len]==0||p[wt_len]=='/');}
static void wt_note(char kind,int dirfd,const char*path){
 if(wt_fd<0||!path||!*path)return;
 int saved=errno;char line[2*PATH_MAX+8];int n=-1;
 if(path[0]=='/'){if(wt_inside(path))n=snprintf(line,sizeof line,"%c %s\n",kind,path);}
 else{char base[PATH_MAX];ssize_t m=-1;
  if(dirfd==AT_FDCWD){if(getcwd(base,sizeof base))m=(ssize_t)strlen(base);}
  else{char link[64];snprintf(link,sizeof link,"/proc/self/fd/%d",dirfd);m=readlink(link,base,sizeof base-1);if(m>=0)base[m]=0;}
  if(m>=0&&wt_inside(base))n=snprintf(line,sizeof line,"%c %s/%s\n",kind,base,path);}
 if(n>0&&n<(int)sizeof line&&wt_first(line,n)){ssize_t w=write(wt_fd,line,(size_t)n);(void)w;}
 errno=saved;}
#define REAL(f) static __typeof__(f)*real=NULL;if(!real)real=(__typeof__(f)*)dlsym(RTLD_NEXT,#f)
static mode_t wt_mode(int flags,va_list a){return (flags&(O_CREAT|O_TMPFILE))?(mode_t)va_arg(a,int):0;}
int open(const char*p,int f,...){va_list a;va_start(a,f);mode_t m=wt_mode(f,a);va_end(a);REAL(open);int r=real(p,f,m);wt_note('r',AT_FDCWD,p);return r;}
int open64(const char*p,int f,...){va_list a;va_start(a,f);mode_t m=wt_mode(f,a);va_end(a);REAL(open64);int r=real(p,f,m);wt_note('r',AT_FDCWD,p);return r;}
int openat(int d,const char*p,int f,...){va_list a;va_start(a,f);mode_t m=wt_mode(f,a);va_end(a);REAL(openat);int r=real(d,p,f,m);wt_note('r',d,p);return r;}
int openat64(int d,const char*p,int f,...){va_list a;va_start(a,f);mode_t m=wt_mode(f,a);va_end(a);REAL(openat64);int r=real(d,p,f,m);wt_note('r',d,p);return r;}
int __open_2(const char*p,int f){REAL(__open_2);int r=real(p,f);wt_note('r',AT_FDCWD,p);return r;}
int __open64_2(const char*p,int f){REAL(__open64_2);int r=real(p,f);wt_note('r',AT_FDCWD,p);return r;}
int __openat_2(int d,const char*p,int f){REAL(__openat_2);int r=real(d,p,f);wt_note('r',d,p);return r;}
int __openat64_2(int d,const char*p,int f){REAL(__openat64_2);int r=real(d,p,f);wt_note('r',d,p);return r;}
FILE*fopen(const char*p,const char*m){REAL(fopen);FILE*r=real(p,m);wt_note('r',AT_FDCWD,p);return r;}
FILE*fopen64(const char*p,const char*m){REAL(fopen64);FILE*r=real(p,m);wt_note('r',AT_FDCWD,p);return r;}
DIR*opendir(const char*p){REAL(opendir);DIR*r=real(p);wt_note('d',AT_FDCWD,p);return r;}
int statx(int d,const char*p,int f,unsigned int m,struct statx*b){REAL(statx);int r=real(d,p,f,m,b);wt_note('s',d,p);return r;}
int stat(const char*p,struct stat*b){REAL(stat);int r=real(p,b);wt_note('s',AT_FDCWD,p);return r;}
int lstat(const char*p,struct stat*b){REAL(lstat);int r=real(p,b);wt_note('s',AT_FDCWD,p);return r;}
int stat64(const char*p,struct stat64*b){REAL(stat64);int r=real(p,b);wt_note('s',AT_FDCWD,p);return r;}
int lstat64(const char*p,struct stat64*b){REAL(lstat64);int r=real(p,b);wt_note('s',AT_FDCWD,p);return r;}
int fstatat(int d,const char*p,struct stat*b,int f){REAL(fstatat);int r=real(d,p,b,f);wt_note('s',d,p);return r;}
int fstatat64(int d,const char*p,struct stat64*b,int f){REAL(fstatat64);int r=real(d,p,b,f);wt_note('s',d,p);return r;}
int access(const char*p,int m){REAL(access);int r=real(p,m);wt_note('s',AT_FDCWD,p);return r;}
int faccessat(int d,const char*p,int m,int f){REAL(faccessat);int r=real(d,p,m,f);wt_note('s',d,p);return r;}"""
SHADOW_INDEX_KEEP=2000
# The narrow key's test-environment version, in place of the executor's own hash (which changes at every broker
# install). Raise it with any change to how a test executable runs: container flags, mounts, tmpfs, stack,
# environment, the trace shim or the suite script.
SHADOW_ENV_VERSION=2
SHADOW_TRACE_BYTES=256*1024*1024
# The Core tier (desktop and phone installers, crates/app-shell/package.py) builds the root without the
# Administrator pack or the local worker. Checking it in every Rust release keeps those feature gates from
# breaking unseen; the log line gives its cost.
CORE_CHECK="started=$(date +%s)\ncargo check --locked --offline -p webagent-v3 --bin webagent-v3 --no-default-features --features linked-context,stable-abilities\necho \"Core features check: $(( $(date +%s) - started )) s\""
COMPILE_TEST_ARGV=["sh","-c","set -e\ncargo test --workspace --locked --offline --no-run --message-format=json-render-diagnostics > /output/test-artifacts.json\ncargo build --workspace --exclude webagent-v3 --locked --offline --bins --message-format=json-render-diagnostics >> /output/test-artifacts.json\n"+CORE_CHECK]
# A dev build_deploy runs the core-features check as its own phase beside the suite instead of at the end of
# its test compile (same command and target; a failure still fails the release before deployment). Stable
# releases keep COMPILE_TEST_ARGV. The recipe names that phase so the stage table leaves it out of "compile tests".
DEV_COMPILE_TEST_ARGV=["sh","-c",COMPILE_TEST_ARGV[2].removesuffix("\n"+CORE_CHECK)]
CORE_CHECK_ARGV=["sh","-c","set -e\n"+CORE_CHECK]
CORE_CHECK_RECIPE="engine:rust1.90:compile_test:core-v1"
# A full check=test is release-grade evidence (finish --if-checked, merged releases): it tests as a release tests
# (the test compile, the suite in lanes at the release's thread counts, the one re-run), on the sidekick when it
# is free, and compiles the two builds the release adds - the linked live build (this check) and the Core tier
# (CORE_CHECK) - beside the suite, compile-only. Its time budget replaces the 600 s check cap.
LIVE_CHECK_ARGV=["cargo","check","--locked","--offline",*FEATURE_PROFILES["live"]]
LIVE_CHECK_RECIPE="engine:rust1.90:check:live-context-v1"
# A check waits this long at most for another check to free the sidekick; then it runs on this server.
SIDEKICK_CHECK_WAIT_SECONDS=600
# A release's cancel of a lower-priority job holding the sidekick must complete within this; then it tests here.
SIDEKICK_PREEMPT_SECONDS=60
def with_timings(argv,name):
    """An sh -c compile recipe with Cargo's stable --timings on each cargo build/test line, and the report names.

    Reporting only: no compiler argument, output or fingerprint changes. The HTML reports move from
    /output/target/cargo-timings to /output/timings/<name>-<n>.html when the script exits, pass or fail, so the
    seeded and hashed target never keeps them; stale reports of an earlier job go first (the sidekick's /output
    persists)."""
    commands=("cargo build ","cargo test ");lines=["rm -f /output/timings/"+name+"-*.html",
        "trap 'mkdir -p /output/timings||true;n=0;for f in /output/target/cargo-timings/cargo-timing-*.html;do [ -f \"$f\" ]||continue;"
        "n=$((n+1));mv \"$f\" /output/timings/"+name+"-$n.html||true;done;rm -rf /output/target/cargo-timings||true' EXIT"]
    for line in argv[2].split("\n"):
        command=next((c for c in commands if line.startswith(c)),None)
        lines.append(command+"--timings "+line[len(command):]if command else line)
    count=sum(line.startswith(commands)for line in argv[2].split("\n"))
    return ["sh","-c","\n".join(lines)],["timings/%s-%d.html"%(name,n)for n in range(1,count+1)]
def timing_summary(path,limit=20):
    """The numbers of one Cargo --timings report that explain a slow compile: units rebuilt and reused, the CPUs Cargo
    saw, total seconds and the slowest units. The report is pruned with the job's output; this stays in the job.
    {} when it cannot be read."""
    try:
        if path.stat().st_size>8*1024*1024:return {}
        text=path.read_text(errors="replace")
        def cell(label):
            found=re.search(r"<td>%s:</td>\s*<td>([^<]*)</td>"%label,text)
            return found[1].strip()if found else None
        value={key:int(cell(label))for key,label in (("fresh","Fresh units"),("dirty","Dirty units"),("total","Total units"))if (cell(label)or"").isdigit()}
        for key,label in (("concurrency","Max concurrency"),("time","Total time")):
            if cell(label):value[key]=cell(label)[:80]
        start=text.find("const UNIT_DATA = ")
        if start>=0:
            units=json.JSONDecoder().raw_decode(text,text.index("[",start))[0]
            value["slowest"]=[[(str(u.get("name"))+str(u.get("target")or""))[:100],round(float(u.get("duration")or 0),1)]
                              for u in sorted(units,key=lambda u:-float(u.get("duration")or 0))[:limit]]
        return value
    except (OSError,ValueError,TypeError,AttributeError):return {}
# Compile ahead (Executor.compile_ahead): the token in its key, its sidekick program version, its compile time limit
# and how many stored results are kept.
AHEAD_RECIPE="compile-ahead-v1"
AHEAD_SIDEKICK_VERSION=6
AHEAD_COMPILE_SECONDS=3600
AHEAD_KEEP=4
# Context entries the Rust build never reads, left out of the ahead key's source part (host.py execution_compile_digest):
# a broker, docs, Python-test or UI commit landing between an ahead compile and its release no longer voids the result
# (12-21: release b5956cd3 missed ahead job 1da17544 over group E's build-service/host.py alone). ahead_store refuses
# a result whose build read anything under them (ahead_unread_read), so a later include_str! there cannot slip past.
AHEAD_UNREAD=("v3/build-service","v3/tests","v3/docs","v3/README.md","v3/ui","v3/web","v3/tools","v3/brand")
# Everything outside the source, the image and the recipe argv that decides the generated code, exactly as both the
# server's phases (_phase_workload) and the sidekick program (sidekick.py cmd_run) set it; tests hold all three
# equal. Not listed because it cannot change the output: CARGO_BUILD_JOBS (parallelism; the codegen units are fixed by
# the profile) and the memory cap. No --remap-path-prefix is used: both machines compile at /build into /output.
AHEAD_ENVIRONMENT={"RUSTFLAGS":RUSTFLAGS,"CARGO_INCREMENTAL":"1","CARGO_PROFILE_DEV_DEBUG":"0","CARGO_PROFILE_TEST_DEBUG":"0",
    "CARGO_PROFILE_RELEASE_DEBUG":"0","CARGO_HOME":"/output/cargo","CARGO_TARGET_DIR":"/output/target","workdir":"/build"}
def ahead_script(argv):
    """The live recipe (an sh -c argv) for compile ahead: the cargo build line also writes Cargo's JSON messages
    (stdout only; the compiler arguments, profile, features and environment are the recipe's), then the build's own
    files and units are listed: every /output/target/release path the messages name (build scripts left out) and,
    for each uplifted file, the deps/ unit it is a hard link of. Reporting only; nothing else changes."""
    lines=[line+" --message-format=json-render-diagnostics > /output/ahead-messages.json"if line.startswith("cargo build ")else line
        for line in argv[2].split("\n")]
    return ["sh","-c","\n".join(lines+[
        "grep -o '\"/output/target/release/[^\"]*\"' /output/ahead-messages.json | tr -d '\"' | grep -v '^/output/target/release/build/' | sort -u > /output/ahead-files.txt",
        "while read f; do case \"$f\" in */deps/*) echo \"$f\";; *) find /output/target/release/deps -maxdepth 1 -samefile \"$f\" || true;; esac; done < /output/ahead-files.txt > /output/ahead-units.txt"])]
# Compiled-dependency snapshots: stub compiles mirror the engine profiles exactly.
SNAPSHOT_RECIPE="compiled-dependencies-v3"  # v3 (12-20): keyed by third_party_binding, not every manifest
SNAPSHOT_COMPILES="set -e\ncargo test --workspace --locked --offline --no-run\ncargo build --workspace --locked --offline --bins\ncargo build --workspace --release --locked --offline --no-default-features --features webagent-v3/live-context"
SNAPSHOT_KEEP=3
SNAPSHOT_HEADROOM=16*1024**3
# Workspace snapshots: module crate objects reused across builds. Unchanged sources
# get FROZEN_MTIME so Cargo's mtime freshness keeps their objects; changed or new
# files keep their extraction time and rebuild with every dependent.
WORKSPACE_RECIPE="compiled-workspace-v1"
WORKSPACE_KEEP=2
FROZEN_MTIME=946684800
PINNED_EXECUTION="4f605f3b-4444-4447-a511-3a9d4b9677df"  # retained for recovery (operator pin)
STABLE_FEATURE="stable-abilities"  # root feature a stable release adds to link ability crates
# Root feature with the build-time boundary checks (crate webagent-boundary, 12-20). It sits in `default` only, so
# tests and checks have it and --no-default-features builds do not: a DEV live compile adds it when the captured root
# Cargo.toml declares it; a stable release never does, and the core-features check stays without it.
DEV_BOUNDARY_FEATURE="dev-boundaries"
HASH_THREADS=4  # files artifact_hashes reads at once
# Log text that makes a Cargo exit 101 a killed, crashed or starved compiler rather than a code error: the warm target
# is then never handed on (warm_trusted_failure), since a unit may have been cut off mid-write.
# What one kept check folder may need before its first return records its size (debug deps about 6 GB, 12-21).
WARM_CHECK_FOLDER_BYTES=8*1024**3
WARM_UNTRUSTED_COMPILE=("signal:","SIGKILL","SIGSEGV","internal compiler error","No space left","Cannot allocate memory","error: linking with")
def declared_feature(source,name):
    """Whether the root Cargo.toml under source declares feature name (the stable release's guard style)."""
    try:return name in tomllib.loads((Path(source)/"Cargo.toml").read_text()).get("features",{})
    except (OSError,UnicodeError,ValueError):return False
def snapshot_compiles(boundaries=False):
    """SNAPSHOT_COMPILES with the dev live compile's boundary feature when the app declares it."""
    return SNAPSHOT_COMPILES+(",webagent-v3/"+DEV_BOUNDARY_FEATURE if boundaries else "")
# Cargo profile and target directory of the deployed live binary: stable releases use the
# root's [profile.stable] (thin LTO, opt-level 3); dev releases keep the release profile; fast ones use LIGHT_PROFILE_ARGS.
def live_profile(mode="dev"):return{"stable":"stable","light":"light"}.get(mode,"release")
# Every folder a build writes below its target.
PROFILE_FOLDERS=("debug","release","stable","light")
# The test step's own programs, which the compiler image lacks (#659): the static build of the ripgrep version the app
# image installs. Mounted as a file, so the compiler image and every result kept for it stay as they are.
TEST_RG_URL="https://github.com/BurntSushi/ripgrep/releases/download/13.0.0/ripgrep-13.0.0-x86_64-unknown-linux-musl.tar.gz"
TEST_RG_MEMBER="ripgrep-13.0.0-x86_64-unknown-linux-musl/rg"
TEST_RG_LOCK=threading.Lock()
EARLY_RETRY_SECONDS=15  # how often early work without a place asks for one again (Executor.early)
TEST_RG_MISSING="ripgrep is missing in this test step (the broker is fetching it); tests that need it skip themselves.\n"
TEST_RG_SHA256="4ef156371199b3ddac1bf584e0e52b1828279af82e4ea864b4d9c816adb5db40"
MOLD_VERSION="1.10.1+dfsg-1"
MOLD_SHA256="f85b0102cabeaee34b76ab195aacfa9ff9442d670948c88f6f353dd666ea5b64"
MOLD_COMPILER_DOCKERFILE_SHA256="9efba3943ef7e5d9ee4ca90913cc9710572e927444e1d3e458985f42434cf9dd"
MOLD_COMPILER_STAGE_SHA256="cce5bddb6c58a318ad2794caa9efcd997fecc4b367e02c548323dc46dfb46ef8"
BUILDKIT="moby/buildkit:v0.25.1@sha256:79cc6476ab1a3371c9afd8b44e7c55610057c43e18d9b39b68e2b0c2475cc1b6"
COMPILER_STAGE_SHA256="474b034d7a843ebf324b654a785b5a5b23135804ef39c662f92fcb3e160dfeaf"
# Coordinated Automation extraction removes only its root-bin distribution closure.
EXTRACTED_AUTOMATION_COMPILER_STAGE_SHA256="9a6fa4db4b7a122990056f005117a0c4e0944243e02a2ee42b9957ec12f65908"
CONTEXT_COMPILER_STAGE_SHA256="04d76d4efb9fe52ecc1f7ef778aef9a0c096fea97b22011e628d6891bf2fa072"
CONTEXT_EXTRACTED_AUTOMATION_COMPILER_STAGE_SHA256="a47b7c8928469f1d9dc535cf9d1df9c6b256052c84f10bd238f36a3b9541597d"
SHARED_RELEASE_CONTEXT_COMPILER_STAGE_SHA256="1b281eed8db8d8ee5fe71e5efab39e1684fe1256f9ad6e12fdeb179d472403cc"
PARALLEL_COMPILER_STAGE_SHA256="0cff9cfb6139da95442c7199d49867a88f6becdeba5eaf81e84376792011b020"
# The Mold stage after abilities moved from plugins/abilities to the checkout root.
MOVED_ABILITIES_COMPILER_STAGE_SHA256="0a29ef16dee6fa62b189c0b38b7b4e4fe97b2551ac7ab62d6f387fa84aba24f0"
# The same stage with only its `COPY v3/ui ./ui` line removed (ui/ retired; web/ is the application UI).
NO_UI_COMPILER_STAGE_SHA256="0c1163ee0987c8554b2b9fa2db75a40baecf89d739e5bc842c92ff93e4841060"
NEW_CONTEXT_BINARIES={"webagent-assets-service","webagent-capability-service","webagent-provider-service"}
BINARIES=["webagent-v3","webagent-mcp","webagent-diagnostics","webagent-optimization","webagent-outbound-notifications","webagent-context-service","webagent-background-service","webagent-boot-service","webagent-boot-host","webagent-assets-service","webagent-capability-service","webagent-provider-service"]
# Official non-test debug ELFs needed by actual subprocess integration tests.
SERVICE_SOURCES={
 "webagent-context-service":"/build/crates/context-service/src/main.rs",
 "webagent-background-service":"/build/crates/background-service/src/main.rs",
 "webagent-boot-service":"/build/crates/boot-service/src/main.rs",
 "webagent-assets-service":"/build/crates/assets-service/src/main.rs",
 "webagent-capability-service":"/build/crates/capability-service/src/main.rs",
 "webagent-provider-service":"/build/crates/provider-service/src/main.rs",
 # Module services: their integration tests spawn the real binary, so replayed tests need it too.
 "webagent-toy-service":"/build/crates/module-toy/src/bin/webagent-toy-service.rs",
 "webagent-usage-service":"/build/crates/usage-service/src/main.rs",
 "webagent-models-service":"/build/crates/models-service/src/main.rs",
}
SMOKE_CASE_KEYS=("prepared","background_prepared","boot_prepared","assets_prepared","capability_prepared","provider_prepared")
# Pinned attributable compiler/test/packaging recipes and verified content-addressed artifact reuse.
COMPILER_MEMORY_CAP=4026531840
# Protected compiler ceilings and live growth. Config: build-service/scheduler-defaults.json -> compiler_memory_default_bytes, compiler_memory_min_bytes, compiler_memory_max_bytes, allow_live_memory_increase; installation JSON overrides.
def compiler_cap(value,policy=None):
    """Validate a pinned compiler ceiling; protected bounds apply when admitting a new request."""
    if value is None:return None
    policy=policy or{};minimum=policy.get("compiler_memory_min_bytes",1024**3);maximum=policy.get("compiler_memory_max_bytes",16*1024**3)
    if type(value)is not int or not minimum<=value<=maximum or value%os.sysconf("SC_PAGE_SIZE"):raise ValueError("Unsupported compiler memory cap")
    return value

def package_cap(value):
    """Preserve the separate legacy disk-packaging ceiling; RAM packaging remains policy-owned."""
    if value is not None and(type(value)is not int or value!=COMPILER_MEMORY_CAP):raise ValueError("Unsupported package memory cap")
    return value

RERUN_TESTS_LIMIT=16
FILTERED_TEST_THREADS=8  # scheduler.filtered_test_threads

def test_filter(value):
    """Allow a bounded Rust unit-name substring, or a comma-separated list of up to 16 test names
    (a failed release's failing_tests, or bare test function names), never command options or arbitrary arguments."""
    if value is None:return None
    names=value.split(",")if isinstance(value,str)else[]
    if(not names or len(names)>RERUN_TESTS_LIMIT
            or not all(re.fullmatch(r"[A-Za-z0-9_:]{1,160}",name)for name in names)):
        raise ValueError("Invalid bounded Rust test filter: one name, or up to %d comma-separated test names"%RERUN_TESTS_LIMIT)
    return value

# What a check or a waiver names is looked up in the task's own files before it is queued (README "Named tests that do not
# exist"). A name counts as missing only when no test could have it; any doubt makes it "unsure", which is only said.
RUST_NAME=re.compile(r"\b(?:fn|mod)\s+(?:r#)?([A-Za-z_]\w*)")
PAGE_TEST_CALL=re.compile(r"\b(?:test|it|describe|suite)(?:\.\w+)?\(\s*(?:(['\"`])((?:\\.|(?!\1)[^\\])*)\1\s*[,)])?",re.S)  # one reading per backslash, so the search stays linear
def nearest_names(name,known):
    """Up to 3 real names like name: those holding all of it or its longest word first, then close spellings."""
    known=sorted(set(known));word=max(re.split(r"[^A-Za-z0-9]+",name),key=len)
    holding=[k for k in known if name.lower()in k.lower()]or[k for k in known if len(word)>5 and word.lower()in k.lower()]
    return(difflib.get_close_matches(name,known,3,.6)or sorted(holding,key=len))[:3]
def tree_text(path):
    return""if path.is_symlink()or not path.is_file()else path.read_text("utf-8","replace")
def missing_rust(tree,filters):
    """A filter matches part of crate-module::...::function. Each of its words must be part of a function, module, file or
    folder name; one that is only elsewhere in the code may come from a macro."""
    names=set();texts=[]
    for folder,dirs,files in os.walk(tree):
        dirs[:]=[d for d in dirs if d not in("target","node_modules",".git")]
        rust=[f for f in files if f.endswith(".rs")]
        if rust:names.update(Path(folder).relative_to(tree).parts);names.update(f[:-3]for f in rust)
        for name in rust:
            text=tree_text(Path(folder)/name);texts.append(text);names.update(RUST_NAME.findall(text))
    if not texts:return[],[]
    missing,unsure=[],[];every="\n".join(names)
    for name in filters:
        gone=[word for word in re.split(":+",name)if word and word not in every]
        if gone:(unsure if all(any(word in text for text in texts)for word in gone)else missing).append(("test "+name,nearest_names(gone[-1],names)))
    return missing,unsure
def missing_page_tests(tree,tests):
    """(v3/ path, name or None) pairs. A name is surely missing only when every test name in the file is a plain text, without a code such as \\n or \\u2019."""
    missing,unsure=[],[]
    for path,name in tests:
        file=tree/path.removeprefix("v3/")
        if not file.is_file():
            known=[str(p.relative_to(tree))for root in("web","ui")for p in(tree/root).rglob("*.test.*js")if"node_modules"not in p.parts]
            same=[k for k in known if Path(k).name==file.name]
            missing.append(("file "+path.removeprefix("v3/"),same[:3]or nearest_names(path.removeprefix("v3/"),known)));continue
        if not name:continue
        text=tree_text(file);calls=PAGE_TEST_CALL.findall(text)
        known=[re.sub(r"\\(.)",r"\1",value)for quote,value in calls if quote and not(quote=="`"and"${"in value)and not re.search(r"\\[^'\"`\\]",re.sub(r"\\\\","",value))]
        if name in known:continue
        helpers=[file.parent/p for p in re.findall(r"from\s*['\"](\.[^'\"]+)['\"]",text)]
        sure=calls and len(known)==len(calls)and not any("node:test"in tree_text(p)for p in helpers)
        (missing if sure else unsure).append(("test "+path.removeprefix("v3/")+"::"+name,nearest_names(name,known)))
    return missing,unsure
def missing_python(tree,targets):
    """test_x or test_x.Class[.test]. A class or test is surely missing only when the file makes none at run time and the
    class's parents are all in the file or unittest's own."""
    missing,unsure=[],[];folder=tree/"tests"
    for target in targets:
        module,_,rest=target.partition(".");owner,_,test=rest.partition(".");file=folder/(module+".py")
        if not file.is_file():
            missing.append(("file tests/"+module+".py",nearest_names(module,[p.stem for p in folder.glob("test_*.py")])));continue
        if not owner:continue
        text=tree_text(file)
        try:body=ast.parse(text)
        except SyntaxError:continue  # the run says what is wrong with the file
        classes={node.name:node for node in ast.walk(body)if isinstance(node,ast.ClassDef)}
        bound={a.asname or a.name for node in ast.walk(body)if isinstance(node,(ast.Import,ast.ImportFrom))for a in node.names}
        bound|={node.id for node in ast.walk(body)if isinstance(node,ast.Name)and isinstance(node.ctx,ast.Store)}
        dynamic=re.search(r"\b(?:setattr|globals|load_tests|__getattr__|type)\s*\(|metaclass",text)is not None or"*"in bound
        if owner not in classes:
            if owner not in bound:(unsure if dynamic else missing).append(("class tests/"+module+".py::"+owner,nearest_names(owner,classes)))
            continue
        if not test:continue
        line,known,own=[owner],set(),True
        for name in line:
            node=classes[name];own=own and not node.decorator_list
            known|={n.name for n in ast.walk(node)if isinstance(n,(ast.FunctionDef,ast.AsyncFunctionDef))}
            known|={n.id for n in ast.walk(node)if isinstance(n,ast.Name)and isinstance(n.ctx,ast.Store)}
            for base in map(ast.unparse,node.bases):
                if base in classes:line+=[base]if base not in line else[]
                elif base.rsplit(".",1)[-1]not in("TestCase","IsolatedAsyncioTestCase","object"):own=False
        if test not in known:(missing if own and not dynamic else unsure).append(("test tests/"+module+".py::"+owner+"."+test,nearest_names(test,{k for k in known if k.startswith("test")})))
    return missing,unsure
def missing_tests(tree,rust=(),pages=(),python=()):
    """(refusal, note) for the tests a request names, each a text or None; reads files only, compiles nothing."""
    missing,unsure=[],[];tree=Path(tree)
    for find,named in((missing_rust,rust),(missing_page_tests,pages),(missing_python,python)):
        if named:
            gone,maybe=find(tree,named);missing+=gone;unsure+=maybe
    say=lambda rows:"; ".join(what+(" (nearest: "+", ".join(near)+")"if near else"")for what,near in rows)
    return("Not in this task's source: "+say(missing)+". Nothing was started: correct the name or leave it out."if missing else None,
           "Not found in this task's source, but it may be made while the tests run: "+say(unsure)+"."if unsure else None)

def test_run_argv(selected,threads=1,names=None):
    """cargo test argv: a single filter as a substring, or a list; the matching tests run threads at a time.

    A list whose names are all test paths (tests::name, as failing_tests gives them) and the
    rerun-alone names match exactly; a list with any bare name (a test function name, which never
    equals its full path tests::name) or a module ending in :: (tools::, every test in it; issue 330) matches every
    name as a substring (issue 326). Side by side, a failure may pass alone afterwards, so the run goes on to every
    test executable (--no-fail-fast): the ones after the failing one must have run too."""
    base=["cargo","test","--locked","--offline",*(["--no-fail-fast"]if selected is not None and threads>1 else[])]
    if selected is None:return base+["--","--test-threads=1"]
    listed=names if names is not None else selected.split(",")
    if names is None and len(listed)==1:return base+[selected,"--","--test-threads=%d"%threads,"--nocapture"]
    exact=["--exact"]if names is not None or all("::"in name and not name.endswith("::")for name in listed)else[]
    return base+["--",*exact,*listed,"--test-threads=%d"%threads,"--nocapture"]

# Tests kept from a run that ended before its result (README "Tests kept after a time-out"). Each test program prints its
# name first, so every passed test is known with its program; the next run of the same filter on exactly the same inputs
# asks the program for its list and runs, by exact name, what is not on the kept one.
TESTS_OF="webagent-tests-of "
KEPT_TESTS="tests passed in an earlier run on exactly these inputs that ran out of time or was cut off; not run again"
ONE_TEST_PROGRAM="""f=$1;shift;n=${f##*/}
case $n in *-????????????????);;*)exec "$f" "$@";;esac
echo "webagent-tests-of $n"
p=/tmp/webagent-kept-tests
if [ -s $p ]&&grep -q "^$n " $p;then
  sed -n "s/^$n //p" $p >$p.now
  all=$("$f" "$@" --list 2>/dev/null|sed -n 's/: test$//p')
  if [ -n "$all" ];then
    rest=$(printf '%s\n' "$all"|grep -vxF -f $p.now)
    [ -n "$rest" ]||exit 0
    options=;for a in "$@";do case $a in --exact);;--*)options="$options $a";;esac;done
    exec "$f" --exact $rest $options
  fi
fi
exec "$f" "$@"
"""
def filtered_run_argv(argv,kept):
    """A filtered run (test_run_argv, or warm_check_test_argv's script) with ONE_TEST_PROGRAM around every test program.
    kept is {program: [test names]}; programs that would make the command too long are left out and run in full."""
    kept=dict(kept)
    while True:
        text="".join(program+" "+name+"\n"for program,names in sorted(kept.items())for name in names)
        packed=base64.b64encode(gzip.compress(text.encode(),mtime=0)).decode()if text else""
        if len(packed)<=90000:break
        kept.pop(max(kept,key=lambda program:len(kept[program])))
    lines=["cat >/tmp/webagent-one-test.sh <<'ONE_TEST_PROGRAM'",*ONE_TEST_PROGRAM.split("\n"),"ONE_TEST_PROGRAM"]
    if packed:lines.append("echo "+packed+"|base64 -d|gzip -d >/tmp/webagent-kept-tests")
    if argv[:1]==["cargo"]:lines+=["export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER='sh /tmp/webagent-one-test.sh'","exec "+shlex.join(argv)]
    else:lines.append(re.sub(r"(?<= && )(?=/output/artifacts/tests/[a-z0-9_]+-[a-f0-9]{16} )","sh /tmp/webagent-one-test.sh ",argv[2]))
    return ["sh","-c","\n".join(lines)]
def finished_tests(log):
    """{program: names} of the tests that passed in a filtered_run_argv log; lines before the first program are left out."""
    found={};program=None
    for line in log.splitlines():
        if line.startswith(TESTS_OF):program=line[len(TESTS_OF):].strip();continue
        name=re.fullmatch(r"test ([A-Za-z0-9_:]+)(?: - should panic)? \.\.\. ok",line)
        if name and program and re.fullmatch(r"[a-z0-9_]+-[a-f0-9]{16}",program):found.setdefault(program,set()).add(name[1])
    return {program:sorted(names)for program,names in found.items()}

# Opt-in test groups: tests too slow or load-sensitive for every release's suite, run on request
# (buildctl test-group) and nightly (buildctl nightly-tests). Each entry fixes the whole cargo
# command; a caller only names a group, so task source can never add cargo arguments.
OPT_IN_TEST_GROUPS={
 # The two-process loop tests (src/multi_loop_tests.rs) start real loop processes; ignored in the
 # release suite since 8de753f and run one at a time.
 "multi_loop":{"bin":"webagent-v3","filter":"multi_loop","ignored":True,"test_threads":1,"run_timeout_seconds":1800},
 # The worker's journey through a real Chromium (#659). The compiler image has no browser, so the test executable
 # runs in the image of the running app, which has Chromium and chromedriver.
 "browser":{"package":"webagent-worker","test":"browser","filter":"a_real_browser","app_image":True,"run_timeout_seconds":300},
}
MAX_TEST_GROUP_REPEAT=30
# Kept in the receipt for a failed test run: which tests failed and the end of their captured output.
FAILED_TESTS_LIMIT=20
FAILED_TEST_NAME_CHARS=200
FAILURE_EXCERPT_CHARS=8000
FAILURE_REASON_CHARS=1200
BASE_TEST_COMPARE_LIMIT=10
BASE_TEST_COMPARE_SECONDS=90  # the whole comparison with the base, waiting for a place included
BASE_TEST_RUN_SECONDS=90
FIRST_ERROR_CHARS=2000
def failure_log_excerpt(log,limit=8000):
    """The end of a failed check's log, at most `limit` characters, that still shows the first compiler error.

    The first `error[...]`/`error:` block (to its first blank line, at most FIRST_ERROR_CHARS) leads, then a marker,
    then the end of the log. Each piece is masked on its own, so a key block cut by either cut never swallows
    the other piece (12-22: check f7d14f94's error was beyond its last 8,000 characters)."""
    log=_masking.mask_credentials(log)
    if len(log)<=limit:return log
    tail=log[-limit:]
    first=re.search(r"(?m)^error(?:\[E\d+\])?:",log)
    if not first or first.start()>=len(log)-limit:return _masking.mask_credentials(tail)
    end=log.find("\n\n",first.start())
    head=log[first.start():end if end!=-1 else len(log)][:FIRST_ERROR_CHARS]
    marker="\n[... first error above; end of the log below ...]\n"
    return _masking.mask_credentials(head)+marker+_masking.mask_credentials(log[-(limit-len(head)-len(marker)):])
# Two lanes of one job's page tests end at once: each adds its row to ui_test_usage under this lock.
UI_USAGE_LOCK=threading.Lock()

# What sending a run to the sidekick and starting its container there may take on top of the run's own limit.
SIDEKICK_START_SECONDS=30
class CheckTimeUsed(TimeoutError):
    """A check used up its own time on the sidekick; running it again on this server would only use it twice."""
def check_time_used(error,began,allowed,compiling):
    """CheckTimeUsed when a sidekick step ended because its time (allowed seconds from began) was up, else None. It
    keeps the step's log and names the last test that began, as a time-out on this server does."""
    if not Executor.sidekick_infrastructure(error)or time.monotonic()-began<allowed-2:return None
    log=getattr(error,"log",None)or str(error);last=re.findall(r"(?m)^test (\S+) \.\.\. ",log)
    used=CheckTimeUsed("fixed build task timeout after %ds on the broker sidekick; %s"%(max(allowed,time.monotonic()-began),
        "still compiling, no test had started"if compiling else"last test reported: "+last[-1]if last else"no test reported yet"))
    used.log=log
    return used
def rerun_alone_decides(error,failed):
    """Whether running these failed tests alone can clear a side-by-side run: every test executable that began also
    reported its result (none crashed) and no failure is missing from the list."""
    text=getattr(error,"log",None)or str(error)
    results=re.findall(r"^test result: .*?(\d+) failed;",text,re.M)
    return bool(failed)and len(re.findall(r"^running \d+ tests?$",text,re.M))==len(results)and sum(map(int,results))<=len(failed)
def test_failure_report(output):
    """failed_tests and failure_excerpt read from cargo test output; {} when it names no failed test.

    output is already redacted by the host's command boundary. A truncated output still yields whatever
    FAILED lines, failures: list entries or captured blocks it kept."""
    names=[];blocks=[];listing=capturing=False
    for line in output.splitlines():
        found=re.match(r"test (.+?) \.\.\. FAILED$",line)
        block=re.match(r"---- (.+?) stdout ----$",line)
        if block or line=="failures:"or line.startswith("test result:"):capturing=False
        if listing:
            if line.startswith("    ")and line.strip():names.append(line.strip())
            else:listing=False
        if line=="failures:":listing=True
        if found:names.append(found[1])
        if block:names.append(block[1]);capturing=True
        if capturing:blocks.append(line)
    names=list(dict.fromkeys(name[:FAILED_TEST_NAME_CHARS]for name in names))[:FAILED_TESTS_LIMIT]
    if not names:return {}
    if not blocks:
        # --nocapture prints test output live, so no stdout block exists: keep each panic line,
        # the line before it and its assertion lines up to the first blank or note: line.
        lines=output.splitlines()
        for index,line in enumerate(lines):
            if "panicked at" not in line:continue
            blocks+=lines[max(0,index-1):index+1]
            for following in lines[index+1:index+8]:
                if not following.strip()or following.startswith("note:"):break
                blocks.append(following)
            blocks.append("")
    return {"failed_tests":names,"failure_excerpt":"\n".join(blocks).strip()[-FAILURE_EXCERPT_CHARS:]}
def test_failure_reason(report,text):
    """A bounded reason: the failed tests first, then the first panic with its assertion lines, then the end of the output."""
    names=report.get("failed_tests")
    if names:
        head="failing tests: "+", ".join(names[:5])+(" (+%d more)"%(len(names)-5)if len(names)>5 else"")+"\n"
        lines=report.get("failure_excerpt","").splitlines();cause=[]
        for index,line in enumerate(lines):
            if "panicked at" in line:
                cause=[line.strip()[:1200]]
                for following in lines[index+1:index+8]:
                    if not following.strip()or following.startswith("note:"):break
                    cause.append(following.strip()[:1200])
                break
        return head+("\n".join(cause)+"\n"if cause else"")+text[-FAILURE_REASON_CHARS:]
    return text if len(text)<=FAILURE_REASON_CHARS else text[:120]+" ... "+text[-(FAILURE_REASON_CHARS-125):]
# Kept per failed repetition in the receipt: the start of libtest's failures section and its end,
# where the panic text is (the old job log cut it off).
FAILURE_HEAD_BYTES=4096
FAILURE_TAIL_BYTES=28672
def test_group_request(group,repeat=None,run_timeout=None):
    """Validate a named opt-in group, a repeat count (1-30) and a per-run timeout (60-3600 s)."""
    if not isinstance(group,str)or group not in OPT_IN_TEST_GROUPS:
        raise ValueError("Unknown opt-in test group; listed groups: "+", ".join(sorted(OPT_IN_TEST_GROUPS)))
    repeat=1 if repeat is None else repeat
    if type(repeat)is not int or not 1<=repeat<=MAX_TEST_GROUP_REPEAT:raise ValueError("Repeat count must be 1 to "+str(MAX_TEST_GROUP_REPEAT))
    run_timeout=OPT_IN_TEST_GROUPS[group]["run_timeout_seconds"]if run_timeout is None else run_timeout
    if type(run_timeout)is not int or not 60<=run_timeout<=3600:raise ValueError("Per-run timeout must be 60 to 3600 seconds")
    return group,repeat,run_timeout
def test_group_argv(group,compile_only=False):
    entry=OPT_IN_TEST_GROUPS[group]
    if entry.get("app_image"):
        if compile_only:return ["cargo","test","--locked","--offline","-p",entry["package"],"--test",entry["test"],"--no-run"]
        # The app image has no Cargo: run the one executable the compile step left (its .d file lies beside it).
        return ["sh","-c",'for f in /output/target/debug/deps/"$1"-*;do case "$f" in *.d);;*)exec "$f" "$2";;esac;done;exit 1',"sh",entry["test"],entry["filter"]]
    if compile_only:return ["cargo","test","--locked","--offline","--bin",entry["bin"],"--no-run"]
    return ["cargo","test","--locked","--offline","--bin",entry["bin"],entry["filter"],"--","--test-threads="+str(entry["test_threads"]),*(["--ignored"]if entry["ignored"]else[])]
def test_run_report(output):
    """Each test's outcome in one libtest run, and the failure text to keep (bounded, panic kept)."""
    names={"ok":"passed","FAILED":"failed","ignored":"ignored"}
    tests={m.group(1):names[m.group(2)]for m in re.finditer(r"^test (\S+) \.\.\. (ok|FAILED|ignored)",output,re.M)}
    # #616: other output can land inside a result line, which then names no outcome; libtest lists every failed test
    # again under "failures:" and prints its captured output under its name. Only names the nightly report can show
    # (host.opt_in_tests_view) count: that list can be broken the same way.
    tests.update({name:"failed"for name in test_failure_report(output).get("failed_tests",())if re.fullmatch(r"[A-Za-z0-9_:]{1,160}",name)})
    counts=re.findall(r"^test result: FAILED\. \d+ passed; (\d+) failed",output,re.M)
    unnamed=sum(int(n)for n in counts)>sum(v=="failed"for v in tests.values())
    start=output.find("\nfailures:\n")
    text=output[start+1:]if start>=0 else output
    data=text.encode("utf-8","replace")
    if len(data)>FAILURE_HEAD_BYTES+FAILURE_TAIL_BYTES:
        text=data[:FAILURE_HEAD_BYTES].decode("utf-8","ignore")+"\n[... "+str(len(data)-FAILURE_HEAD_BYTES-FAILURE_TAIL_BYTES)+" bytes cut ...]\n"+data[-FAILURE_TAIL_BYTES:].decode("utf-8","ignore")
    return {"tests":tests,"failure_output":text,"names_missing":unnamed}
def test_group_summary(result,inputs):
    lines=["Opt-in test group "+result["group"]+": "+str(result["passed_runs"])+" of "+str(len(result["runs"]))+" repetitions passed (source "+inputs[:12]+")."]
    for row in result["runs"]:
        failed=[n for n,v in sorted(row["tests"].items())if v=="failed"]
        lines.append("repetition "+str(row["repetition"])+": "+row["status"]+" in "+str(round(row["seconds"]))+" s"
                     +(("; failed: "+", ".join(failed))if failed else"")
                     +("; the name of a failed test could not be read from the output"if row.get("names_missing")else""))
    return "\n".join(lines)+"\n"

# Protected registrations; source paths select fixed assertions, never shell text.
HOST_FOCUSED_POLICY="registered-host-v2"
HOST_FOCUSED_REGISTRY=(
 {"id":"host-prompt-restoration","test":"provider::tests::instructions_for_turn_strips_leading_blank_lines",
  "paths":("src/engine/","crates/modules/engine/","src/models/provider/","crates/modules/models/","config/prompts.json","src/agent_loop/","src/context/","src/engine_components.rs","src/main.rs","Cargo.toml","Cargo.lock","build.rs","crates/context-contracts/","crates/context-assembly/","crates/context-service/","plugins/engine/context-assembly/")},
 {"id":"host-offline-descriptor-identity","test":"components::offline_smoke_uses_frozen_descriptor_versions",
  "package":"webagent-engine","target":"webagent_engine","target_kind":"lib","source_path":"/build/crates/modules/engine/src/lib.rs",
  "paths":("src/engine/","crates/modules/engine/","src/engine_components.rs","src/context/","src/agent_loop/","src/main.rs","Cargo.toml","Cargo.lock","build.rs","crates/context-contracts/","crates/context-assembly/","crates/context-service/","crates/engine-service/","crates/context-assets/","crates/assets-contracts/","crates/assets-service/","crates/capability-contracts/","crates/capability-context/","crates/capability-service/","crates/provider-contracts/","crates/provider-projection/","crates/provider-service/","crates/background-contracts/","crates/background-dispatch/","crates/background-service/","crates/boot-contracts/","crates/boot-supervisor/","crates/boot-service/","plugins/engine/")},
)
HOST_FOCUSED_POLICY_SHA256=hashlib.sha256(json.dumps({"version":HOST_FOCUSED_POLICY,"registry":HOST_FOCUSED_REGISTRY,"component_limit":3},sort_keys=True).encode()).hexdigest()


class ContainerNotStarted(RuntimeError):
    """No phase container ever ran (#527): the check is queued again once instead of failing for good."""


def create_reason(error):
    """A safe reason for a failed `docker create`, never Docker's own text (it can name paths and settings)."""
    if isinstance(error,TimeoutError):return "create timed out"
    text=str(error).lower()
    if "already in use" in text or "conflict" in text:return "name in use"
    return "docker create failed"

# After a lost connection: seconds between two questions whether the sidekick answers again (scheduler.sidekick
# return_probe_seconds), and how long after its return another job may still report that same loss.
SIDEKICK_RETURN_PROBE_SECONDS=15
SIDEKICK_SAME_LOSS_SECONDS=120
class SidekickDeclined(ValueError):
    """The sidekick is busy or switched off; the job tests here without counting a failure."""


class EarlyReleaseUnused(PermissionError):
    """An early release job (README "Early release work") ends without a result. A PermissionError, so every step stops
    and cleans up as for a cancel; the release then compiles and tests itself as always."""


class PrecheckInconclusive(RuntimeError):
    """An ahead-of-time merged check that ended without evidence against any change (README "Merged releases")."""

COMPILE_FAILURE_MARKERS=("error[E","could not compile")


METADATA_SCRIPT="cargo metadata --locked --offline --format-version 1 --no-default-features --features webagent-v3/live-context > /output/core-metadata.json"
# The Mold files the API image carries; they need neither program.
MOLD_FILES_SCRIPT=("set -e\nmkdir -p /output/compiler\ninstall -m755 /usr/bin/mold /output/compiler/mold\n"
    "install -m644 /usr/share/doc/mold/copyright /usr/share/doc/mold/LICENSE.gz /output/compiler/")
def mold_script(linked,profile):
    """The linker proof's commands: Mold comments of the linked and live binaries."""
    return ("set -e\nreadelf -p .comment "+linked+" > /output/linked-comment.txt\nreadelf -p .comment /output/target/"+profile+"/webagent-v3 > /output/live-comment.txt")


class Executor:
    """Fixed phase recipes; model arguments never become host commands or mount paths."""
    def __init__(self,runner,resources,config):
        """Bind fixed build recipes to the broker resource controller and reviewed installation."""
        self.runner=runner;self.resources=resources;self.config=config
        self.sidekick_returning,self.sidekick_return_lock=None,threading.Lock()  # sidekick_watch_return
        self.preempted={}  # check job id -> the release that pre-empted its sidekick hold
    def compiler_recipe(self):
        """Bind every object/output certificate to the actual immutable linker image."""
        return COMPILER_RECIPE+":"+self.runner.compiler_runtime()["image"]
    def plugin_compiler_recipe(self):
        """The recipe native ability plugin receipts carry, independent of dev-only engine settings."""
        return PLUGIN_COMPILER_RECIPE+":"+self.runner.compiler_runtime()["image"]
    def preflight_packaging(self,job,blob):
        """Pin all local execution images and verify OCI dependencies before compiler admission."""
        references={"compiler":self.runner.compiler_runtime(job)["image"],"toolchain":RUST,"packager":BUILDKIT}
        cache=getattr(self.runner,"package_cache",None)
        if cache is None or not cache.enabled:
            files=self.runner.execution_entries(blob)
            text=files["v3/Dockerfile"][1].decode()
            for number,ref in enumerate(re.findall(r"^FROM ([^ \n]+)",text,re.M)):
                if "@sha256:" not in ref:raise ValueError("Pinned packaging base required: "+ref)
                references["runtime-"+str(number)]=ref
        retained={}
        for role,reference in references.items():
            try:
                result=self.runner.retain_image(reference,job["job_id"])
                if getattr(self.runner,"retention_enabled",False):
                    if not isinstance(result,dict) or result.get("retained") is not True:raise ValueError("Retention receipt unavailable")
                    actual=result.get("image")
                else:
                    actual=self.runner.command(["docker","image","inspect","--format","{{.Id}}",reference],timeout=15).strip()
                if not isinstance(actual,str) or not re.fullmatch(r"sha256:[a-f0-9]{64}",actual):raise ValueError("Image identity unavailable")
                retained[role]={"reference":reference,"image_id":actual}
            except (OSError,RuntimeError,ValueError,TimeoutError,PermissionError) as error:
                raise ValueError("Required "+role+" dependency missing or cannot be retained: "+reference+"; provision this pinned image before retry") from error
        if cache is not None and cache.enabled:
            try:job["dependency_bases"]=cache.ready(blob)
            except ValueError as error:
                # 12-21: the APT runtime bases expire after package_cache_max_age_seconds and a release failed at the
                # expiry every week (12-21 bcd56e13) until an operator refreshed them by hand: refresh here, exactly as
                # prepare_dependency_cache does, and continue. Any other cache problem still stops the release.
                if str(error)!="Runtime dependency refresh required" or not self.tuning("package_cache_auto_refresh",True):
                    raise ValueError("Verified runtime dependency bases unavailable ("+str(error)+"); run build_work prepare_dependency_cache on this task (refresh: true when they expired), then retry the release") from error
                started=time.time();job["dependency_auto_refresh"]={"started_at":round(started,3),"reason":"expired"}
                getattr(self.runner,"resource_progress",lambda _:None)(job)
                # A refresh already running (the broker's automatic one, or an operator's) is waited for, not repeated.
                with cache.preparation_guard:pass
                try:job["dependency_bases"]=cache.ready(blob);job["dependency_auto_refresh"]["waited_for_running_refresh"]=True
                except ValueError as again:
                    if str(again)!="Runtime dependency refresh required":raise
                    cache.prewarm(job,blob,refresh=True);cache.verify_consumption(job,blob)
                    job["dependency_bases"]=cache.ready(blob)
                job["dependency_auto_refresh"]["seconds"]=round(time.time()-started,3)
            except (KeyError,OSError) as error:
                raise ValueError("Verified runtime dependency bases unavailable ("+str(error)+"); run build_work prepare_dependency_cache on this task (refresh: true when they expired), then retry the release") from error
        job["packaging_preflight"]={"version":1,"source_sha256":hashlib.sha256(blob).hexdigest(),"images":retained,"verified_at":time.time()}
        getattr(self.runner,"resource_progress",lambda _:None)(job)
        return job["packaging_preflight"]

    @staticmethod
    def test_stack_env(phase):
        """Give Rust test-harness phases stack headroom; other phases keep the default."""
        return ["-e","RUST_MIN_STACK="+str(TEST_STACK_BYTES)]if phase=="test"else[]
    @staticmethod
    def open_files_args(phase):
        """A Rust test process may hold more files open (README "Open files of the tests"); other phases keep the default."""
        return ["--ulimit","nofile=%d:%d"%(TEST_OPEN_FILES,TEST_OPEN_FILES)]if phase=="test"else[]
    @staticmethod
    def test_tmpfs_args(phase):
        """Test databases live in tempdirs; keep /tmp in RAM so their per-commit fsyncs do
        not queue behind the parallel release compile's disk writes. Exec stays allowed:
        component tests run service binaries copied into a tempdir. An engine component's tests run in its
        plugin_compile step (12-31, ea10f6da: 485 s there at a third of one processor, waiting for the disk;
        200 of those tests took 133 s, and 45 s in the main suite)."""
        return ["--tmpfs","/tmp:rw,exec,nosuid,nodev,size=2g,mode=1777"]if phase in {"test","plugin_compile"}else[]
    @staticmethod
    def incremental(job,profile):
        """Incremental only for a dev engine job's own engine phases; every phase sharing its target must agree,
        since a 0-to-1 switch rebuilds every workspace crate. Snapshots, components, plugins, checks and
        stable releases stay non-incremental."""
        return "1"if job.get("cargo_incremental")is True and profile.startswith("engine:rust1.90:")else"0"
    def early(self,wait=0):
        """True while this thread's work is ahead of its usual step, after waiting up to `wait` seconds for the release to
        need it (job_context.early_wanted); from then on it is ordinary work. Raises EarlyDeferred once it was stopped
        (early_stop)."""
        context=getattr(self.runner,"job_context",None);stop=getattr(context,"early_stop",None)
        if stop is None:return False
        if context.early:context.early=not context.early_wanted.wait(wait)
        if stop.is_set():raise self.resources.EarlyDeferred("Early work stopped")
        return context.early
    def stop_early(self,job):
        """Kill this job's early (beside-the-compile) phase containers; their phases fail and the work is redone
        at its usual step. Never raises: a container already gone needs nothing."""
        jobhex=uuid.UUID(job["job_id"]).hex
        try:names=self.runner.command(["docker","ps","-q","--filter","label=webagent.scheduler.job="+jobhex,"--filter","label=webagent.scheduler.early=1"],timeout=30).split()
        except Exception:return
        for name in names:
            try:self.runner.command(["docker","kill",name],timeout=30)
            except Exception:pass
    def tuning(self,key,default):
        """A build tuning value from the scheduler config (scheduler-defaults.json fills unset keys)."""
        return (self.config.get("scheduler")or{}).get(key,default)
    def sidekick_seconds(self,job,timeout):
        """What the sidekick is told as a run's limit: the longest this server may let it go on (README "More time"). This
        server ends the run at its real limit by closing the connection, which stops the container there."""
        # From the same start as this server's own limit, so extensions, a share of it, never carry this server past it.
        start=int(timeout)+SIDEKICK_START_SECONDS;longest=getattr(self.runner,"longest_time",None)
        return str(int(longest(job,start)if longest else start)+90)
    @contextlib.contextmanager
    def long_run(self):
        """A sidekick run may get more time here, although it has no observation of its own (Runner.command)."""
        context=getattr(self.runner,"job_context",None)
        if context is None:yield;return
        context.long_run=True
        try:yield
        finally:context.long_run=False
    def kept_tests_file(self,key):
        return Path(self.config["state_root"])/"kept-tests"/(key+".json")
    def run_filtered(self,job,key,argv,run):
        """run(argv) for one test filter; key is the verification key of its inputs, filter and recipe. Tests that passed in
        an earlier cut-off run of the same key are not run again, and what passed is kept when this one is cut off too."""
        kept={}
        if key and(self.tuning("check_reactions",None)or{}).get("reuse_passed",True):
            try:kept=json.loads(self.kept_tests_file(key).read_text())["tests"]
            except (OSError,ValueError,KeyError,TypeError):kept={}
        count=sum(map(len,kept.values()))
        try:text=run(filtered_run_argv(argv,kept))
        except Exception as error:
            if key and not Executor.suite_test_failure(error):self.keep_tests(job,key,kept,finished_tests(getattr(error,"log",None)or""))
            if isinstance(error,TimeoutError)and job.get("kept_tests")and error.args:
                error.args=(str(error.args[0])+"; %d tests that passed are kept: the same check on unchanged code runs only the rest"%job["kept_tests"],*error.args[1:])
            raise
        if not count:return text
        job["kept_tests_used"]=job.get("kept_tests_used",0)+count
        return text+"\n%d %s.\n"%(count,KEPT_TESTS)
    def keep_tests(self,job,key,kept,found):
        """Remember the tests that passed before a filtered run was cut off, for a week; never fails the check."""
        if not found or job.get("test_rg_missing"):return
        tests={program:sorted({*kept.get(program,()),*found.get(program,())})for program in{*kept,*found}}
        path=self.kept_tests_file(key)
        try:
            path.parent.mkdir(mode=0o700,exist_ok=True)
            temporary=path.with_name(".%s.%s.new"%(path.name,uuid.uuid4().hex[:8]))
            temporary.write_text(json.dumps({"job_id":job["job_id"],"at":time.time(),"tests":tests}));os.replace(temporary,path)
            for old in path.parent.iterdir():
                if old.stat().st_mtime<time.time()-7*86400:old.unlink(missing_ok=True)
        except OSError:return
        job["kept_tests"]=sum(map(len,tests.values()))
    def pids_limit_args(self):
        """Tasks (threads count) one build phase container may run. The test phase runs 8 tests at once, each opening
        app fixtures whose SQLite connections are one thread each (application pool up to 8, shared pools 4, account
        pools 2) plus runtimes and supervised processes: measured 11-27 its peak reached 254 and 256 of the former
        256 limit, and at 256 a fixture's database open failed with EAGAIN (os error 11). The dependency phase also
        reached 256. 1024 matches the API container's limit and still stops a runaway fork.
        Config: scheduler-defaults.json -> phase_pids_limit."""
        return ["--pids-limit",str(self.tuning("phase_pids_limit",1024))]
    @staticmethod
    def oom_args(job):
        """Which build container the kernel kills first if the build slice reaches its MemoryMax (admission now
        uses measured needs, so two compiles can outgrow it together): checks and opt-in test groups score
        800, so a check dies before a release compile (0). App containers are outside the build slice."""
        return["--oom-score-adj","800"]if job is not None and job.get("operation")=="check"else[]
    def cpu_weight_args(self,phase,job=None):
        """CPU shares a phase container starts with. Opt-in test groups are optional work: every phase of theirs takes
        the lowest weight (release_cpu_shares). The release compile takes that lowest weight only while its own suite
        runs on this server, so timing-sensitive tests get CPU first (same work, no added CPU-seconds); with the suite
        on the sidekick it keeps normal shares. With release_priority on (README "Release priority") check containers
        start at release_priority.check_shares, so a release comes first when the build slice is short of CPU."""
        low=["--cpu-shares",str(self.tuning("release_cpu_shares",2))]
        if job is not None and job.get("check_task")=="test_group":return low
        # Early confined work (plugins beside the release compile) takes the lowest weight too: it uses only what the
        # compile leaves idle (review C1).
        if getattr(getattr(self.runner,"job_context",None),"early",False):return low
        # A stacked early job (README "Early release work") runs beside the last steps of the release in front.
        if job is not None and self.stacked_early_job(job):return low
        reader=getattr(self,"release_priority",None)
        try:priority=reader()if callable(reader)else None
        except Exception:priority=None  # an unreadable setting keeps the shares as before
        if phase=="compile_release":
            remote=priority is not None and(job or{}).get("sidekick",{}).get("decision")in("started","passed")
            return[]if remote else low
        if priority is not None and job is not None and job.get("operation")=="check"and priority["check_shares"]!=1024:
            return["--cpu-shares",str(priority["check_shares"])]
        return[]
    @staticmethod
    def suite_totals(output):
        """Sum one cargo test run's result counts; an empty run proves nothing executed."""
        totals=[0,0,0]
        for line in output.splitlines():
            match=re.search(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored",line)
            if match:totals=[current+int(value) for current,value in zip(totals,match.groups())]
        return totals
    def job_lock(self):
        """Serialize read-modify-write job updates with receipt saves while phases overlap."""
        return getattr(self.runner,"observation_lock",None)or contextlib.nullcontext()
    def background(self,work,name="background"):
        """Start work() on a thread carrying this job's context; join with result(), which re-raises its error."""
        shared=getattr(self.runner,"job_context",None)
        context={key:value for key,value in vars(shared).items()if key not in {"phase_container","observation_scope","verification_id","last_observation"}}if shared is not None else {}
        outcome={}
        def run():
            for key,value in context.items():setattr(shared,key,value)
            try:outcome["value"]=work()
            except BaseException as error:outcome["error"]=error
        worker=threading.Thread(target=run,name=name,daemon=True);worker.start()
        def result():
            worker.join()
            if "error"in outcome:raise outcome["error"]
            return outcome["value"]
        return types.SimpleNamespace(result=result,done=lambda:not worker.is_alive())
    def watched(self,watch,work):
        """Run a suite whose output watch follows (Runner.command); one that ends without passing ends the watch."""
        if watch is None:return work()
        context=self.runner.job_context;context.output_watch=watch
        try:return work()
        except BaseException:
            watch.ended=True;raise
        finally:context.output_watch=None
    def watched_core(self,watch,*args):
        result=self.core_check(*args)
        if watch is not None and result[1]is None:watch.core=True
        return result
    def concurrent_phase(self,job,*args,**kwargs):
        """Start one phase on a thread carrying this job's context; join with result()."""
        return self.background(lambda:self.phase(job,*args,**kwargs),"phase-"+args[0])
    def phase(self,job,phase,kind,source,output,argv,profile,timeout=None,network=False,cargo_home=None,sidekick=None):
        """Expose bounded phase timing and current work without command text or private paths.

        sidekick (from sidekick_test_half) runs the container on the broker sidekick instead of here."""
        if timeout is None:timeout=60*((job.get("build_settings")or{}).get("step_minutes")or(self.tuning("time_limits",None)or{}).get("step_minutes",60))
        # A release's owner may give its own build more time (README "Settings for one build"); a check's limit holds it already.
        if job.get("operation")!="check":timeout+=60*int((job.get("build_settings")or{}).get("more_minutes")or 0)
        started=time.monotonic();wall=time.time();token=uuid.uuid4().hex;outcome="failed";report={}
        load_start=None if sidekick else self.load_snapshot()
        job["active_verification"]={"id":token,"phase":phase,"recipe":profile,"started_at":time.time()}
        if getattr(self.runner,"job_context",None)is not None:self.runner.job_context.verification_id=token
        # Every running phase is listed: overlapping phases share one live observation.
        with self.job_lock():job["active_phases"]=[a for a in job.get("active_phases",[])if a.get("id")!=token]+[{"id":token,"phase":phase,"recipe":profile,"started_at":time.time(),
            **({"early":True}if getattr(getattr(self.runner,"job_context",None),"early",False)else{})}]
        getattr(self.runner,"resource_progress",lambda _:None)(job)
        try:
            result=(self._sidekick_workload(job,phase,argv,profile,timeout,sidekick)if sidekick else
                self._phase_workload(job,phase,kind,source,output,argv,profile,timeout,network,cargo_home))
            outcome="completed"
            # The test build compiled: a build audit may start now (Broker._audit_compiled, which never raises).
            if phase=="compile_test"and profile=="engine:rust1.90:compile_test":getattr(self.runner,"audit_compiled",lambda _:None)(job)
            return result
        except Exception as error:
            if phase=="test":
                report=test_failure_report(getattr(error,"log",None)or str(error))
                if report:error.failed_tests=report["failed_tests"]
            raise
        finally:
            with self.job_lock():
                # A sidekick phase has no local container record, so its timing carries its start and place for the stage table.
                context=getattr(self.runner,"job_context",None)
                load={}
                if load_start:
                    limits=getattr(self.resources,"cpu_limits",None);used=getattr(self.resources,"cpu_used",None)
                    load={"load":{"start":load_start,"end":self.load_snapshot()},
                          **({"cpu_limits":limits(job.get("job_id"),phase,wall)}if limits else{}),
                          **({"cpu_seconds":used(job.get("job_id"),phase,wall)}if used else{})}
                marks=getattr(context,"phase_marks",None)if context is not None and not sidekick else None
                if context is not None:context.phase_marks=None
                job.setdefault("phase_timings",[]).append({"phase":phase,"recipe":profile,"seconds":round(time.monotonic()-started,3),"outcome":outcome,**({"marks":marks}if marks else{}),**load,
                    **({"where":"sidekick","started_at":wall}if sidekick else{}),**report})
                job["phase_timings"]=job["phase_timings"][-128:]
                job["active_phases"]=[a for a in job.get("active_phases",[])if a.get("id")!=token]
            if job.get("active_verification",{}).get("id")==token:job.pop("active_verification",None)
            getattr(self.runner,"resource_progress",lambda _:None)(job)

    def load_snapshot(self):
        take=getattr(self.resources,"load_snapshot",None)
        return take()if take else{}
    def phase_marks_recorded(self,job,marks):
        """Attach a finished phase's step marks to its execution record (same verification id)."""
        token=getattr(self.runner.job_context,"verification_id",None)
        with self.job_lock():
            for entry in reversed(job.get("execution_history")or[]):
                if token and entry.get("verification_id")==token:entry["marks"]=dict(marks);break
    CREATE_LIMITS=(30,90,90)
    # Seconds a retry waits for the failed try's name to be free again (#527: a create that timed out may still finish).
    NAME_FREE_SECONDS=60
    def create_phase_container(self,job,name,create,mark):
        """`docker create` for a phase container, retried when it timed out or failed (12-21, check bf95b62f: no
        answer within 30 s while a release exported images). Nothing has run yet: the container is created with
        `sleep infinity` and never started, so before another try the half-made name is removed and the same name
        (and with it the same resource reservation) is reused, once Docker shows it free (#527: a timed-out create
        that Docker was still finishing made the next tries fail at once on the name). A stop request
        (PermissionError) is never retried. Each retry is kept in the receipt's `container_create_retries` with a
        safe reason (`create_reason`), never Docker's own text; after the last try ContainerNotStarted says that no
        container ever ran, so the check is queued again once instead of failing.
        Under a job_context.phase_deadline there is one try within it; the phase's own clean-up removes the name."""
        hard=getattr(getattr(self.runner,"job_context",None),"phase_deadline",None)
        if hard is not None:return self.runner.command(create,timeout=max(1,min(self.CREATE_LIMITS[0],hard-time.monotonic())),private_raw=True)
        for attempt,limit in enumerate(self.CREATE_LIMITS,1):
            try:return self.runner.command(create,timeout=limit,private_raw=True)
            except (TimeoutError,RuntimeError)as error:
                reason=create_reason(error)
                record={"container":name,"attempt":attempt,"limit_seconds":limit,"error":type(error).__name__,"reason":reason,"at":round(time.time(),3)}
                mark("create_failed_"+str(attempt))
                free=self.wait_name_free(name)
                record["name_free"]=free
                with self.job_lock():job.setdefault("container_create_retries",[]).append(record)
                if attempt==len(self.CREATE_LIMITS)or not free:
                    raise ContainerNotStarted("starting the build container failed after %d tries (last: %s%s)"
                        %(attempt,reason,"" if free else "; its name stayed in use"))from None
    def wait_name_free(self,name):
        """Remove `name` and wait until Docker no longer lists it, at most NAME_FREE_SECONDS in all (each call's own
        timeout is cut to the time left). True when free; False at the limit or when the job is stopped."""
        deadline=time.monotonic()+self.NAME_FREE_SECONDS
        stop=getattr(getattr(self.runner,"job_context",None),"event",None)
        def left():return max(1,int(deadline-time.monotonic()))
        while True:
            if stop is not None and getattr(stop,"is_set",lambda:False)():return False
            try:self.runner.command(["docker","rm","-f",name],timeout=min(60,left()))
            except (TimeoutError,RuntimeError):pass
            try:
                if not self.runner.command(["docker","ps","-a","-q","--filter","name=^/"+re.escape(name)+"$"],timeout=min(30,left())).strip():return True
            except (TimeoutError,RuntimeError):pass
            if time.monotonic()>=deadline:return False
            time.sleep(2)
    def test_rg(self):
        """The pinned ripgrep of the test step, checked against its checksum on every use; None while it is missing.
        A missing one is fetched in the background, so no job waits for the network or fails because of it."""
        target=Path(self.config["state_root"])/"test-tools"/("rg-"+TEST_RG_SHA256)
        if target.is_file()and not target.is_symlink()and hashlib.sha256(target.read_bytes()).hexdigest()==TEST_RG_SHA256:return target
        with TEST_RG_LOCK:
            if not any(t.name=="fetch-test-rg"for t in threading.enumerate()):
                threading.Thread(target=self.fetch_test_rg,args=(target,),name="fetch-test-rg",daemon=True).start()
        return None
    @staticmethod
    def fetch_test_rg(target):
        """Download, check and place the pinned ripgrep. A failure is printed to the broker's journal; the next test step tries again."""
        token=uuid.uuid4().hex;archive=target.with_name(token+".tar.gz");fresh=target.with_name(token+".new")
        try:
            if target.parent.is_symlink():raise ValueError("Test tools directory symlink")
            target.parent.mkdir(mode=0o755,parents=True,exist_ok=True)
            subprocess.run(["curl","--fail","--silent","--show-error","--location","--proto","=https","--proto-redir","=https",
                "--max-time","300","--output",str(archive),TEST_RG_URL],check=True,capture_output=True,timeout=330)
            with tarfile.open(archive)as tar:body=tar.extractfile(TEST_RG_MEMBER).read()
            if hashlib.sha256(body).hexdigest()!=TEST_RG_SHA256:raise ValueError("Downloaded ripgrep differs from its pinned checksum")
            fresh.write_bytes(body);fresh.chmod(0o555);os.replace(fresh,target)
        except Exception as error:print("test ripgrep not fetched: "+type(error).__name__+": "+str(error)[:300],file=sys.stderr,flush=True)
        finally:
            archive.unlink(missing_ok=True);fresh.unlink(missing_ok=True)
    def _phase_workload(self,job,phase,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None):
        """Launch one identified container and preserve counters before removing a terminal container."""
        # Where a phase's seconds go outside its container (RELEASE CRITICAL PATH items 5-7, 12-20: 25-100 s per
        # server step): seconds after entry for each step, kept on the phase timing and its execution record.
        entered=time.monotonic();marks={"at":round(time.time(),3)}
        def mark(name):marks[name]=round(time.monotonic()-entered,2)
        self.runner.job_context.phase_marks=marks
        # A listed test group may run its executable in the running app's image (test_group sets it).
        app_image=job.get("test_app_image")if phase=="test"else None
        image=app_image or self.runner.compiler_runtime(job)["image"];mark("runtime")
        rg=self.test_rg()if phase=="test"and not app_image else None
        if phase=="test"and not app_image and rg is None:job["test_rg_missing"]=True
        extra=["--no-healthcheck","--entrypoint",""]if app_image else["--mount","type=bind,src="+str(rg)+",dst=/usr/local/bin/rg,readonly"]if rg else[]
        jobhex=uuid.UUID(job["job_id"]).hex
        name="webagent-build-"+self.config["instance"]+"-"+jobhex+"-"+phase+"-"+uuid.uuid4().hex[:8]
        output.mkdir(parents=True,exist_ok=True)
        cap=compiler_cap(job.get("compiler_memory_cap"))if phase in {"compile_test","compile_release","compile_linked","plugin_compile","plugin_test"}and kind in {"engine","plugin"}else None
        if cap is not None and not self.resources.enabled:raise ValueError("Compiler cap requires enforced resource admission")
        # Early work (beside the release compile) runs at the compile's low CPU weight with fewer jobs and takes a place
        # only when one is free. Without one the step itself waits, so nothing prepared for it is done again; once the
        # release needs the result it is an ordinary step.
        early=self.early()
        while True:
            admission_started=time.monotonic()
            try:self.resources.enter(name,job,phase,profile,kind,timeout=timeout,hard_cap=cap,early=early);break
            except self.resources.EarlyDeferred:early=self.early(EARLY_RETRY_SECONDS)
        admission_seconds=time.monotonic()-admission_started;mark("admitted")
        # Checks budget only execution: queued time for a slot is added to the job's wait total.
        with self.job_lock():job["admission_wait_seconds"]=round(job.get("admission_wait_seconds",0)+admission_seconds,3)
        # The phase's time limit starts at admission: time queued for a slot is recorded, not charged.
        identity=None;success=False;diagnostic_complete=False;primary=False
        parent="webagent-build-"+self.config["instance"]+".slice"
        create=["docker","create","--name",name,"--cgroup-parent",parent,"--label","webagent.scheduler.instance="+self.config["instance"],"--label","webagent.scheduler.job="+jobhex,"--label","webagent.scheduler.phase="+phase,
            *(["--label","webagent.scheduler.early=1"]if early else[]),"--cap-drop","ALL",*self.open_files_args(phase),"--security-opt","no-new-privileges",*self.pids_limit_args(),"--user",str(self.config["service_uid"])+":"+str(self.config["service_gid"]),
            "--network","bridge"if network else"none","--mount","type=bind,src="+str(source)+",dst=/build"+(""if phase=="test"else",readonly"),
            "--mount","type=bind,src="+str(output)+",dst=/output",*(["--mount","type=bind,src="+str(cargo_home)+",dst=/output/cargo"]if cargo_home else[]),*extra,"-w","/build",
            "-e","CARGO_HOME=/output/cargo","-e","CARGO_TARGET_DIR=/output/target","-e","CARGO_BUILD_JOBS="+str(self.tuning("early_confined_jobs",4)if early else self.tuning("cargo_build_jobs",int(CARGO_BUILD_JOBS))),"-e","CARGO_INCREMENTAL="+self.incremental(job,profile),"--env","RUSTFLAGS="+RUSTFLAGS,
            "-e","CARGO_PROFILE_DEV_DEBUG=0","-e","CARGO_PROFILE_TEST_DEBUG=0","-e","CARGO_PROFILE_RELEASE_DEBUG=0",*self.test_stack_env(phase),*self.test_tmpfs_args(phase),*self.cpu_weight_args(phase,job),*self.oom_args(job),image,"sleep","infinity"]
        if cap is not None:create[create.index(image):create.index(image)]=["--memory",str(cap),"--memory-swap",str(cap)]
        try:
            self.create_phase_container(job,name,create,mark);mark("created")
            # Only the protected helper binds exact name, labels and cgroup parent;
            # Docker's merged diagnostic stream is not a machine identity channel.
            created=self.runner.resource_request({"operation":"identity","container":name})
            candidate=created.get("container_id")
            if not isinstance(candidate,str)or not re.fullmatch(r"[a-f0-9]{64}",candidate)or created.get("state")!="created"or created.get("phase")!=phase:raise ValueError("Compiler container identity invalid")
            identity=candidate;mark("identified")
            with self.resources.lock:self.resources.rows[name]["container_id"]=identity
            hard=getattr(self.runner.job_context,"phase_deadline",None)
            self.runner.command(["docker","start",name],timeout=30 if hard is None else max(1,min(30,hard-time.monotonic())));mark("started")
            if cap is not None:self.runner.resource_request({"operation":"seal","container":name,"expected_id":identity})
            self.resources.attached(name,identity)
            self.runner.job_context.phase_container=name
            if cap is not None:
                observed=self.runner.resource_request({"operation":"stats","container":name})
                if observed.get("container_id")!=identity or observed.get("memory_max")!=cap or observed.get("swap_max")!=0:raise ValueError("Compiler memory cap was not enforced by the kernel")
                job.setdefault("compiler_cap_outcomes",[]).append({"phase":phase,"recipe":profile,"requested_bytes":cap,"observed_memory_max":observed["memory_max"],"observed_swap_max":observed["swap_max"],"container_id":identity,"outcome":"running"})
                getattr(self.runner,"resource_progress",lambda _:None)(job)
            # Docker wait reports exit status as data. Logs and counters remain available afterward.
            self.runner.job_context.observation_scope={"phase":phase,"recipe":profile,"kind":kind,
                "target":job.get("test_filter")or("workspace"if "--workspace"in argv else phase),
                "verification_id":getattr(self.runner.job_context,"verification_id",None),"admission_seconds":round(admission_seconds,3),
                **({"early":True}if early else{})}
            self.runner.job_context.last_observation=None
            try:
                mark("exec");logs=self.runner.command(["docker","exec",name,*argv],timeout=timeout)
                if phase=="test"and not app_image and rg is None:logs=TEST_RG_MISSING+logs
            finally:
                mark("exited");self.runner.job_context.observation_scope=None
                # This thread's own observation: a concurrent phase of the job may own the shared one.
                observed=getattr(self.runner.job_context,"last_observation",None)
                if observed:
                    with self.job_lock():
                        job.setdefault("execution_history",[]).append({k:v for k,v in observed.items()if k!="events"})
                        job["execution_history"]=job["execution_history"][-128:]
            self.persist_phase_log(job,logs)
            success=True;return logs
        except BaseException as error:
            primary=True
            diagnostic_complete=(isinstance(error,RuntimeError) and cap is None and argv[:2]==["cargo","check"] and getattr(error,"exit_code",None)==1 and self.resources.diagnostic_check(str(error)))
            raise
        finally:
            self.runner.job_context.phase_container=None
            oom=False;proof_error=None
            try:
                if cap is not None and identity is not None:
                    try:
                        observed=self.runner.resource_request({"operation":"stats","container":name})
                        oom=observed.get("oom_kills",0)>0 or observed.get("oom_events",0)>0
                        # Final kernel proof must match the durable reservation after any resize.
                        with self.resources.lock:
                            row=self.resources.rows[name];change=row.get("memory_change")
                            if change and change.get("state")in {"intent","uncertain"}:
                                self.resources.reconcile_memory(name,observed)
                            final_cap=row.get("hard_cap",cap)
                            if observed.get("container_id")!=identity or observed.get("memory_max")!=final_cap or observed.get("swap_max")!=0 or row.get("memory_change",{}).get("state")in {"intent","uncertain"}:
                                raise ValueError("Compiler memory completion proof changed or needs reconciliation")
                            timeline=list(row.get("memory_history",[]))
                    except (OSError,ValueError,RuntimeError,TimeoutError,PermissionError)as error:
                        proof_error=error;observed={};timeline=[];success=False
                    if job.get("compiler_cap_outcomes"):
                        result=job["compiler_cap_outcomes"][-1];result.update(final_memory_max=observed.get("memory_max"),memory_changes=timeline,oom_events=observed.get("oom_events"),oom_kills=observed.get("oom_kills"),peak_memory=observed.get("peak_memory"),outcome="oom"if oom else("completed"if success and proof_error is None else"failed"))
                        getattr(self.runner,"resource_progress",lambda _:None)(job)
            finally:
                try:
                    try:
                        measure=getattr(self.runner,"measure_disk_output",None)
                        if callable(measure)and success and not oom and proof_error is None:measure(name,output)
                    finally:
                        self.finish_phase(name,identity,success and not oom and proof_error is None,diagnostic_complete and not oom and proof_error is None)
                        mark("cleaned");self.phase_marks_recorded(job,marks)
                except BaseException:
                    if not primary:raise
            if not primary:
                if oom:raise RuntimeError("Compiler memory cap exceeded (OOM); check failed")
                if proof_error is not None:raise RuntimeError("Compiler memory completion evidence unavailable or changed")from proof_error
    # --- Broker sidekick (scheduler.sidekick): the Rust test half on a second machine ---
    def sidekick_state_path(self):
        # Never a top-level state_root/*.json: the broker reads every one of those as a job receipt at startup.
        folder=Path(self.config["state_root"])/"coordination"/"sidekick";folder.mkdir(parents=True,exist_ok=True)
        return folder/"state.json"
    def sidekick_state(self):
        """The live switch and automatic pause; read at every job start, so changes need no restart. Absent means on."""
        try:value=json.loads(self.sidekick_state_path().read_text())
        except (OSError,ValueError):value={}
        return value if isinstance(value,dict)else{}
    def sidekick_update_state(self,change):
        """Read-modify-write the live record under its lock (the switch command and jobs both write it)."""
        path=self.sidekick_state_path()
        with open(path.with_suffix(".lock"),"a")as guard:
            fcntl.flock(guard,fcntl.LOCK_EX)
            value=self.sidekick_state();change(value)
            temporary=path.with_suffix(".new");temporary.write_text(json.dumps(value,sort_keys=True));os.replace(temporary,path)
            return value
    def sidekick_settings(self):
        value=self.tuning("sidekick",None)
        if not isinstance(value,dict):value=self.tuning("remote_tests",None)  # its name before the sidekick rename
        return value if isinstance(value,dict)else None
    def job_record(self,job_id):
        """Another job's receipt (the job holding the sidekick); {} when unknown."""
        if not isinstance(job_id,str)or not re.fullmatch(r"[a-f0-9-]{36}",job_id):return{}
        try:value=json.loads((Path(self.config["state_root"])/(job_id+".json")).read_text())
        except (OSError,ValueError):return{}
        return value if isinstance(value,dict)else{}
    @staticmethod
    def sidekick_rank(job):
        """Priority on the sidekick, lower first: 0 a release's test half, 0.5 compile ahead, 1 a check, 2 the
        ahead-of-time merged check (item A marks its job sidekick_priority 2). An unknown holder ranks first, so it is
        never pre-empted."""
        if not job:return -1
        if job.get("operation")!="check":return 0
        if job.get("check_task")=="compile_ahead":return 0.5
        return 2 if job.get("sidekick_priority")==2 else 1
    @staticmethod
    def suite_started(record):
        """Whether a job's suite phase is running (its receipt lists an active test phase)."""
        return any(phase.get("phase")=="test"for phase in record.get("active_phases")or[])
    def server_check_slot_free(self,job):
        """Whether this server's check compile slot (the engine-check component) is free of other jobs."""
        rows=getattr(self.resources,"rows",None)or{}
        return not any(row.get("component")=="engine-check"and row.get("job_id")!=job["job_id"]
                       and row.get("state")in {"admitted","running","parked"}for row in rows.values())
    def free_own_hold(self,job):
        """A check queued again after a broker restart may still hold the sidekick from its first run. Taking this
        server's path, it frees that hold itself (`end` frees only a hold of its own job id; K6, 12-20)."""
        if not job.get("requeued_after_restart"):return
        settings=self.sidekick_settings()or{}
        if not all(isinstance(settings.get(k),str)and settings[k]for k in ("host","user","key","known_hosts")):return
        try:self.sidekick_call(settings,"end",job["job_id"],"fallback",timeout=60)
        except PermissionError:raise
        except Exception:pass  # the sidekick's own status repair frees it once this job has ended
    def sidekick_checks_on(self,job=None):
        """The live switch for checks on the sidekick, default off: on for every check (checks-on), or only for named
        tasks (checks-task TASK, for the measurements before it goes on)."""
        state=self.sidekick_state()
        return state.get("checks")is True or(job is not None and job.get("task_id")in(state.get("checks_tasks")or[]))
    def sidekick_for_check(self,job):
        """The sidekick for a check when checks may use it and it is free of a release: a check holding it is waited
        for ("waiting for the sidekick behind <job>", at most SIDEKICK_CHECK_WAIT_SECONDS) when that check has started
        its suite and this server's check compile slot is busy. While a release compiles on this server
        (checks_wait_for_sidekick, README "Checks wait for the sidekick") it waits behind any holder instead, a release
        included, for checks_sidekick_wait_minutes in all per check. Otherwise a release holding it, a switch that is
        off or anything failing sends the check to this server. Returns (settings, state) or None."""
        if not self.sidekick_checks_on(job):self.free_own_hold(job);return None
        # Its early release job has the sidekick for the full suite; this check's compiles run here.
        if (job.get("early_release")or{}).get("state")=="running":return None
        settings=self.sidekick(job)
        if not settings:self.free_own_hold(job);return None
        state={};deadline=time.monotonic()+SIDEKICK_CHECK_WAIT_SECONDS;since=time.time()
        try:
            while True:
                try:self.sidekick_claim(job,settings,state);return settings,state
                except PermissionError:raise
                except SidekickDeclined as error:
                    holder=re.search(r"[a-f0-9-]{36}",str(error))
                    record=self.job_record(holder[0]) if holder else {}
                    # K4 (the design's rule): wait only for a check that has started its suite (it ends within
                    # minutes) and only while this server's check compile slot is busy; otherwise test here at once.
                    leave=self.leave_server_to_release(job)
                    if(not holder or job.get("revoked")or self.check_stopping()or not leave and(self.sidekick_rank(record)!=1
                       or not Executor.suite_started(record)or self.server_check_slot_free(job)or time.monotonic()>=deadline)):raise
                    job["resource_waiting"]={"state":"waiting","resource":"sidekick","reason":"sidekick_busy_release_compiling"if leave else"sidekick_busy","since":since,
                        "elapsed_seconds":round(time.time()-since),"owners":[{"job_id":holder[0],"phase":"check"if record.get("operation")=="check"else"release","state":"running"}]}
                    getattr(self.runner,"resource_progress",lambda _:None)(job)
                    self.sidekick_wait(job)
                    # Switched off or paused meanwhile: test here now.
                    if not self.sidekick_checks_on(job)or not self.sidekick(job):return None
        except PermissionError:raise
        except Exception as error:
            self.sidekick_note(job,settings,error,state,"claim",failed_step="claim");self.sidekick_release(settings,job,"fallback")
            return None
        finally:
            if job.pop("resource_waiting",None):getattr(self.runner,"resource_progress",lambda _:None)(job)
    def leave_server_to_release(self,job):
        """Whether this check should go on waiting for the sidekick because a release compiles on this server. Read
        again at each look, so a changed setting, or the end of that compile, ends the wait at once."""
        compiling=getattr(self.runner,"release_compiling",None)
        return bool(self.tuning("checks_wait_for_sidekick",True)is True and compiling and compiling()
                    and job.get("sidekick_wait_seconds",0)<60*self.tuning("checks_sidekick_wait_minutes",20))
    def check_stopping(self):
        """Whether this thread's check was cancelled or pre-empted, or the broker stops: its next step then ends it."""
        event=getattr(getattr(self.runner,"job_context",None),"event",None);stop=getattr(self.runner,"cancel",None)
        return any(value is not None and value.is_set()for value in(event,stop))
    def sidekick_wait(self,job,seconds=15):
        """One wait for the sidekick. Like a wait for memory it costs the check none of its own time: not its budget
        (admission_wait_seconds, budget_left) and not its lease."""
        left=job["lease_until"]-time.time()if "lease_until"in job else None
        time.sleep(seconds)
        with self.job_lock():
            for key in("sidekick_wait_seconds","admission_wait_seconds"):job[key]=job.get(key,0)+seconds
        if left is not None and left>0 and not job.get("revoked"):job["lease_until"]=max(job["lease_until"],time.time()+left)
    def sidekick(self,job,state=None):
        """The sidekick's settings when it should take this job's test half; otherwise None, with the reason on the job.
        state: the live record (sidekick_state()) when the caller read it before taking the broker lock."""
        value=self.sidekick_settings()
        if not value or value.get("enabled")is not True or job.get("release_mode")=="stable":return None
        if not all(isinstance(value.get(k),str)and value[k]for k in ("host","user","key","known_hosts")):return None
        state=self.sidekick_state()if state is None else state
        if state.get("enabled")is False:
            job["sidekick"]={"decision":"switched_off","reason":state.get("reason","")[:300]};return None
        if state.get("paused_until",0)>time.time():
            self.sidekick_watch_return(value,state)
            job["sidekick"]={"decision":"paused","until":state["paused_until"],"reason":state.get("last_error","")[:300]};return None
        return value
    def sidekick_ui(self,job,arguments,timeout):
        """One page test run (the docker arguments of release.ui_test_command) on the sidekick: (output, traces, files at
        once there) after a clean pass; the error, with its traces in ui_traces, when tests failed (the caller keeps the files that passed and
        runs the rest here); else None and the caller runs the same tests here. It takes no job hold: page tests have
        slots of their own there (scheduler.sidekick page_tests_max), so a run goes there beside a Rust test half. With
        every slot taken it waits up to page_tests_wait_seconds, but only while this server is busy with other work.
        A fault of the sidekick pauses only its page tests; failing tests and a taken slot pause nothing."""
        state=self.sidekick_state()
        settings=self.sidekick({"release_mode":job.get("release_mode")},state)
        if not settings or state.get("ui")is not True or state.get("ui_paused_until",0)>time.time():return None
        entry=arguments.index("--entrypoint");image=arguments[entry+2]
        value=lambda flag:arguments[arguments.index(flag)+1]
        mount=Path(re.fullmatch(r"type=bind,src=([^,]+),dst=/candidate,readonly",value("--mount"))[1])
        program=list(arguments[entry+3:]);files=settings.get("page_test_files")or int(value("--cpus"))
        program=["--test-concurrency=%d"%files if a.startswith("--test-concurrency=")else a for a in program]
        record={"where":"sidekick","files_at_once":files,"passed":False};started=time.monotonic();run=None
        context=self.runner.job_context;outer=getattr(context,"observation_scope",None)
        try:
            if image not in self.sidekick_sync(settings,record).get("images",[]):
                saver=subprocess.Popen(["docker","save",image],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
                try:loaded=self.sidekick_json(settings,"load-ui-image",image,stdin=saver.stdout,timeout=1800)
                finally:saver.stdout.close();saver.wait(120)
                if saver.returncode or not loaded.get("present"):raise ValueError("Page test image transfer to the sidekick failed")
                record["image_transferred"]=True
            tree,sha=self.sidekick_tree(mount);run=uuid.uuid4().hex
            request=json.dumps({"image":image,"user":value("--user"),"files_at_once":files,"arguments":program,"sha256":sha,"slots":settings.get("page_tests_max",1)})
            # As in index_command: only the run before publication marks the job's progress.
            if job.get("phase")=="frontend_tests":context.observation_scope={"phase":"ui_test","recipe":"sidekick:"+image,"kind":"ui_test","target":"ui-fixtures"}
            give_up=time.monotonic()+settings.get("page_tests_wait_seconds",120)
            try:
                while True:
                    try:
                        with self.long_run():output=self.runner.command(self.sidekick_argv(settings,"ui",job["job_id"],run,self.sidekick_seconds(job,timeout)),stdin=request.encode()+b"\n"+tree,timeout=int(timeout)+SIDEKICK_START_SECONDS)
                        break
                    except RuntimeError as error:
                        if getattr(error,"exit_code",None)!=4 or"slot busy"not in str(error)or time.monotonic()>=give_up or not self.server_busy(job):raise
                        stop=getattr(context,"event",None)or threading.Event()
                        if stop.wait(10):raise PermissionError("host job stop requested while waiting for the sidekick's page test slot")from error
                        record["waited_seconds"]=round(time.monotonic()-started,1)
            finally:context.observation_scope=outer
            # The pass is proven here; as on the server, traces that cannot be read only forgo traced reuse.
            record["passed"]=True
            try:result=self.sidekick_json(settings,"ui-result",run)
            except PermissionError:raise
            except Exception:result={}
            record["cpu_seconds"]=result.get("cpu_seconds")
            return output,result.get("traces"),files
        except PermissionError:raise
        except Exception as error:
            if getattr(error,"exit_code",None)==1:
                record["reason"]="tests failed";error.ui_record=record
                try:error.ui_traces=self.sidekick_json(settings,"ui-result",run).get("traces")
                except PermissionError:raise
                except Exception:error.ui_traces=None
                return error
            record["reason"]=str(error)[-300:]
            # Tests that still went on when their time was up would only use it up here once more, and the sidekick is well.
            # A silent run says nothing about either: it runs here, as before.
            if isinstance(error,TimeoutError)and getattr(error,"progressing",False):raise
            if self.sidekick_infrastructure(error):
                until=time.time()+int(settings.get("pause_seconds",1800));lost=self.sidekick_lost(error)
                try:self.sidekick_watch_return(settings,self.sidekick_update_state(lambda live:live.update(ui_paused_until=until,ui_last_error=str(error)[-300:],
                    ui_lost=lost and not self.sidekick_lost_again(live,settings))))
                except OSError:pass
            return None
        finally:
            record["seconds"]=round(time.monotonic()-started,1)
            with UI_USAGE_LOCK:job["ui_test_usage"]=[*job.get("ui_test_usage",[]),record][-32:]
    def server_busy(self,job):
        """True while a step of another job runs on this server: then waiting for the sidekick beats starting here."""
        load=getattr(getattr(self.runner,"resources",None),"load_snapshot",None)
        return any(not str(p).startswith(str(job["job_id"])[:8])for p in((load()if load else{}).get("phases")or[]))
    @staticmethod
    def sidekick_test_failure(error):
        """The failing test names and first panic line when the error is a finished test result (not a
        disconnect, timeout or decline); otherwise None."""
        if isinstance(error,(SidekickDeclined,TimeoutError))or Executor.sidekick_infrastructure(error):return None
        text=getattr(error,"log",None)or str(error)
        tests=list(dict.fromkeys(re.findall(r"^test (\S+) \.\.\. FAILED$",text,re.M)))
        if not tests and "test result: FAILED" not in text:return None
        line=next((row.strip()[:300]for row in text.splitlines()if "panicked at" in row),"")
        # The names are all of them only when every result line counts exactly as many: a name can be lost in the
        # output (text before it on its line, a cut log), and a program that crashed prints no result line at all.
        failed=re.findall(r"test result: FAILED\. \d+ passed; (\d+) failed",text)
        return {"tests":tests[:10],"line":line,**({"names_missing":True}if not failed or any(int(n)!=len(tests)for n in failed)else{})}
    @staticmethod
    def sidekick_reason(error):
        """A short reason: the failing tests for a test result, else the error's start and end (the start
        alone is often compiler warnings that say nothing about the failure)."""
        failure=Executor.sidekick_test_failure(error)
        if failure:return ("failing tests: "+", ".join(failure["tests"])if failure["tests"]else"tests failed")+("; "+failure["line"]if failure["line"]else"")
        text=str(error)
        return text if len(text)<=600 else text[:120]+" ... "+text[-470:]
    def sidekick_note(self,job,settings,error,state,step,**extra):
        """Record why the sidekick did not finish. True when the error is a test failure in its suite that
        fails the job as it stands (trust_test_failures, default on): its binaries and script were checked."""
        failure=self.sidekick_test_failure(error)if step=="suite"else None
        final=failure is not None and settings.get("trust_test_failures",True)is not False
        job.setdefault("sidekick",{}).update(decision="declined"if isinstance(error,SidekickDeclined)else"failed"if final else"fallback",
            reason=self.sidekick_reason(error),kept_steps=len(state.get("done")or[]),**extra,**({"failing_tests":failure["tests"],"names_missing":failure.get("names_missing",False)}if failure else{}))
        if failure:
            # The assertion message follows the panic line, which the reason alone cuts off. The log is
            # already scrubbed at the host's command boundary (host.scrub), like the kept job log.
            text=getattr(error,"log",None)or str(error)
            job["sidekick"].update(panic_excerpt=self.panic_excerpt(text),
                **({"container_pids":pids[-1][:200]}if(pids:=re.findall(r"^sidekick container pids: (.*)$",text,re.M))else{}))
        self.sidekick_outcome(settings,error)
        return final
    @staticmethod
    def panic_excerpt(text,each=2048,total=8192):
        """Up to each characters from every panic line on (the panic and its message), at most total in all."""
        parts=[]
        for found in re.finditer(r"^.*panicked at.*$",text,re.M):
            part=text[found.start():found.start()+each]
            if sum(map(len,parts))+len(part)>total:break
            parts.append(part)
        return "\n...\n".join(parts)
    @staticmethod
    def failed_step_command(script,done):
        """The command (without arguments) of the first test executable in the suite script that did not pass;
        None when that step is the doctests or every step passed."""
        for line in script:
            found=re.match(r"((?:cd \S+ && )?/output/artifacts/(tests/[a-z0-9_]+-[a-f0-9]{16})) ",line)
            if found and found[2]not in done:return found[1]
            if Executor.suite_step(line)=="doctests"and "doctests"not in done:return None
        return None
    def sidekick_recheck(self,job,application,output,state,record=None):
        """After a test failure on the sidekick, run only its failing tests here, in the same executable. True when
        they all pass: a false alarm, so that step counts as passed and the rest of the suite runs here. False when
        any fails again, the step is the doctests or the names may be incomplete: the job fails as before.
        record is the sidekick record, or job["test_rerun"] for a suite that failed on this server."""
        record=job["sidekick"]if record is None else record;tests=record.get("failing_tests")or[]
        command=Executor.failed_step_command(state.get("script")or[],state.get("done")or[])
        # The failing test executable names its crate: a merged build pins the failure on the member that changed it.
        if command is not None:record["failed_step"]=command.rsplit("/output/artifacts/",1)[1]
        if not tests or len(tests)>=10 or command is None or record.get("names_missing"):record["recheck"]="not_possible";return False
        threads="--test-threads="+str(self.tuning("test_threads",TEST_THREADS))
        script=['export LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"',
            command+" --exact "+" ".join(shlex.quote(name)for name in tests)+" "+threads]
        try:logs=self.phase(job,"test","test",application,output,["sh","-c","\n".join(script)],"engine:rust1.90:test")
        except PermissionError:raise
        except Exception:record["recheck"]="failed";return False
        if sorted(re.findall(r"^test (\S+) \.\.\. ok$",logs,re.M))!=sorted(tests):record["recheck"]="failed";return False
        record.update(recheck="passed",**({"decision":"fallback"}if "decision" in record else{}))
        state["done"]=[*(state.get("done")or[]),command.rsplit("/output/artifacts/",1)[1]]
        state["partial"]=state.get("partial","")+logs
        return True
    def local_recheck(self,job,application,output,selection,steps,error):
        """A suite run here that reported failing tests: run only those once, alone, in their executable, then the
        steps after it. Returns the suite output when everything passes (the failure was a flake, recorded in
        job["test_rerun"]); otherwise raises the failure that stands, so a real failure still fails the job."""
        failure=self.sidekick_test_failure(error)
        record=job["test_rerun"]={"failing_tests":(failure or{}).get("tests",[]),"first_failure":self.sidekick_reason(error)[:300],
            **({"names_missing":True}if(failure or{}).get("names_missing")else{})}
        if failure is None or selection["argv"][:2]!=["sh","-c"]:
            record["recheck"]="not_possible";raise error
        partial,done=self.sidekick_partial(getattr(error,"log",None)or str(error),steps)
        state={"script":selection["argv"][2].split("\n"),"done":done,"partial":partial}
        if not self.sidekick_recheck(job,application,output,state,record):raise error
        try:rest=self.phase(job,"test","test",application,output,self.suite_remainder(selection,state["done"]),"engine:rust1.90:test")
        except Exception:
            record["remainder"]="failed";record.pop("failed_step",None);raise  # that program passed; a later one failed
        record["remainder"]="passed"
        return state["partial"]+rest
    def replay_here(self,job,application,output,names):
        """Run retained test executables on this server, one by one. As in a suite run here (local_recheck), the first
        one that reports failing tests gets those tests run once more, alone (job["test_rerun"]); a second failure in
        any executable stands (12-24, job 90685956: one slow terminal test failed a release)."""
        text="";rerun=False
        for name in names:
            command="/output/artifacts/tests/"+name;threads="--test-threads="+str(self.tuning("test_threads",TEST_THREADS))
            try:text+=self.phase(job,"test","test",application,output,Executor.replay_argv(command,threads),"engine:rust1.90:test")
            except Exception as error:
                if rerun:job["test_rerun"].update(failed_step="tests/"+name,remainder="failed")  # a merged build blames this one
                if rerun or not Executor.suite_test_failure(error):raise
                rerun=True;failure=self.sidekick_test_failure(error)or{}
                record=job["test_rerun"]={"failing_tests":failure.get("tests",[]),"first_failure":self.sidekick_reason(error)[:300],
                    **({"names_missing":True}if failure.get("names_missing")else{})}
                state={"script":[command+" "+threads],"partial":text}
                if not self.sidekick_recheck(job,application,output,state,record):raise
                text=state["partial"]
        return text
    @staticmethod
    def suite_test_failure(error):
        """A suite that ran and reported failing tests, as opposed to a timeout, disconnect, compile or setup error."""
        if isinstance(error,TimeoutError)or Executor.sidekick_infrastructure(error):return False
        return "test result: FAILED"in(getattr(error,"log",None)or str(error))
    @staticmethod
    def sidekick_infrastructure(error):
        """A connection, timeout, transfer or capacity problem, as opposed to a compile or test result or a decline."""
        if isinstance(error,SidekickDeclined):return False
        if isinstance(error,(TimeoutError,OSError,ValueError)):return True
        return isinstance(error,RuntimeError)and getattr(error,"exit_code",None)in {2,3,124,255}
    def sidekick_outcome(self,settings,error=None):
        """Infrastructure failures pause the sidekick for pause_seconds, then switch it off after max_failures in a
        row; a job it completed clears the count. Declines and real compile or test failures change nothing. After a lost
        connection the pause ends as soon as the sidekick answers again (sidekick_watch_return), once per pause_seconds;
        a further loss within that time counts as the same one, so a shaky link is not switched off sooner than before."""
        if error is not None and not self.sidekick_infrastructure(error):return
        pause=int(settings.get("pause_seconds",1800));limit=int(settings.get("max_failures",3))
        def change(value):
            if error is None:value.update(failures=0,paused_until=0,lost=False);return
            now=time.time();again=self.sidekick_lost_again(value,settings);lost=self.sidekick_lost(error)
            same=lost and now-value.get("returned_at",0)<pause and now-value.get("counted_at",0)<pause
            value.update(failures=value.get("failures",0)+(not same),last_error=str(error)[:300],last_failure_at=now,paused_until=now+pause,lost=lost and not again)
            if not same:value["counted_at"]=now
            if value["failures"]>=limit:
                value.update(enabled=False,changed_by="broker",changed_at=now,
                    reason="switched off automatically after %d failures in a row: %s"%(value["failures"],str(error)[:200]))
        try:self.sidekick_watch_return(settings,self.sidekick_update_state(change))
        except OSError:pass
    @staticmethod
    def sidekick_lost(error):
        """Whether the connection itself failed, so an answer shows the sidekick is well again: ssh's own exit code, or a
        control call that got no reply in its time. Running out of time in a build or test step is not one."""
        return getattr(error,"exit_code",None)==255 or isinstance(error,ConnectionError)or getattr(error,"sidekick_silent",False)is True
    @staticmethod
    def sidekick_lost_again(state,settings):
        """Whether a pause already ended early within pause_seconds: then the next one runs its full time. Jobs that
        report the same loss a little later (SIDEKICK_SAME_LOSS_SECONDS) do not make it a second one."""
        return SIDEKICK_SAME_LOSS_SECONDS<time.time()-state.get("returned_at",0)<int(settings.get("pause_seconds",1800))
    def sidekick_watch_return(self,settings,state):
        """After a lost connection, ask the sidekick every return_probe_seconds (0: never) until it answers, and end the pause
        then instead of after pause_seconds. One background thread; a job that finds the pause starts it again after a
        broker restart."""
        every=settings.get("return_probe_seconds",SIDEKICK_RETURN_PROBE_SECONDS)
        waiting=lambda value:value.get("enabled")is not False and(value.get("lost")is True and value.get("paused_until",0)>time.time()
            or value.get("ui_lost")is True and value.get("ui_paused_until",0)>time.time())
        if not every or not waiting(state):return
        with self.sidekick_return_lock:
            if self.sidekick_returning is not None and self.sidekick_returning.is_alive():return
            self.sidekick_returning=threading.Thread(target=self._sidekick_await_return,args=(settings,every,waiting),name="sidekick-return",daemon=True)
            self.sidekick_returning.start()
    def _sidekick_await_return(self,settings,every,waiting):
        argv=self.sidekick_argv(settings,"status")
        while True:
            time.sleep(every)
            if not waiting(self.sidekick_state()):return
            try:reply=subprocess.run(argv,capture_output=True,timeout=20);answered=reply.returncode==0 and isinstance(json.loads(reply.stdout),dict)
            except (OSError,ValueError,subprocess.SubprocessError):answered=False
            if not answered:continue
            def change(value):
                if value.get("lost")is True:value.update(paused_until=0)
                if value.get("ui_lost")is True:value.update(ui_paused_until=0)
                value.update(lost=False,ui_lost=False,returned_at=time.time())
            try:self.sidekick_update_state(change)
            except OSError:continue
            return
    @staticmethod
    def sidekick_argv(settings,*words):
        """SSH to the sidekick's forced command with the broker's own key and pinned host key; no shell is reachable."""
        return ["ssh","-i",settings["key"],"-o","BatchMode=yes","-o","IdentitiesOnly=yes","-o","StrictHostKeyChecking=yes",
            "-o","UserKnownHostsFile="+settings["known_hosts"],"-o","ConnectTimeout=10","-o","ServerAliveInterval=15",
            "-o","ServerAliveCountMax=4",settings["user"]+"@"+settings["host"],*words]
    def sidekick_call(self,settings,*words,stdin=None,timeout=120,output_file=None):
        """A control verb; its small JSON reply is read raw, since the log scrubber masks hash-like values. A failure
        names the verb, the exit code and the end of the error output (ssh's or the sidekick's own message)."""
        with tempfile.TemporaryFile()as errors:
            try:return self.runner.command(self.sidekick_argv(settings,*words),stdin=stdin,timeout=timeout,output_file=output_file,private_raw=output_file is None,errors_file=errors)
            except TimeoutError as error:error.sidekick_silent=True;raise
            except RuntimeError as error:
                errors.seek(0,os.SEEK_END);errors.seek(max(0,errors.tell()-4000))
                detail=" ".join(_masking.mask_credentials(errors.read().decode("utf-8","replace")).split())[-300:]
                # The same error object: its exit_code still decides whether this counts against the sidekick.
                error.args=("sidekick %s failed, exit %s: %s"%(words[0]if words else"command",getattr(error,"exit_code","?"),detail or error),)
                raise
    def sidekick_json(self,settings,*words,**kwargs):
        return json.loads(self.sidekick_call(settings,*words,**kwargs))
    def sidekick_send_rg(self,job,settings):
        """The tools of a sidekick test step: ripgrep, sent once and kept there by checksum; {} while it is missing here."""
        rg=self.test_rg()
        if rg is None:return {}
        if self.sidekick_json(settings,"have",stdin=json.dumps([TEST_RG_SHA256]).encode()):
            body=io.BytesIO()
            with tarfile.open(fileobj=body,mode="w")as tar:tar.add(rg,arcname=TEST_RG_SHA256,recursive=False)
            self.sidekick_call(settings,"put-binaries",job["job_id"],stdin=body.getvalue(),timeout=300)
        return {"rg":TEST_RG_SHA256}
    def _sidekick_workload(self,job,phase,argv,profile,timeout,remote):
        """One phase on the sidekick: the same image, recipe, test tools and incremental setting as a local phase."""
        tools=self.sidekick_send_rg(job,remote["settings"])if phase=="test"else{}
        if phase=="test"and not tools:job["test_rg_missing"]=True
        request=json.dumps({"argv":argv,"image":remote["image"],"cargo_key":remote["cargo_key"],"incremental":self.incremental(job,profile),
            "output":remote.get("output","compile"),"tools":tools}).encode()
        # Phase output is a log: it keeps the scrubbed, observed path of a local phase.
        with self.long_run():logs=self.runner.command(self.sidekick_argv(remote["settings"],"run",job["job_id"],phase,self.sidekick_seconds(job,timeout)),stdin=request,timeout=int(timeout)+SIDEKICK_START_SECONDS)
        if phase=="test"and not tools:logs=TEST_RG_MISSING+logs
        self.persist_phase_log(job,logs);return logs
    @staticmethod
    def sidekick_program():
        """The sidekick program this broker release ships; None outside an installed release."""
        path=Path(__file__).with_name("sidekick.py")
        return path.read_bytes()if path.is_file()else None
    def sidekick_job_finished(self,job_id):
        """True only when this broker's receipt for job_id exists and is no longer queued or running. A missing or
        unreadable receipt (a production release id, a pruned job, a save in progress) counts as live."""
        if not isinstance(job_id,str)or not re.fullmatch(r"[a-f0-9-]{36}",job_id):return False
        try:value=json.loads((Path(self.config["state_root"])/(job_id+".json")).read_text())
        except (OSError,ValueError):return False
        return isinstance(value,dict)and value.get("job_id")==job_id and value.get("status")not in {"queued","running"}
    def sidekick_repair(self,settings,status,record):
        """A hold left by a job that has finished here (its end call was lost, e.g. the sidekick stopped
        answering) is freed through the sidekick's own cancel verb, which frees only a hold that job still owns
        and kills only that job's containers. A hold of a queued or running job, or of an unknown one, stays."""
        held=(status.get("busy")or{}).get("job_id")
        if not self.sidekick_job_finished(held):return status
        self.sidekick_call(settings,"cancel",held,timeout=60)
        record["repaired_hold"]=held
        return self.sidekick_json(settings,"status",timeout=30)
    def sidekick_status(self,settings,record,timeout=30):
        """The sidekick's status, with a stale hold of a finished job repaired first."""
        return self.sidekick_repair(settings,self.sidekick_json(settings,"status",timeout=timeout),record)
    def sidekick_sync(self,settings,record):
        """Health check plus version sync: push this release's sidekick program when the hashes differ."""
        status=self.sidekick_status(settings,record)
        program=self.sidekick_program()
        if program is not None and status.get("code_sha256")!=hashlib.sha256(program).hexdigest():
            sha=hashlib.sha256(program).hexdigest()
            self.sidekick_call(settings,"update",sha,stdin=program,timeout=60)
            status=self.sidekick_json(settings,"status",timeout=30)
            if status.get("code_sha256")!=sha:raise ValueError("Sidekick program update did not take effect")
            record["program_updated"]=sha[:12]
        if status.get("version",0)<SIDEKICK_PROTOCOL:raise ValueError("Sidekick program is older than this broker")
        if status.get("accepting")is False:raise SidekickDeclined("switched off on the sidekick")
        return status
    @staticmethod
    def sidekick_tree(root):
        """Tar of the application tree plus the digest sidekick.tree_digest computes over the same files."""
        rows=[];stream=io.BytesIO()
        with tarfile.open(fileobj=stream,mode="w")as archive:
            for path in sorted(root.rglob("*")):
                name=path.relative_to(root).as_posix()
                if path.is_symlink():rows.append((name,"link",os.readlink(path)))
                elif path.is_file():
                    with path.open("rb")as body:sha=hashlib.file_digest(body,"sha256").hexdigest()
                    rows.append((name,"x"if path.stat().st_mode&0o111 else"f",sha))
                elif not path.is_dir():continue
                archive.add(path,arcname=name,recursive=False)
        return stream.getvalue(),hashlib.sha256(json.dumps(rows).encode()).hexdigest()
    @staticmethod
    def sidekick_test_files(metadata):
        """Every debug executable the test compile listed: the files retain_test_manifest and the suite read."""
        names=set()
        for line in metadata.read_text().splitlines():
            value=json.loads(line)
            executable=value.get("executable")if value.get("reason")=="compiler-artifact"else None
            if not executable:continue
            if not executable.startswith("/output/target/debug/")or ".."in Path(executable).parts:raise ValueError("Sidekick test executable escaped fixed target")
            names.add(executable.removeprefix("/output/"))
        return sorted(names)
    def sidekick_fetch(self,settings,job,output,names):
        """Copy named sidekick outputs into this job's output; only the requested regular files are accepted."""
        archive=output/("sidekick-fetch-"+uuid.uuid4().hex+".tar")
        try:
            with archive.open("xb")as stream:self.sidekick_call(settings,"fetch",job["job_id"],stdin=json.dumps(names).encode(),timeout=900,output_file=stream)
            with tarfile.open(archive)as tar:
                members=tar.getmembers()
                if sorted(m.name for m in members)!=sorted(names)or not all(m.isfile()for m in members):raise ValueError("Sidekick fetch returned other files")
                for member in members:
                    target=output/member.name
                    if target.is_symlink():raise ValueError("Sidekick fetch target symlink")
                    if target.exists():target.unlink()
                tar.extractall(output,filter="data")
        finally:archive.unlink(missing_ok=True)
    @staticmethod
    def suite_step(line):
        """The suite script step a line runs: the doctests or one retained test executable; None otherwise."""
        if line.startswith("cargo test --workspace --locked --offline --doc"):return "doctests"
        found=re.match(r"cd \S+ && /output/artifacts/(tests/[a-z0-9_]+-[a-f0-9]{16}) ",line)
        return found[1]if found else None
    @staticmethod
    def lane_step(step):
        """Whether a suite step is one that runs in its own lane (SUITE_LANE_STEMS)."""
        return bool(step)and step.startswith("tests/")and step.removeprefix("tests/").rsplit("-",1)[0]in SUITE_LANE_STEMS
    @staticmethod
    def gate_steps(steps):
        """What a release ahead of its tests waits for besides the important tests: every program but the lane's, not the doctests."""
        return {step for step in steps if step!="doctests"and not Executor.lane_step(step)}
    @staticmethod
    def trace_env(step):
        """The environment line that traces one test executable into its own log (test-skip shadow)."""
        return "export WT_LOG=/output/test-trace/"+step.removeprefix("tests/")+".log LD_PRELOAD=$wt"
    @staticmethod
    def trace_prologue():
        """Compile the trace shim; any failure leaves $wt empty, so the suite runs untraced exactly as before."""
        return ["rm -rf /output/test-trace /output/test-trace.tar && mkdir -p /output/test-trace || :",
                "wt=; cat > /tmp/wt.c <<'WT_SHIM'",*TRACE_SHIM.split("\n"),"WT_SHIM",
                "cc -shared -fPIC -O2 -o /tmp/wt.so /tmp/wt.c -ldl >/dev/null 2>&1 && wt=/tmp/wt.so && : >/output/test-trace/.enabled || :"]
    @staticmethod
    def trace_epilogue():
        """After every step passed: one sorted log per executable, packed into one file the server can fetch."""
        return ["unset LD_PRELOAD WT_LOG",
                "(cd /output/test-trace && for f in *.log; do [ -f \"$f\" ] && sort -u -o \"$f\" \"$f\"; done; cd /output && tar -cf test-trace.tar test-trace) >/dev/null 2>&1 || :"]
    @staticmethod
    def sidekick_suite_argv(selection,side_threads=0,trace=False):
        """The selection's script with a marker after each step, so steps that passed survive a disconnect.
        A whole-workspace fallback selection (no script) has no steps.

        With side_threads, each lane step (SUITE_LANE_STEMS, last in the script) starts first in the
        background with its own thread count and output file; the other steps run one after another beside
        it with side_threads; at the end its output is printed whole, then its marker. A failing step stops
        the script (set -e) and the lane with it, so markers still name exactly the steps that passed, in
        script order.

        With trace (test-skip shadow), each test executable runs with the file-access shim and its own log; the
        steps, markers and exit status are unchanged, and a shim that does not compile leaves the run untraced.

        A lane step in two parts (suite_script always) reports its failures and the result of each part while it runs
        (LANE_MARK lines, worded so that nothing counts them as test results), for SuiteWatch."""
        if selection["argv"][:2]!=["sh","-c"]:return selection["argv"],[]
        script=selection["argv"][2].split("\n")
        export=next((line for line in script if line.startswith("export LD_LIBRARY_PATH=")),None)
        lanes=[line for line in script if Executor.lane_step(Executor.suite_step(line))]if side_threads and export else[]
        order=[Executor.lane_step(step)for step in map(Executor.suite_step,script)if step]
        if order!=sorted(order):lanes=[]  # a lane step before another step: its marker would print out of order
        lines=[];steps=[];starts=[];joins=[]
        for line in script:
            step=Executor.suite_step(line)
            if line in lanes:
                n=len(joins);log="/tmp/suite-lane-%d.log"%n
                cd,command=line.split(" && ",1)
                two=" && "in command
                starts+=["("+export+"; "+(Executor.trace_env(step)+"; "if trace else"")+cd+" && "+(""if two else"exec ")+command+") >"+log+" 2>&1 &","lane_%d=$!"%n]
                if two:
                    starts+=["tail --pid=$lane_%d -s 1 -n +1 -F %s 2>/dev/null | sed -un 's/^test result: /%sresult: /p; s/^test \\(.*\\) \\.\\.\\. FAILED$/%sfailed \\1/p' &"%(n,log,LANE_MARK,LANE_MARK),"relay_%d=$!"%n]
                    # The reporter ends first: a line of its own in the middle of the printed output would break that up.
                    joins.append(("lane_status=0; wait $lane_%d || lane_status=$?; kill $relay_%d 2>/dev/null || :; wait $relay_%d 2>/dev/null || :; cat %s; [ $lane_status = 0 ] || exit $lane_status"%(n,n,n,log),step));continue
                joins.append(("if wait $lane_%d; then cat %s; else lane_status=$?; cat %s; exit $lane_status; fi"%(n,log,log),step))
                continue
            if lanes and step:line=re.sub(r"--test-threads=\d+$","--test-threads=%d"%side_threads,line)
            traced=trace and step and step!="doctests"
            if traced:lines.append(Executor.trace_env(step))
            lines.append(line)
            # Only this executable runs traced: the doctests, markers and later steps never see the shim.
            if traced:lines.append("unset LD_PRELOAD WT_LOG")
            if step:lines.append("echo "+shlex.quote(SUITE_MARK+step));steps.append(step)
        at=1 if lines[:1]==["set -e"]else 0
        if starts:
            # The lanes start first (after set -e) and stop with the script, whatever ends it.
            lines[at:at]=starts+["trap 'kill "+" ".join("$lane_%d"%i for i in range(len(joins)))+" 2>/dev/null || :' EXIT"]
        if trace:lines[at:at]=Executor.trace_prologue()
        for join,step in joins:lines+=[join,"echo "+shlex.quote(SUITE_MARK+step)];steps.append(step)
        if trace:lines+=Executor.trace_epilogue()
        return ["sh","-c","\n".join(lines)],steps
    @staticmethod
    def sidekick_partial(text,steps):
        """The output up to the last step marker the sidekick printed, and the steps that passed (set -e stops at a failure)."""
        done=[];end=0
        for match in re.finditer("^"+re.escape(SUITE_MARK)+r"(\S+)$",text,re.M):
            if match[1]in steps and match[1]not in done:done.append(match[1]);end=match.end()
        return text[:end]+("\n"if end else""),done
    @staticmethod
    def suite_remainder(selection,done):
        """The selection's script without the steps already passed."""
        return ["sh","-c","\n".join(line for line in selection["argv"][2].split("\n")if Executor.suite_step(line)not in done)]
    def sidekick_prepare(self,job,application,settings,record):
        """The compiler image by ID (sent once if missing) and the captured application tree, checked by digest."""
        jid=job["job_id"];image=self.runner.compiler_runtime(job)["image"]
        if image not in self.sidekick_json(settings,"status").get("images",[]):
            saver=subprocess.Popen(["docker","save",image],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
            try:loaded=self.sidekick_json(settings,"load-image",jid,image,stdin=saver.stdout,timeout=1800)
            finally:saver.stdout.close();saver.wait(120)
            if saver.returncode or not loaded.get("present"):raise ValueError("Compiler image transfer to the sidekick failed")
            record["image_transferred"]=True
        tree,digest_value=self.sidekick_tree(application)
        synced=self.sidekick_json(settings,"sync-source",jid,stdin=tree,timeout=600)
        if synced.get("sha256")!=digest_value:raise ValueError("Sidekick source differs from captured inputs")
        return image,digest_value,synced
    def sidekick_replay(self,job,application,output,artifacts,manifest,settings,state):
        """Replay the retained test executables on the sidekick, which holds them by sha256 (only missing ones are
        sent). A marker follows each one, so those that passed survive a disconnect; the caller replays the rest
        here; after a test failure the caller re-runs only the failing tests here (sidekick_recheck), unless
        trust_test_failures is off. Staged hashes must equal the retained manifest's."""
        jid=job["job_id"];record=job["sidekick"];record["mode"]="replay"
        image,digest_value,synced=self.sidekick_prepare(job,application,settings,record)
        record.update(image=image,source_sha256=digest_value,source_changed=synced.get("changed"))
        local={};wanted={}
        for row in manifest["tests"]:
            wanted["artifacts/"+row["file"]]=row["sha256"];local[row["sha256"]]=artifacts/row["file"]
        for item in [manifest["support"],*manifest.get("additional_support",[])]:
            wanted[item["destination"]]=item["sha256"];local[item["sha256"]]=artifacts/item["file"]
        missing=self.sidekick_json(settings,"have",stdin=json.dumps(sorted(set(wanted.values()))).encode())
        if missing:
            archive=output/"sidekick-binaries.tar"
            try:
                with tarfile.open(archive,"w")as tar:
                    for sha in missing:tar.add(local[sha],arcname=sha,recursive=False)
                with archive.open("rb")as stream:self.sidekick_call(settings,"put-binaries",jid,stdin=stream,timeout=1800)
            finally:archive.unlink(missing_ok=True)
        record["binaries_sent"]=len(missing)
        staged=self.sidekick_json(settings,"stage-replay",jid,stdin=json.dumps([[sha,destination]for destination,sha in wanted.items()]).encode(),timeout=300)
        if staged!=wanted:raise ValueError("Sidekick replay executables differ from the retained manifest")
        threads="--test-threads="+str(self.tuning("test_threads",TEST_THREADS));steps=[]
        lines=["set -e",'export LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"']
        for row in sorted(manifest["tests"],key=lambda r:r["file"]):
            lines+=["/output/artifacts/"+row["file"]+" "+threads,"echo "+shlex.quote(SUITE_MARK+row["file"])];steps.append(row["file"])
        state["script"]=lines
        remote={"settings":settings,"image":image,"cargo_key":None,"output":"replay"}
        try:logs=self.phase(job,"test","test",application,output,["sh","-c","\n".join(lines)],"engine:rust1.90:test",sidekick=remote)
        except PermissionError:raise
        except Exception as error:
            state["partial"],state["done"]=self.sidekick_partial(getattr(error,"log",None)or str(error),steps);raise
        record.update(decision="passed",seconds=round(time.time()-record["started_at"],3))
        return "Retained tests replayed on the broker sidekick "+settings["host"]+".\n"+logs
    def sidekick_claim(self,job,settings,state):
        """Health check, program sync and the job lock, in seconds and before the release compile starts:
        a sidekick that is off, paused, busy or failing leaves this job on the usual server order."""
        jid=job["job_id"];record=job["sidekick"]={"host":settings["host"],"decision":"started","started_at":time.time()}
        self.sidekick_sync(settings,record)
        accepted=self.sidekick_json(settings,"begin",jid)
        holder=accepted.get("job_id")if accepted.get("decision")=="busy"else None
        if holder and self.sidekick_rank(job)<self.sidekick_rank(self.job_record(holder)):
            # Priority on the sidekick (design-sidekick-checks.md): a release's test half, then checks in queue order,
            # then the ahead-of-time merged check. A lower-priority holder is pre-empted: its cancel must complete
            # within SIDEKICK_PREEMPT_SECONDS, then the claim is retried once; otherwise this job tests here as before
            # and records why (a decline: no sidekick failure counts). The pre-empted job keeps its verified steps.
            self.preempted[holder]=jid
            try:self.sidekick_call(settings,"cancel",holder,timeout=SIDEKICK_PREEMPT_SECONDS)
            except PermissionError:raise
            except Exception as error:
                self.preempted.pop(holder,None)
                raise SidekickDeclined("pre-emption of job "+holder+" did not complete within %d s (%s)"%(SIDEKICK_PREEMPT_SECONDS,str(error)[:120]))from error
            record["preempted"]=holder
            accepted=self.sidekick_json(settings,"begin",jid)
            if accepted.get("decision")=="accepted"and(self.job_record(holder).get("status")not in("running","queued")):
                self.preempted.pop(holder,None)  # it had ended on its own as the cancel went out (nothing to finish)
        if accepted.get("decision")in {"busy","disabled"}:raise SidekickDeclined("sidekick "+accepted["decision"]+": "+str(accepted.get("reason")or accepted.get("job_id")or""))
        if accepted.get("decision")!="accepted":raise ValueError("Sidekick "+str(accepted.get("decision"))+": "+str(accepted.get("reason")or""))
        state["held"]=True
    def sidekick_remote(self,job,application,output,settings):
        """Make the sidekick ready for this job's phases: the compiler image by ID, the captured source checked by
        digest, and the job's offline crate store (sent once per dependency key); returns the phase's remote."""
        jid=job["job_id"];record=job["sidekick"]
        image,digest_value,synced=self.sidekick_prepare(job,application,settings,record)
        key=(job.get("dependency_cache")or{}).get("key")
        if not isinstance(key,str)or not re.fullmatch(r"[a-f0-9]{64}",key):raise ValueError("Dependency cache key unavailable")
        if not self.sidekick_json(settings,"has-cargo",key).get("present"):
            archive=output/"sidekick-cargo.tar"
            try:
                with tarfile.open(archive,"w")as tar:tar.add(output/"cargo/registry",arcname="registry")
                with archive.open("rb")as stream:self.sidekick_call(settings,"put-cargo",jid,key,stdin=stream,timeout=1800)
            finally:archive.unlink(missing_ok=True)
            record["cargo_transferred"]=True
        record.update(image=image,source_sha256=digest_value,source_changed=synced.get("changed"),cargo_key=key)
        return {"settings":settings,"image":image,"cargo_key":key}
    def wait_target(self,job,state):
        """RELEASE CRITICAL PATH item 3: the sidekick half's first write into this job's output waits until the
        server's own target is prepared (seed copy, snapshots); a failed preparation ends the half."""
        ready=state.get("target_ready")
        if ready is None:return
        if not ready.wait(3600):raise RuntimeError("Server compile target not prepared within an hour")
        if state.get("target_failed"):raise RuntimeError("Server compile target preparation failed; the release stops")
    def sidekick_test_half(self,job,blob,application,output,settings,state):
        """Compile the workspace tests on the sidekick, fetch them, then run the suite there.

        Runs beside the release compile. It fills state as it goes (manifest, smoke proof, selection, and the suite
        steps that passed), so the caller finishes here from the last completed step if anything fails. Passing
        results are trusted: same image by ID, same source by digest, staged binaries hash-checked against the
        manifest built here, so a test that fails in the suite fails the job once those tests also fail when re-run
        here (sidekick_recheck; trust_test_failures, default on); anything else, or a failure with that setting
        off, is rerun here before it can fail the job."""
        jid=job["job_id"];record=job["sidekick"]
        remote=self.sidekick_remote(job,application,output,settings)
        compile_argv,timings=with_timings(DEV_COMPILE_TEST_ARGV,"compile_test")
        state["logs"]=self.phase(job,"compile_test","engine",application,output,compile_argv,"engine:rust1.90:compile_test",sidekick=remote)
        self.wait_target(job,state);self.sidekick_fetch(settings,job,output,["test-artifacts.json"])
        try:self.sidekick_fetch(settings,job,output,timings)
        except PermissionError:raise
        except Exception:pass  # reporting only; record_timings lists what arrived
        self.record_timings(job,output,"compile_test")
        names=self.sidekick_test_files(output/"test-artifacts.json");rows=self.sidekick_test_rows(output/"test-artifacts.json")
        # The suite starts on the sidekick at once; the executables copy here meanwhile. Its result counts only
        # if the staged hashes equal the manifest built here and its script equals the one that manifest gives.
        staged=self.sidekick_json(settings,"stage",jid,stdin=json.dumps([[row["source"],row["file"]]for row in rows]).encode(),timeout=300)
        early={"argv":self.early_suite_argv(output,rows,job)}
        argv,steps=self.sidekick_suite_argv(early,self.tuning("suite_side_threads",SUITE_SIDE_THREADS),self.shadow_on(job))
        # Step order for a re-run (failed_step_command) is the script's own, which the markers follow.
        state["script"]=early["argv"][2].split("\n")if early["argv"][:2]==["sh","-c"]else[]
        watch=state.get("watch")
        if watch is not None:watch.needed=Executor.gate_steps(steps)
        def suite_run():
            try:return self.watched(watch,lambda:self.phase(job,"test","test",application,output,argv,"engine:rust1.90:test",sidekick=remote))
            except PermissionError:raise
            except Exception as error:
                state["partial"],state["done"]=self.sidekick_partial(getattr(error,"log",None)or str(error),steps)
                # The steps that passed before the first test failure, for the test-skip shadow record.
                if Executor.suite_test_failure(error):state["shadow_first"]=list(state["done"])
                raise
        running=self.background(suite_run,"sidekick-suite")
        # The core-features check runs on the sidekick beside its suite, on the target its test compile warmed.
        core=self.background(lambda:self.watched_core(watch,job,application,output,remote),"sidekick-core-check")
        # An evidence check also compiles the linked live build there (a release compiles it on this server).
        live=self.background(lambda:self.live_check(job,application,output,remote),"sidekick-live-check")if job.get("operation")=="check"else None
        try:
            self.sidekick_fetch(settings,job,output,names)
            record["fetched_files"]=len(names)
            artifacts=output/"artifacts";artifacts.mkdir(exist_ok=True)
            state["manifest"]=self.retain_test_manifest(output,artifacts)
            # Fail-fast checks exist to stop before the release compile; it is already running here.
            job["focused_verification"]={"policy":HOST_FOCUSED_POLICY,"policy_sha256":HOST_FOCUSED_POLICY_SHA256,"required_suite":"workspace",
                "status":"not_applicable","reason":"suite_on_sidekick_beside_release_compile","runs":[]}
            state["logs"]+=self.linked_reference(job,application,output,state)
            selection=self.test_selection(job,blob,application,output,state["manifest"],run_all=True)
            if staged!={row["file"]:row["sha256"]for row in state["manifest"]["tests"]}:raise ValueError("Sidekick test executables differ from the retained manifest")
            if selection["argv"]!=early["argv"]:raise ValueError("Sidekick suite script differs from the one the retained manifest gives")
            state["selection"]=selection
        except BaseException:
            # Stop the early suite: its result cannot count. Then wait for its thread before this job continues.
            self.sidekick_release(settings,job,"cancelled")
            for handle in (running,core,*([live]if live else[])):
                try:handle.result()
                except BaseException:pass
            state.pop("partial",None);state.pop("done",None)
            raise
        try:suite=running.result()
        finally:
            state["core"]=core.result()  # (log, error); the caller decides, after any suite failure
            if live is not None:state["live"]=live.result()
        if self.shadow_on(job):
            # Test-skip shadow: the traces of a fully passed suite; a missing or failed fetch only leaves it untraced.
            try:self.sidekick_fetch(settings,job,output,["test-trace.tar"])
            except PermissionError:raise
            except Exception:(output/"test-trace.tar").unlink(missing_ok=True)
        record.update(decision="passed",seconds=round(time.time()-record["started_at"],3))
        return "Workspace tests compiled and run on the broker sidekick "+settings["host"]+".\n"+suite
    def core_check(self,job,application,output,sidekick=None):
        """The core-features check (CORE_CHECK) of a dev build_deploy as its own phase beside the suite.

        Returns (log, None) or ("", error); only cancellation (PermissionError) raises, so a caller can join it
        before reporting a suite failure first. The caller fails the release with the error before deployment."""
        try:return self.phase(job,"compile_test","engine",application,output,CORE_CHECK_ARGV,CORE_CHECK_RECIPE,**({"sidekick":sidekick}if sidekick else{})),None
        except PermissionError:raise
        except Exception as error:return "",error
    def live_check(self,job,application,output,sidekick=None):
        """The live-feature compile check (LIVE_CHECK_ARGV) beside an evidence check's suite; like core_check, returns
        (log, None) or ("", error) and raises only on cancellation."""
        try:return self.phase(job,"compile_test","engine",application,output,LIVE_CHECK_ARGV,LIVE_CHECK_RECIPE,**({"sidekick":sidekick}if sidekick else{})),None
        except PermissionError:raise
        except Exception as error:return "",error
    def record_timings(self,job,output,name):
        """Name the cargo --timings reports (with_timings) a compile left in this job's execution output; they never
        enter images, releases or the receipt body."""
        try:
            files=sorted(p.name for p in (output/"timings").glob(name+"-*.html")if p.is_file()and not p.is_symlink())
            folder=(output/"timings").relative_to(Path(self.config["state_root"])).as_posix()
        except (OSError,ValueError,KeyError):files,folder=[],"output/timings"
        with self.job_lock():
            value=job.setdefault("cargo_timings",{"folder":folder,"reports":{}})
            value["reports"][name]=files
            for file in files:
                summary=timing_summary(output/"timings"/file)
                if summary:value.setdefault("summaries",{})[file]=summary
    def linked_reference(self,job,application,output,state):
        """Linked reference: the root crate's default-features (linked) debug test binary, which compile_test
        built and the suite runs, executes the context smoke through an ignored test hook here."""
        stable=output/"stable";stable.mkdir(exist_ok=True)
        linked=self.linked_test_binary(state["manifest"])
        logs=self.phase(job,"linked_smoke","test",application,output,self.smoke_recipe("linked",linked),"engine:rust1.90:linked-smoke",60)
        if not (stable/"linked-smoke-result.json").exists():
            # Sources without the hook run nothing; build the debug app once, as before.
            logs+=self.phase(job,"linked_smoke","engine",application,output,self.warm_argv(job,["cargo","build","--locked","--offline","-p","webagent-v3","--bin","webagent-v3"],"linked_smoke"),"engine:rust1.90:compile_test")
            linked="/output/target/debug/webagent-v3"
            logs+=self.phase(job,"linked_smoke","test",application,output,self.smoke_recipe("linked",linked),"engine:rust1.90:linked-smoke",60)
        state["linked"]=linked;state["proof"]=self.linked_smoke(self.smoke_artifact(stable/"linked-smoke-result.json"))
        return logs
    def sidekick_release(self,settings,job,result):
        """Free the sidekick; a stop or error also kills its containers. Never fails the job. When the call does
        not get through (the sidekick stopped answering), a background thread retries every release_retry_seconds
        (default 60) up to release_retry_attempts (default 120) times; status reads repair what is still left."""
        argv=self.sidekick_argv(settings,*(["end",job["job_id"],result]if result in {"passed","fallback"}else["cancel",job["job_id"]]))
        def send():
            try:return subprocess.run(argv,capture_output=True,timeout=60).returncode==0
            except (OSError,subprocess.SubprocessError):return False
        if send():return None
        delay=float(settings.get("release_retry_seconds",60));attempts=int(settings.get("release_retry_attempts",120))
        def retry():
            for _ in range(attempts):
                time.sleep(delay)
                if send():return
        worker=threading.Thread(target=retry,name="sidekick-release-retry",daemon=True);worker.start()
        return worker

    # Fixed RAM BuildKit workspace and proof. Config: build-service/scheduler-defaults.json -> package_ram_bytes, package_tmpfs_bytes, reserve_percent.
    @contextlib.contextmanager
    def packager(self,job,role="generic"):
        """Keep the cache volume exclusively owned until this BuildKit daemon is removed."""
        cache=getattr(self.runner,"package_cache",None)
        with (cache.claim(job) if cache is not None else contextlib.nullcontext(None)) as volume:
            with self._packager(job,role,volume) as builder:
                yield builder

    @contextlib.contextmanager
    def _packager(self,job,role,volume):
        """Bound only this dedicated BuildKit ancestor, preserving reserve and measured role profiles."""
        name="webagent-build-"+self.config["instance"]+"-"+uuid.UUID(job["job_id"]).hex+"-package-"+uuid.uuid4().hex[:8]
        if role not in {"api","loop","generic"}:raise ValueError("Fixed packaging role required")
        cap=package_cap(job.get("package_memory_cap"));identity=None;success=False;oom=False;proof_error=None;primary=False;stage="container_create";cap_outcome=None
        policy=self.config.get("scheduler",{});scratch=0 if volume else policy.get("package_tmpfs_bytes",0)
        # Persistent cache uses disk; the RAM scratch recipe remains for legacy jobs.
        if volume:cap=(policy.get("package_cache_prepare_memory_bytes",3*1024**3)
                       if getattr(self.runner.job_context,"preparing_runtime_base",False)
                       else policy.get("package_ram_bytes",0) or cap)
        elif scratch:cap=policy["package_ram_bytes"]
        if cap is not None and not self.resources.enabled:raise ValueError("Package cap requires enforced admission")
        profile="buildkit:v0.25.1:runtime-base-v1:"+role if getattr(self.runner.job_context,"preparing_runtime_base",False) else "buildkit:v0.25.1:role-context-v2:"+role+(":disk-cache-v1"if volume else ":ram-v1"if scratch else "")
        self.resources.enter(name,job,"package",profile,"package",timeout=600,hard_cap=cap)
        try:
            create=["docker","create","--name",name,"--privileged","--cgroup-parent","webagent-build-"+self.config["instance"]+".slice",
                "--label","webagent.scheduler.instance="+self.config["instance"],"--label","webagent.scheduler.job="+uuid.UUID(job["job_id"]).hex,"--label","webagent.scheduler.phase=package","--pids-limit","512"]
            if cap is not None:create +=["--memory",str(cap),"--memory-swap",str(cap)]
            if scratch:create +=["--tmpfs","/var/lib/buildkit:rw,exec,nosuid,nodev,size="+str(scratch)+",mode=0700"]
            if volume:create +=["--mount","type=volume,src="+volume+",dst=/var/lib/buildkit,volume-nocopy"]
            create +=[BUILDKIT,"--addr","unix:///run/buildkit/buildkitd.sock"]
            if volume:
                # BuildKit owns only this v3 cache volume. Keep its GC budget tied to
                # protected policy; Docker's unrelated caches are never pruned here.
                budget_mb=policy["package_cache_max_bytes"]//1_000_000
                reserved_mb=max(1,budget_mb//4)
                free_mb=max(reserved_mb,budget_mb//2)
                create +=["--oci-worker-gc","--oci-worker-gc-keepstorage",
                          f"{reserved_mb},{free_mb},{budget_mb}"]
            self.runner.command(create,timeout=30,private_raw=True)
            # Docker diagnostics share the command stream; only the protected helper identifies this exact container.
            stage="container_identity";created=self.runner.resource_request({"operation":"identity","container":name})
            candidate=created.get("container_id")
            if not isinstance(candidate,str)or not re.fullmatch(r"[a-f0-9]{64}",candidate)or created.get("state")!="created"or created.get("phase")!="package":raise ValueError("Packaging container identity invalid")
            identity=candidate
            with self.resources.lock:self.resources.rows[name]["container_id"]=identity
            stage="container_start";self.runner.command(["docker","start",name],timeout=30)
            if cap is not None:
                stage="admission_seal";self.runner.resource_request({"operation":"seal","container":name,"expected_id":identity})
            self.resources.attached(name,identity)
            stage="initial_attestation"
            if cap is not None:
                observed=self.runner.resource_request({"operation":"stats","container":name})
                if observed.get("container_id")!=identity or observed.get("memory_max")!=cap or observed.get("swap_max")!=0 or (observed.get("oom_kills",0)>0 or observed.get("oom_events",0)>0):raise ValueError("Dedicated BuildKit ancestor memory cap not enforced")
                cap_outcome={"role":role,"requested_bytes":cap,"observed_memory_max":observed["memory_max"],"observed_swap_max":observed["swap_max"],"container_id":identity,"initial_oom_events":observed.get("oom_events",0),"initial_oom_kills":observed.get("oom_kills",0),"outcome":"running"}
                job.setdefault("package_cap_outcomes",[]).append(cap_outcome)
                getattr(self.runner,"resource_progress",lambda _:None)(job)
            if scratch:
                # Verify the actual mount before BuildKit can unpack any candidate layers.
                actual=self.runner.command(["docker","exec",name,"stat","-f","-c","%T","/var/lib/buildkit"],timeout=10).strip()
                if actual!="tmpfs":raise ValueError("RAM packaging scratch mount not enforced")
                cap_outcome["scratch_bytes"]=scratch
            stage="builder_create"
            self.runner.command(["docker","buildx","create","--name",name,"--driver","remote","docker-container://"+name],timeout=30)
            stage="builder_bootstrap";self.runner.command(["docker","buildx","inspect",name,"--bootstrap"],timeout=60)
            stage="workload";self.runner.job_context.phase_container=name
            self.runner.job_context.observation_scope={"phase":"package","recipe":profile,"kind":"package","target":role}
            try:
                yield name;success=True
            finally:
                self.runner.job_context.observation_scope=None
                observed=job.get("execution_observation",{})
                if observed.get("phase")=="package":
                    job.setdefault("execution_history",[]).append({k:v for k,v in observed.items()if k!="events"})
                    job["execution_history"]=job["execution_history"][-128:]
        except BaseException as error:
            primary=True;job.setdefault("package_failures",[]).append({"role":role,"stage":stage,"exception_type":type(error).__name__})
            getattr(self.runner,"resource_progress",lambda _:None)(job);raise
        finally:
            self.runner.job_context.phase_container=None
            try:
                if cap is not None and identity is not None:
                    try:
                        observed=self.runner.resource_request({"operation":"stats","container":name});oom=observed.get("oom_kills",0)>0 or observed.get("oom_events",0)>0
                        if observed.get("container_id")!=identity or observed.get("memory_max")!=cap or observed.get("swap_max")!=0:proof_error=ValueError("BuildKit ancestor cap changed during packaging")
                    except (OSError,ValueError,RuntimeError,TimeoutError,PermissionError):
                        observed={};success=False;proof_error=ValueError("BuildKit cap completion evidence unavailable")
                        job.setdefault("package_failures",[]).append({"role":role,"stage":"completion_attestation","exception_type":"EvidenceUnavailable"})
                        getattr(self.runner,"resource_progress",lambda _:None)(job)
                    if cap_outcome is not None:
                        cap_outcome.update(oom_events=observed.get("oom_events"),oom_kills=observed.get("oom_kills"),peak_memory=observed.get("peak_memory"),outcome="oom"if oom else("completed"if success and proof_error is None else"failed"))
                        getattr(self.runner,"resource_progress",lambda _:None)(job)
            finally:
                try:
                    environment={"PATH":"/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin","LANG":"C.UTF-8","HOME":self.config.get("service_home",os.path.expanduser("~"))}
                    subprocess.run(["docker","buildx","rm",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=30,env=environment)
                finally:self.finish_phase(name,identity,success and not oom and proof_error is None)
            if oom:raise RuntimeError("Package memory cap exceeded (OOM); publication failed")
            if proof_error is not None and not primary:raise proof_error
    def finish_phase(self,name,identity,success,diagnostic_complete=False):
        """Record a terminal phase only after exact-container cleanup is confirmed."""
        if identity is not None:
            try:
                counters=self.runner.resource_request({"operation":"stats","container":name})
                with self.resources.lock:self.resources.rows[name]["metrics"]=counters
            except (OSError,ValueError,RuntimeError,TimeoutError):pass
        if identity is None:
            with self.resources.condition:
                self.resources.rows[name].update(state="recovery_required",reason="Container creation outcome requires exact identity reconciliation")
                self.resources.persist();self.resources.condition.notify_all()
            return
        try:
            self.runner.cleanup_phase(name)
        except (OSError,ValueError,RuntimeError,PermissionError,subprocess.SubprocessError):
            with self.resources.condition:
                self.resources.rows[name].update(state="recovery_required",reason="Container cleanup needs explicit reconciliation")
                self.resources.persist();self.resources.condition.notify_all()
            raise
        self.resources.finish(name,success,diagnostic_complete=diagnostic_complete)

    def probe(self,job):
        """Run a fixed networkless toolchain/limit probe with no application-source or state mounts."""
        root=Path(self.config["state_root"])/"checks"/job["job_id"]
        source=root/"empty-source";source.mkdir(parents=True,exist_ok=True)
        job["artifact_component"]="resource-probe:"+job["job_id"]
        if job.get("check_task")=="execution_probe":
            # Fixed, source-free acceptance of the actual docker-exec stream and libtest.
            program="#[test] fn slow_observation_probe() { std::thread::sleep(std::time::Duration::from_secs(3)); }"
            script="set -e\nprintf '%s' "+shlex.quote(program)+" > /output/observation.rs\nrustc --test /output/observation.rs -o /output/observation-test\ni=0; while [ $i -lt 8192 ]; do printf 'bounded observation output line 01234567890123456789012345678901234567890123456789\\n'; i=$((i+1)); done\n/output/observation-test --test-threads=1"
            return self.phase(job,"test","test",source,root/"output",["sh","-c",script],"resource:execution-probe-v1",90)
        return self.phase(job,"compile_test","engine",source,root/"output",["sh","-c","rustc --version && sleep 30"],"resource:memory-probe-v1",90)

    @staticmethod
    def dependency_binding(source):
        """Bind downloads to locked dependencies, manifests, Cargo configuration and pinned toolchain."""
        import platform
        paths=[source/"Cargo.lock",*sorted(source.rglob("Cargo.toml")),
            *sorted((source/".cargo").glob("**/*"))]
        if len(paths)>4096:raise ValueError("Dependency manifest bound exceeded")
        inputs={}
        for path in paths:
            if path.is_symlink():raise ValueError("Dependency input symlink")
            if path.is_dir():continue
            if not path.is_file():raise ValueError("Locked dependency input unavailable: "+path.name)
            inputs[path.relative_to(source).as_posix()]=hashlib.sha256(path.read_bytes()).hexdigest()
        return {"schema_version":1,"toolchain":RUST,"architecture":platform.machine(),"inputs":inputs}

    @staticmethod
    def verify_dependency_archives(source,cargo):
        """Require each crates.io archive to match the checksum in this exact lockfile."""
        locked=tomllib.loads((source/"Cargo.lock").read_text());required={}
        for package in locked.get("package",[]):
            origin=package.get("source")
            if origin is None:continue
            if origin!="registry+https://github.com/rust-lang/crates.io-index":
                raise ValueError("Shared offline cache requires reviewed support for non-crates.io dependencies")
            checksum=package.get("checksum")
            if not isinstance(checksum,str)or not re.fullmatch(r"[a-f0-9]{64}",checksum):raise ValueError("Locked registry checksum missing")
            required[package["name"]+"-"+package["version"]+".crate"]=checksum
        found={}
        for path in (cargo/"registry/cache").glob("*/*.crate"):
            if path.is_symlink()or not path.is_file():raise ValueError("Dependency archive identity invalid")
            if path.name in required:
                sha=hashlib.sha256(path.read_bytes()).hexdigest()
                if sha!=required[path.name]:raise ValueError("Dependency archive checksum mismatch: "+path.name)
                found[path.name]=sha
        missing=sorted(set(required)-set(found))
        if missing:raise ValueError("Missing locked dependency archives: "+", ".join(missing[:12]))
        return len(found)

    def dependencies(self,job,source,output,*,prepare=False,timeout=600):
        """Share verified downloads only; compiler objects and tests retain independent proof rules."""
        binding=self.dependency_binding(source);key=hashlib.sha256(json.dumps(binding,sort_keys=True).encode()).hexdigest()
        root=Path(self.config["state_root"])/"cargo-dependencies"
        if root.is_symlink():raise ValueError("Shared dependency directory symlink")
        root.mkdir(mode=0o700,parents=True,exist_ok=True)
        destination=root/key;cargo=output/"cargo";cargo.mkdir(parents=True,exist_ok=True)
        if cargo.is_symlink():raise ValueError("Private Cargo directory symlink")
        names=("registry",)
        def inventory(folder):return self.artifact_hashes(folder)
        def persist(value):
            job["dependency_cache"]={"key":key,"toolchain":RUST,"lockfile_sha256":binding["inputs"]["Cargo.lock"],**value}
            getattr(self.runner,"resource_progress",lambda _:None)(job)
        def preserve_private():
            # Cargo-home configuration is compiler-writable scratch too; never inherit it into a trusted fetch.
            if cargo.is_symlink():raise ValueError("Private dependency symlink")
            if any(cargo.iterdir()):
                cargo.rename(output/("previous-cargo-"+uuid.uuid4().hex));cargo.mkdir()
        validated=False
        # Early work leaves a missing download to the release's own dependency step, which needs the lock below.
        early=self.early()
        while early and not destination.exists():early=self.early(EARLY_RETRY_SECONDS)
        with self.runner.plugin_build_lock("dependencies-"+key):
            if destination.is_symlink():raise ValueError("Shared dependency cache symlink")
            if destination.exists():
                receipt=destination/"receipt.json";shared=destination/"cargo"
                if receipt.is_symlink()or not receipt.is_file()or receipt.stat().st_size>16*1024*1024:raise ValueError("Dependency receipt unavailable")
                saved=json.loads(receipt.read_bytes())
                if saved.get("binding")!=binding or inventory(shared)!=saved.get("inventory"):raise ValueError("Verified dependency cache changed")
                preserve_private()
                for name in names:
                    if (shared/name).exists():shutil.copytree(shared/name,cargo/name)
                if inventory(shared)!=saved["inventory"]or {p:sha for p,sha in inventory(cargo).items()if p.startswith("registry/")}!=saved["inventory"]:
                    raise ValueError("Dependency copy verification failed")
                persist({"decision":"hit","reason":"matching_lock_manifests_toolchain","archives":saved["archives"]})
                # The receipt's mtime records the last reuse; the broker prunes long-unused download sets.
                os.utime(receipt)
                log="Verified shared Cargo downloads reused: "+key+"\n"
            else:
                persist({"decision":"miss","reason":"no_verified_dependency_entry","preparation_required":not prepare})
                if not prepare:
                    raise ValueError(DEPENDENCY_MISS+": "+key+"; run build_work action=check check=dependencies on this task before compilation")
                # A compiler child can mutate its scratch. Fresh fetch never certifies old private bytes.
                preserve_private()
                log=self.phase(job,"dependency","dependency",source,output,["cargo","fetch","--locked"],"cargo-dependencies:rust1.90:fetch-v1",timeout,network=True)
                count=self.verify_dependency_archives(source,cargo)
                self.phase(job,"dependency","dependency",source,output,["sh","-c","cargo metadata --locked --offline --format-version 1 > /output/dependency-metadata.json"],"cargo-dependencies:rust1.90:offline-v1",timeout)
                validated=True
                captured={p:sha for p,sha in inventory(cargo).items()if p.startswith("registry/")}
                temporary=root/(key+".preparing-"+uuid.uuid4().hex);temporary.mkdir(mode=0o700);copy=temporary/"cargo";copy.mkdir()
                for name in names:
                    if (cargo/name).exists():shutil.copytree(cargo/name,copy/name)
                if inventory(copy)!=captured:raise ValueError("Dependency snapshot changed during publication")
                with (temporary/"receipt.json").open("x")as stream:
                    json.dump({"binding":binding,"inventory":captured,"archives":count},stream,sort_keys=True);stream.flush();os.fsync(stream.fileno())
                if self.dependency_binding(source)!=binding:raise ValueError("Dependency inputs changed during preparation")
                os.rename(temporary,destination)
                fd=os.open(root,os.O_RDONLY|os.O_DIRECTORY)
                try:os.fsync(fd)
                finally:os.close(fd)
                persist({"decision":"prepared","reason":"locked_fetch_checksum_and_offline_metadata_verified","archives":count})
        try:
            if not validated:log+=self.phase(job,"dependency","dependency",source,output,["sh","-c","cargo metadata --locked --offline --format-version 1 > /output/dependency-metadata.json"],"cargo-dependencies:rust1.90:offline-v1",timeout)
        except (RuntimeError,ValueError)as error:
            raise ValueError("Offline dependency preflight failed for "+key+": "+str(error)[:1600])from error
        if self.dependency_binding(source)!=binding:raise ValueError("Dependency inputs changed during offline verification")
        return log

    @staticmethod
    def third_party_binding(source,metadata=None):
        """What third-party units compile from: the crates.io entries of Cargo.lock, Cargo configuration, toolchain and
        architecture, and with metadata each registry package's resolved features. Workspace-member lock entries and
        member manifests are left out, so a member-only change (a moved file, a new crate) keeps every third-party
        unit name and the compiled-dependency snapshot."""
        full=Executor.dependency_binding(source)
        locked=tomllib.loads((source/"Cargo.lock").read_text())
        value={"schema_version":1,"toolchain":full["toolchain"],"architecture":full["architecture"],
            "config":{name:sha for name,sha in full["inputs"].items()if name.startswith(".cargo/")},
            "packages":sorted([p["name"],p["version"],p["source"],p.get("checksum"),sorted(p.get("dependencies",[]))]
                for p in locked.get("package",[])if p.get("source")is not None)}
        if metadata is not None:
            if metadata.is_symlink()or not metadata.is_file()or metadata.stat().st_size>64*1024*1024:raise ValueError("Dependency metadata unavailable")
            data=json.loads(metadata.read_bytes());registry={p["id"]:p for p in data.get("packages",[])if p.get("source")is not None}
            value["features"]=sorted([registry[n["id"]]["name"],registry[n["id"]]["version"],sorted(n.get("features",[]))]
                for n in (data.get("resolve")or{}).get("nodes",[])if n.get("id")in registry)
        return value
    def snapshot_binding(self,source,metadata=None):
        """Key compiled third-party objects by their own inputs (third_party_binding), compiler image, flags and every
        compile recipe. The snapshot holds third-party objects only and Cargo fingerprints still decide freshness, so a
        member-only change reuses it; a feature drift the metadata misses makes a hit less warm, never wrong. The
        compiles include the dev boundary feature only once the app declares it (one snapshot rebuild then)."""
        boundaries=declared_feature(source,DEV_BOUNDARY_FEATURE)
        return {"dependencies":self.third_party_binding(source,metadata),"recipe":self.compiler_recipe(),"rustflags":RUSTFLAGS,
            "version":SNAPSHOT_RECIPE,"compiles":[snapshot_compiles(boundaries),self.live_recipe(boundaries=boundaries)]}

    @staticmethod
    def snapshot_stub(source,metadata,stub):
        """Copy exact manifests and replace every workspace target with an empty stub; return member names."""
        if metadata.is_symlink()or not metadata.is_file()or metadata.stat().st_size>64*1024*1024:raise ValueError("Snapshot metadata unavailable")
        value=json.loads(metadata.read_bytes());members=set(value.get("workspace_members")or[])
        if not members:raise ValueError("Snapshot workspace members missing")
        manifests=set()
        for relative,sha in Executor.dependency_binding(source)["inputs"].items():
            body=(source/relative).read_bytes()
            if hashlib.sha256(body).hexdigest()!=sha:raise ValueError("Snapshot manifest changed")
            destination=stub/relative;destination.parent.mkdir(parents=True,exist_ok=True);destination.write_bytes(body);manifests.add(relative)
        names=set()
        for package in value.get("packages",[]):
            if package.get("id")not in members:continue
            name=package.get("name")
            if not isinstance(name,str)or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}",name):raise ValueError("Snapshot package name invalid")
            names.add(name)
            for target in package.get("targets",[]):
                kinds=target.get("kind");path=target.get("src_path");label=target.get("name")
                if not isinstance(kinds,list)or not isinstance(label,str)or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}",label):raise ValueError("Snapshot target invalid")
                if not isinstance(path,str)or not path.startswith("/build/"):raise ValueError("Snapshot target outside workspace")
                relative=posixpath.normpath(path[len("/build/"):])
                if relative.startswith("..")or relative.startswith("/")or not relative.endswith(".rs")or relative in manifests:raise ValueError("Snapshot target path invalid")
                destination=stub/relative;destination.parent.mkdir(parents=True,exist_ok=True)
                if not destination.parent.resolve().is_relative_to(stub.resolve()):raise ValueError("Snapshot target path escaped")
                library=any(kind in {"lib","rlib","proc-macro"}for kind in kinds)
                destination.write_text("#![allow(warnings)]\n"+(""if library else"fn main(){}\n"))
                names.add(label)
        if "webagent-v3"not in names:raise ValueError("Snapshot root package missing")
        return sorted(names),sorted(package.get("name")for package in value["packages"]if package.get("id")in members)

    @staticmethod
    def snapshot_leftovers(target,names):
        """List products of stubbed workspace crates that cleaning left in a dependency snapshot."""
        forms={name.replace("-","_")for name in names};found=[]
        def stubbed(stem):
            crate=stem.rsplit("-",1)[0].replace("-","_")
            return crate in forms or(crate.startswith("lib")and crate[3:]in forms)
        for profile in ("debug","release"):
            base=target/profile
            if not base.is_dir():continue
            for path in base.iterdir():
                if path.is_file()and path.name.split(".",1)[0].replace("-","_")in forms:found.append(path.relative_to(target).as_posix())
            for folder in (".fingerprint","build","deps"):
                if (base/folder).is_dir():found+=[path.relative_to(target).as_posix()for path in (base/folder).iterdir()if stubbed(path.name.split(".",1)[0])]
        return sorted(found)

    def dependency_snapshot(self,job,source,output):
        """Seed a fresh private target with third-party objects compiled from a stubbed workspace.

        No task source is compiled into the snapshot: every workspace target is an
        empty stub and all stub products are cleaned and checked before atomic
        publication. Each job gets a verified private copy, Cargo fingerprints
        still decide freshness and every test, smoke and equivalence gate runs
        unchanged. Any failure leaves an empty target, so the job compiles cold.
        """
        target=output/"target";started=time.monotonic()
        def persist(decision,**value):
            job["dependency_snapshot"]={"decision":decision,"seconds":round(time.monotonic()-started,3),**value}
            getattr(self.runner,"resource_progress",lambda _:None)(job)
        if target.is_dir()and not target.is_symlink()and not any(target.iterdir()):target.rmdir()
        if target.exists()or target.is_symlink():
            persist("skipped",reason="private_target_present");return ""
        try:
            binding=self.snapshot_binding(source,output/"dependency-metadata.json");key=hashlib.sha256(json.dumps(binding,sort_keys=True).encode()).hexdigest()
            # Verified downloads stay keyed by the full dependency binding (dependencies()).
            fetched=hashlib.sha256(json.dumps(self.dependency_binding(source),sort_keys=True).encode()).hexdigest()
            downloads=Path(self.config["state_root"])/"cargo-dependencies"/fetched/"cargo"
            root=Path(self.config["state_root"])/"compiled-dependencies"
            if root.is_symlink():raise ValueError("Snapshot directory symlink")
            root.mkdir(mode=0o700,parents=True,exist_ok=True);destination=root/key;log=""
            with self.runner.plugin_build_lock("compiled-dependencies-"+key):
                if destination.is_symlink():raise ValueError("Snapshot symlink")
                decision="hit"
                if not destination.exists():
                    reserve=int(self.config.get("scheduler",{}).get("disk_min_free_bytes",5*1024**3))+SNAPSHOT_HEADROOM
                    if shutil.disk_usage(root).free<reserve:
                        persist("skipped",key=key,reason="insufficient_disk");return ""
                    temporary=root/(key+".preparing-"+uuid.uuid4().hex);temporary.mkdir(mode=0o700)
                    try:
                        stub=temporary/"stub";work=temporary/"output";stub.mkdir();work.mkdir()
                        names,packages=self.snapshot_stub(source,output/"dependency-metadata.json",stub)
                        if downloads.is_symlink()or not (downloads/"registry").is_dir():raise ValueError("Verified downloads unavailable")
                        shutil.copytree(downloads/"registry",work/"cargo/registry")
                        selected=" ".join("-p "+shlex.quote(name)for name in packages)
                        log=self.phase(job,"dependency","engine",stub,work,["sh","-c",snapshot_compiles(declared_feature(source,DEV_BOUNDARY_FEATURE))+"\ncargo clean --locked --offline "+selected+"\ncargo clean --release --locked --offline "+selected],"compiled-dependencies:rust1.90:stub-v1")
                        built=work/"target"
                        if built.is_symlink()or not built.is_dir():raise ValueError("Snapshot target missing")
                        leftovers=self.snapshot_leftovers(built,names)
                        if leftovers:raise ValueError("Stub products survived cleaning: "+", ".join(leftovers[:6]))
                        inventory=self.artifact_hashes(built);built.rename(temporary/"target")
                        shutil.rmtree(stub);shutil.rmtree(work)
                        with (temporary/"receipt.json").open("x")as stream:
                            json.dump({"binding":binding,"inventory":inventory,"members":names},stream,sort_keys=True);stream.flush();os.fsync(stream.fileno())
                        if self.snapshot_binding(source,output/"dependency-metadata.json")!=binding:raise ValueError("Snapshot inputs changed during preparation")
                        os.rename(temporary,destination)
                    finally:
                        if temporary.exists():shutil.rmtree(temporary,ignore_errors=True)
                    fd=os.open(root,os.O_RDONLY|os.O_DIRECTORY)
                    try:os.fsync(fd)
                    finally:os.close(fd)
                    decision="prepared"
                    entries=[path for path in root.iterdir()if not path.is_symlink()and path!=destination]
                    stale=sorted((path for path in entries if re.fullmatch(r"[a-f0-9]{64}",path.name)),key=lambda path:path.stat().st_mtime,reverse=True)[SNAPSHOT_KEEP-1:]
                    stale+=[path for path in entries if ".preparing-"in path.name and time.time()-path.stat().st_mtime>6*3600]
                    for path in stale:shutil.rmtree(path,ignore_errors=True)
                receipt=destination/"receipt.json"
                if receipt.is_symlink()or not receipt.is_file()or receipt.stat().st_size>64*1024*1024:raise ValueError("Snapshot receipt unavailable")
                saved=json.loads(receipt.read_bytes())
                if saved.get("binding")!=binding:raise ValueError("Snapshot receipt binding mismatch")
                shutil.copytree(destination/"target",target,symlinks=True)
                if self.artifact_hashes(target)!=saved.get("inventory"):raise ValueError("Snapshot copy verification failed")
                os.utime(destination)
            persist(decision,key=key,files=len(saved["inventory"]),downloads=fetched)
            return log+"Verified compiled-dependency snapshot "+decision+": "+key+"\n"
        except PermissionError:
            raise
        except (OSError,RuntimeError,ValueError,KeyError,TypeError)as error:
            if target.is_symlink():target.unlink()
            elif target.exists():shutil.rmtree(target)
            # A failed compile's message starts with progress lines; its cause is at the end.
            persist("unavailable",reason=type(error).__name__,detail=str(error)[-2000:])
            return "Compiled-dependency snapshot unavailable; compiling cold: "+str(error)[-2000:]+"\n"

    @staticmethod
    def workspace_stub(source,metadata,stub):
        """Copy the application with only the root package's targets stubbed; return (root names, real file hashes).

        Module crates compile for real with the real manifests, so feature resolution
        matches the engine build. A module build script or proc-macro would run task
        code at compile time, so either refuses the snapshot."""
        if metadata.is_symlink()or not metadata.is_file()or metadata.stat().st_size>64*1024*1024:raise ValueError("Workspace metadata unavailable")
        value=json.loads(metadata.read_bytes());members=set(value.get("workspace_members")or[])
        hashes={}
        for path in sorted(source.rglob("*")):
            if path.is_symlink():raise ValueError("Workspace source symlink")
            if path.is_file():hashes[path.relative_to(source).as_posix()]=hashlib.sha256(path.read_bytes()).hexdigest()
        shutil.copytree(source,stub,symlinks=True)
        names=set();roots=0
        for package in value.get("packages",[]):
            if package.get("id")not in members:continue
            kinds={kind for target in package.get("targets",[])for kind in target.get("kind",[])}
            if package.get("name")!="webagent-v3":
                if kinds&{"custom-build","proc-macro"}:raise ValueError("Workspace snapshot requires build-script-free module crates: "+str(package.get("name")))
                continue
            roots+=1;names.add("webagent-v3")
            for target in package.get("targets",[]):
                path=target.get("src_path");label=target.get("name")
                if not isinstance(label,str)or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}",label)or not isinstance(path,str)or not path.startswith("/build/"):raise ValueError("Workspace root target invalid")
                relative=posixpath.normpath(path[len("/build/"):])
                if relative.startswith("..")or relative.startswith("/")or not relative.endswith(".rs")or relative not in hashes:raise ValueError("Workspace root target path invalid")
                library=any(kind in {"lib","rlib","proc-macro"}for kind in target.get("kind",[]))
                (stub/relative).write_text("#![allow(warnings)]\n"+(""if library else"fn main(){}\n"))
                names.add(label)
        if roots!=1:raise ValueError("Workspace root package missing")
        return sorted(names),hashes

    @staticmethod
    def root_leftovers(target,names):
        """Root package products left in a workspace snapshot: its fingerprints and build
        script, and its binaries' executables and dep-info. Module crates may share a name
        with a root binary (webagent-diagnostics), so a deps entry counts only when no
        library artifact with the same hash sits beside it."""
        bins={name.replace("-","_")for name in names if name!="build-script-build"}
        found=[]
        for profile in ("debug","release"):
            base=target/profile
            if not base.is_dir():continue
            for folder in (".fingerprint","build"):
                if (base/folder).is_dir():found+=[p.relative_to(target).as_posix()for p in (base/folder).iterdir()if p.name.rsplit("-",1)[0]=="webagent-v3"]
            deps=base/"deps"
            if deps.is_dir():
                for p in deps.iterdir():
                    stem=p.name[:-2]if p.name.endswith(".d")else p.name
                    if "."in stem or p.name.startswith("lib")or stem.rsplit("-",1)[0]not in bins:continue
                    if not any((deps/("lib"+stem+suffix)).exists()for suffix in (".rlib",".rmeta",".so")):found.append(p.relative_to(target).as_posix())
            found+=[p.relative_to(target).as_posix()for p in base.iterdir()if p.is_file()and p.name.split(".",1)[0].replace("-","_")in bins]
        return sorted(found)

    @staticmethod
    def freshen(root,hashes):
        """Give files whose bytes match the snapshot record FROZEN_MTIME; changed and new files stay newer."""
        frozen=0
        for path in root.rglob("*"):
            if path.is_file()and not path.is_symlink():
                relative=path.relative_to(root).as_posix()
                if relative in hashes and hashlib.sha256(path.read_bytes()).hexdigest()==hashes[relative]:
                    os.utime(path,(FROZEN_MTIME,FROZEN_MTIME),follow_symlinks=False);frozen+=1
        return frozen

    def workspace_snapshot(self,job,source,output):
        """Reuse module crate objects compiled from earlier sources in a trusted stub-root phase.

        The phase copies the newest snapshot for this dependency key, rebuilds only the
        module crates whose sources changed (plus dependents) in a copy of the current
        source with the root package stubbed and cleaned, and publishes the result.
        The job's target is replaced only after the copy verifies; any failure keeps
        the dependency snapshot and the job compiles its modules as before."""
        started=time.monotonic();dependency=job.get("dependency_snapshot")or{}
        def persist(decision,**value):
            job["workspace_snapshot"]={"decision":decision,"seconds":round(time.monotonic()-started,3),**value}
            getattr(self.runner,"resource_progress",lambda _:None)(job)
        if dependency.get("decision")not in {"hit","prepared"}:
            persist("skipped",reason="no_dependency_snapshot");return ""
        target=output/"target";replacement=output/"workspace-target"
        try:
            base=dependency["key"];root=Path(self.config["state_root"])/"compiled-workspace"/base
            if root.parent.is_symlink()or root.is_symlink():raise ValueError("Workspace snapshot directory symlink")
            root.mkdir(mode=0o700,parents=True,exist_ok=True);log=""
            if not re.fullmatch(r"[a-f0-9]{64}",str(dependency.get("downloads",""))):raise ValueError("Dependency download key unavailable")
            downloads=Path(self.config["state_root"])/"cargo-dependencies"/dependency["downloads"]/"cargo"
            with self.runner.plugin_build_lock("compiled-workspace-"+base):
                temporary=root/("preparing-"+uuid.uuid4().hex);temporary.mkdir(mode=0o700)
                try:
                    stub=temporary/"stub";work=temporary/"output";work.mkdir()
                    names,hashes=self.workspace_stub(source,output/"dependency-metadata.json",stub)
                    compiles=snapshot_compiles(declared_feature(source,DEV_BOUNDARY_FEATURE))
                    binding={"dependency":base,"recipe":WORKSPACE_RECIPE,"compiles":compiles,"compiler":self.compiler_recipe()}
                    key=hashlib.sha256(json.dumps({"binding":binding,"hashes":hashes},sort_keys=True).encode()).hexdigest()
                    destination=root/key;decision="hit"
                    if destination.is_symlink():raise ValueError("Workspace snapshot symlink")
                    if not destination.exists():
                        reserve=int(self.config.get("scheduler",{}).get("disk_min_free_bytes",5*1024**3))+SNAPSHOT_HEADROOM
                        if shutil.disk_usage(root).free<reserve:
                            persist("skipped",reason="insufficient_disk");return ""
                        previous=None
                        for candidate in sorted((p for p in root.iterdir()if re.fullmatch(r"[a-f0-9]{64}",p.name)and not p.is_symlink()),key=lambda p:p.stat().st_mtime,reverse=True):
                            saved=self.workspace_receipt(candidate)
                            if saved is not None and saved.get("binding")==binding:previous=(candidate,saved);break
                        # Seed from the previous snapshot (verified against its receipt) or from
                        # the job's dependency-snapshot target (verified when it was copied).
                        expected=previous[1]["inventory"]if previous else self.artifact_hashes(target)
                        shutil.copytree(previous[0]/"target"if previous else target,work/"target",symlinks=True)
                        if self.artifact_hashes(work/"target")!=expected:raise ValueError("Workspace seed copy verification failed")
                        if downloads.is_symlink()or not (downloads/"registry").is_dir():raise ValueError("Verified downloads unavailable")
                        shutil.copytree(downloads/"registry",work/"cargo/registry")
                        # Unchanged files keep the previous objects fresh; without a previous
                        # snapshot every module compiles once from the dependency seed.
                        self.freshen(stub,previous[1]["hashes"]if previous else hashes)
                        log=self.phase(job,"dependency","engine",stub,work,["sh","-c",compiles+"\ncargo clean --locked --offline -p webagent-v3\ncargo clean --release --locked --offline -p webagent-v3"],"compiled-workspace:rust1.90:stub-root-v1")
                        built=work/"target"
                        if built.is_symlink()or not built.is_dir():raise ValueError("Workspace snapshot target missing")
                        leftovers=self.root_leftovers(built,names)
                        if leftovers:raise ValueError("Root stub products survived cleaning: "+", ".join(leftovers[:6]))
                        inventory=self.artifact_hashes(built);built.rename(temporary/"target")
                        with (temporary/"receipt.json").open("x")as stream:
                            json.dump({"binding":binding,"hashes":hashes,"inventory":inventory,"seeded_from":previous[0].name if previous else "dependency"},stream,sort_keys=True);stream.flush();os.fsync(stream.fileno())
                        os.rename(temporary,destination);decision="prepared"
                        entries=[p for p in root.iterdir()if not p.is_symlink()and p!=destination]
                        stale=sorted((p for p in entries if re.fullmatch(r"[a-f0-9]{64}",p.name)),key=lambda p:p.stat().st_mtime,reverse=True)[WORKSPACE_KEEP-1:]
                        stale+=[p for p in entries if p.name.startswith("preparing-")and time.time()-p.stat().st_mtime>6*3600]
                        for path in stale:shutil.rmtree(path,ignore_errors=True)
                finally:
                    if temporary.exists():shutil.rmtree(temporary,ignore_errors=True)
                saved=self.workspace_receipt(destination)
                if saved is None or saved.get("binding")!=binding or saved.get("hashes")!=hashes:raise ValueError("Workspace snapshot receipt mismatch")
                if replacement.exists():shutil.rmtree(replacement)
                shutil.copytree(destination/"target",replacement,symlinks=True)
                if self.artifact_hashes(replacement)!=saved["inventory"]:raise ValueError("Workspace snapshot copy verification failed")
                shutil.rmtree(target);replacement.rename(target)
                os.utime(destination)
            frozen=self.freshen(source,hashes)
            persist(decision,key=key,files=len(saved["inventory"]),frozen_sources=frozen)
            return log+"Verified workspace snapshot "+decision+": "+key+"\n"
        except PermissionError:
            raise
        except (OSError,RuntimeError,ValueError,KeyError,TypeError)as error:
            if replacement.exists():shutil.rmtree(replacement,ignore_errors=True)
            persist("unavailable",reason=type(error).__name__,detail=str(error)[-2000:])
            return "Workspace snapshot unavailable; module crates compile in the build: "+str(error)[-2000:]+"\n"

    @staticmethod
    def workspace_receipt(folder):
        """A bounded workspace snapshot receipt, or None."""
        receipt=folder/"receipt.json"
        if receipt.is_symlink()or not receipt.is_file()or receipt.stat().st_size>64*1024*1024:return None
        try:return json.loads(receipt.read_bytes())
        except ValueError:return None

    def verification_source(self,blob):
        """Conservatively bind every captured application/fixture file, excluding private inspection data."""
        files=self.runner.execution_entries(blob)
        return hashlib.sha256(json.dumps([(name,mode,hashlib.sha256(body).hexdigest())for name,(mode,body)in sorted(files.items())],separators=(",",":")).encode()).hexdigest()

    def test_proof(self,blob,job=None):
        """What a kept test result was made from. With its job, a suite that ran without ripgrep says so, so that no
        later job (which compares without a job) takes it as a full pass."""
        import platform
        return {"policy":"exact-source-tests-v1","source_sha256":self.verification_source(blob),"toolchain":RUST,
            "compiler_recipe":self.compiler_recipe(),"architecture":platform.machine(),"kernel":platform.release(),"executor_sha256":hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            "identities":{k:self.config.get(k)for k in ("service_uid","service_gid","app_uid","app_gid","worker_uid","worker_gid")},
            # The suite may have run on the sidekick: its program sets that container's flags and environment.
            "sidekick_program_sha256":self.ahead_program_sha256(),
            # The configured thread counts are part of how the suite ran.
            "test_threads":self.tuning("test_threads",TEST_THREADS),"suite_side_threads":self.tuning("suite_side_threads",SUITE_SIDE_THREADS),
            **({"ripgrep":"missing"}if job and job.get("test_rg_missing")else{})}

    def verification_binding(self,job,blob,task,profile):
        return {**self.test_proof(blob),"task":task,"feature_profile":profile,"test_filter":job.get("test_filter"),"lint_paths":job.get("lint_paths"),
            "compiler_memory_cap":job.get("compiler_memory_cap"),"executor_sha256":hashlib.sha256(Path(__file__).read_bytes()).hexdigest()}

    def cached_check_result(self,binding):
        key=hashlib.sha256(json.dumps(binding,sort_keys=True).encode()).hexdigest()
        folder=Path(self.config["state_root"])/"verification-certificates"
        if folder.is_symlink():raise ValueError("Verification certificate directory symlink")
        folder.mkdir(mode=0o700,parents=True,exist_ok=True);path=folder/(key+".json")
        if path.is_symlink():raise ValueError("Verification certificate symlink")
        if not path.exists():return key,None
        if path.stat().st_size>2*1024*1024:raise ValueError("Verification certificate exceeds bound")
        value=json.loads(path.read_bytes())
        if value.get("binding")!=binding or not isinstance(value.get("log"),str):raise ValueError("Verification certificate binding changed")
        identity=value.get("job_id","")
        if not re.fullmatch(r"[a-f0-9-]{36}",identity):raise ValueError("Verification certificate job identity invalid")
        receipt=Path(self.config["state_root"])/(identity+".json")
        if receipt.is_symlink():raise ValueError("Verification job receipt symlink")
        if not receipt.is_file():return key,None
        previous=json.loads(receipt.read_bytes())
        if previous.get("operation")!="check"or previous.get("revoked"):return key,None
        # A combined check's parts have their own verdicts: one that passed counts although another failed or ran out of time.
        if key in(previous.get("verified_parts")or[])and previous.get("status")in("completed","failed"):return key,value
        if previous.get("status")!="completed"or previous.get("verification_key")!=key:
            return key,None
        return key,value

    def record_check_result(self,job,binding,key,log):
        if job.get("test_rg_missing"):return  # tests that need ripgrep skipped themselves: run the next one in full
        folder=Path(self.config["state_root"])/"verification-certificates"
        if folder.is_symlink():raise ValueError("Verification certificate directory symlink")
        folder.mkdir(mode=0o700,parents=True,exist_ok=True)
        value={"binding":binding,"job_id":job["job_id"],"log":log[-1024*1024:]}
        temporary=folder/(key+".new-"+uuid.uuid4().hex)
        with temporary.open("x")as stream:json.dump(value,stream,sort_keys=True);stream.flush();os.fsync(stream.fileno())
        os.replace(temporary,folder/(key+".json"));job["verification_key"]=key
        getattr(self.runner,"resource_progress",lambda _:None)(job)

    @staticmethod
    def focused_test_plan(changed,metadata):
        """Registered host assertions precede at most three affected library packages."""
        paths=sorted({p.removeprefix("v3/")for p in changed});plan=[];packages=[]
        for rule in HOST_FOCUSED_REGISTRY:
            affected=[p for p in paths if any(p==prefix or prefix.endswith("/")and p.startswith(prefix)for prefix in rule["paths"])]
            if affected:plan.append({"id":rule["id"],"package":rule.get("package","webagent-v3"),"target":rule.get("target","webagent-v3"),"test":rule["test"],"feature_profile":"default","affected_paths":affected,**{key:rule[key]for key in ("target_kind","source_path")if key in rule}})
        local=[]
        for item in metadata.get("packages",[]):
            path=item.get("manifest_path","")
            if item.get("source")is None and path.startswith("/build/")and path.endswith("/Cargo.toml"):
                local.append((path[len("/build/"):-len("/Cargo.toml")],item.get("name","")))
        for relative in paths:
            if not relative.endswith((".rs","Cargo.toml")):continue
            matches=[(prefix,name)for prefix,name in local if prefix and relative.startswith(prefix+"/")]
            if matches:
                _,name=max(matches,key=lambda entry:len(entry[0]))
                if re.fullmatch(r"[a-zA-Z][a-zA-Z0-9_-]{0,79}",name)and name not in packages:packages.append(name)
        return plan+[{"package":name}for name in packages[:3]]

    def focused_tests(self,job,application,output,retained=None,fresh_tests=None):
        """Fail fast without certifying a partial pass or replacing the required suite.

        Each phase uses the normal host cancellation/admission controls. Guards bind
        bytes and file modes before any successful assertion can be reused.
        """
        source=application.parent;before=self.runner.execution_source_digest(source)
        metadata_path=output/"dependency-metadata.json"
        metadata=self.metadata_receipt(metadata_path)if retained is None and metadata_path.is_file()else {"packages":[]}
        plan=self.focused_test_plan(job.get("changed_paths",[]),metadata)
        proof={"policy":HOST_FOCUSED_POLICY,"policy_sha256":HOST_FOCUSED_POLICY_SHA256,"required_suite":"workspace",
            "inputs_sha256":job.get("inputs_sha256"),"source_sha256":before,"toolchain":RUST,"selection":plan,
            "reuse":"verified_retained_test_binaries"if retained is not None else"fresh_workspace_test_binaries"if fresh_tests is not None else"existing_private_cargo_target",
            "status":"running"if plan else"not_applicable","runs":[]}
        job["focused_verification"]=proof;started=time.monotonic();deadline=started+600
        progress=getattr(self.runner,"resource_progress",lambda _:None);progress(job)
        manifest=None
        def unchanged():
            try:return self.runner.execution_source_digest(source)==before
            except (OSError,ValueError):return False
        def authorized():
            event=getattr(getattr(self.runner,"job_context",None),"event",None)
            if job.get("revoked")or job.get("lease_until",float("inf"))<=time.time()or(event is not None and event.is_set()):
                raise PermissionError("Focused verification cancelled or authorization expired")
        try:
            manifest=self.test_manifest(retained if retained is not None else fresh_tests)if (retained is not None or fresh_tests is not None)and plan else None
            for item in plan:
                label=item.get("test",item["package"]);entry={**item,"feature_profile":"default","status":"running","matched":0,"started_at":time.time()}
                proof["runs"].append(entry);run_started=time.monotonic();log="";progress(job)
                try:
                    authorized();remaining=deadline-time.monotonic()
                    if remaining<=0:raise TimeoutError("Focused verification stage deadline exceeded")
                    argv=["cargo","test","--locked","--offline","-p",item["package"]]
                    if "test"in item:argv.extend((["--lib"]if item.get("target_kind")=="lib"else["--bin",item["target"]])+[item["test"],"--","--exact","--test-threads=1"])
                    else:argv.extend(["--","--test-threads=1"])
                    entry["recipe"]="engine:rust1.90:focused-v2:"+item.get("id",item["package"])
                    package=self.focused_package_binaries(item,metadata,manifest)if fresh_tests is not None and "test"not in item else None
                    if package is not None:
                        # `cargo test -p` resolves features for that package alone and so compiles a second
                        # debug variant of its closure (tower-http, reqwest, sqlx, models, chat, host-core
                        # for accounts-host). compile_test already built this package's test executables
                        # with the workspace features the required suite runs; execute those instead.
                        argv=self.package_replay_argv(*package);entry.update(recipe="engine:rust1.90:focused-v3:"+item["package"],reuse="workspace_test_binaries",binaries=len(package[1]))
                    if retained is not None or fresh_tests is not None and "test"in item:
                        matches=[row for row in manifest["tests"]if row["target_name"]==item.get("target")and row["source_path"]==item.get("source_path","/build/src/main.rs")]
                        if item.get("target_kind")=="lib":
                            # This is one fixed protected registration, not a model-selected package/target.
                            if (item["package"],item["target"],item["source_path"])!=("webagent-engine","webagent_engine","/build/crates/modules/engine/src/lib.rs"):raise ValueError("Unregistered focused library target")
                            prefix="path+file:///build/crates/modules/engine#webagent-engine@"
                            matches=[row for row in matches if row.get("kind")==["lib"]and row.get("package_id","").startswith(prefix)and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][A-Za-z0-9.-]+)?",row["package_id"][len(prefix):])]
                        else:
                            if (item["package"],item.get("target"),item.get("source_path","/build/src/main.rs"))!=("webagent-v3","webagent-v3","/build/src/main.rs"):raise ValueError("Unregistered focused binary target")
                            prefix="path+file:///build#webagent-v3@"
                            matches=[row for row in matches if row.get("kind")==["bin"]and row.get("package_id","").startswith(prefix)and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][A-Za-z0-9.-]+)?",row["package_id"][len(prefix):])]
                        if len(matches)!=1:raise ValueError("Registered retained host test binary unavailable")
                        argv=["/output/artifacts/"+matches[0]["file"],item["test"],"--exact","--test-threads=1"]
                    entry["argv"]=argv
                    log=self.phase(job,"test","test",application,output,argv,entry["recipe"],min(120 if "test"in item else 300,remaining))
                    authorized()
                    counts=re.findall(r"test result: ok\. ([0-9]+) passed; ([0-9]+) failed",log[-1024*1024:])
                    entry["matched"]=sum(int(passed)for passed,failed in counts)
                    if any(int(failed)for passed,failed in counts):raise ValueError("Test summary reports failed assertions")
                    # A whole-package entry whose programs all report 0 passed/failed/ignored/filtered out has no tests:
                    # record it and carry on (the required workspace suite still follows). Exact tests, missing result
                    # lines and ignored or filtered-out-only results stay failures below.
                    empty=re.findall(r"test result: ok\. 0 passed; 0 failed; 0 ignored; [0-9]+ measured; 0 filtered out",log[-1024*1024:])
                    if not entry["matched"]and "test"not in item and counts and len(empty)==len(counts)and "test result: FAILED"not in log:
                        entry["no_tests"]=True
                    elif not entry["matched"]:raise ValueError("Zero matched assertions for registered selection")
                    if "test"in item and entry["matched"]!=1:raise ValueError("Exact registered test count differs from one")
                    if not unchanged():raise ValueError("Focused test changed captured inputs, including file modes")
                    entry.update(status="passed",inputs_unchanged=True)
                except PermissionError as error:
                    entry.update(status="cancelled",reason=str(error)[:1200]);proof["status"]="cancelled";raise
                except Exception as error:
                    output_text=getattr(error,"log",None)or log or str(error)
                    report=test_failure_report(output_text);reason=test_failure_reason(report,output_text if report else str(error))
                    entry.update(status="failed",reason=reason,**report);proof["status"]="failed"
                    failure=ValueError("Focused verification failed: "+label+": "+reason)
                    if report:failure.failed_tests=report["failed_tests"]
                    raise failure from error
                finally:
                    entry["seconds"]=round(time.monotonic()-run_started,3)
                    entry["inputs_unchanged"]=unchanged()
                    if not entry["inputs_unchanged"]:entry["status"]="input_mutated";proof["status"]="failed"
                    progress(job)
            if plan:proof["status"]="passed"
            empty="".join("Package "+run["package"]+" has no tests; nothing to run in focused verification.\n"for run in proof["runs"]if run.get("no_tests"))
            return empty+"Fail-fast registered checks complete; required workspace suite follows.\n"
        except BaseException:
            if proof["status"]=="running":proof["status"]="failed"
            raise
        finally:
            proof["seconds"]=round(time.monotonic()-started,3);progress(job)

    @staticmethod
    def budget_left(job,timeout,start,waited):
        """Seconds left of a check's timeout, counting only execution: slot and headroom
        waits since start (the job's admission_wait_seconds growth) are not charged."""
        spent=time.monotonic()-start-(job.get("admission_wait_seconds",0)-waited)
        return timeout-int(max(0,spent))
    def check(self,job,blob,task,timeout,extract):
        """Use the same attributable recipes for bounded foreground checks and release compilation."""
        if task=="combined":return self.combined_check(job,blob,timeout,extract)
        try:return self.single_check(job,blob,task,timeout,extract)
        except BaseException as error:self.warm_check_return(job,error);raise
        finally:self.warm_check_return(job,None)
    def single_check(self,job,blob,task,timeout,extract):
        profile=check_profile(job.get("feature_profile"));argv=None if task=="dependencies"or task in LINT_TASKS else check_argv(task,profile)
        # The executor's own hash is in every certificate binding, so a reused result was made with this same command.
        if task=="check"and profile in CHECK_TESTS_PROFILES:job["tests_compiled"]=True
        # Checks own their output folder, so they admit beside a release's engine phases; memory and CPU admission still apply.
        job["artifact_component"]="engine-check"
        root=Path(self.config["state_root"])/"checks"/job["job_id"];source=root/"source";output=root/"output"
        blob=self.runner.execution_application_blob(blob);root.mkdir(parents=True,exist_ok=True);extract(source,blob);output.mkdir(exist_ok=True)
        application=source/"v3";before=self.runner.execution_source_digest(source);start=time.monotonic()
        waited=job.get("admission_wait_seconds",0);left=lambda:Executor.budget_left(job,timeout,start,waited)
        binding=None;key=None
        # fmt_write's result is the formatted text it hands back, which a reused certificate does not carry.
        if task!="dependencies"and not job.get("fmt_write"):
            binding=self.verification_binding(job,blob,task,profile)
            # A result of only the affected tests is reused only for the same change, never as a full suite's.
            if task=="test"and not job.get("test_filter")and (self.tuning("check_reactions",None)or{}).get("affected_tests",True):
                binding["affected_tests_of"]=sorted(job.get("changed_paths")or[])
                job["affected_tests"]={}  # the live setting is read once: evidence_test_run follows what the binding says
            key,cached=self.cached_check_result(binding)
            job["verification_cache"]={"decision":"hit"if cached else"miss","key":key,"reason":"exact_source_recipe_profile_and_fixture_binding"if cached else"no_completed_matching_certificate"}
            if cached:
                job["verification_cache"]["source_job_id"]=cached["job_id"]
                if"affected_tests"in job:
                    # What that check ran, never more: a receipt that does not say so counts as the affected tests only.
                    job["affected_tests"]=dict(self.job_record(cached["job_id"]).get("affected_tests")or{"scope":"affected","packages":[],"left_for_release":[]})
                    job["evidence_check"]={"tests":"affected"if job["affected_tests"].get("scope")!="full"else"release_suite","reused_from":cached["job_id"]}
                getattr(self.runner,"resource_progress",lambda _:None)(job)
                return "Reused completed verification from "+cached["job_id"]+"; no compiler or tests executed for this receipt.\n"+cached["log"]
        if task in LINT_TASKS:
            log=self.lint(job,application,output,task,timeout)
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Check changed its captured application inputs")
            if key is not None:self.record_check_result(job,binding,key,log)
            return log
        # K5 (12-20): a full test check headed for the sidekick runs its offline dependency step under its own
        # component, not the server's single check slot (engine-check): check 582ebfb3 waited 145 s there for another
        # task's compile although its compiles went to the sidekick. A fallback to this server takes the slot again.
        evidence=task=="test"and not job.get("test_filter")
        filtered=task=="test"and not evidence and self.tests_for_sidekick(job)
        if filtered or evidence and self.sidekick_checks_on(job)and self.sidekick(job):job["artifact_component"]="check-dependencies:"+job["job_id"]
        try:log=self.dependencies(job,application,output,prepare=task=="dependencies"or fetch_allowed(job),timeout=min(timeout,600))
        finally:job["artifact_component"]="engine-check"
        if task=="dependencies":return log
        if task=="test"and not job.get("test_filter"):
            # A full check=test is release-grade evidence: it tests the way a release does (evidence_test).
            if not job.get("revoked")and"lease_until"in job:job["lease_until"]=max(job["lease_until"],time.time()+timeout+120)
            log+=self.evidence_test(job,blob,application,output,source,before)
            job["evidence_check"]={"tests":"affected"if(job.get("affected_tests")or{}).get("scope")=="affected"else"release_suite","sidekick":(job.get("sidekick")or{}).get("decision"),"live_compile":"passed","core_compile":"passed"}
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Check changed its captured application inputs")
            self.record_check_result(job,binding,key,log)
            return log
        remaining=max(1,left())
        # The authority lease was sized at queue time; extend it past any admission wait.
        if not job.get("revoked")and"lease_until"in job:job["lease_until"]=max(job["lease_until"],time.time()+remaining+120)
        recipe="engine:rust1.90:"+("check"if task=="check"else"compile_test")+(":live-context-v1"if profile=="live"else":core-v1"if profile=="core"else":light-v2"if profile=="light"else"")
        there=None
        if filtered:
            selected=test_filter(job.get("test_filter"))
            def budget():
                # As below: a slow compile never leaves the tests a budget of seconds.
                value=max(left(),max(1,timeout//2))
                if not job.get("revoked")and"lease_until"in job:job["lease_until"]=max(job["lease_until"],time.time()+value+120)
                return value
            there=self.sidekick_filtered(job,application,output,argv,{selected:key},budget)
        if there is not None and selected in there["results"]:
            result=there["results"][selected]
            if result["error"]is not None:raise result["error"]
            if result["rerun"]:job["rerun_passed_alone"]=result["rerun"]
            log+=there["build"]+result["log"]
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Check changed its captured application inputs")
            self.record_check_result(job,binding,key,log)
            return log
        remaining=max(1,left())
        remote=self.sidekick_compile_check(job,application,output,argv,recipe,remaining)if task=="check"else None
        if remote is not None:log+=remote
        else:
            # A kept check folder (README "Warm check folders") for this compile, as in a combined check.
            # Full test checks compile cold: their doctests would write into the folder.
            # check() gives the folder back on every way out.
            if task=="check"or job.get("test_filter"):self.warm_check_take(job,blob,source,output)
            log+=self.warm_check_compile(job,application,output,argv,recipe,"test_build",max(1,left()))
            runner=self.warm_check_tests(job,output,"test_build")if task=="test"else None
        if task=="test":
            run_argv=(lambda argv:self.warm_check_test_argv(runner,argv))if runner is not None else(lambda argv:argv)
            selected=test_filter(job.get("test_filter"))
            listed=selected.split(",")if selected else[]
            threads=self.tuning("filtered_test_threads",FILTERED_TEST_THREADS);runtime=run_argv(test_run_argv(selected,threads))
            # A compile slowed by other jobs can use the whole check budget, which left the test run
            # a 1-2 s budget and a cancel ("authorization expired") while it waited for the engine.
            # The run keeps at least half the budget, and the check's authority covers it.
            budget=max(left(),max(1,timeout//2))
            if not job.get("revoked")and"lease_until"in job:job["lease_until"]=max(job["lease_until"],time.time()+budget+120)
            try:
                log+=self.run_filtered(job,key,runtime,lambda argv:self.phase(job,"test","test",application,output,argv,"engine:rust1.90:test",budget))
            except RuntimeError as error:
                failed=[n for n in(getattr(error,"failed_tests",None)or[])if any(name in n for name in listed)]
                if threads<2 or not rerun_alone_decides(error,failed):raise
                # Tests run side by side can disturb each other (shared statics); a failure counts
                # only if it also fails alone, so rerun just those, one at a time, once.
                budget=max(left(),60)
                try:log+=self.phase(job,"test","test",application,output,run_argv(test_run_argv(selected,1,failed)),"engine:rust1.90:test",budget)
                except TimeoutError as again:
                    if self.no_turn(again):raise error from again  # no turn for the run alone: the first failure stands
                    raise
                job["rerun_passed_alone"]=failed
        if self.runner.execution_source_digest(source)!=before:raise ValueError("Check changed its captured application inputs")
        self.record_check_result(job,binding,key,log)
        return log

    def combined_check(self,job,blob,timeout,extract,build_argv=None):
        """One job for a change's checks (README "Combined checks"): the dependency step once, ONE test build, every test
        filter run against that build, compile:live, compile:core then compile:stable beside it on the sidekick (else here after it), and compile:default
        from the test build when test_build_covers_default holds, else its own command. Each part gets its own verdict,
        seconds and certificate under the binding a single check of that kind uses, so either reuses the other's; a part
        with a passed certificate on these inputs is skipped. A failed part names itself and independent parts still
        finish. build_argv is fixed to check_argv("test"); tests pass a narrowed one to prove the fallback."""
        parts=check_parts(job.get("check_parts"))
        build_argv=list(build_argv or check_argv("test"))
        job["artifact_component"]="engine-check"
        root=Path(self.config["state_root"])/"checks"/job["job_id"];source=root/"source";output=root/"output"
        blob=self.runner.execution_application_blob(blob);root.mkdir(parents=True,exist_ok=True);extract(source,blob);output.mkdir(exist_ok=True)
        application=source/"v3";before=self.runner.execution_source_digest(source);start=time.monotonic()
        waited=job.get("admission_wait_seconds",0);left=lambda:max(1,Executor.budget_left(job,timeout,start,waited))
        rows={part:{"part":part,"status":"pending"}for part in parts};job["check_parts_result"]=[rows[part]for part in parts]
        progress=lambda:getattr(self.runner,"resource_progress",lambda _:None)(job)
        def kind(part):
            """The single check whose certificate binding this part shares: (task, profile, filter)."""
            if part.startswith("compile:"):return "check",part[8:],None
            if part.startswith("test:"):return "test","default",part[5:]
            return "dependencies","default",None
        def mark(part,status,started,**fields):
            rows[part].update(status=status,seconds=round(time.monotonic()-started,1),**fields);progress()
        bindings,part_logs={},{}
        for part in parts:
            if part=="dependencies":continue
            task,profile,selected=kind(part)
            binding=self.verification_binding({**job,"test_filter":selected,"lint_paths":None},blob,task,profile)
            key,cached=self.cached_check_result(binding);bindings[part]=(binding,key)
            if cached:
                rows[part].update(status="reused",seconds=0,reused_from=cached["job_id"])
                if task=="check":rows[part]["tests_compiled"]=COMBINED_COVERED in cached["log"]or"--tests"in check_argv("check",profile)
        pending=lambda part:rows.get(part,{}).get("status")=="pending"
        tests=[part for part in parts if part.startswith("test:")and pending(part)]
        if not any(pending(part)for part in parts):
            job["verification_cache"]={"decision":"hit","reason":"every part has a completed matching certificate"}
            progress();return "Every part reused a completed verification; no compiler or tests executed for this receipt.\n"+self.parts_summary(job)
        logs=[]
        if not job.get("revoked")and"lease_until"in job:job["lease_until"]=max(job["lease_until"],time.time()+left()+120)
        started=time.monotonic();there=bool(tests)and self.tests_for_sidekick(job,combined=True)
        if there:job["artifact_component"]="check-dependencies:"+job["job_id"]
        try:logs.append(self.dependencies(job,application,output,prepare="dependencies"in rows or fetch_allowed(job),timeout=min(timeout,600)))
        except PermissionError:raise
        except Exception as error:
            for part in parts:
                if part=="dependencies":mark(part,"not_run"if self.no_turn(error)else"failed",started,reason=str(error)[:300])
                elif pending(part):rows[part].update(status="not_run",reason="the dependency step failed")
            raise
        finally:job["artifact_component"]="engine-check"
        if "dependencies"in rows:mark("dependencies","passed",started)
        if there:
            self.combined_tests_there(job,rows,tests,pending,mark,logs,part_logs,application,output,build_argv,left,{part[5:]:bindings[part][1]for part in tests})
            tests=[part for part in tests if pending(part)]
        # A kept check folder (scheduler.warm_check_targets) for this check's server compiles; off: none, as before.
        if tests or any(pending(part)for part in COMPILE_PARTS):self.warm_check_take(job,blob,source,output)
        try:return self.combined_compiles_and_tests(job,parts,rows,tests,pending,mark,logs,part_logs,bindings,application,output,source,before,build_argv,left)
        except BaseException as error:
            # Out of time in one part: the parts that passed before keep their results, so the next check runs the rest.
            if isinstance(error,TimeoutError)and self.runner.execution_source_digest(source)==before:self.record_parts(job,rows,bindings,part_logs)
            # Still held here only on an unexpected end: kept only after a compile error (warm_trusted_failure).
            self.warm_check_return(job,error);raise
        finally:self.warm_check_return(job,None)
    def combined_tests_there(self,job,rows,tests,pending,mark,logs,part_logs,application,output,build_argv,left,filters):
        """A combined check's test build and filters on the sidekick (sidekick_filtered). Parts it decided get their
        verdict here; the others stay pending and run on this server as if it had not been tried."""
        started=time.monotonic();covers=test_build_covers_default(build_argv);error=None
        try:found=self.sidekick_filtered(job,application,output,build_argv,filters,left)
        except CheckTimeUsed:raise
        except RuntimeError as failure:
            if not Executor.compiler_failure(failure):raise
            found=None;error=failure
        if found is None and error is None:return
        build=str(error)if error is not None else found["build"];logs.append(build)
        job["combined_test_build"]={"status":"passed"if error is None else"failed","seconds":round(time.monotonic()-started-sum(row["seconds"]for row in(found or{"results":{}})["results"].values()),1),"covers_default":covers,"where":"sidekick"}
        if error is not None:
            for part in tests:rows[part].update(status="not_run",reason="the test build failed")
        if pending("compile:default")and covers:
            mark("compile:default","passed"if error is None else"failed",started,covered_by="test build",tests_compiled=error is None,where="sidekick",**({}if error is None else{"reason":build[-300:]}))
            part_logs["compile:default"]=COMBINED_COVERED+"\n"+build[-4000:]
        for part in tests if error is None else[]:
            row=found["results"].get(part[5:])
            if row is None:continue
            failure=row["error"];text=row["log"]
            if failure is not None:
                mark(part,"failed",started,failing_tests=list(getattr(failure,"failed_tests",None)or[])[:20],reason=str(failure)[-300:],where="sidekick");logs.append(str(failure))
            else:
                summary=test_summary(text);logs.append(text+summary)
                if summary.startswith("Tests: 0 run")and KEPT_TESTS not in text:mark(part,"failed",started,reason="the filter matched no Rust test",where="sidekick")
                else:mark(part,"passed",started,where="sidekick",**({"rerun_passed_alone":row["rerun"]}if row["rerun"]else{}));part_logs[part]=text+summary
            rows[part]["seconds"]=row["seconds"]
    def record_parts(self,job,rows,bindings,part_logs):
        """Keep the result of every part of a combined check that passed, for any later check of the same inputs."""
        for part,(binding,key)in bindings.items():
            if rows[part]["status"]=="passed"and key not in job.get("verified_parts",[]):
                self.record_check_result(job,binding,key,part_logs.get(part,""))
                job["verified_parts"]=[*job.get("verified_parts",[]),key]
    def no_turn(self,error):
        """Whether a step never started because the build server had no room for it (#567): not a failed step."""
        return isinstance(error,getattr(self.resources,"AdmissionTimeout",()))
    def combined_compiles_and_tests(self,job,parts,rows,tests,pending,mark,logs,part_logs,bindings,application,output,source,before,build_argv,left):
        """combined_check after its dependency step. With a kept check folder (warm_check_take) every server compile
        runs first and is audited, the folder goes back, then the test filters run the copied executables; without one
        the order is as it always was (test build, tests, compile:default, then compile:live, compile:core and compile:stable)."""
        # compile:live, then compile:core (the release's core-features check: the root without server-bins), then
        # compile:stable (the feature set only a stable release builds; never required as release evidence), each beside
        # the test build on the sidekick when checks may use it; a part the sidekick hands back (None) runs here afterwards.
        side_parts=[part for part in("compile:live","compile:core","compile:stable")if pending(part)]
        side_argv={"compile:live":(check_argv("check","live"),"engine:rust1.90:check:live-context-v1"),
                   "compile:core":(check_argv("check","core"),"engine:rust1.90:check:core-v1"),
                   "compile:stable":(check_argv("check","stable"),"engine:rust1.90:check:stable-v1")}
        def beside():
            done={}
            for part in side_parts:
                started=time.monotonic()
                try:done[part]=(self.sidekick_compile_check(job,application,output,*side_argv[part],left()),None,started)
                except PermissionError:raise
                except Exception as error:done[part]=(None,error,started)
            return done
        side=self.background(beside,"combined-side")if side_parts else None
        build_ok=None;unadmitted=None;code_failed=(job.get("combined_test_build")or{}).get("status")=="failed"  # on the sidekick
        def ended(part,error,started,**fields):
            """A step that failed, or never got its turn: then not_run, and the check is queued again if nothing else failed."""
            nonlocal unadmitted
            if self.no_turn(error):unadmitted=unadmitted or error;mark(part,"not_run",started,reason=str(error)[-300:])
            else:mark(part,"failed",started,reason=str(error)[-300:],**fields)
        if tests:
            started=time.monotonic()
            try:
                build_log=self.warm_check_compile(job,application,output,build_argv,"engine:rust1.90:compile_test","test_build",left());build_ok=True
                logs.append(build_log)
            except PermissionError:raise
            except Exception as error:
                build_ok=False;build_log=str(error);logs.append(build_log)
                if self.no_turn(error):unadmitted=error
                else:code_failed=True
            covers=test_build_covers_default(build_argv)
            job["combined_test_build"]={"status":"passed"if build_ok else"failed"if code_failed else"not_run","seconds":round(time.monotonic()-started,1),"covers_default":covers}
            for part in tests:
                if not build_ok:rows[part].update(status="not_run",reason="the test build failed"if code_failed else build_log[-300:])
            if pending("compile:default")and covers:
                # The whole-workspace test build type-checked every target a default compile check does.
                mark("compile:default","passed"if build_ok else"failed"if code_failed else"not_run",started,covered_by="test build",tests_compiled=bool(build_ok),
                     **({}if build_ok else{"reason":"the test build failed"if code_failed else build_log[-300:]}))
                part_logs["compile:default"]=COMBINED_COVERED+"\n"+build_log[-4000:]
        def run_tests(run_argv):
            for part in tests if build_ok else[]:
                selected=part[5:];listed=selected.split(",");started=time.monotonic()
                threads=self.tuning("filtered_test_threads",FILTERED_TEST_THREADS);argv=test_run_argv(selected,threads)
                try:
                    text=self.run_filtered(job,bindings[part][1],run_argv(argv),lambda one:self.phase(job,"test","test",application,output,one,"engine:rust1.90:test",left()))
                except PermissionError:raise
                except TimeoutError as error:
                    if not self.no_turn(error):raise
                    ended(part,error,started);logs.append(str(error));continue
                except RuntimeError as error:
                    failed=[name for name in(getattr(error,"failed_tests",None)or[])if any(item in name for item in listed)]
                    if threads<2 or not rerun_alone_decides(error,failed):
                        mark(part,"failed",started,failing_tests=list(getattr(error,"failed_tests",None)or[])[:20],reason=str(error)[-300:]);logs.append(str(error));continue
                    # As a single check: side-by-side names count as failed only if they also fail alone.
                    try:text=str(error)+self.phase(job,"test","test",application,output,run_argv(test_run_argv(selected,1,failed)),"engine:rust1.90:test",left())
                    except (RuntimeError,TimeoutError)as again:
                        if self.no_turn(again):again=error  # the run alone got no turn: the first failure stands
                        elif isinstance(again,TimeoutError):raise
                        mark(part,"failed",started,failing_tests=list(getattr(again,"failed_tests",None)or failed)[:20],reason=str(again)[-300:]);logs.append(str(again));continue
                    rows[part]["rerun_passed_alone"]=failed
                summary=test_summary(text)
                if summary.startswith("Tests: 0 run")and KEPT_TESTS not in text:mark(part,"failed",started,reason="the filter matched no Rust test");logs.append(text+summary);continue
                mark(part,"passed",started);part_logs[part]=text+summary;logs.append(text+summary)
        def run_default():
            if pending("compile:default"):
                # No test build ran, or it was narrowed: the compile check's own command decides.
                argv=check_argv("check","default");started=time.monotonic()
                try:text=self.warm_check_compile(job,application,output,argv,"engine:rust1.90:check","compile_default",left())
                except PermissionError:raise
                except Exception as error:ended("compile:default",error,started,tests_compiled=False);logs.append(str(error))
                else:mark("compile:default","passed",started,tests_compiled="--tests"in argv);part_logs["compile:default"]=text;logs.append(text)
        def finish_side():
            for part,(remote,error,started)in(side.result()if side is not None else{}).items():
                argv,recipe=side_argv[part]
                if error is not None:mark(part,"failed",started,reason=str(error)[-300:],tests_compiled=False,where="sidekick");logs.append(str(error));continue
                if remote is None:
                    try:remote=self.warm_check_compile(job,application,output,argv,recipe,part.replace(":","_"),left())
                    except PermissionError:raise
                    except Exception as error:ended(part,error,started,tests_compiled=False,where="server");logs.append(str(error));continue
                    rows[part]["where"]="server"
                else:rows[part]["where"]="sidekick"
                mark(part,"passed",started,tests_compiled="--tests"in argv);part_logs[part]=remote;logs.append(remote)
        if job["job_id"]in self.__dict__.get("warm_check_owners",{}):
            # Warm: every compile first (each audited), then the folder goes back before any test process starts.
            run_default();finish_side()
            runner=None
            if build_ok and tests:runner=self.warm_check_tests(job,output,"test_build")
            # No test will run (none asked, or the test build failed on its code): the folder goes back now.
            else:self.warm_check_return(job,None)
            run_tests((lambda argv:self.warm_check_test_argv(runner,argv))if runner is not None else(lambda argv:argv))
        else:
            run_tests(lambda argv:argv);run_default();finish_side()
        if self.runner.execution_source_digest(source)!=before:raise ValueError("Check changed its captured application inputs")
        self.record_parts(job,rows,bindings,part_logs)
        log="\n".join(logs)+"\n"+self.parts_summary(job)
        bad=[row for row in job["check_parts_result"]if row["status"]in("failed","not_run")]
        if unadmitted is not None and not code_failed and all(row["status"]=="not_run"for row in bad):
            raise type(unadmitted)(str(unadmitted)+"\n"+self.parts_summary(job))from unadmitted
        if bad:
            error=RuntimeError(failure_log_excerpt(log)+"\nFailed parts: "+", ".join(row["part"]+" ("+row["status"]+")"for row in bad))
            error.failed_tests=[name for row in bad for name in row.get("failing_tests",[])]
            error.parts_decided=True  # every other part has its own verdict (checks run together read it)
            raise error
        return log

    @staticmethod
    def parts_summary(job):
        """One line per part, last in the log because a notice shows only its end."""
        return "\n".join("Part %s: %s%s"%(row["part"],row["status"],(" in %s s"%row["seconds"])if row.get("seconds")else"")
                         for row in job.get("check_parts_result")or[])+"\n"

    def sidekick_compile_check(self,job,application,output,argv,recipe,timeout=3600):
        """A compile check (check=check, any feature profile) on the sidekick's warm target when checks may use it
        and it is free: same image by ID and source by digest; only the log comes back. Returns the log, or None
        when it should run here (switch off, sidekick busy with a release, pre-empted, or any failure that is not
        the compile's own). A compile error there fails the check as it would here."""
        claimed=self.sidekick_for_check(job)
        if not claimed:return None
        settings,state=claimed;began=None
        try:
            remote=self.sidekick_remote(job,application,output,settings);began=time.monotonic()
            log=self.phase(job,"compile_test","engine",application,output,argv,recipe,timeout=timeout,sidekick=remote)
        except PermissionError:
            if not self.preempted.get(job["job_id"]):
                self.sidekick_release(settings,job,"cancelled");raise
            self.check_preempted(job,settings,SidekickDeclined("pre-empted by a release"),state);return None
        except Exception as error:
            if self.preempted.get(job["job_id"]):
                self.check_preempted(job,settings,SidekickDeclined("pre-empted by a release"),state);return None
            # A limit the caller chose is no fault of the sidekick: no pause for everyone, no second compile here.
            used=check_time_used(error,began,timeout,True)if began is not None else None
            if used:self.sidekick_release(settings,job,"failed");job["sidekick"]["decision"]="failed";raise used from error
            # Only the compiler's own verdict fails the check there (K2); a kill for memory, a timeout or a lost
            # container is the sidekick's, so the check runs here and this server decides.
            if not Executor.compiler_failure(error):
                self.sidekick_note(job,settings,error,state,"compile",failed_step="compile");self.sidekick_release(settings,job,"fallback");return None
            self.sidekick_release(settings,job,"failed");raise
        finally:self.preempted.pop(job["job_id"],None)  # K3: never relabels a later failure
        self.sidekick_outcome(settings);self.sidekick_release(settings,job,"passed")
        job["sidekick"].update(decision="passed",seconds=round(time.time()-job["sidekick"]["started_at"],3))
        return "Compile check run on the broker sidekick "+settings["host"]+".\n"+log
    def tests_for_sidekick(self,job,combined=False):
        """Whether this check's filtered tests should try the sidekick (scheduler.filtered_tests_on_sidekick, live).
        A combined check goes there only while this server is busy (a release compiles, or another check has the check
        compile slot): on a free server its test build runs here with the compile parts beside it on the sidekick."""
        if self.tuning("filtered_tests_on_sidekick",True)is not True or not self.sidekick_checks_on(job)or not self.sidekick(job):return False
        compiling=getattr(self.runner,"release_compiling",None)
        return not combined or bool(compiling and compiling())or not self.server_check_slot_free(job)
    def sidekick_filtered(self,job,application,output,build_argv,filters,budget):
        """The test build and then each filter's `cargo test` on the sidekick, on the build it just made, as this server
        runs them; filters is {filter: verification key} (run_filtered). Returns None when nothing was decided there (run here), else {"build": log, "results": {filter:
        {"log","error","rerun","seconds"}}}; a filter missing from results was cut off and runs here. A compile error
        raises: the compiler's own verdict. A failed test counts when it also fails alone there (rerun_alone_decides);
        with trust_test_failures off it is left to this server. budget() is the seconds a step may take: using them up
        is the check's own time-out, never a fault of the sidekick (which would pause it for everyone)."""
        claimed=self.sidekick_for_check(job)
        if not claimed:return None
        settings,state=claimed;results={};build=None;step="compile"
        def run(phase,argv,recipe):
            allowed=budget();began=time.monotonic()
            try:return self.phase(job,phase,"engine"if phase=="compile_test"else"test",application,output,argv,recipe,allowed,sidekick=remote)
            except PermissionError:raise
            except Exception as error:
                used=check_time_used(error,began,allowed,phase=="compile_test")
                if used:raise used from error
                raise
        try:
            remote=self.sidekick_remote(job,application,output,settings)
            build=run("compile_test",build_argv,"engine:rust1.90:compile_test");step="suite"
            threads=self.tuning("filtered_test_threads",FILTERED_TEST_THREADS)
            for selected in filters:
                began=time.monotonic();failed=None;error=None;text=""
                try:text=self.run_filtered(job,filters[selected],test_run_argv(selected,threads),lambda argv:run("test",argv,"engine:rust1.90:test"))
                except RuntimeError as first:
                    if not Executor.suite_test_failure(first):raise
                    names=[n for n in(getattr(first,"failed_tests",None)or[])if any(item in n for item in selected.split(","))]
                    error=first
                    if threads>1 and rerun_alone_decides(first,names):
                        failed=names
                        try:text=str(first)+run("test",test_run_argv(selected,1,names),"engine:rust1.90:test");error=None
                        except RuntimeError as again:
                            if not Executor.suite_test_failure(again):raise
                            error=again
                    if error is not None and settings.get("trust_test_failures",True)is False:continue
                results[selected]={"log":text,"error":error,"rerun":failed if error is None else None,"seconds":round(time.monotonic()-began,1)}
        except PermissionError:
            if not self.preempted.get(job["job_id"]):self.sidekick_release(settings,job,"cancelled");raise
            self.check_preempted(job,settings,SidekickDeclined("pre-empted by a release"),state)
            return {"build":build,"results":results}if results else None
        except CheckTimeUsed:self.sidekick_release(settings,job,"failed");job["sidekick"]["decision"]="failed";raise
        except Exception as error:
            if self.preempted.get(job["job_id"]):self.check_preempted(job,settings,SidekickDeclined("pre-empted by a release"),state)
            elif step=="compile"and Executor.compiler_failure(error):
                self.sidekick_release(settings,job,"failed");job["sidekick"]["decision"]="failed";raise
            else:self.sidekick_note(job,settings,error,state,step,failed_step=step);self.sidekick_release(settings,job,"fallback")
            return {"build":build,"results":results}if results else None
        finally:self.preempted.pop(job["job_id"],None)
        self.sidekick_outcome(settings)
        bad=any(row["error"]is not None for row in results.values())
        self.sidekick_release(settings,job,"failed"if bad else"passed")
        job["sidekick"].update(decision="failed"if bad else"passed",seconds=round(time.time()-job["sidekick"]["started_at"],3))
        return {"build":"Test build and filtered tests run on the broker sidekick "+settings["host"]+".\n"+build,"results":results}
    @staticmethod
    def compiler_failure(error):
        """Whether a failed compile phase failed on the compiler's own verdict. Cargo prints "error: could not
        compile" also when rustc was killed ("(signal: 9, SIGKILL: kill)", or 11, 6): that counts only with no
        "(signal:" in the output and another error line besides it (K2b); an "error[E" code always counts. With
        --message-format=short each error starts with its path. A killed linker, a full disk or no memory
        (WARM_UNTRUSTED_COMPILE) is never the code's verdict."""
        if not isinstance(error,RuntimeError):return False
        text=getattr(error,"log",None)or str(error)
        if "error[E"in text:return True
        if "error: could not compile"not in text or any(marker in text for marker in WARM_UNTRUSTED_COMPILE):return False
        return any(re.match(r"(\S+:\d+:\d+: )?error(\[|:)",line)and not line.startswith("error: could not compile")for line in text.splitlines())
    def check_preempted(self,job,settings,error,state):
        """A release took the sidekick from this check: recorded as a decline (no sidekick failure counts)."""
        step="suite"if state.get("selection")else"compile"
        self.sidekick_note(job,settings,error,state,step,failed_step=step);job["sidekick"]["preempted"]=True
        return "Broker sidekick pre-empted by a release ("+str(error)[:120]+"); the check finishes here.\n"
    def check_rest_here(self,job,blob,application,output,state):
        """What the sidekick did not finish of a check's test half, here: the test compile when the manifest is
        missing, then the suite steps it did not pass (kept ones stay)."""
        logs=state.pop("logs","")
        if state.get("manifest")is None:
            logs+=self.phase(job,"compile_test","engine",application,output,DEV_COMPILE_TEST_ARGV,"engine:rust1.90:compile_test")
            # A check's output folder starts empty (a release's test half creates artifacts/ before this).
            (output/"artifacts").mkdir(exist_ok=True)
            state["manifest"]=self.retain_test_manifest(output,output/"artifacts")
        # Steps the sidekick passed count only once its staged executables and script were checked against the
        # manifest built here (state["selection"] is set only then; sidekick_test_half drops them otherwise).
        done=(state.get("done")or[])if state.get("selection")else[]
        if not done:state.pop("partial",None)
        selection=state.get("selection")or self.test_selection(job,blob,application,output,state["manifest"],run_all=True)
        state["logs"]=logs
        return state.get("partial","")+self.phase(job,"test","test",application,output,self.suite_remainder(selection,done)if done else selection["argv"],"engine:rust1.90:test")
    def evidence_test(self,job,blob,application,output,source,before):
        """evidence_test_run; a pre-emption mark for this job never outlives it (K3: a stale mark would relabel a later,
        unrelated failure of the same job as a pre-emption)."""
        try:return self.evidence_test_run(job,blob,application,output,source,before)
        finally:self.preempted.pop(job["job_id"],None)
    def evidence_test_run(self,job,blob,application,output,source,before):
        """A full check=test run the way a release tests: on the sidekick when it is free,
        the same test half (test compile there, the suite in lanes, the core-features and live compile checks
        beside it); otherwise here, the release's own test compile and lane suite with both compile checks beside
        it. A failing test gets the one re-run alone; a suite failure is reported before a compile-check failure.
        Raises on any failure; returns the log."""
        job["affected_tests"]=self.affected_tests(job,application,output)if "affected_tests"in job else\
            {"scope":"full","reason":"scheduler.check_reactions.affected_tests is off"}
        logs="";claimed=self.sidekick_for_check(job);sidekick,state=claimed if claimed else(None,{})
        if not claimed and(job.get("sidekick")or{}).get("reason"):
            logs+="Broker sidekick not used ("+job["sidekick"]["reason"][:200]+"); the check tests here.\n"
        suite=None;checks=[];unadmitted=None
        def rest_here():
            """check_rest_here; when it gets no turn (#567), a compile error the sidekick already found is the result."""
            try:return self.check_rest_here(job,blob,application,output,state)
            except TimeoutError as error:
                found=next((value[1]for value in(state.get("core"),state.get("live"))
                            if value and value[1]is not None and Executor.compiler_failure(value[1])),None)
                if self.no_turn(error)and found is not None:raise found from error
                raise
        if sidekick:
            try:suite=self.sidekick_test_half(job,blob,application,output,sidekick,state)
            except PermissionError:
                if not self.preempted.get(job["job_id"]):
                    self.sidekick_release(sidekick,job,"cancelled");raise
                error=SidekickDeclined("pre-empted by release "+self.preempted.pop(job["job_id"]))
                logs+=self.check_preempted(job,sidekick,error,state)
                suite=rest_here()
            except Exception as error:
                if self.preempted.get(job["job_id"]):
                    logs+=self.check_preempted(job,sidekick,SidekickDeclined("pre-empted by release "+self.preempted.pop(job["job_id"])),state)
                else:
                    step="suite"if state.get("selection")else"compile"
                    final=self.sidekick_note(job,sidekick,error,state,step,failed_step=step);self.sidekick_release(sidekick,job,"fallback")
                    # The compiler's own verdict on the test build (same image, source and command) stands, as in
                    # sidekick_compile_check: this server would compile minutes to the same error (12-30: 826ffd7e).
                    if step=="compile"and Executor.compiler_failure(error):job["sidekick"]["decision"]="failed";raise
                    if final and not self.sidekick_recheck(job,application,output,state):raise
                suite=rest_here()
            else:
                self.sidekick_outcome(sidekick);self.sidekick_release(sidekick,job,"passed")
            logs+=state.pop("logs","")
            # What the sidekick did not finish, or finished with an error (a fallback or pre-emption may have cut it
            # off), runs here: this server's result decides, as for a release's core check.
            # A compile error there is the compiler's own verdict and stands as well (K2): no second compile here.
            done_there=lambda value:value if value and(value[1]is None or Executor.compiler_failure(value[1]))else None
            checks=[done_there(state.get("core"))or self.core_check(job,application,output),
                    done_there(state.get("live"))or self.live_check(job,application,output)]
        else:
            logs+=self.phase(job,"compile_test","engine",application,output,DEV_COMPILE_TEST_ARGV,"engine:rust1.90:compile_test")
            # A check's output folder starts empty (12-20: checks 29620903, 6f44038e failed here with ENOENT).
            (output/"artifacts").mkdir(exist_ok=True)
            manifest=self.retain_test_manifest(output,output/"artifacts")
            selection=self.test_selection(job,blob,application,output,manifest,run_all=True)
            argv,steps=self.sidekick_suite_argv(selection,self.tuning("suite_side_threads",SUITE_SIDE_THREADS))
            running=self.concurrent_phase(job,"test","test",application,output,argv,"engine:rust1.90:test")
            handles=[self.background(lambda:self.core_check(job,application,output),"core-check"),
                     self.background(lambda:self.live_check(job,application,output),"live-check")]
            failure=None
            try:
                try:suite=running.result()
                except Exception as error:
                    if self.no_turn(error):unadmitted=error
                    elif not Executor.suite_test_failure(error)or not steps:raise
                    else:failure=error
            finally:checks=[handle.result()for handle in handles]
            if failure is not None:
                try:suite=self.local_recheck(job,application,output,selection,steps,failure)
                except TimeoutError as again:
                    # The failing tests passed alone; only the steps after them got no turn.
                    if not self.no_turn(again):raise
                    unadmitted=again
        # A real error first: a step that only got no turn (#567) must not hide it.
        errors=sorted((error for _,error in checks if error is not None),key=self.no_turn)
        if unadmitted is not None:errors.append(unadmitted);errors.sort(key=self.no_turn)
        if errors:raise errors[0]
        logs+="".join(check_log for check_log,_ in checks)
        if self.runner.execution_source_digest(source)!=before:raise ValueError("Tests changed captured application inputs")
        counts=Executor.suite_totals(suite)
        if not any(counts):raise ValueError("Suite executed no tests")
        job["suite_counts"]={"passed":counts[0],"failed":counts[1],"ignored":counts[2]}
        return logs+suite+self.affected_line(job["affected_tests"])
    @staticmethod
    def affected_line(affected):
        """The check's own plain sentence on which tests it ran."""
        if affected["scope"]!="affected":return "\nThe full test suite ran: "+affected["reason"]+".\n"
        return ("\nOnly the tests this change can affect ran: %d of %d packages, and every documentation test. The other %d packages' tests "
                "were left for the release, which runs the full suite before anything goes live.\n"
                %(len(affected["packages"]),len(affected["packages"])+len(affected["left_for_release"]),len(affected["left_for_release"])))
    def affected_tests(self,job,application,output):
        """Which packages' tests an unfiltered check=test runs (README "Affected tests"): {"scope":"affected","packages",
        "left_for_release"} or {"scope":"full","reason"}. Packages owning a changed Rust file, packages that can read a
        changed other file, and everything depending on either. Whatever cannot be placed runs the full suite. For
        checks only: a release never sets job["affected_tests"], and affected_rows ignores it on any other job."""
        full=lambda reason:{"scope":"full","reason":reason}
        if job.get("operation")!="check"or job.get("check_task")!="test"or job.get("check_source"):return full("not a check of a task's own change")
        changed=job.get("changed_paths")
        if not changed:return full("the changed files are not known")
        try:packages,readers=self.affected_packages(changed,self.metadata_receipt(output/"dependency-metadata.json"),application)
        except (OSError,ValueError,KeyError,TypeError,AttributeError)as error:return full("the affected packages could not be worked out: "+str(error)[:200])
        run=sorted(name for name,hit in packages.items()if hit);left=sorted(name for name,hit in packages.items()if not hit)
        if not run:return full("no package's tests are tied to the changed files")
        if not left:return full("the change can affect every package")
        return {"scope":"affected","packages":run,"left_for_release":left,**({"file_readers":readers}if readers else{})}
    @staticmethod
    def affected_packages(changed,metadata,application):
        """({package id: affected?}, {changed file: packages that can read it}). ValueError when a file has no provable reach."""
        folder=lambda path:posixpath.relpath(path,"/build").removeprefix(".")
        local={folder(posixpath.dirname(p["manifest_path"])):p for p in metadata["packages"]if p.get("source")is None}
        if ""not in local or any(d.startswith("..")for d in local):raise ValueError("a package outside the application")
        users={d:set()for d in local}
        for d,package in local.items():
            # Normal, development and build dependencies alike; a path crate outside the workspace has users but no tests here.
            for dependency in package["dependencies"]:
                if dependency.get("path"):users.setdefault(folder(dependency["path"]),set()).add(d)
        def reach(start):
            seen=set(start);queue=list(seen)
            while queue:
                for user in users.get(queue.pop(),()):
                    if user not in seen:seen.add(user);queue.append(user)
            return seen
        owner=lambda name:max((d for d in users if not d or name.startswith(d+"/")),key=len)
        text={d:[]for d in users}
        for path in application.rglob("*.rs"):
            name=path.relative_to(application).as_posix()
            if name.startswith(("target/",".git/"))or path.is_symlink():continue
            text[owner(name)].append("\n".join(line for line in path.read_text(errors="replace").split("\n")if not line.lstrip().startswith("//")))
        text={d:"\n".join(parts)for d,parts in text.items()}
        # A package that starts another one's program needs it as it needs a library.
        for d,package in local.items():
            for target in package.get("targets",[]):
                if target.get("kind")==["bin"]and d:users[d]|={u for u,body in text.items()if u!=d and '"'+target["name"]+'"'in body}
        # Folder listings started from the source tree can meet any file without naming it.
        listing=re.compile(r"read_dir\(|walkdir|WalkDir|ignore::|\bglob\(|ls-files|ls-tree")
        lists={d for d in reach({d for d,body in text.items()if listing.search(body)})if "CARGO_MANIFEST_DIR"in text[d]or '"/build'in text[d]}
        hit=set();readers={}
        for path in changed:
            name=path.removeprefix("v3/")
            if name==path or not name or ".."in name.split("/"):raise ValueError(path+" is outside the application")
            if any(name==shared or shared.endswith("/")and name.startswith(shared)for shared in SHARED_BUILD_FILES):raise ValueError(name+" is a shared build file")
            home=owner(name)
            if name.endswith((".rs","/Cargo.toml"))and(home or name.startswith(("src/","tests/")))and name.startswith(("crates/","src/","tests/")):hit.add(home);continue
            # Read at run time or included at compile time: by its own package, by whoever names the file or its top folder.
            top,base=name.split("/")[0],posixpath.basename(name)
            found={d for d,body in text.items()if base in body or any(mark in body for mark in('"'+top+'"','"'+top+"/","/"+top+"/","/"+top+'"'))}|lists
            if home:found.add(home)
            if not found:raise ValueError("nothing shows which tests read "+name)
            readers[name]=sorted(local[d]["name"]for d in found if d in local);hit|=found
        hit=reach(hit)
        tested={d:p for d,p in local.items()if any(t.get("test")for t in p.get("targets",[]))}
        return {p["name"]:d in hit for d,p in tested.items()},readers
    @staticmethod
    def affected_rows(job,rows,metadata):
        """The suite's test executables, without those this check leaves for the release (affected_tests). Everything
        for any other job, and when an executable's package is unknown."""
        affected=(job or{}).get("affected_tests")or{}
        if affected.get("scope")!="affected"or job.get("operation")!="check"or job.get("check_task")!="test":return rows
        names={p.get("id"):p.get("name")for p in metadata.get("packages",[])}
        left=set(affected["left_for_release"])
        return [row for row in rows if names.get(row.get("package_id"))not in left]
    def merge_precheck(self,job,blob,extract,settings,state):
        """Ahead-of-time check of the next merged source (README "Merged releases", setting merge_precheck): on the
        sidekick only, while a build holds this server's slot. The caller has already claimed the sidekick (settings,
        state from sidekick_claim) and this releases it. Dependency step here (as any check), then on the
        sidekick compile_test, the whole suite at the release thread count, the core-features check and the
        live-profile compile check (sidekick_test_half's integrity checks apply). Passing executables enter the
        test-pass ledger. Returns the log on a pass. Raises PrecheckInconclusive when nothing was proven against the source (a false alarm, a disconnect, anything without
        compiler or test-failure evidence), and the failure itself only for a compile error with compiler markers or a
        test failure that also failed when re-run alone here."""
        job["artifact_component"]="engine-check";result="cancelled"
        try:
            root=Path(self.config["state_root"])/"checks"/job["job_id"];source=root/"source";output=root/"output"
            blob=self.runner.execution_application_blob(blob);root.mkdir(parents=True,exist_ok=True);extract(source,blob);output.mkdir(exist_ok=True)
            application=source/"v3"
            # On a cache miss the locked download step runs as for operator checks (fetch_allowed), while this
            # check holds the sidekick; a starting release cancels it through the job's event, and finally frees it.
            log=self.dependencies(job,application,output,prepare=fetch_allowed(job),timeout=600)
            try:
                log+=self.sidekick_test_half(job,blob,application,output,settings,state)
                core_log,core_error=state.get("core")or("",PrecheckInconclusive("core-features check did not finish"))
                if core_error is not None:raise core_error
                log+=core_log
                record=job["sidekick"];remote={"settings":settings,"image":record["image"],"cargo_key":record["cargo_key"]}
                log+=self.phase(job,"compile_test","engine",application,output,LIVE_CHECK_ARGV,
                                "engine:rust1.90:check:live-context-v1",sidekick=remote)
            except (PermissionError,SidekickDeclined,PrecheckInconclusive):raise
            except Exception as error:
                # Another job took the sidekick: no fault of the sidekick, and no verdict on the source.
                if self.preempted.get(job["job_id"]):raise PermissionError("pre-empted by job "+self.preempted[job["job_id"]])from error
                step="suite"if state.get("selection")else"compile"
                final=self.sidekick_note(job,settings,error,state,step,failed_step=step)
                if final:
                    # A test failure counts only when the failing tests also fail re-run alone here.
                    if self.sidekick_recheck(job,application,output,state):raise PrecheckInconclusive("failing tests passed when re-run alone")from error
                    result="fallback";raise
                if any(marker in str(error)for marker in COMPILE_FAILURE_MARKERS):result="fallback";raise
                raise PrecheckInconclusive("ended without failure evidence: "+self.sidekick_reason(error)[:300])from error
            self.record_test_passes(job,state["selection"])
            self.sidekick_outcome(settings);result="passed"
            return log
        finally:
            self.preempted.pop(job["job_id"],None)
            self.sidekick_release(settings,job,result)

    def merge_precheck_here(self,job,blob,extract):
        """merge_precheck on this server while the sidekick is off (scheduler.merge_precheck_here): one release-grade full
        test check of the merged source. Ordinary check admission applies: it waits for memory and a release stops it.
        Raises the failure itself only for a compile error or tests that failed again alone, else PrecheckInconclusive."""
        try:return self.check(job,blob,"test",3000,extract)
        except(PermissionError,PrecheckInconclusive):raise
        except Exception as error:
            if any(marker in str(error)for marker in COMPILE_FAILURE_MARKERS)or(job.get("test_rerun")or{}).get("recheck")=="failed":raise
            raise PrecheckInconclusive("ended without failure evidence: "+self.sidekick_reason(error)[:300])from error

    # --- Compile ahead on the sidekick (scheduler.sidekick.compile_ahead: off | observe | on; README "Compile ahead") ---
    # The release that would start next is compiled optimised on the sidekick, on top of the running build's
    # candidate, by the exact live recipe; its binaries and the dep-info of the units its Cargo messages name are
    # stored under ahead_key. "on": a release adopts them at its release compile only when its own captured source
    # gives the same key (ahead_adopt); everything after the compile (live smoke, artifacts, dep-info proof, Mold/linker
    # proof, metadata) runs unchanged on those files. "observe": the release compiles here exactly as today and the
    # two results are compared afterwards (ahead_observe); nothing is adopted. "off": nothing here runs.
    def ahead_mode(self):
        settings=self.sidekick_settings()or{}
        mode=settings.get("compile_ahead","off")
        return mode if settings.get("enabled")is True and mode in("observe","on")else"off"
    def ahead_on(self):
        return self.ahead_mode()!="off"
    def ahead_argv(self,application):
        """The deployed dev release recipe exactly as _engine runs it (live_recipe, incremental, dev boundaries)."""
        return self.live_recipe(False,True,boundaries=declared_feature(application,DEV_BOUNDARY_FEATURE))
    def ahead_program_sha256(self):
        """The sidekick program this broker ships (its container flags and environment, sidekick.py)."""
        program=self.sidekick_program()
        return hashlib.sha256(program).hexdigest()if program is not None else None
    def ahead_key(self,source_sha256,argv,dependency_key):
        """Binds a stored result to everything that decides the generated code (README "Compile ahead": binding):
        the application source (its Cargo.toml profiles included), the compiler recipe (image id: rustc, target
        triple, Mold), the release mode, the recipe argv (package set, profile, features), the offline dependency key,
        the compile environment (AHEAD_ENVIRONMENT) and the sidekick program that sets it there."""
        return hashlib.sha256(json.dumps([AHEAD_RECIPE,source_sha256,self.compiler_recipe(),"dev",argv,dependency_key,
            AHEAD_ENVIRONMENT,self.ahead_program_sha256()],sort_keys=True).encode()).hexdigest()
    def ahead_store_root(self):
        return Path(self.config["state_root"])/"compile-ahead"
    @staticmethod
    def ahead_dep_info(unit):
        """deps/<unit>.d of a unit file under release/deps (libfoo-HASH.rlib -> foo-HASH.d, an executable as is)."""
        stem=unit
        for suffix in (".rlib",".rmeta",".so",".a"):
            if stem.endswith(suffix):stem=stem[:-len(suffix)].removeprefix("lib");break
        return stem+".d"
    def compile_ahead(self,job,blob,extract,settings,state):
        """Compile the given candidate (the next release on top of the running build) on the sidekick and store the
        result under its key; returns (key, log). The caller has claimed the sidekick; this releases it. A release's
        test half pre-empts it through the usual cancel (raised here as PermissionError, so the caller retries later
        on the sidekick's warm ahead target); anything else is the caller's to record, and the release that starts
        next then simply compiles on the server."""
        job["artifact_component"]="engine-check";job["cargo_incremental"]=True;result="cancelled"
        try:
            status=self.sidekick_json(settings,"status")
            if status.get("version",0)<AHEAD_SIDEKICK_VERSION:raise SidekickDeclined("the sidekick program predates compile ahead")
            if status.get("code_sha256")!=self.ahead_program_sha256():raise SidekickDeclined("the sidekick runs another program than this broker ships")
            root=Path(self.config["state_root"])/"checks"/job["job_id"];source=root/"source";output=root/"output"
            blob=self.runner.execution_application_blob(blob);root.mkdir(parents=True,exist_ok=True);extract(source,blob);output.mkdir(exist_ok=True)
            application=source/"v3";before=self.runner.execution_source_digest(source);compiled=self.runner.execution_compile_digest(source)
            # A new lock file (a release adding a crate, 12-21: 4fedc77e for 7d5dfce4) runs the locked download step
            # here, as the merged precheck does; the release then finds its dependencies already verified.
            try:log=self.dependencies(job,application,output,prepare=fetch_allowed(job),timeout=600)
            except ValueError as error:
                if str(error).startswith(DEPENDENCY_MISS):raise SidekickDeclined("no verified offline dependencies for this source yet")from error
                raise
            argv=self.ahead_argv(application);dependency=job["dependency_cache"]["key"]
            key=self.ahead_key(compiled,argv,dependency)
            remote=dict(self.sidekick_remote(job,application,output,settings),output="ahead")
            started=time.time()
            try:log+=self.phase(job,"compile_release","engine",application,output,ahead_script(argv),"engine:rust1.90:release",AHEAD_COMPILE_SECONDS,sidekick=remote)
            except PermissionError:raise
            except Exception as error:
                if self.preempted.get(job["job_id"]):raise PermissionError("pre-empted by release "+self.preempted[job["job_id"]])from error
                raise
            seconds=round(time.time()-started,3)
            self.ahead_store(job,settings,output,key,compiled,argv,dependency,seconds)
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Compile ahead changed its captured inputs")
            result="passed"
            return key,log+"Compiled ahead on the broker sidekick in %d s; stored for key %s.\n"%(seconds,key[:16])
        finally:
            self.preempted.pop(job["job_id"],None)
            self.sidekick_release(settings,job,result)
    def ahead_store(self,job,settings,output,key,before,argv,dependency,seconds):
        """Fetch the build's binaries and its units' dep-info from the sidekick's ahead target (one tar stream) and
        store them with their sha256 under <state_root>/compile-ahead/<key>/ (written aside, then renamed); keeps
        AHEAD_KEEP results. Measured 12-20: 15 binaries + 600 dep-info files (215 MB) in 9-10 s between the machines."""
        self.sidekick_fetch(settings,job,output,["ahead/ahead-files.txt","ahead/ahead-units.txt"])
        prefix="/output/target/release/"
        files=[line for line in (output/"ahead/ahead-files.txt").read_text().split("\n")if line.startswith(prefix)]
        units=[line for line in (output/"ahead/ahead-units.txt").read_text().split("\n")if line.startswith(prefix+"deps/")]
        binaries=sorted({line[len(prefix):]for line in files if "/"not in line[len(prefix):]and "."not in line[len(prefix):]
            and not line[len(prefix):].startswith("lib")})
        infos=sorted({self.ahead_dep_info(line[len(prefix+"deps/"):])for line in units})
        if not set(BINARIES)<=set(binaries):raise ValueError("Compile ahead built fewer binaries than a release packages")
        names=["ahead/target/release/"+name for name in binaries]+["ahead/target/release/deps/"+name for name in infos]
        for name in names:
            if not re.fullmatch(r"ahead/target/release/(deps/)?[A-Za-z0-9_.+-]+",name):raise ValueError("Compile ahead output name")
        self.sidekick_fetch(settings,job,output,names)
        read=self.ahead_unread_read(settings,job,output,infos)
        if read is not None:
            job.setdefault("compile_ahead",{})["unread_read"]=read
            raise SidekickDeclined("the build read "+read+", which the compile-ahead key leaves out (AHEAD_UNREAD); not stored")
        store=self.ahead_store_root();store.mkdir(mode=0o700,parents=True,exist_ok=True)
        if store.is_symlink():raise ValueError("Compile ahead store symlink")
        temporary=store/(key+".new-"+uuid.uuid4().hex);temporary.mkdir(mode=0o700)
        hashes={}
        for name in names:
            relative=name[len("ahead/target/"):];destination=temporary/relative;destination.parent.mkdir(parents=True,exist_ok=True)
            fetched=output/name
            if fetched.is_symlink()or not fetched.is_file():raise ValueError("Compile ahead output missing: "+relative)
            shutil.move(fetched,destination);hashes[relative]=hashlib.sha256(destination.read_bytes()).hexdigest()
        receipt={"key":key,"job_id":job["job_id"],"source_sha256":before,"argv":argv,"dependency_key":dependency,
            "compiler_recipe":self.compiler_recipe(),"environment":AHEAD_ENVIRONMENT,"sidekick_program_sha256":self.ahead_program_sha256(),
            "files":hashes,"sidekick_seconds":seconds,"created_at":time.time(),
            "base_job":(job.get("compile_ahead")or{}).get("base_job"),"members":(job.get("compile_ahead")or{}).get("members")}
        (temporary/"receipt.json").write_text(json.dumps(receipt,sort_keys=True))
        final=store/key
        if final.exists():shutil.rmtree(final)
        os.replace(temporary,final)
        for old in sorted((p for p in store.iterdir()if p.is_dir()and not p.is_symlink()and p!=final),key=lambda p:p.stat().st_mtime,reverse=True)[AHEAD_KEEP-1:]:
            shutil.rmtree(old,ignore_errors=True)
        job.setdefault("compile_ahead",{}).update(key=key,binaries=len(binaries),dep_info=len(infos),sidekick_seconds=seconds)
    def ahead_unread_read(self,settings,job,output,infos):
        """The first path the ahead build read under an AHEAD_UNREAD entry (or a folder holding one), else None. Every way the
        build reads a file: rustc's dep-info of each unit (include_str!, include_bytes!, modules); each workspace build
        script's cargo:rerun-if-changed paths, or its whole package folder when it names none (Cargo then watches all of it;
        third-party scripts watch their own registry folder); every workspace manifest and target source in Cargo's
        messages. rerun-if-env-changed names no path: the compile environment is AHEAD_ENVIRONMENT, bound into the key.
        The compile container is given only the source mounted at /build and the cargo home; nothing else is copied in."""
        unread=["/build/"+entry.removeprefix("v3/")for entry in AHEAD_UNREAD]
        def under(path):
            path=posixpath.normpath(path);inside=path.rstrip("/")+"/"
            return path if any(path==entry or path.startswith(entry+"/")or entry.startswith(inside)for entry in unread)else None
        self.sidekick_fetch(settings,job,output,["ahead/ahead-messages.json"])
        scripts={}
        for line in (output/"ahead/ahead-messages.json").read_text(errors="replace").split("\n"):
            try:message=json.loads(line)
            except ValueError:continue
            package=str(message.get("package_id")or"")
            if not package.startswith("path+file://"):continue
            folder=package[len("path+file://"):].split("#")[0]
            if message.get("reason")=="compiler-artifact":
                for path in (message.get("manifest_path"),(message.get("target")or{}).get("src_path")):
                    if path and under(path):return under(path)
            elif message.get("reason")=="build-script-executed":
                found=re.fullmatch(r"/output/target/release/build/([A-Za-z0-9_.+-]+)/out",str(message.get("out_dir")or""))
                if found is None:return "build script output "+str(message.get("out_dir"))[:160]
                scripts["ahead/target/release/build/"+found.group(1)+"/output"]=folder
        if scripts:self.sidekick_fetch(settings,job,output,sorted(scripts))
        for name,folder in sorted(scripts.items()):
            lines=(output/name).read_text(errors="replace").split("\n")
            watched=[line.split("=",1)[1]for line in lines if line.startswith(("cargo:rerun-if-changed=","cargo::rerun-if-changed="))]
            for path in watched or[folder]:
                if under(posixpath.join(folder,path)):return under(posixpath.join(folder,path))
        for name in infos:
            text=(output/"ahead/target/release/deps"/name).read_text(errors="replace")
            for token in text.replace("\\\n"," ").split():
                if token.startswith("/")and under(token.rstrip(":")):return under(token.rstrip(":"))
        return None
    def ahead_result(self,job,before,application,legacy_automation,record):
        """(folder, receipt, files) of the stored result for exactly this job's key, every stored hash re-checked;
        None with record["reason"] saying why not."""
        dependency=(job.get("dependency_cache")or{}).get("key");argv=self.ahead_argv(application)
        key=self.ahead_key(before,argv,dependency);folder=self.ahead_store_root()/key;record["key"]=key
        if folder.is_symlink()or not(folder/"receipt.json").is_file():record["reason"]="no_result_for_these_inputs";return None
        receipt=json.loads((folder/"receipt.json").read_text())
        if((receipt.get("key"),receipt.get("source_sha256"),receipt.get("argv"),receipt.get("dependency_key"),receipt.get("compiler_recipe"),
                receipt.get("environment"),receipt.get("sidekick_program_sha256"))
                !=(key,before,argv,dependency,self.compiler_recipe(),AHEAD_ENVIRONMENT,self.ahead_program_sha256())):
            record["reason"]="binding_differs";return None
        files=receipt.get("files")or{}
        needed={"release/"+name for name in BINARIES}|({"release/webagent-automation"}if legacy_automation else set())
        if not needed<=set(files):record["reason"]="binaries_missing";return None
        for relative,sha in files.items():
            if not re.fullmatch(r"release/(deps/[A-Za-z0-9_.+-]+\.d|[A-Za-z0-9_.+-]+)",relative):raise ValueError("Stored compile ahead name")
            path=folder/relative
            if path.is_symlink()or not path.is_file()or hashlib.sha256(path.read_bytes()).hexdigest()!=sha:
                record["reason"]="stored_bytes_changed";return None
        return folder,receipt,files
    def ahead_adopt(self,job,before,application,output,legacy_automation):
        """At a dev release's compile step with compile_ahead "on": the stored result for exactly this job's key,
        copied into output/target/release; returns the log line, or None (record says why) and the release compiles
        here as before. Each file is copied to a temporary name, hash-checked, then renamed into place; if anything
        fails, every file this touched is removed, so Cargo finds those outputs missing and rebuilds them (never a
        truncated or foreign file under a fresh fingerprint). Nothing happens in "observe" or "off" or a stable release."""
        if job.get("release_mode","dev")!="dev"or self.ahead_mode()!="on":return None
        record=job["compile_ahead"]={"decision":"not_used"};touched=[]
        try:
            found=self.ahead_result(job,before,application,legacy_automation,record)
            if found is None:return None
            folder,receipt,files=found
            started=time.time();target=output/"target"
            try:
                for relative,sha in sorted(files.items()):
                    destination=target/relative;destination.parent.mkdir(parents=True,exist_ok=True)
                    if destination.is_symlink():raise ValueError("Compiler target symlink")
                    temporary=destination.with_name(destination.name+".ahead-"+uuid.uuid4().hex[:8]);touched.append(temporary)
                    shutil.copyfile(folder/relative,temporary)
                    if hashlib.sha256(temporary.read_bytes()).hexdigest()!=sha:raise ValueError("Compile ahead copy differs from its hash: "+relative)
                    if not relative.endswith(".d"):temporary.chmod(0o755)
                    touched.append(destination);os.replace(temporary,destination)
            except BaseException:
                for path in touched:path.unlink(missing_ok=True)
                raise
            seconds=round(time.time()-started,3)
            record.update(decision="adopted",reused_from=receipt["job_id"],sidekick_seconds=receipt.get("sidekick_seconds"),
                copy_seconds=seconds,compile_seconds_saved_estimate=receipt.get("sidekick_seconds"))
            with self.job_lock():
                job.setdefault("phase_timings",[]).append({"phase":"compile_release","recipe":"engine:rust1.90:release","seconds":seconds,
                    "outcome":"completed","where":"sidekick (compiled ahead)","started_at":started})
                job["phase_timings"]=job["phase_timings"][-128:]
            return ("Release binaries were compiled ahead on the broker sidekick by job %s (%s s there) on exactly these inputs "
                "(key %s); copied in %s s, server compile skipped.\n"%(receipt["job_id"],receipt.get("sidekick_seconds"),record["key"][:16],seconds))
        except (OSError,ValueError,KeyError,TypeError)as error:
            record.update(decision="not_used",reason="error: "+type(error).__name__+": "+str(error)[:200]);return None
    @staticmethod
    def elf_loaded_sections(path):
        """{section name: (address, size, sha256 or "nobits")} of an ELF64 little-endian file's loaded (SHF_ALLOC)
        sections, the build-id note left out: the code and data a process maps. Raises ValueError on anything else."""
        body=Path(path).read_bytes()
        if body[:4]!=b"\x7fELF"or body[4]!=2 or body[5]!=1:raise ValueError("Not an ELF64 little-endian file")
        shoff=int.from_bytes(body[0x28:0x30],"little");size=int.from_bytes(body[0x3A:0x3C],"little")
        count=int.from_bytes(body[0x3C:0x3E],"little");names=int.from_bytes(body[0x3E:0x40],"little")
        headers=[body[shoff+i*size:shoff+(i+1)*size]for i in range(count)]
        def field(header,at,width):return int.from_bytes(header[at:at+width],"little")
        strings=headers[names];table=body[field(strings,0x18,8):field(strings,0x18,8)+field(strings,0x20,8)]
        sections={}
        for header in headers:
            name=table[field(header,0,4):table.index(b"\0",field(header,0,4))].decode()
            flags,kind,address,offset,length=field(header,8,8),field(header,4,4),field(header,0x10,8),field(header,0x18,8),field(header,0x20,8)
            if not flags&0x2 or name==".note.gnu.build-id":continue
            sections[name]=(address,length,"nobits"if kind==8 else hashlib.sha256(body[offset:offset+length]).hexdigest())
        return sections
    def ahead_observe(self,job,before,application,output,legacy_automation,server_seconds):
        """compile_ahead "observe": after this release's own compile, compare each stored binary with the one compiled
        here: "identical" (same bytes), "expected_difference" (every loaded section identical; only the root's local
        symbol suffixes and the build-id differ, as measured) or "different". Records, never adopts, never fails."""
        if job.get("release_mode","dev")!="dev"or self.ahead_mode()!="observe":return
        record=job["compile_ahead"]={"decision":"not_observed"}
        try:
            found=self.ahead_result(job,before,application,legacy_automation,record)
            if found is None:return
            folder,receipt,files=found;binaries={}
            for relative in sorted(r for r in files if not r.endswith(".d")):
                ours=output/"target"/relative
                if not ours.is_file():continue
                if(folder/relative).read_bytes()==ours.read_bytes():binaries[relative[len("release/"):]]="identical"
                else:
                    same=self.elf_loaded_sections(folder/relative)==self.elf_loaded_sections(ours)
                    binaries[relative[len("release/"):]]="expected_difference"if same else"different"
            record.update(decision="observed",identical=bool(binaries)and"different"not in binaries.values(),binaries=binaries,
                reused_from=receipt["job_id"],sidekick_seconds=receipt.get("sidekick_seconds"),server_seconds=round(server_seconds,3),
                would_have_saved=round(server_seconds,3))
        except Exception as error:  # noqa: BLE001 - observing never changes the release
            record.update(decision="not_observed",reason="error: "+type(error).__name__+": "+str(error)[:200])

    def test_group(self,job,blob,extract):
        """Run one listed opt-in test group repeat times on captured source; deploys and promotes nothing.

        Compiles the group's test binary once, then runs it once per repetition with the per-run
        timeout. Every repetition runs even after a failure; the receipt lists each test of each
        repetition and keeps the failure output. Any failed repetition fails the job."""
        group,repeat,run_timeout=test_group_request(job.get("test_group"),job.get("test_repeat"),job.get("test_run_timeout"))
        job["artifact_component"]="engine-check"
        root=Path(self.config["state_root"])/"checks"/job["job_id"];source=root/"source";output=root/"output"
        blob=self.runner.execution_application_blob(blob);root.mkdir(parents=True,exist_ok=True);extract(source,blob);output.mkdir(exist_ok=True)
        application=source/"v3";before=self.runner.execution_source_digest(source)
        log=self.dependencies(job,application,output,prepare=fetch_allowed(job),timeout=600)
        log+=self.phase(job,"compile_test","engine",application,output,test_group_argv(group,compile_only=True),"engine:rust1.90:compile_test",3600)
        result={"group":group,"repeat":repeat,"run_timeout_seconds":run_timeout,"runs":[],"passed_runs":0,"failed_runs":0}
        job["test_group_result"]=result
        if OPT_IN_TEST_GROUPS[group].get("app_image"):
            for wait in (10,20,0):  # a release may be swapping the container right now
                try:found=self.runner.command(["docker","inspect","--format","{{.Image}}",self.config["api_container"]],timeout=30,private_raw=True).strip();break
                except RuntimeError:
                    if not wait:raise
                    time.sleep(wait)
            if not re.fullmatch(r"sha256:[a-f0-9]{64}",found):raise ValueError("Image of the running app unavailable")
            job["test_app_image"]=found
        event=getattr(getattr(self.runner,"job_context",None),"event",None)
        for number in range(1,repeat+1):
            if event is not None and event.is_set():raise PermissionError("Test group cancelled")
            started=time.monotonic();status="passed"
            try:out=self.phase(job,"test","test",application,output,test_group_argv(group),"engine:rust1.90:test",run_timeout)
            except TimeoutError as error:status="timed_out";out=getattr(error,"log","")or""
            except RuntimeError as error:status="failed";out=str(error).removeprefix("fixed command failed: ")
            report=test_run_report(out)
            # A run that reports no passed test (none ran, or all skipped themselves), or any failed test, proves nothing.
            if status=="passed"and("passed"not in report["tests"].values()or "failed"in report["tests"].values()):status="failed"
            row={"repetition":number,"status":status,"seconds":round(time.monotonic()-started,3),"tests":report["tests"]}
            if status!="passed":
                row["failure_output"]=report["failure_output"]
                # A failed run always names its test or says it cannot (no result line at all: a crash or a cut output).
                if report["names_missing"]or status=="failed"and "failed"not in report["tests"].values():row["names_missing"]=True
            with self.job_lock():
                result["runs"].append(row);result["passed_runs" if status=="passed"else"failed_runs"]+=1
            getattr(self.runner,"resource_progress",lambda _:None)(job)
        if self.runner.execution_source_digest(source)!=before:raise ValueError("Test group changed its captured application inputs")
        summary=test_group_summary(result,job.get("inputs_sha256")or"")
        if result["failed_runs"]:raise RuntimeError(summary)
        return log+summary

    def lint_dependencies(self,job,application,output,timeout):
        """The dependency step of a crate or clippy check; headed for the sidekick it does not wait for this server's
        check compile slot, as in check() (K5)."""
        if self.tests_for_sidekick(job):job["artifact_component"]="check-dependencies:"+job["job_id"]
        try:return self.dependencies(job,application,output,prepare=fetch_allowed(job),timeout=min(timeout,600))
        finally:job["artifact_component"]="engine-check"
    def lint_compile(self,job,application,output,argv,recipe,timeout):
        """A crate or clippy check's compile: on the sidekick's warm build folder when it is free, else here."""
        there=self.sidekick_compile_check(job,application,output,argv,recipe,timeout)if self.tests_for_sidekick(job)else None
        return there if there is not None else self.phase(job,"compile_test","engine",application,output,argv,recipe,timeout)
    def lint(self,job,application,output,task,timeout):
        """Run rustfmt --check or Clippy and report only findings in the task's own changed Rust files;
        crate compiles (with tests) only the packages those files belong to, a fast first check after edits."""
        paths=job.get("lint_paths")or[]
        if not paths:return "No changed Rust files in this task; nothing to "+task+".\n"
        start=time.monotonic();log="";waited=job.get("admission_wait_seconds",0)
        left=lambda:max(1,Executor.budget_left(job,timeout,start,waited))
        if task=="fmt"and job.get("fmt_write"):
            # #180: format each of the task's own changed files from stdin (so rustfmt follows no `mod` into other files)
            # into /output, as the source copy is mounted read only; the broker writes the changed ones into the draft.
            formatted=output/"fmt-write";shutil.rmtree(formatted,ignore_errors=True)
            script='set -e\nfor f; do mkdir -p "/output/fmt-write/$(dirname "$f")"; rustfmt --edition 2021 --emit stdout < "/build/$f" > "/output/fmt-write/$f"; done\n'
            self.phase(job,"fmt","engine",application,output,["sh","-c",script,"fmt-write",*paths],"engine:rust1.90:fmt",left())
            written={}
            for p in paths:
                body=(formatted/p).read_bytes()
                if body and body!=(application/p).read_bytes():written[p]=body.decode()
            job["fmt_written"]=written
            return log+("Formatted "+str(len(written))+" of "+str(len(paths))+" changed Rust files: "+", ".join(sorted(written))
                        if written else"No formatting changes in this task's "+str(len(paths))+" changed Rust files")+".\n"
        if task=="fmt":argv=["rustfmt","--edition","2021","--check",*paths];phase="fmt";recipe="engine:rust1.90:fmt"
        elif task=="crate":
            log=self.lint_dependencies(job,application,output,timeout)
            skipped=[];packages=crate_packages(application,paths,skipped)
            # Crates depend on the engine without a mode, which the app's own package chooses. Named beside them, its
            # default mode is on; alone they would compile an engine with none, which always fails (#1004).
            checked=packages+[ENGINE_PACKAGE]*(ENGINE_PACKAGE not in packages and reaches_package(application,packages,ENGINE_PACKAGE))
            argv=["cargo","check","--locked","--offline","--tests","--message-format=short"]+[part for name in checked for part in ("-p",name)]
            phase="compile_test";recipe="engine:rust1.90:crate"
            # A compile error raises from phase with the compiler's error lines; warnings never fail this check.
            self.lint_compile(job,application,output,argv,recipe,left())
            return (log+"Compiled "+", ".join(packages)+" with tests: no errors."
                    +(" Not compiled (no owning package): "+", ".join(skipped)+"."if skipped else"")
                    +" Run check=test for behaviour and check=check before finishing.\n")
        else:
            log=self.lint_dependencies(job,application,output,timeout)
            # --tests mirrors the release's test compile; --all-targets also checks the plain binary with dev-only features on.
            argv=["cargo","clippy","--locked","--offline","--tests","--message-format=short"];phase="compile_test";recipe="engine:rust1.90:clippy"
        try:out=(self.phase(job,phase,"engine",application,output,argv,recipe,left())if task=="fmt"else self.lint_compile(job,application,output,argv,recipe,left()))
        except RuntimeError as error:
            # rustfmt exits 1 for differences, including in unedited files it reaches through `mod`; anything else is a failure.
            if task!="fmt"or getattr(error,"exit_code",None)!=1:raise
            out=str(error).removeprefix("fixed command failed: ")
            if any(line.startswith("error")for line in out.splitlines()):raise
        prefixes=tuple(("Diff in /build/"+p+":")if task=="fmt"else(p+":")for p in paths)
        mine=[];keep=False
        per_file={}
        for line in out.splitlines():
            if task=="fmt":
                if line.startswith("Diff in "):keep=line.startswith(prefixes)
                if keep:
                    mine.append(line)
                    # Track per-file diff lines so each file's diff is bounded independently.
                    if line.startswith("Diff in "):
                        current_file=line.split(":",1)[0].removeprefix("Diff in /build/")
                    per_file.setdefault(current_file,[]).append(line)
            elif line.startswith(prefixes):mine.append(line)
        # Bound each file's diff independently (per-file limit) rather than one global tail.
        PER_FILE_LIMIT=200
        bounded=[]
        for f in sorted(per_file):
            lines=per_file[f]
            if len(lines)<=PER_FILE_LIMIT:
                bounded.extend(lines)
            else:
                bounded.extend(lines[:PER_FILE_LIMIT])
                bounded.append("(cut: %d more lines not shown for %s)"%(len(lines)-PER_FILE_LIMIT,f))
        if bounded:mine=bounded
        # The instruction goes last: the broker keeps only the tail of a long failure reason.
        # Say when the list was cut, and which files the dropped lines were in, so none is mistaken for clean.
        cut=""
        if len(mine)>400:
            dropped=sorted({line.split(":",1)[0].removeprefix("Diff in /build/")for line in mine[400:]if line.startswith(("Diff in ",)+tuple(paths))})
            cut="\n(cut: "+str(len(mine)-400)+" more lines not shown, in "+", ".join(dropped[:20])+")"
        if mine:raise ValueError(task+" findings in this task's changed Rust files:\n"+"\n".join(mine[:400])+cut+("\nApply these exact changes with file_edit, or run check=fmt with fmt_write true to write them into the draft." if task=="fmt"else""))
        return log+"No "+task+" findings in this task's "+str(len(paths))+" changed Rust files.\n"
    @staticmethod
    def file_sha256(path):
        """One output file's sha256, read back from disk; a link is refused, as artifact_hashes refuses it."""
        if path.is_symlink():raise ValueError("Artifact symlink")
        with path.open("rb")as stream:return hashlib.file_digest(stream,"sha256").hexdigest()
    @staticmethod
    def artifact_hashes(folder,tests=True):
        """Bind every packaged output, including descriptors and offline registry, to its exact bytes. About 1.4 GB in
        15,000 files, read several times per release, so HASH_THREADS files are read at once. tests=False leaves out what
        the test build adds, which may still be arriving while a fast release's images are made."""
        if folder.is_symlink():raise ValueError("Artifact symlink")
        files=[]
        for path in sorted(folder.rglob("*")):
            if not tests and path.relative_to(folder).parts[0]in("tests","test-support","test-manifest.json"):continue
            if path.is_symlink():raise ValueError("Artifact symlink")
            if path.is_file():files.append(path)
        def digest(path):
            with path.open("rb")as stream:return hashlib.file_digest(stream,"sha256").hexdigest()
        with concurrent.futures.ThreadPoolExecutor(HASH_THREADS)as pool:
            return dict(zip([path.relative_to(folder).as_posix()for path in files],pool.map(digest,files)))
    @staticmethod
    def rust_inputs(files):
        """Detect all core Rust/Cargo source changes and added files, independent of old compiler dependencies."""
        return {name:hashlib.sha256(body).hexdigest()for name,(_,body)in files.items()
            if name in {"v3/Cargo.toml","v3/Cargo.lock","v3/build.rs"}or(name.startswith("v3/crates/")or name.startswith("v3/src/")and(name.endswith(".rs")or name.startswith("v3/src/plugin_packages/"))or name.startswith("v3/abilities/Core/mcp/service/")or name.startswith("v3/abilities/")and name.endswith(".rs"))}
    def cached_engine(self,blob,output,mode="dev",deadline=None):
        """Reuse only artifacts whose pinned recipe, release mode and complete compiled inputs still match the candidate.
        `deadline` (monotonic) bounds the wait for the lock and the copy; past it the answer is None or TimeoutError."""
        cache=Path(self.config["state_root"])/"engine-artifacts";cache.mkdir(mode=0o700,exist_ok=True)
        files=self.runner.execution_entries(blob);rust=self.rust_inputs(files)
        with self.target_lock(deadline):return self._cached_engine(cache,files,rust,output,mode,deadline)
    def _cached_engine(self,cache,files,rust,output,mode,deadline=None):
        for path in sorted(cache.glob("*.json"),key=lambda p:p.stat().st_mtime,reverse=True)[:64]:
            if path.is_symlink():raise ValueError("Engine cache receipt symlink")
            value=json.loads(path.read_text())
            if value["recipe"]!=self.compiler_recipe() or value["rust_inputs"]!=rust or value.get("release_mode","dev")!=mode:continue
            if any(name not in files or hashlib.sha256(files[name][1]).hexdigest()!=sha for name,sha in value["compiled_inputs"].items()):continue
            if not re.fullmatch(r"[a-f0-9-]{36}",value["job_id"]):raise ValueError("Engine cache job identity invalid")
            source=Path(self.config["state_root"])/"execution"/value["job_id"]/"output/artifacts"
            # Removed (not altered) output is simply unavailable; any other difference still fails closed.
            if not source.exists()and not source.is_symlink():continue
            # Output retained under an older inventory rule (e.g. before a service joined
            # SERVICE_SOURCES) cannot replay its tests: compile fresh instead of failing.
            destination=output/"artifacts";taken=self.take_kept_output(source,destination,value["artifacts"],
                **({}if deadline is None else{"seconds":max(1,deadline-time.monotonic())}))
            if taken=="unusable":continue
            if taken!="copied":return None
            return destination,value
        return None
    KEPT_OUTPUT_SECONDS=600
    def kept_output_argv(self):return [sys.executable,"-I","-B",str(Path(__file__).resolve()),"take-kept-output"]
    def take_kept_output(self,source,destination,expected,seconds=None):
        """check_and_copy_kept_output in its own process: "copied", "unusable" (its test manifest is not valid today)
        or "failed". In a broker thread the 14,000 small files waited for every other thread's turn (12-21 f9e5d11a:
        41 s, 4 s alone). A mismatch raises as before. A helper that fails, is killed or runs out of time proved
        nothing: its partial copy is deleted and the release compiles itself."""
        try:
            done=subprocess.run(self.kept_output_argv(),input=json.dumps({"source":str(source),"destination":str(destination),"artifacts":expected}),
                capture_output=True,text=True,timeout=seconds or self.KEPT_OUTPUT_SECONDS)
            answer=json.loads(done.stdout)if done.returncode==0 else{}
            if not isinstance(answer,dict):answer={}
            reason="exit "+str(done.returncode)+": "+done.stderr.strip()[-300:]
        except (OSError,ValueError,subprocess.SubprocessError)as error:answer={};reason=type(error).__name__
        if isinstance(answer.get("refused"),str):raise ValueError(answer["refused"])
        if answer.get("result")=="copied"and destination.is_dir():return "copied"
        if answer.get("result")=="unusable":return "unusable"
        print("kept build output not reused, the helper process failed: "+reason,file=sys.stderr,flush=True)
        if destination.exists():shutil.rmtree(destination)
        return "failed"
    def check_and_copy_kept_output(self,source,destination,expected):
        """Every kept file must still have its recorded bytes and the test manifest must be valid; then copy."""
        if self.artifact_hashes(source)!=expected:raise ValueError("Cached compiler output changed")
        try:self.test_manifest(source)
        except ValueError:return "unusable"
        shutil.copytree(source,destination);return "copied"
    @staticmethod
    def replay_argv(binary,*args):
        """Run a retained test binary the way `cargo test` does: proc-macro crates' tests link
        the toolchain's libstd dynamically; under rustup it lives in the target libdir, not sysroot/lib."""
        return ["sh","-c",'LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" exec "$0" "$@"',binary,*args]
    @staticmethod
    def package_replay_argv(directory,binaries):
        """Run one package's test executables in sequence the way `cargo test -p` does: from the
        package directory, with the toolchain libdir for proc-macro tests; the first failure stops."""
        return ["sh","-c",'set -e\ncd "$0"\nexport LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"\nfor binary in "$@"; do "$binary" --test-threads=1; done',directory,*binaries]
    @staticmethod
    def focused_package_binaries(item,metadata,manifest):
        """(package directory, retained executables) of a focused package's workspace-built tests, or
        None when Cargo metadata or the retained manifest cannot name them (then `cargo test -p` runs)."""
        found=[p for p in metadata.get("packages",[])if p.get("name")==item["package"]and p.get("source")is None]
        if len(found)!=1 or not isinstance(manifest,dict):return None
        directory=posixpath.dirname(found[0].get("manifest_path",""))
        if not directory.startswith("/build")or ".."in directory.split("/"):return None
        rows=[row for row in manifest.get("tests",[])if row.get("package_id")==found[0].get("id")]
        if not rows or any(not re.fullmatch(r"tests/[a-z0-9_]+-[a-f0-9]{16}",row.get("file",""))for row in rows):return None
        return directory,["/output/artifacts/"+row["file"]for row in sorted(rows,key=lambda row:row["file"])]
    @staticmethod
    def local_dependency(name):
        """Normalize actual Cargo dep-info paths while rejecting escaped local inputs."""
        if name.startswith("/build/"):name=name[len("/build/"):]
        elif name.startswith("/"):return None
        name=posixpath.normpath(name)
        if name in {"",".",".."}or name.startswith("../"):raise ValueError("Compiler dependency escapes source")
        return "v3/"+name
    @staticmethod
    def compiler_dependencies(target,units=None):
        """Read Cargo make-style dependencies, excluding its environment/comment metadata.
        units (warm_units) limits the read to those dep-info files; None reads every one, as before."""
        dependencies=set()
        for profile in PROFILE_FOLDERS:
            for path in(target/profile/"deps").glob("*.d"):
                if units is not None and path not in units:continue
                for line in path.read_text().replace(chr(92)+chr(10)," ").splitlines():
                    if not line.lstrip().startswith("#")and ":"in line:
                        dependencies.update(shlex.split(line.split(":",1)[1]))
        return dependencies
    @staticmethod
    def smoke_recipe(mode,linked=None,profile="release"):
        """Write only fixed mode-proof artifacts; structured JSON never enters public log scrubbing."""
        if mode=="linked"and linked=="/output/target/debug/webagent-v3":return ["sh","-c","set -e\ntest ! -L /output/stable/linked-smoke-result.json\n/output/target/debug/webagent-v3 --context-smoke > /output/stable/linked-smoke-result.json"]
        # The root test binary writes the proof through its ignored hook; a filter that
        # matches nothing writes no file, which the caller detects.
        if mode=="linked"and linked is not None and re.fullmatch(r"/output/artifacts/tests/webagent_v3-[a-f0-9]{16}",linked):return ["sh","-c","set -e\ntest ! -L /output/stable/linked-smoke-result.json\nrm -f /output/stable/linked-smoke-result.json\nWEBAGENT_CONTEXT_SMOKE_OUT=/output/stable/linked-smoke-result.json "+linked+" engine_components::smoke_probe::context_smoke_to_file --exact --ignored --test-threads=1"]
        if mode=="live"and profile in {"release","stable","light"}:return ["sh","-c","set -e\ntest ! -L /output/stable/live-smoke-result.json\n/output/target/"+profile+"/webagent-v3 --context-smoke > /output/stable/live-smoke-result.json"]
        raise ValueError("Fixed context smoke mode required")
    @staticmethod
    def smoke_artifact(path):
        """Read a bounded single-link regular proof file without redacting its typed JSON values."""
        try:fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        except OSError:raise ValueError("Context smoke artifact identity invalid")from None
        with os.fdopen(fd,"rb")as stream:
            info=os.fstat(stream.fileno())
            if not stat.S_ISREG(info.st_mode)or info.st_nlink!=1 or info.st_size>65536:raise ValueError("Context smoke artifact identity or bound invalid")
            body=stream.read(65537)
            if len(body)>65536:raise ValueError("Context smoke artifact exceeds bound")
            return body.decode("utf-8")
    def persist_phase_log(self,job,logs):
        """Retain already-scrubbed successful phase output before later recipe validation can fail."""
        with self.job_lock():job["log"]=(job.get("log","")+logs).encode("utf-8")[-1024*1024:].decode("utf-8","ignore")
        getattr(self.runner,"resource_progress",lambda _:None)(job)

    @staticmethod
    def smoke_result(text,mode):
        """Validate every registered pure component's two optimized deterministic cases."""
        if len(text)>65536:raise ValueError("Context smoke result exceeds bound")
        value=json.loads(text)
        if not isinstance(value,dict)or value.get("mode")!=mode or value.get("equivalence")is not True or type(value.get("interface_version"))is not int or value["interface_version"]not in (1,2):raise ValueError("Optimized context smoke failed")
        if value["interface_version"]==1 and any(key in value for key in SMOKE_CASE_KEYS[3:]):raise ValueError("Legacy smoke cannot attest newer component proofs")
        for key in SMOKE_CASE_KEYS[:3]if value["interface_version"]==1 else SMOKE_CASE_KEYS:
            if not isinstance(value.get(key),list)or len(value[key])!=2:raise ValueError("Optimized component smoke failed")
        if mode=="linked"and value.get("service_started")is not False:raise ValueError("Linked smoke started external service")
        if mode=="live"and(value.get("service_reused")is not True or value.get("service_drained")is not True):raise ValueError("Live smoke lifecycle failed")
        return value
    @staticmethod
    def linked_smoke(text):
        """Require optimized linked context/planner equivalence before retaining the stable executable."""
        return Executor.smoke_result(text,"linked")
    @staticmethod
    def live_smoke(text,linked):
        """Require actual host service reuse/drain and exact prepared-result equivalence across modes."""
        value=Executor.smoke_result(text,"live")
        if value["interface_version"]!=linked["interface_version"]or any(value[key]!=linked[key]for key in (SMOKE_CASE_KEYS[:3]if value["interface_version"]==1 else SMOKE_CASE_KEYS)):raise ValueError("Optimized linked/live results differ")
        return value
    @staticmethod
    def linked_recipe():
        """Share optimized dependency objects while keeping the linked executable as a frozen artifact."""
        return ["cargo","build","--release","--locked","--offline","--bin","webagent-v3"]
    @staticmethod
    def live_recipe(stable=False,incremental=False,boundaries=False,light=False):
        """The deployed release build; a stable release also links ability crates (STABLE_FEATURE) under the stable profile.

        An incremental dev build keeps the root's incremental state instead of cleaning it; Cargo's
        fingerprints (with restored source mtimes) still decide what rebuilds."""
        # boundaries (DEV_BOUNDARY_FEATURE) applies to dev only: a stable release never passes it.
        features="webagent-v3/live-context"+(",webagent-v3/"+STABLE_FEATURE if stable else ",webagent-v3/"+DEV_BOUNDARY_FEATURE if boundaries else "");profile="--profile stable"if stable else shlex.join(LIGHT_PROFILE_ARGS)if light else"--release"  # dev keeps its exact recipe (snapshot keys bind it)
        clean=""if incremental and not stable else"cargo clean "+profile+" --package webagent-v3 --locked --offline\n"
        return ["sh","-c","set -e\n"+clean+"cargo build --workspace "+profile+" --locked --offline --no-default-features --features "+features]
    def linked_dependencies(self,metadata,target,files):
        """Attest linked implementation inputs separately from the deployed live dependency closure."""
        captured={}
        for name in self.core_dependencies(metadata,target):
            relative=self.local_dependency(name)
            if relative is None:continue
            if relative not in files:raise ValueError("Linked compiler input absent from captured source")
            captured[relative]=hashlib.sha256(files[relative][1]).hexdigest()
        if "v3/crates/context-assembly/src/lib.rs"not in captured:raise ValueError("Linked implementation dependency attestation missing")
        return captured

    @staticmethod
    def metadata_receipt(path):
        """Read bounded compiler metadata from its output artifact rather than truncated public logs."""
        if path.is_symlink()or not path.is_file()or path.stat().st_nlink!=1 or path.stat().st_size>16*1024*1024:raise ValueError("Compiler metadata artifact identity")
        return json.loads(path.read_bytes())

    @staticmethod
    def core_dependencies(metadata,target,profile="release",units=None):
        """Attest only the live root's resolved local dependency closure, excluding service-only crates.
        units (warm_units) limits the read to those dep-info files; None reads every one, as before."""
        packages={p["id"]:p for p in metadata["packages"]};nodes={n["id"]:n for n in metadata["resolve"]["nodes"]}
        roots=[p["id"]for p in metadata["packages"]if p["name"]=="webagent-v3"]
        if len(roots)!=1:raise ValueError("Main package metadata missing")
        pending=roots[:];seen=set();dependencies=set()
        while pending:
            identity=pending.pop()
            if identity in seen:continue
            seen.add(identity);package=packages[identity]
            pending.extend(d["pkg"]for d in nodes[identity].get("deps",[])if any(k["kind"]in (None,"normal","build")for k in d.get("dep_kinds",[])))
            if package.get("source")is not None:continue
            for item in package["targets"]:
                if not any(kind in {"bin","lib","rlib","proc-macro"}for kind in item["kind"]):continue
                for path in(target/profile/"deps").glob(item["name"].replace("-","_")+"-*.d"):
                    if units is not None and path not in units:continue
                    for line in path.read_text().replace(chr(92)+chr(10)," ").splitlines():
                        if not line.lstrip().startswith("#")and ":"in line:dependencies.update(shlex.split(line.split(":",1)[1]))
        if not any(name in {"src/main.rs","/build/src/main.rs"}for name in dependencies):raise ValueError("Live root dependency attestation missing")
        return dependencies

    @staticmethod
    def incremental_path(relative):
        """A target-relative path inside a profile's rustc incremental state (target/<profile>/incremental)."""
        parts=relative.split("/");return len(parts)>2 and parts[1]=="incremental"
    @staticmethod
    def present_lstat(path):
        """lstat of path, or None when it vanished after it was listed: a compiler still running in a target deletes its
        temporary files (*.rcgu.o) at any time (#614). Only for sizes, times and lookups over live compiler output; any
        other error still raises, and walks that verify inputs, artifacts or copies stay strict."""
        try:return Path(path).lstat()
        except FileNotFoundError:return None
    @staticmethod
    def newest_mtime_ns(target):
        """Newest mtime_ns of the regular files under target (0 when none); files that vanish mid-walk are skipped."""
        return max((info.st_mtime_ns for p in target.rglob("*")if p.is_file()and not p.is_symlink()and(info:=Executor.present_lstat(p))is not None),default=0)
    @staticmethod
    def live_size(paths,test=lambda p:True):
        """Total lstat size of paths passing test; a file that vanished mid-walk counts 0."""
        return sum(info.st_size for p in paths if test(p)and(info:=Executor.present_lstat(p))is not None)
    @staticmethod
    def inode_map(deps,temporaries_only=False):
        """{(dev, ino): path} of the non-.d regular files in deps; a file that vanished mid-walk is skipped. With
        temporaries_only only a compiler temporary (*.rcgu.o, *.tmp, rustc temp names) may vanish; any other raises."""
        value={}
        if not deps.is_dir():return value
        for p in deps.iterdir():
            if p.suffix==".d"or not p.is_file()or p.is_symlink():continue
            info=Executor.present_lstat(p)
            if info is None and temporaries_only and not re.search(r"\.rcgu\.o$|\.tmp$|^(?:rmeta|rustc)[A-Za-z0-9]{6}$",p.name):
                raise FileNotFoundError(2,"Compiler output vanished",str(p))
            if info is not None:value[(info.st_dev,info.st_ino)]=p
        return value
    @staticmethod
    def restore_mtimes(source,previous,target):
        """Give files byte-identical to the previous execution its mtime; make every other file newer than all seeded objects.

        Cargo decides path-crate freshness by comparing dep-info sources with the unit's recorded
        output time, so an unchanged file must look as old as when the seeded objects were built and
        a changed or new file must look strictly newer than any of them. Returns (restored, newer)."""
        newest=Executor.newest_mtime_ns(target)
        restored=newer=0
        for path in source.rglob("*"):
            if path.is_symlink()or not path.is_file():continue
            old=previous/path.relative_to(source);info=path.stat()
            if not old.is_symlink()and old.is_file()and old.stat().st_size==info.st_size and old.read_bytes()==path.read_bytes():
                mtime=old.stat().st_mtime_ns;os.utime(path,ns=(mtime,mtime),follow_symlinks=False);restored+=1
            else:
                newer+=1
                if info.st_mtime_ns<=newest:os.utime(path,ns=(newest+10**9,newest+10**9),follow_symlinks=False)
        return restored,newer
    def target_lock(self,deadline=None):
        """Serialize seeding copies with target pruning so a copy never reads a target being deleted."""
        lock=getattr(self.runner,"plugin_build_lock",None)
        if lock is None:return contextlib.nullcontext()
        return lock("execution-targets")if deadline is None else lock("execution-targets",max(0,deadline-time.monotonic()))
    def seed_cargo_cache(self,job,blob,output):
        """Seed under the execution-target lock (see _seed_cargo_cache)."""
        with self.target_lock():return self._seed_cargo_cache(job,blob,output)
    def seedable_execution(self,name,execution):
        """Whether seed_cargo_cache could take this execution's target: its source still holds the bytes of its
        captured candidate (a publication rebase rewrites candidate.tar; such a target never seeds)."""
        captured=Path(self.config["state_root"])/name/"candidate.tar"
        try:
            if captured.is_symlink()or not captured.is_file()or(execution/"source").is_symlink():return False
            blob=self.runner.execution_application_blob(captured.read_bytes())
            return self.runner.execution_source_digest(execution/"source")==self.runner.execution_source_digest_blob(blob)
        except (OSError,ValueError):return False
    def prune_execution_targets(self,job):
        """Delete execution output that no future build can select; keep everything else.

        Protected entirely: this job, the pinned recovery job and every execution whose receipt is
        missing or not terminal (completed/failed/cancelled). Of the rest:
        - output/target survives only for the newest completed execution per (current compiler recipe,
          release mode, dependency_binding), and, when that one cannot seed (seedable_execution), also for the
          newest one that can, the one seed_cargo_cache then selects;
        - output/artifacts and verified.json survive only when referenced by an engine-artifacts receipt
          cached_engine can still select (current recipe, among the newest 64 valid receipts, artifacts
          present), by a packaging-resume or legacy-image proof of a protected job, or for a failed
          pre-activation build_deploy newer than the newest completed job (packaging-only retry);
        - unselectable receipts are deleted before their artifacts, so cached_engine never sees one dangling;
        - output/cargo, previous-cargo-* and workspace-target are never read after a job ends.
        Symlinks are refused, never followed; the seed lock is held; failures are recorded, never fatal.
        It runs beside the rest of the release, so the job gets the finished record only."""
        state=Path(self.config["state_root"]);folder=state/"execution";cache=state/"engine-artifacts";recipe=self.compiler_recipe()
        record={"removed":[],"bytes":0,"artifacts_removed":[],"receipts_removed":0,"scratch_bytes":0,"refused":[]}
        def size(path):return self.live_size(path.rglob("*"),lambda p:p.is_file()or p.is_symlink())if path.is_dir()else path.lstat().st_size
        def remove(path):
            freed=size(path);shutil.rmtree(path)if path.is_dir()else path.unlink();return freed
        try:
            if folder.is_symlink()or not folder.is_dir()or cache.is_symlink():raise ValueError("Execution folder unavailable")
            with self.target_lock():
                states={}
                for execution in folder.iterdir():
                    name=execution.name;receipt=state/(name+".json")
                    if not re.fullmatch(r"[a-f0-9-]{36}",name):continue
                    if execution.is_symlink()or receipt.is_symlink()or any((execution/p).is_symlink()for p in ("output","output/target","output/artifacts","verified.json")):
                        record["refused"].append(name);continue
                    try:value=json.loads(receipt.read_text())if receipt.is_file()else{}
                    except ValueError:value={}
                    states[name]=(execution,value if value.get("job_id")==name else{})
                protected={name for name,(_,value)in states.items()if value.get("status")not in {"completed","failed","cancelled"}}|{job["job_id"],PINNED_EXECUTION}
                completed=[execution.lstat().st_mtime for execution,value in states.values()if value.get("status")=="completed"]
                newest_completed=max(completed,default=float("inf"))
                keep_artifacts=set(protected)
                for name,(execution,value)in states.items():
                    if value.get("status")=="failed"and value.get("operation")=="build_deploy"and not value.get("effects_started")and value.get("compiler_checkpoint")and execution.lstat().st_mtime>newest_completed:keep_artifacts.add(name)
                for name in list(keep_artifacts):
                    value=states.get(name,(None,{}))[1]
                    for proof in (value.get("packaging_resume")or{},value.get("legacy_image_proof")or{}):
                        if isinstance(proof.get("source_job_id"),str):keep_artifacts.add(proof["source_job_id"])
                valid=[];stale=[]
                for path in (sorted(cache.glob("*.json"),key=lambda p:p.lstat().st_mtime,reverse=True)if cache.is_dir()else[]):
                    if path.is_symlink():record["refused"].append(path.name);continue
                    try:value=json.loads(path.read_text())
                    except ValueError:value={}
                    owner=value.get("job_id")
                    usable=value.get("recipe")==recipe and isinstance(owner,str)and owner in states and(folder/owner/"output/artifacts").is_dir()
                    (valid if usable else stale).append((path,owner))
                stale+=valid[64:]
                keep_artifacts|={owner for _,owner in valid[:64]}
                for path,_ in stale:path.unlink();record["receipts_removed"]+=1
                newest={};seedable={};kept=set()
                for name,(execution,value)in sorted(states.items(),key=lambda item:item[1][0].lstat().st_mtime,reverse=True):
                    if name in protected:continue
                    output=execution/"output"
                    if value.get("status")=="completed"and value.get("compiler_recipe")==recipe and(output/"target").is_dir():
                        try:key=json.dumps([value.get("release_mode","dev"),self.dependency_binding(execution/"source/v3")],sort_keys=True)
                        except (OSError,ValueError):key=None
                        if key is not None and key not in newest:newest[key]=name;kept.add(name)
                        # Also keep the newest target that can still seed: a release rebased at publication rewrites
                        # its candidate.tar, so seed_cargo_cache refuses it (source differs), and keeping only it
                        # deleted the last seedable target (12-20: aba506b0 and 8dda906c started cold).
                        if key is not None and not seedable.get(key)and(name==newest[key]or name not in kept):
                            if self.seedable_execution(name,execution):seedable[key]=name;kept.add(name)
                    if (output/"target").is_dir()and name not in kept:
                        freed=remove(output/"target");record["removed"].append({"job_id":name,"bytes":freed});record["bytes"]+=freed
                    if name not in keep_artifacts and((output/"artifacts").is_dir()or(execution/"verified.json").is_file()):
                        freed=sum(remove(path)for path in (output/"artifacts",execution/"verified.json")if path.exists())
                        record["artifacts_removed"].append({"job_id":name,"bytes":freed});record["bytes"]+=freed
                    for path in [output/"cargo",output/"workspace-target",*output.glob("previous-cargo-*")]if output.is_dir()else[]:
                        if path.is_symlink():record["refused"].append(name);continue
                        if path.exists():freed=remove(path);record["scratch_bytes"]+=freed;record["bytes"]+=freed
                record["kept_seeds"]=sorted(kept);record["kept_artifacts"]=sorted(keep_artifacts&set(states))
        except (OSError,ValueError)as error:
            record["error"]=type(error).__name__+": "+str(error)[:300]
        with self.job_lock():job["execution_target_prune"]=record
        getattr(self.runner,"resource_progress",lambda _:None)(job)
        return record
    @staticmethod
    def compiled_inputs_sha256(execution):
        """The hash of the application inputs an execution compiled: output/compiled-inputs.json (written by _engine
        before compiling, never pruned), else verified.json (written after its tests passed); None when neither."""
        for path,key in ((execution/"output/compiled-inputs.json","inputs_sha256"),(execution/"verified.json","inputs_sha256")):
            try:
                if path.is_file()and not path.is_symlink():
                    value=json.loads(path.read_text()).get(key)
                    if isinstance(value,str)and re.fullmatch(r"[a-f0-9]{64}",value):return value
            except (OSError,ValueError):pass
        return None
    def _seed_cargo_cache(self,job,blob,output):
        """Seed the private target from the newest compatible previous execution; Cargo fingerprints decide what rebuilds.

        Identical Rust inputs keep the old rule (every compiled local input equal). A Rust change seeds only
        from a completed execution with the same compiler recipe, release mode and locked manifests and no
        deleted Rust input, so every unit keeps its name and no orphaned dep-info can reach attestation.
        Unchanged files then take the previous mtimes and changed or new files are newer than every seeded
        object, so only changed crates and their dependents rebuild. Seeding only supplies starting objects:
        every compile, test and smoke still runs on the captured inputs. Downloads come from dependencies()."""
        files=self.runner.execution_entries(blob);folder=Path(self.config["state_root"])/"execution"
        if folder.is_symlink():raise ValueError("Compiler cache directory replaced")
        source=output.parent/"source";rust=self.rust_inputs(files);mode=job.get("release_mode","dev");binding=None;third=None;changed=None
        # Every candidate skipped gets a content-free reason (recording only: it never changes the choice).
        rejections=[]
        def skip(reason):
            rejections.append({"job_id":previous.name,"reason":reason})
            job["cargo_cache_rejections"]=rejections[:65]  # 64 candidates at most, plus insufficient_disk
        def miss(reason):
            job["cargo_cache_seed"]={"decision":"miss","reason":reason,"candidates_skipped":len(rejections)};return False
        for previous in sorted(folder.iterdir(),key=lambda p:p.stat().st_mtime,reverse=True)[:64]:
            if previous.name==job["job_id"]or not re.fullmatch(r"[a-f0-9-]{36}",previous.name):continue
            receipt=Path(self.config["state_root"])/(previous.name+".json")
            captured=Path(self.config["state_root"])/previous.name/"candidate.tar"
            if any(path.is_symlink()for path in (previous,receipt,captured,previous/"source",previous/"output",previous/"output/cargo",previous/"output/target",
                    previous/"output/compiled-inputs.json",previous/"verified.json")):
                raise ValueError("Compiler cache symlink")
            # What that execution compiled: the hash its engine recorded (compiled-inputs.json, else verified.json),
            # checked against its own source folder. candidate.tar is only the fallback: a publication rebase onto
            # releases that landed meanwhile rewrites it (12-21: every release from 05:54 refused, seeds 80 inputs
            # apart) and the job folder holding it is pruned after two hours.
            recorded=self.compiled_inputs_sha256(previous)
            if not receipt.is_file()or(recorded is None and not captured.is_file()):skip("no_receipt_or_captured_candidate");continue
            state=json.loads(receipt.read_text())
            if state["job_id"]!=previous.name:skip("receipt_names_other_job");continue
            if state["status"]not in {"failed","completed"}:skip("status_"+("not_terminal"if state["status"]in {"queued","running"}else"cancelled_or_other"));continue
            if state.get("compiler_recipe")!=self.compiler_recipe():skip("compiler_recipe_differs");continue
            if state.get("release_mode","dev")!=mode:skip("release_mode_differs");continue
            # The job's own receipt proves its compile and suite finished; the in-memory resource
            # ledger keeps only the last 64 finished phases, which one full build already exceeds.
            success={p.get("phase")for p in state.get("phase_timings")or[]if p.get("outcome")=="completed"
                and p.get("recipe")in {"engine:rust1.90:compile_test","engine:rust1.90:test","engine:rust1.90:release"}}
            if not {"compile_test","test","compile_release"}<=success:skip("compile_test_suite_or_release_not_completed");continue
            # A build from before a layout change (such as abilities leaving plugins/) fails today's
            # allowlist; it simply cannot seed this compile.
            try:
                if recorded is not None:
                    old_blob=self.runner.execution_source_blob(previous/"source")
                    if self.runner.execution_source_digest_blob(old_blob)!=recorded:skip("previous_execution_source_differs_from_compiled_inputs");continue
                else:old_blob=self.runner.execution_application_blob(captured.read_bytes())
                old=self.runner.execution_entries(old_blob)
            except ValueError:skip("captured_candidate_unreadable");continue
            old_rust=self.rust_inputs(old)
            def ineligible():
                """None when this candidate may seed with changed inputs; otherwise why not."""
                nonlocal binding,third
                if changed:return "newer_changed_input_candidate_kept"
                if state["status"]!="completed":return "failed_job_needs_identical_inputs"
                if binding is None:binding=self.dependency_binding(source/"v3")
                if set(old_rust)<=set(rust)and self.dependency_binding(previous/"source/v3")==binding:return None
                # A member-only change (files moved or deleted, a crate added, its lock entries) keeps third-party unit
                # names; drop_stale_units removes local units whose sources are gone after the copy.
                try:
                    if third is None:third=self.third_party_binding(source/"v3")
                    return None if self.third_party_binding(previous/"source/v3")==third else "third_party_dependencies_differ"
                except (OSError,ValueError,KeyError,TypeError):return "third_party_binding_unreadable"
            identical=old_rust==rust
            if not identical and (reason:=ineligible()):skip(reason);continue
            if recorded is None and self.runner.execution_source_digest(previous/"source")!=self.runner.execution_source_digest_blob(old_blob):
                # A final UI rebase can differ from the original compiler snapshot; never seed mismatching bytes.
                skip("previous_execution_source_differs_from_candidate")
                continue
            target=previous/"output/target"
            if not target.is_dir():skip("target_pruned");continue
            local={self.local_dependency(name)for name in self.compiler_dependencies(target)}-{None}
            if "v3/src/main.rs"not in local:skip("target_lacks_root_dep_info");continue
            if identical and any(name not in old or name not in files or old[name]!=files[name]for name in local):
                # A changed non-Rust compiled input (embedded JSON) seeds only as a changed-input candidate.
                if (reason:=ineligible()):skip("compiled_non_rust_input_changed:"+reason);continue
                identical=False
            if identical:break
            # Remember the newest changed-input candidate; an older identical one is still preferred.
            changed=(previous,old_rust)
        else:
            if changed is None:return miss("no_compatible_execution")
            previous,old_rust=changed;identical=False
        target=previous/"output/target"
        # Incremental folders of older unit identities are never read again: deleted from the kept target (held under
        # the execution-targets lock) before anything is measured or copied (stale_incremental).
        owner=json.loads((Path(self.config["state_root"])/(previous.name+".json")).read_text())
        dropped=self.stale_incremental(target,owner.get("started_at"),self.host_crates(previous/"output/dependency-metadata.json"))
        dropped_bytes=0
        for folder in dropped:
            dropped_bytes+=self.live_size(folder.rglob("*"),Path.is_file);shutil.rmtree(folder)
        size=incremental=0
        for path in target.rglob("*"):
            info=self.present_lstat(path)if path.is_file()else None
            if info is not None:
                size+=info.st_size
                if self.incremental_path(path.relative_to(target).as_posix()):incremental+=info.st_size
        free=shutil.disk_usage(output).free-int(self.config.get("scheduler",{}).get("disk_min_free_bytes",5*1024**3))
        # Incremental state is only a speed-up: drop it before giving up the whole seed. A stable release compiles with
        # CARGO_INCREMENTAL=0 and never reads it.
        keep=free>=size and mode!="stable"
        if free<size-incremental:
            skip("insufficient_disk");return miss("insufficient_disk")
        before=self.seed_copy(target,output/"target",keep)
        stale=0 if identical else self.drop_stale_units(output/"target",files)
        restored,newer=self.restore_mtimes(source,previous/"source",output/"target")
        job["cargo_cache_reuse"]=previous.name
        job["cargo_cache_seed"]={"job_id":previous.name,"decision":"identical_rust_inputs"if identical else"changed_rust_inputs",
            "rust_inputs_differing":sum(old_rust.get(name)!=sha for name,sha in rust.items()),"target_files":len(before),
            "target_bytes":size,"incremental_bytes":incremental,
            "incremental":"copied"if keep else"not_read_stable"if mode=="stable"else"dropped_insufficient_disk",
            "stale_incremental_removed":len(dropped),"stale_incremental_bytes":dropped_bytes,
            "mtimes_restored":restored,"files_newer":newer,"stale_units_removed":stale}
        return True
    @staticmethod
    def host_crates(metadata_path):
        """Crate names a release build compiles for the host (proc-macro targets, and every target of a workspace
        package that is a build dependency): such a crate can have two release units at once, so its incremental
        folders are never dropped. None when the metadata is unreadable, and then nothing is dropped."""
        try:
            value=json.loads(Path(metadata_path).read_text());packages={p["id"]:p for p in value["packages"]};host=set()
            for package in value["packages"]:
                host.update(t["name"].replace("-","_")for t in package["targets"]if "proc-macro"in t["kind"])
            for node in value["resolve"]["nodes"]:
                for dep in node.get("deps")or[]:
                    if any(k.get("kind")=="build"for k in dep.get("dep_kinds")or[]):
                        host.update(t["name"].replace("-","_")for t in packages[dep["pkg"]]["targets"])
            return host
        except (OSError,ValueError,KeyError,TypeError):return None
    @staticmethod
    def stale_incremental(target,since,host,profile="release"):
        """Incremental folders of target/<profile> (the live build's) that no build reads again. A private execution target is written only
        by its own job, so a folder holding a session written at or after `since` (that job's start) is one that job's
        compile used. For a crate the job compiled, every other folder of that crate is an older unit identity (its
        -C metadata changed with a dependency or feature change) and is dropped. Kept: every folder of a crate the job
        did not compile (a fresh unit's folder is untouched), of a host crate (two units may be current) and all
        folders when since or host is None."""
        folder=Path(target)/profile/"incremental"
        if since is None or host is None or folder.is_symlink()or not folder.is_dir():return[]
        crates={};busy=set()  # busy: something vanished during the look, so a compiler is at work on that crate (#614)
        for entry in folder.iterdir():
            if entry.is_symlink()or not entry.is_dir():continue
            crate=entry.name.rsplit("-",1)[0]
            try:touched=max([entry.lstat().st_mtime]+[p.lstat().st_mtime for p in entry.iterdir()])>=since
            except FileNotFoundError:busy.add(crate);continue
            crates.setdefault(crate,[]).append((touched,entry))
        return sorted(entry for crate,items in crates.items()if crate not in host and crate not in busy and any(t for t,_ in items)
            for touched,entry in items if not touched)
    @staticmethod
    def seed_copy(target,destination,incremental):
        """Copy target to destination (without the profiles' incremental/ folders unless incremental) and prove the copy
        the way the three hash passes did, without reading file contents again: no link anywhere (refused, as the hash
        passes did); the (size, mtime_ns, inode) of every file in the source before and after the copy must be equal (nothing wrote the source meanwhile), and
        the copy must hold exactly those paths with those sizes (nothing missing, short or empty). Returns the
        snapshot; raises ValueError("Previous compiler cache changed during copy") as before."""
        target,destination=Path(target),Path(destination)
        def skipped(parent,name):return not incremental and name=="incremental"and len(Path(parent).parts)==1
        def snapshot(root,full):
            value={}
            for folder,folders,names in os.walk(root):
                parent=Path(folder).relative_to(root)
                # A link could point anywhere (the hash passes refused them too): a cache holding one never seeds.
                if any(os.path.islink(os.path.join(folder,n))for n in folders+names):raise ValueError("Compiler cache symlink in "+parent.as_posix())
                folders[:]=[n for n in folders if not skipped(parent,n)]
                for name in names:
                    info=os.lstat(os.path.join(folder,name))
                    value[(parent/name).as_posix()]=(info.st_size,info.st_mtime_ns,info.st_ino)if full else info.st_size
            return value
        before=snapshot(target,True)
        shutil.copytree(target,destination,symlinks=True,ignore=lambda folder,names:[n for n in names if skipped(Path(folder).relative_to(target),n)])
        if before!=snapshot(target,True)or{name:size for name,(size,_,_)in before.items()}!=snapshot(destination,False):
            raise ValueError("Previous compiler cache changed during copy")
        return before
    def drop_stale_units(self,target,files):
        """Remove the dep-info, fingerprint and incremental state of every unit whose dep-info names a local source this
        job's captured files lack (a moved or deleted input). Cargo rebuilds a unit with no fingerprint, and attestation
        (compiler_dependencies, core_dependencies) then reads only dep-info whose local sources exist. Returns the count."""
        removed=0
        for profile in PROFILE_FOLDERS:
            folder=target/profile;deps=folder/"deps"
            if deps.is_symlink():raise ValueError("Compiler cache symlink")
            if not deps.is_dir():continue
            for info in sorted(deps.glob("*.d")):
                if info.is_symlink():raise ValueError("Compiler cache symlink")
                names=set()
                for line in info.read_text().replace(chr(92)+chr(10)," ").splitlines():
                    if not line.lstrip().startswith("#")and ":"in line:names.update(shlex.split(line.split(":",1)[1]))
                if all(name in files for name in {self.local_dependency(n)for n in names}-{None}):continue
                crate,_,unit=info.stem.rpartition("-")
                info.unlink();removed+=1
                for stale in [*(folder/".fingerprint").glob("*-"+unit),*(folder/"incremental").glob(crate+"-*")]:
                    if stale.is_symlink():raise ValueError("Compiler cache symlink")
                    shutil.rmtree(stale)if stale.is_dir()else stale.unlink()
        return removed
    # --- Warm compile target kept in place (scheduler.warm_target_in_place, default off; README "Warm compile target") ---
    # One target per (compiler recipe, release mode) under <state_root>/warm-targets/<key>/: target/, state.json
    # (recipe, mode, created_at, builds, last_job_id), sources.json (path -> [sha256, mtime_ns] of the source the last
    # build compiled) and in-use.json, the crash marker naming the job that owns the slot. An engine job renames the
    # target into its output/target (no copy, no hash passes), compiles with the unchanged recipes, and renames it
    # back only after a sound end. Nothing here runs unless the setting is on.
    def warm_enabled(self,job):
        """Whether engine compiles may use the warm target (scheduler.warm_target_in_place, default off)."""
        return self.tuning("warm_target_in_place",False)is True
    def warm_slot(self,job):
        key=hashlib.sha256(json.dumps([self.compiler_recipe(),job.get("release_mode","dev")]).encode()).hexdigest()[:24]
        return Path(self.config["state_root"])/"warm-targets"/key
    @staticmethod
    def warm_read(path):
        """A small JSON record of the slot, or {} when absent or unreadable (an unreadable marker still counts)."""
        try:
            if path.is_symlink():raise ValueError("Warm target symlink")
            value=json.loads(path.read_text())if path.is_file()else{}
        except (OSError,UnicodeError,json.JSONDecodeError):value={}
        return value if isinstance(value,dict)else{}
    @staticmethod
    def warm_write(path,value):
        """Durable atomic replace (write, fsync, rename, fsync the folder)."""
        temporary=path.with_name(path.name+".new-"+uuid.uuid4().hex)
        with temporary.open("x")as stream:json.dump(value,stream,sort_keys=True);stream.flush();os.fsync(stream.fileno())
        os.replace(temporary,path);Executor.warm_sync_folder(path.parent)
    @staticmethod
    def warm_sync_folder(folder):
        fd=os.open(folder,os.O_RDONLY|os.O_DIRECTORY)
        try:os.fsync(fd)
        finally:os.close(fd)
    @staticmethod
    def warm_inventory(target):
        """{relative path: size} of every file under target (stat only, about 0.4 s for a release target); a link
        anywhere raises ValueError. Written when a target is handed back; a mismatch at take is damage."""
        value={};target=Path(target)
        for folder,folders,names in os.walk(target):
            if any(os.path.islink(os.path.join(folder,n))for n in folders+names):raise ValueError("Warm target symlink")
            parent=Path(folder).relative_to(target)
            for name in names:value[(parent/name).as_posix()]=os.lstat(os.path.join(folder,name)).st_size
        return value
    # The disk pace of a background backup copy. The apps' databases share the disk and its journal: an unpaced copy
    # (26 GB at 100-175 MB/s each way) held their commits for up to minutes (#537).
    WARM_COPY_CHUNK=4*1024*1024
    WARM_COPY_BYTES_PER_SECOND=60*1024*1024
    WARM_COPY_FILES_PER_SECOND=1000
    # A smaller last piece is left to the kernel: together they are too little to hold anyone up.
    WARM_COPY_FLUSH_MIN=64*1024
    # Below this much free disk (above disk_min_free_bytes) old copies are deleted at full speed: space comes first.
    WARM_DELETE_HURRY_BYTES=100*1024**3
    WARM_DELETE_LOCK=threading.Lock()  # one paced delete at a time
    @staticmethod
    def warm_flush(fd,offset,size):
        """Write one just-copied range to the disk now, without a journal commit (sync_file_range: wait before, write,
        wait after), so a copy never leaves gigabytes for a later flush that every other writer waits behind."""
        call=ctypes.CDLL(None,use_errno=True).sync_file_range
        call.argtypes=[ctypes.c_int,ctypes.c_int64,ctypes.c_int64,ctypes.c_uint];call.restype=ctypes.c_int
        if call(fd,offset,size,7)!=0:
            code=ctypes.get_errno();raise OSError(code,os.strerror(code))
    def warm_copy(self,source,target,cancel):
        """Copy a folder as cp -a does (modes, owners, times, extended attributes, hard links inside it) at a fixed
        disk pace, slower when the disk itself is slow. False as soon as `cancel` is set."""
        links={};folders=[]
        def pace(began,cost):
            """Rest until this step's share of the pace has passed, and at least as long as the step took."""
            took=time.monotonic()-began
            return cancel.wait(max(cost-took,took))
        def failed(error):raise error
        began=time.monotonic();small=0
        for folder,names,files in os.walk(source,onerror=failed):
            here=Path(target)/Path(folder).relative_to(source)
            here.mkdir(mode=0o700,exist_ok=True);folders.append((folder,here))
            if any(os.path.islink(os.path.join(folder,name))for name in names+files):raise ValueError("Warm target symlink")
            for name in files:
                path=os.path.join(folder,name);copy=here/name;info=os.lstat(path)
                if not stat.S_ISREG(info.st_mode):raise ValueError("Warm target special file")
                first=links.get((info.st_dev,info.st_ino))
                if first is not None:os.link(first,copy)
                else:
                    with open(path,"rb",buffering=0)as reader,open(copy,"xb",buffering=0)as writer:
                        offset=0;step=time.monotonic()
                        while chunk:=reader.read(self.WARM_COPY_CHUNK):
                            view=memoryview(chunk)
                            while view:view=view[writer.write(view):]
                            if len(chunk)>=self.WARM_COPY_FLUSH_MIN:self.warm_flush(writer.fileno(),offset,len(chunk))
                            offset+=len(chunk)
                            if len(chunk)<self.WARM_COPY_FLUSH_MIN and offset==len(chunk):continue
                            if pace(step,len(chunk)/self.WARM_COPY_BYTES_PER_SECOND):return False
                            step=began=time.monotonic();small=0  # rested already
                    os.chown(copy,info.st_uid,info.st_gid);shutil.copystat(path,copy)
                    if info.st_nlink>1:links[(info.st_dev,info.st_ino)]=copy
                small+=1
                if small==100:
                    if pace(began,small/self.WARM_COPY_FILES_PER_SECOND):return False
                    began=time.monotonic();small=0
            if cancel.is_set():return False
        # Folders last, deepest first: adding their files changed their times.
        for folder,copy in reversed(folders):
            info=os.lstat(folder);os.chown(copy,info.st_uid,info.st_gid);shutil.copystat(folder,copy)
        return True
    def warm_space_short(self,folder):
        """Whether a build could soon want the space old copies hold."""
        return shutil.disk_usage(folder).free<int(self.tuning("disk_min_free_bytes",5*1024**3))+self.WARM_DELETE_HURRY_BYTES
    def warm_delete(self,folders):
        """Delete old or unfinished backup copies at the copy's disk pace: each deleted file is work for the journal the
        apps' databases commit through (#582). At full speed while the disk is short of space, looked at every second.
        Only under names no build reads (backup.old-*, backup.new-*); what a stop leaves, the next copy's end deletes."""
        def pace(began,cost):
            took=time.monotonic()-began;until=time.monotonic()+max(cost-took,took)
            while(left:=until-time.monotonic())>0 and not self.warm_space_short(parent):time.sleep(min(left,1))
        with self.WARM_DELETE_LOCK:
            for top in folders:
                if top.is_symlink()or not top.is_dir():continue
                parent=top.parent;began=time.monotonic();count=size=0
                for folder,_,names in os.walk(top):
                    for name in names:
                        path=os.path.join(folder,name)
                        try:
                            info=os.lstat(path);os.unlink(path)
                        except OSError:continue
                        count+=1
                        if info.st_nlink==1:size+=info.st_size
                        if count==100 or size>=self.WARM_COPY_CHUNK:
                            pace(began,max(count/self.WARM_COPY_FILES_PER_SECOND,size/self.WARM_COPY_BYTES_PER_SECOND))
                            began=time.monotonic();count=size=0
                shutil.rmtree(top,ignore_errors=True)  # the empty folders
    def warm_backup_start(self,slot,record):
        """Copy the slot's target to slot/backup in the background, at a limited disk pace, never on a release's
        critical path: the copy runs after the target was handed back and the next take cancels it (warm_backup_cancel),
        keeping the previous complete backup. Written aside (backup.new-*), checked against the target's inventory,
        then renamed in with the slot's state, sources and inventory. Old copies are deleted last, slowly (warm_delete):
        by then this copy no longer counts as running, so a new one may start."""
        cancel=threading.Event();handle={"cancel":cancel}
        self.__dict__.setdefault("warm_backups",{})[slot.name]=handle
        def work():
            started=time.monotonic();temporary=slot/("backup.new-"+uuid.uuid4().hex[:8]);left=[]
            try:
                with self.target_lock():
                    # Left by a broker that stopped in mid copy or by early_target_return: every live use of these names
                    # is under this lock or belongs to an ended copy that is deleting it.
                    left=[*slot.glob("backup.new-*"),*slot.glob("backup.old-*")]
                    if cancel.is_set()or not(slot/"target").is_dir():return
                    files=self.warm_read(slot/"inventory.json").get("files");state=self.warm_read(slot/"state.json")
                    sources=self.warm_read(slot/"sources.json")
                    temporary.mkdir(mode=0o700)
                # On Linux this sets the priority of this thread alone.
                os.setpriority(os.PRIO_PROCESS,threading.get_native_id(),19)
                if self.warm_space_short(slot):self.warm_delete(left)
                try:copied=self.warm_copy(slot/"target",temporary/"target",cancel)
                except (OSError,ValueError):
                    # A take renames the target away mid-copy: that is the cancel, not a fault.
                    if not cancel.is_set():raise
                    copied=False
                with self.target_lock():
                    if cancel.is_set()or not copied or self.warm_inventory(temporary/"target")!=files:
                        record["backup"]="cancelled"if cancel.is_set()else"failed";return
                    for name,value in (("state.json",state),("sources.json",sources),("inventory.json",{"files":files})):
                        self.warm_write(temporary/name,value)
                    old=slot/("backup.old-"+uuid.uuid4().hex[:8])
                    if(slot/"backup").exists():os.rename(slot/"backup",old)
                    os.rename(temporary,slot/"backup");left.append(old);self.warm_sync_folder(slot)
                    record.update(backup="made",backup_seconds=round(time.monotonic()-started,3))
            except (OSError,ValueError)as error:
                record["backup"]="failed: "+type(error).__name__
            finally:
                if self.warm_backups.get(slot.name)is handle:self.warm_backups.pop(slot.name,None)
                self.warm_delete([temporary,*left])  # after the lock: a release must not wait for it
        handle["thread"]=threading.Thread(target=work,name="warm-target-backup",daemon=True);handle["thread"].start()
    def warm_backups_resume(self):
        """After a broker start: make again each safety copy the stop cut off. Without it a broker that restarts often has
        none at all, since a copy otherwise starts only after a release (#685)."""
        if not self.warm_enabled(None):return
        for slot in sorted((Path(self.config["state_root"])/"warm-targets").glob("*")):
            last=self.warm_read(slot/"state.json").get("last_job_id")
            if slot.is_symlink()or last is None or(slot/"in-use.json").exists()or not(slot/"target").is_dir():continue
            if self.warm_read(slot/"backup"/"state.json").get("last_job_id")!=last and slot.name not in self.__dict__.get("warm_backups",{}):
                self.warm_backup_start(slot,{})
    def warm_backup_cancel(self,slot):
        """Stop a backup copy still running for this slot (caller holds the execution-targets lock): its partial
        folder is deleted by its own thread and the previous complete backup stays."""
        handle=self.__dict__.get("warm_backups",{}).get(slot.name)
        if handle is None:return
        handle["cancel"].set()
    def warm_target_take(self,job,output):
        """_warm_target_take, timed into warm_target.take_seconds. A release never fails because of the warm target:
        any error here gives up the slot (the marker this job wrote, its ownership) and the job seeds as before."""
        started=time.monotonic()
        try:return self._warm_target_take(job,output)
        except (OSError,ValueError)as error:
            own=self.__dict__.get("warm_owners",{}).pop(job["job_id"],None)
            if own is not None and self.warm_read(own["slot"]/"in-use.json").get("job_id")==job["job_id"]:
                (own["slot"]/"in-use.json").unlink(missing_ok=True)
            job.setdefault("warm_target",{}).update(decision="unavailable",reason="error: "+type(error).__name__+": "+str(error)[:200])
            return False
        finally:
            if "warm_target"in job:job["warm_target"]["take_seconds"]=round(time.monotonic()-started,3)
    def _warm_target_take(self,job,output):
        """Move the warm target into output/target when it can be trusted; True when it is in place.

        A marker naming a job this broker process still runs means the slot is busy: today's seed path, slot
        untouched. Damage, found before any compile: a marker naming any other job (a build the broker never finished:
        crash, power loss, broker restart), no target (the last job discarded it) or a target whose files no longer
        match the (path, size) inventory written when it was handed back (missing, short or empty files). Then the
        backup (warm_backup) is renamed in instead, when it is complete; otherwise the job starts cold. Fallback order:
        warm target, backup, today's seed copy. A slot older than scheduler.warm_target_cold_rebuild_days starts cold
        and drops its backup too. Except when busy, this job writes the marker first and owns the slot until
        warm_target_return; slots of other compiler recipes are deleted."""
        if not self.warm_enabled(job):return False
        # Stable releases (rare) are always compiled exactly as before: today's seed path, no slot is touched.
        if job.get("release_mode")=="stable":job["warm_target"]={"decision":"unavailable","reason":"stable_mode"};return False
        slot=self.warm_slot(job);target=slot/"target";marker=slot/"in-use.json"
        record=job["warm_target"]={"slot":slot.name}
        if (output/"target").exists():record.update(decision="unavailable",reason="private_target_present");return False
        owners=self.__dict__.setdefault("warm_owners",{})
        with self.target_lock():
            for path in (slot.parent,slot,target,marker,slot/"state.json",slot/"sources.json"):
                if path.is_symlink():raise ValueError("Warm target symlink")
            slot.parent.mkdir(mode=0o700,exist_ok=True);slot.mkdir(mode=0o700,exist_ok=True)
            for other in slot.parent.iterdir():
                if other!=slot and not other.is_symlink()and other.is_dir()and self.warm_read(other/"state.json").get("recipe")!=self.compiler_recipe()and self.warm_read(other/"in-use.json").get("job_id")not in owners:
                    shutil.rmtree(other);record.setdefault("other_recipe_slots_removed",[]).append(other.name)
            owner=self.warm_read(marker).get("job_id")if marker.exists()else None
            if owner in owners:record.update(decision="unavailable",reason="in_use_by_other_job",owner=owner);return False
            # The next job owns the slot from here: a backup copy still running is stopped and discarded.
            self.warm_backup_cancel(slot)
            state=self.warm_read(slot/"state.json");days=self.tuning("warm_target_cold_rebuild_days",7)
            if marker.exists():reason="interrupted_previous_build"
            elif not target.is_dir():reason="no_warm_target"
            elif not isinstance(state.get("created_at"),(int,float))or time.time()-state["created_at"]>days*86400:reason="periodic_cold_rebuild"
            elif self.warm_inventory(target)!=self.warm_read(slot/"inventory.json").get("files"):reason="target_damaged"
            else:reason=None
            backup=slot/"backup"
            if reason=="periodic_cold_rebuild"and backup.exists():shutil.rmtree(backup)
            usable=None
            if reason in("interrupted_previous_build","no_warm_target","target_damaged")and backup.is_dir()and not backup.is_symlink():
                saved=self.warm_read(backup/"state.json")
                if(isinstance(saved.get("created_at"),(int,float))and time.time()-saved["created_at"]<=days*86400
                        and self.warm_inventory(backup/"target")==self.warm_read(backup/"inventory.json").get("files")):usable=saved
                else:shutil.rmtree(backup);record["backup_discarded"]="incomplete_or_too_old"
            # The marker is durable before the target moves: a crash from here on leaves it, so the next job starts cold.
            self.warm_write(marker,{"job_id":job["job_id"],"taken_at":time.time()})
            if usable is not None:
                # The damaged target goes; the backup is renamed in (no copy) and is remade after the next success.
                for stale in (target,slot/"sources.json",slot/"state.json",slot/"inventory.json"):
                    if stale.is_dir():shutil.rmtree(stale)
                    elif stale.exists():stale.unlink()
                os.rename(backup/"target",output/"target")
                owners[job["job_id"]]={"slot":slot,"output":output,"taken":True,"sources_file":backup/"sources.json",
                    "created_at":usable["created_at"],"builds":usable.get("builds",0)}
                record.update(decision="used_backup",reason=reason,builds=usable.get("builds",0),backup_of_job=usable.get("last_job_id"))
                return True
            owners[job["job_id"]]={"slot":slot,"output":output,"taken":reason is None,
                "created_at":state["created_at"]if reason is None else time.time(),"builds":state.get("builds",0)if reason is None else 0}
            if reason is None:
                try:os.rename(target,output/"target")
                except OSError as error:
                    # Nothing moved (another filesystem, say): the slot stays as it was and this job seeds a copy.
                    owners.pop(job["job_id"],None);marker.unlink(missing_ok=True)
                    record.update(decision="unavailable",reason="rename_failed",error=type(error).__name__);return False
                record.update(decision="used",builds=state.get("builds",0),age_seconds=round(time.time()-state["created_at"]),last_job_id=state.get("last_job_id"))
                return True
            for stale in (target,slot/"sources.json",slot/"state.json",slot/"inventory.json"):
                if stale.is_dir():shutil.rmtree(stale)
                elif stale.exists():stale.unlink()
            record.update(decision="cold",reason=reason)
            return False
    def warm_target_prepare(self,job,blob,source,output,seeded):
        """After seeding, before any compile: restore source mtimes against the slot's (or the backup's) record when
        the target was taken, drop units whose sources are gone, and remember this job's source state and start time.
        Returns whether output/target is seeded. An error here never fails the release: the taken target is deleted,
        the slot is given up and the job seeds a copy as before."""
        own=self.__dict__.get("warm_owners",{}).get(job["job_id"])
        if own is None:return seeded
        started=time.monotonic();taken=own["taken"]
        try:
            recorded=self.warm_read(own.get("sources_file")or own["slot"]/"sources.json")if taken else{}
            restored,newer,own["sources"]=self.warm_sources(source,recorded,output/"target"if taken else None)
            stale=self.drop_stale_units(output/"target",self.runner.execution_entries(blob))if taken else 0
        except (OSError,ValueError)as error:
            if own.get("early"):raise EarlyReleaseUnused("the warm folder copy could not be prepared: "+str(error)[:200])from error
            self.warm_owners.pop(job["job_id"],None)
            if self.warm_read(own["slot"]/"in-use.json").get("job_id")==job["job_id"]:(own["slot"]/"in-use.json").unlink(missing_ok=True)
            if taken:shutil.rmtree(output/"target",ignore_errors=True)
            job["warm_target"].update(decision="unavailable",reason="prepare error: "+type(error).__name__+": "+str(error)[:200])
            return self.seed_cargo_cache(job,blob,output)if taken else seeded
        # Dep-info written from here on belongs to this job (one second of margin for coarse file times).
        own["since_ns"]=time.time_ns()-10**9
        job["warm_target"].update(mtimes_restored=restored,files_newer=newer,stale_units_removed=stale,prepare_seconds=round(time.monotonic()-started,3))
        return seeded
    @staticmethod
    def warm_sources(source,recorded,target):
        """Each regular file under source: bytes equal to recorded keep the recorded mtime (the time the target last
        saw them); others are made newer than every object in target (restore_mtimes' rule). With target None nothing
        changes. Returns (restored, newer, {path: [sha256, mtime_ns]})."""
        newest=Executor.newest_mtime_ns(target)if target is not None else None
        restored=newer=0;table={}
        for path in sorted(source.rglob("*")):
            if path.is_symlink()or not path.is_file():continue
            relative=path.relative_to(source).as_posix();digest=hashlib.sha256(path.read_bytes()).hexdigest();old=recorded.get(relative)
            if target is not None:
                if isinstance(old,list)and len(old)==2 and old[0]==digest and type(old[1])is int:
                    os.utime(path,ns=(old[1],old[1]),follow_symlinks=False);restored+=1
                else:
                    newer+=1
                    if path.stat().st_mtime_ns<=newest:os.utime(path,ns=(newest+10**9,newest+10**9),follow_symlinks=False)
            table[relative]=[digest,path.stat().st_mtime_ns]
        return restored,newer,table
    def warm_argv(self,job,argv,name):
        """argv unchanged unless this job owns the warm target; then each cargo build/test line without a message
        format also writes Cargo's JSON messages to /output/cargo-messages/<name>.json for the input proof.
        Reporting only, like --timings: the compiler arguments, profile, features, environment and output are those
        of argv (Cargo passes rustc the same flags for every message format), and JSON goes to stdout, which these
        lines never used, while rendered diagnostics stay on stderr as before."""
        if job["job_id"]not in self.__dict__.get("warm_owners",{}):return argv
        if argv[:2]!=["sh","-c"]:argv=["sh","-c",shlex.join(argv)]
        lines=["mkdir -p /output/cargo-messages","rm -f /output/cargo-messages/"+name+".json"]
        for line in argv[2].split("\n"):
            if line.startswith(("cargo build ","cargo test "))and "--message-format"not in line and ">"not in line:
                line+=" --message-format=json-render-diagnostics >> /output/cargo-messages/"+name+".json"
            lines.append(line)
        return ["sh","-c","\n".join(lines)]
    def warm_messages(self,job,path):
        """Name a Cargo JSON message file a compile of this job wrote here (not one fetched from the sidekick)."""
        own=self.__dict__.get("warm_owners",{}).get(job["job_id"])
        if own is not None:own.setdefault("messages",[]).append(path)
    def warm_units(self,job,output):
        """The dep-info files the input proof reads, or None to read every one (warm target off, or not owned).

        Option 2 of the design: every unit this job's local Cargo JSON messages name (built or fresh), plus every
        deps/*.d written since warm_target_prepare (units rebuilt by a command without JSON, such as the core check
        or a focused cargo test). Units older builds left in the shared folder are not read. When a message cannot be
        mapped to its dep-info, every dep-info is read instead (after drop_stale_units each names an existing file:
        strict, never missing) and the job records proof fallback_all_dep_info."""
        own=self.__dict__.get("warm_owners",{}).get(job["job_id"])
        if own is None:return None
        target=output/"target";messages=list(own.get("messages",[]))
        folder=output/"cargo-messages"
        if folder.is_dir()and not folder.is_symlink():messages+=sorted(folder.glob("*.json"))
        units=self.message_units(target,messages)
        record=job["warm_target"]
        if units is None:record.update(proof="fallback_all_dep_info");return None
        for profile in PROFILE_FOLDERS:
            for info in (target/profile/"deps").glob("*.d"):
                if not info.is_symlink()and info.stat().st_mtime_ns>=own["since_ns"]:units.add(info)
        record.update(proof="cargo_messages",proof_units=len(units),message_files=len(messages))
        return units
    @staticmethod
    def message_units(target,paths):
        """deps/<unit>.d of every compiler-artifact in Cargo JSON message files; None when one cannot be mapped.

        Build scripts are skipped (their dep-info is not under deps/, so the proof never read it). A file Cargo uplifted
        (target/<profile>/<name>, a hard link of its deps/ unit) maps by inode in release and stable, which only the
        one release compile writes. Where a later build may have replaced that link (the debug profile, where the test
        compile and its bins build share names, or a name listed twice), every dep-info of the crate in that profile
        is read instead: strict, never missing the unit that was linked first."""
        units=set();inodes={};uplifted=set()
        def unit(file,crate):
            deps=file.parent if file.parent.name=="deps"else file.parent/"deps"
            if file.parent.name=="deps":
                stem=file.name
                for suffix in (".rlib",".rmeta",".so",".a"):
                    if stem.endswith(suffix):stem=stem[:-len(suffix)].removeprefix("lib");break
                info=deps/(stem+".d")
                return {info}if info.is_file()and not info.is_symlink()else None
            exact=None
            if file.parent.name!="debug"and file not in uplifted and file.is_file()and not file.is_symlink():
                if deps not in inodes:
                    inodes[deps]=Executor.inode_map(deps)
                found=Executor.present_lstat(file)  # replaced meanwhile: every dep-info of the crate is read instead, below
                linked=inodes[deps].get((found.st_dev,found.st_ino))if found is not None else None
                if linked is not None:exact=unit(linked,crate)
            uplifted.add(file)
            if exact is not None:return exact
            variants={p for p in deps.glob(crate+"-*.d")if p.is_file()and not p.is_symlink()}if isinstance(crate,str)and crate else set()
            return variants or None
        for path in paths:
            if path.is_symlink()or not path.is_file():return None
            for line in path.read_text(errors="replace").splitlines():
                if not line.startswith("{"):continue
                try:value=json.loads(line)
                except ValueError:return None
                if not isinstance(value,dict)or value.get("reason")!="compiler-artifact":continue
                kind=value.get("target")or{}
                if "custom-build"in(kind.get("kind")or[]):continue
                crate=kind.get("name").replace("-","_")if isinstance(kind.get("name"),str)else None
                for name in value.get("filenames")or[]:
                    if not isinstance(name,str)or not name.startswith("/output/target/")or ".."in name.split("/"):return None
                    found=unit(target/name.removeprefix("/output/target/"),crate)
                    if found is None:return None
                    units|=found
        return units
    @staticmethod
    def warm_trusted_failure(error):
        """Failures after which the target is still sound: tests that ran and failed (every compile had finished)
        and a Rust code error (Cargo exit 101 'could not compile', which never leaves a half-recorded unit).
        Anything else (cancellation, out of memory, a timeout, an attestation or broker error) starts cold, and so does
        a 101 whose log shows rustc or the linker killed, crashed or out of resources (WARM_UNTRUSTED_COMPILE)."""
        if isinstance(error,PermissionError):return False
        if Executor.suite_test_failure(error)or getattr(error,"failed_tests",None):return True
        text=getattr(error,"log",None)or str(error)
        return (isinstance(error,RuntimeError)and getattr(error,"exit_code",None)==101 and "could not compile"in text
            and not any(marker in text for marker in WARM_UNTRUSTED_COMPILE))
    @staticmethod
    def stopped_after_compiles(job):
        """A release its build audit stopped while no compile was cut off (scheduler.audit_timing.stop_on_send_back): its
        target is as sound as after a failed test, so the fixed release compiles from it."""
        return isinstance(job.get("audit_send_back"),dict)and not any(row.get("outcome")!="completed"and str(row.get("recipe","")).startswith("engine:")
            and not str(row.get("recipe","")).startswith("engine:rust1.90:test")for row in job.get("phase_timings",[]))
    @staticmethod
    def early_release_job(job):
        """Whether job is an early release job (README "Early release work"): it writes the reuse record of a release
        that may follow, never blocks one, and never falls back to running the suite here."""
        return job.get("check_task")=="early_release"
    @staticmethod
    def stacked_early_job(job):
        """An early release job for the release queued behind a running one (early_release_work "stacked")."""
        return Executor.early_release_job(job)and(job.get("early_release")or{}).get("front")is not None
    def early_compile_wait(self,job):
        """A stacked early job compiles only once the release in front has built its images (the broker sets the gate)."""
        context=getattr(self.runner,"job_context",None);gate=getattr(context,"compile_gate",None);event=getattr(context,"event",None)
        if gate is None:return
        started=time.monotonic()
        while not gate.wait(0.5):
            if event is not None and event.is_set():raise EarlyReleaseUnused("stopped before its compile started")
        job["early_compile_waited_seconds"]=round(time.monotonic()-started,1)
    def early_half_failed(self,job,sidekick,state,error,note):
        """The early job's suite half did not pass: end the whole early job now (a release may be waiting for it), with
        its plain reason in job["early_end"]. Nothing is retried or run again here; the release decides by itself."""
        taken=self.preempted.pop(job["job_id"],None)
        failed=taken is None and note(error)
        self.sidekick_release(sidekick,job,"fallback")
        tests=(job.get("sidekick")or{}).get("failing_tests")or[]
        reason=("its full suite failed"+(": "+", ".join(tests)if tests else"")if failed else"release or check "+taken[:8]+" took the sidekick"if taken
            else"the sidekick did not finish: "+self.sidekick_reason(error)[:200])
        job["early_end"]={"reason":reason[:400],**({"failing_tests":tests}if failed else{})}
        event=getattr(getattr(self.runner,"job_context",None),"event",None)
        if event is not None:event.set()  # stops its compile, if that still runs
        raise EarlyReleaseUnused(reason)from error
    def early_target_state(self,job=None,older=False):
        """(slot, None) when an early release job can start from the warm folder's backup copy, else (slot, reason).
        It never takes the warm folder itself, so stopping it in mid compile costs the next release nothing.
        older (a stacked job): a complete backup of an earlier build will do; it only compiles more. The release in
        front has just returned the warm folder, and its fresh copy takes about 8 to 15 minutes."""
        slot=self.warm_slot(job or{})
        if not self.warm_enabled(job):return slot,"scheduler.warm_target_in_place is off"
        if (slot/"in-use.json").exists():return slot,"another build is using the warm release folder"
        backup=slot/"backup";state=self.warm_read(backup/"state.json")
        if not(slot/"target").is_dir()or backup.is_symlink():return slot,"there is no warm release folder to copy"
        if not(backup/"target").is_dir()or not older and state.get("last_job_id")!=self.warm_read(slot/"state.json").get("last_job_id"):
            # Missing, or older than the warm folder: copied (again) in the background unless a copy already runs.
            if self.__dict__.get("warm_backups",{}).get(slot.name)is None:self.warm_backup_start(slot,{})
            return slot,"the backup copy of the warm release folder is not ready (it is being copied)"
        if not isinstance(state.get("created_at"),(int,float))or time.time()-state["created_at"]>self.tuning("warm_target_cold_rebuild_days",7)*86400:return slot,"the warm release folder is due for its periodic cold rebuild"
        return slot,None
    def early_target_take(self,job,output):
        """Rename the backup copy into output/target; the warm folder stays in its slot for any release."""
        started=time.monotonic();record=job["warm_target"]={}
        with self.target_lock():
            slot,reason=self.early_target_state(job,older=self.stacked_early_job(job));record["slot"]=slot.name
            if reason is None and self.warm_inventory(slot/"backup/target")!=self.warm_read(slot/"backup/inventory.json").get("files"):
                shutil.rmtree(slot/"backup");reason="the backup copy of the warm release folder was damaged"
            if reason is not None:record.update(decision="unavailable",reason=reason);raise EarlyReleaseUnused(reason)
            taken=output.parent/"early-target";os.rename(slot/"backup",taken);os.rename(taken/"target",output/"target")
            state=self.warm_read(taken/"state.json")
            # base_job: the warm folder this job's result may replace, only while no other build returned a newer one.
            self.__dict__.setdefault("warm_owners",{})[job["job_id"]]={"slot":slot,"output":output,"taken":True,"early":True,"sources_file":taken/"sources.json",
                "base_job":self.warm_read(slot/"state.json").get("last_job_id"),"created_at":state["created_at"],"builds":state.get("builds",0)}
        record.update(decision="used_backup",reason="early release job",builds=state.get("builds",0),take_seconds=round(time.monotonic()-started,3),
            **({"older_backup_of_job":state.get("last_job_id")}if state.get("last_job_id")!=self.warm_owners[job["job_id"]]["base_job"]else{}))
        return True
    def early_target_return(self,job,own,error):
        """After a sound end the early job's folder becomes the warm folder and the previous one its backup (renames), until
        a fresh copy replaces that in the background: the release that follows compiles nothing, so no other build would
        refresh it, and the next early job needs a backup of the current folder. Otherwise it is deleted, the warm folder stays as it was and its backup is copied again in the background."""
        slot=own["slot"];target=own["output"]/"target";record=job["warm_target"];reason=None;started=time.monotonic()
        try:
            if error is not None and not self.warm_trusted_failure(error):reason="stopped"
            elif any(str(a.get("recipe","")).startswith("engine:")for a in job.get("active_phases",[])):reason="compile_still_running"
            elif "sources"not in own:reason="not_prepared"
            elif target.is_symlink()or not target.is_dir():reason="target_missing"
            if reason is None:
                os.sync()
                for folder in self.stale_incremental(target,own["since_ns"]/1e9,self.host_crates(own["output"]/"dependency-metadata.json"),live_profile(job.get("release_mode","dev"))):shutil.rmtree(folder)
            with self.target_lock():
                marker=slot/"in-use.json"
                if reason is None and (marker.exists()or self.warm_read(slot/"state.json").get("last_job_id")!=own["base_job"]):reason="a_release_used_the_warm_folder_meanwhile"
                if reason is None:
                    self.warm_backup_cancel(slot)  # a copy still reading the folder that moves now
                    # The marker covers the renames: a crash between them leaves it, and the next job uses the backup or starts cold.
                    self.warm_write(marker,{"job_id":job["job_id"],"taken_at":time.time()})
                    previous=slot/("backup.new-"+uuid.uuid4().hex[:8]);previous.mkdir(mode=0o700)
                    for name in ("target","state.json","sources.json","inventory.json"):os.rename(slot/name,previous/name)
                    # Set aside, not deleted under this lock: the copy started below deletes it slowly at its end.
                    if (slot/"backup").exists():os.rename(slot/"backup",slot/("backup.old-"+uuid.uuid4().hex[:8]))
                    os.rename(previous,slot/"backup")
                    self.warm_write(slot/"sources.json",own["sources"])
                    self.warm_write(slot/"state.json",{"recipe":self.compiler_recipe(),"mode":job.get("release_mode","dev"),
                        "created_at":own["created_at"],"builds":own["builds"]+1,"last_job_id":job["job_id"]})
                    self.warm_write(slot/"inventory.json",{"files":self.warm_inventory(target)})
                    os.rename(target,slot/"target");self.warm_sync_folder(slot)
                    marker.unlink();self.warm_sync_folder(slot)
                    record.update(returned="adopted",builds=own["builds"]+1)
            if reason is None:self.warm_backup_start(slot,record)
            else:
                record.update(returned="discarded",return_reason=reason)
                if not target.is_symlink()and target.is_dir():shutil.rmtree(target,ignore_errors=True)
                with self.target_lock():copy=not(slot/"in-use.json").exists()and(slot/"target").is_dir()and not(slot/"backup").exists()and self.__dict__.get("warm_backups",{}).get(slot.name)is None
                if copy:self.warm_backup_start(slot,record)
        except (OSError,ValueError)as failure:
            record.update(returned="error",return_error=(type(failure).__name__+": "+str(failure))[:300])
            if not target.is_symlink():shutil.rmtree(target,ignore_errors=True)
        finally:
            self.warm_owners.pop(job["job_id"],None);shutil.rmtree(own["output"].parent/"early-target",ignore_errors=True)
            record["return_seconds"]=round(time.monotonic()-started,3)
    def warm_target_return(self,job,error=None):
        """Give the target back to the slot after a sound end, or delete it; then clear the marker. No-op unless this
        job owns the slot; runs once. Order: compiled files synced to disk, state written, target renamed into the
        slot, marker removed last, so a crash at any point leaves the marker and the next job starts cold."""
        own=self.__dict__.get("warm_owners",{}).get(job["job_id"])
        if own is None:return
        if own.get("early"):return self.early_target_return(job,own,error)
        slot=own["slot"];target=own["output"]/"target";record=job["warm_target"];reason=None;started=time.monotonic()
        try:
            if error is not None and not self.warm_trusted_failure(error)and not self.stopped_after_compiles(job):reason="failure_not_trusted"
            elif any(str(a.get("recipe","")).startswith("engine:")for a in job.get("active_phases",[])):reason="compile_still_running"
            elif "sources"not in own:reason="not_prepared"
            elif target.is_symlink()or not target.is_dir():reason="target_missing"
            # Everything the compiles wrote reaches the disk before the slot can hand it to the next job.
            if reason is None:
                synced=time.monotonic();os.sync();record["sync_seconds"]=round(time.monotonic()-synced,3)
            with self.target_lock():
                if self.warm_read(slot/"in-use.json").get("job_id")!=job["job_id"]:reason="marker_changed"
                elif reason is None and (slot/"target").exists():reason="slot_occupied"
                if reason is None:
                    # Incremental folders this job's compile replaced are never read again (stale_incremental).
                    dropped=self.stale_incremental(target,own["since_ns"]/1e9,self.host_crates(own["output"]/"dependency-metadata.json"),live_profile(job.get("release_mode","dev")))
                    for folder in dropped:shutil.rmtree(folder)
                    self.warm_write(slot/"sources.json",own["sources"])
                    self.warm_write(slot/"state.json",{"recipe":self.compiler_recipe(),"mode":job.get("release_mode","dev"),
                        "created_at":own["created_at"],"builds":own["builds"]+1,"last_job_id":job["job_id"]})
                    self.warm_write(slot/"inventory.json",{"files":self.warm_inventory(target)})
                    os.rename(target,slot/"target");self.warm_sync_folder(slot)
                    record.update(returned="adopted",builds=own["builds"]+1,stale_incremental_removed=len(dropped))
                if reason!="marker_changed":(slot/"in-use.json").unlink(missing_ok=True);self.warm_sync_folder(slot)
            if reason is None:self.warm_backup_start(slot,record)
            if reason is not None:
                record.update(returned="discarded",return_reason=reason)
                if not target.is_symlink()and target.is_dir():shutil.rmtree(target,ignore_errors=True)
        except (OSError,ValueError)as failure:
            record.update(returned="error",return_error=(type(failure).__name__+": "+str(failure))[:300])
        finally:
            self.warm_owners.pop(job["job_id"],None);record["return_seconds"]=round(time.monotonic()-started,3)
    # --- Warm compile folders for checks (scheduler.warm_check_targets, default 0; README "Warm check folders") ---
    # A pool of N kept Cargo targets per compiler recipe under <state_root>/check-targets/<key>/<n>/ (target/, state.json,
    # sources.json, inventory.json, in-use.json), used only by a combined check's server compiles. Same rules as the
    # release's warm target (warm_target_take): the folder is renamed in, source mtimes follow the folder's own record
    # (warm_sources), stale units are dropped, a leftover marker or an inventory mismatch starts cold, and a folder is
    # rebuilt cold after warm_target_cold_rebuild_days. Added for checks: a check never waits (every folder busy: cold,
    # as before), every warm compile writes Cargo's JSON messages and is audited (no unit Cargo called fresh may name
    # a file this check changed; otherwise the compile reruns cold and the folder is dropped), the folder goes back
    # before any test runs (tests run the copied executables), and a folder a test could have written is never kept.
    def warm_check_count(self):
        """How many check folders the pool keeps (0, the default, is off)."""
        value=self.tuning("warm_check_targets",0)
        return value if type(value)is int and value>0 else 0
    def warm_check_pool(self):
        key=hashlib.sha256(json.dumps([self.compiler_recipe(),"check"]).encode()).hexdigest()[:24]
        return Path(self.config["state_root"])/"check-targets"/key
    def warm_check_take(self,job,blob,source,output):
        """Move a free kept folder into output/target and prepare it; True when the check compiles warm. Never waits
        and never fails a check: any error records the reason and the check compiles cold as before."""
        count=self.warm_check_count()
        if not count:return False
        started=time.monotonic();record=job["warm_check_target"]={}
        owners=self.__dict__.setdefault("warm_check_owners",{})
        try:
            if (output/"target").exists():record.update(decision="unavailable",reason="private_target_present");return False
            pool=self.warm_check_pool()
            with self.target_lock():
                for path in (pool.parent,pool):
                    if path.is_symlink():raise ValueError("Check folder symlink")
                pool.mkdir(mode=0o700,parents=True,exist_ok=True)
                copying=self.__dict__.setdefault("warm_check_copying",[])
                busy={own["folder"]for own in owners.values()}|set(copying)
                # Pools of another compiler recipe can never be warm again.
                for other in pool.parent.iterdir():
                    if other!=pool and other.is_dir()and not other.is_symlink()and not any(own["folder"].parent==other for own in owners.values()):
                        shutil.rmtree(other);record.setdefault("other_recipe_pools_removed",[]).append(other.name)
                folders=[pool/str(n)for n in range(1,count+1)]
                # Folders beyond the configured count (the setting was lowered) are dropped when idle.
                for extra in pool.iterdir():
                    if extra.is_dir()and not extra.is_symlink()and extra not in folders and extra not in busy:shutil.rmtree(extra)
                free=[folder for folder in folders if folder not in busy and not folder.is_symlink()]
                if not free:record.update(decision="unavailable",reason="no_folder_free");return False
                states={folder:self.warm_read(folder/"state.json")for folder in free}
                # Same task first (its own last check: the smallest rebuild: 2.9 min against 5.5 in another task's folder
                # and 11.6 cold, 12-30). A task without one gets an empty place, filled with a copy of the most recently
                # returned folder; with every place taken, the one unused longest.
                filled=[f for f in free if(f/"target").is_dir()];used=lambda f:states[f].get("returned_at")or 0
                mine=[f for f in filled if states[f].get("last_task_id")==job.get("task_id")];empty=[f for f in free if f not in filled]
                chosen=max(mine,key=used)if mine else empty[0]if empty else min(filled,key=used)
                donor=max(filled,key=used)if not mine and empty and filled else None
                floor=int(self.tuning("disk_min_free_bytes",5*1024**3))
                need=max([int(s.get("size_bytes")or 0)for s in states.values()]+[WARM_CHECK_FOLDER_BYTES])
                dropped=[]
                # Kept folders count toward the disk floor: idle ones go first, least recently used first.
                for idle in sorted(free,key=lambda f:states[f].get("returned_at")or 0):
                    if shutil.disk_usage(pool).free-floor>=need:break
                    if idle not in(chosen,donor)and (idle/"target").exists():shutil.rmtree(idle/"target");dropped.append(idle.name)
                # No room for a copy: take the donor itself, as before there were copies.
                if donor is not None and shutil.disk_usage(pool).free-floor<need:chosen,donor=donor,None
                if dropped:record["dropped_for_disk"]=dropped
                if shutil.disk_usage(pool).free-floor<need:
                    if (chosen/"target").exists():shutil.rmtree(chosen/"target")
                    record.update(decision="unavailable",reason="disk_below_floor");return False
                chosen.mkdir(mode=0o700,exist_ok=True);target=chosen/"target";marker=chosen/"in-use.json"
                for path in (target,marker,chosen/"state.json",chosen/"sources.json",chosen/"inventory.json"):
                    if path.is_symlink():raise ValueError("Check folder symlink")
                state=states[chosen];days=self.tuning("warm_target_cold_rebuild_days",7)
                if marker.exists():reason="interrupted_previous_build"
                elif not target.is_dir():reason="no_warm_target"
                elif not isinstance(state.get("created_at"),(int,float))or time.time()-state["created_at"]>days*86400:reason="periodic_cold_rebuild"
                elif self.warm_inventory(target)!=self.warm_read(chosen/"inventory.json").get("files"):reason="target_damaged"
                else:reason=None
                self.warm_write(marker,{"job_id":job["job_id"],"taken_at":time.time()})
                own=owners[job["job_id"]]={"folder":chosen,"output":output,"taken":reason is None,"audit":"passed","seen_by_tests":False,
                    "created_at":state["created_at"]if reason is None else time.time(),"builds":state.get("builds",0)if reason is None else 0}
                if donor is not None and reason=="no_warm_target":copying.append(donor)
                else:donor=None
                record.update(folder=chosen.name,folders=count)
                if reason is None:
                    os.rename(target,output/"target")
                    record.update(decision="used",builds=state.get("builds",0),last_job_id=state.get("last_job_id"),last_task_id=state.get("last_task_id"),
                        same_task=state.get("last_task_id")==job.get("task_id"),age_seconds=round(time.time()-state["created_at"]))
                else:
                    for stale in (target,chosen/"sources.json",chosen/"state.json",chosen/"inventory.json"):
                        if stale.is_dir():shutil.rmtree(stale)
                        elif stale.exists():stale.unlink()
                    record.update(decision="cold",reason=reason)
            # Outside the lock: hash the source and give each file its mtime (warm_sources), drop stale units.
            prepared=time.monotonic();records=chosen
            if donor is not None:
                try:
                    if self.warm_check_seed(job,donor,output/"target",own,record):records=donor
                    recorded=self.warm_read(records/"sources.json")if own["taken"]else{}
                finally:
                    with self.target_lock():copying.remove(donor)
            else:recorded=self.warm_read(chosen/"sources.json")if own["taken"]else{}
            restored,newer,own["sources"]=self.warm_sources(source,recorded,output/"target"if own["taken"]else None)
            own["changed"]={path for path,(digest,_)in own["sources"].items()if not(isinstance(recorded.get(path),list)and recorded[path][:1]==[digest])}
            stale=self.drop_stale_units(output/"target",self.runner.execution_entries(blob))if own["taken"]else 0
            record.update(mtimes_restored=restored,files_newer=newer,stale_units_removed=stale,prepare_seconds=round(time.monotonic()-prepared,3))
            return own["taken"]
        except (OSError,ValueError)as error:
            own=owners.pop(job["job_id"],None)
            if own is not None:
                if self.warm_read(own["folder"]/"in-use.json").get("job_id")==job["job_id"]:(own["folder"]/"in-use.json").unlink(missing_ok=True)
                if own["taken"]:shutil.rmtree(output/"target",ignore_errors=True)
            record.update(decision="unavailable",reason="error: "+type(error).__name__+": "+str(error)[:200])
            return False
        finally:record["take_seconds"]=round(time.monotonic()-started,3)
    def warm_check_seed(self,job,donor,target,own,record):
        """Fill this check's target with a copy of another task's idle folder at the disk pace of warm_copy, so that task
        keeps its own. True when copied; anything doubtful (damage, age, a cancelled check) leaves the check cold."""
        state=self.warm_read(donor/"state.json");began=time.monotonic()
        cancel=getattr(getattr(self.runner,"job_context",None),"event",None)or threading.Event()
        try:
            if(donor/"in-use.json").exists()or not isinstance(state.get("created_at"),(int,float))\
               or time.time()-state["created_at"]>self.tuning("warm_target_cold_rebuild_days",7)*86400:return False
            files=self.warm_read(donor/"inventory.json").get("files")
            if self.warm_inventory(donor/"target")!=files or not self.warm_copy(donor/"target",target,cancel)or self.warm_inventory(target)!=files:
                raise ValueError("copy incomplete")
        except (OSError,ValueError)as error:
            shutil.rmtree(target,ignore_errors=True);record["copy_error"]=(type(error).__name__+": "+str(error))[:200];return False
        own.update(taken=True,created_at=state["created_at"],builds=state.get("builds",0))
        record.pop("reason",None)
        record.update(decision="used",builds=own["builds"],last_job_id=state.get("last_job_id"),last_task_id=state.get("last_task_id"),same_task=False,
            copied_from=donor.name,copy_seconds=round(time.monotonic()-began,3),age_seconds=round(time.time()-state["created_at"]))
        return True
    def warm_check_argv(self,job,argv,name):
        """argv unchanged unless this check owns a folder; then the cargo command also writes Cargo's JSON messages to
        /output/cargo-messages/<name>.json (reporting only, as warm_argv: same flags, profile and features; rendered
        diagnostics stay on stderr) for the freshness audit and the copied test executables."""
        if job["job_id"]not in self.__dict__.get("warm_check_owners",{})or not argv or argv[0]!="cargo"or any(a.startswith("--message-format")for a in argv):return argv
        path="/output/cargo-messages/"+name+".json"
        return ["sh","-c","set -e\nmkdir -p /output/cargo-messages\nrm -f "+path+"\n"+shlex.join(argv+["--message-format=json-render-diagnostics"])+" > "+path]
    @staticmethod
    def warm_check_infos(target,messages,fresh=True):
        """The dep-info files of every unit one Cargo run reported fresh (or, with fresh False, compiled itself), from
        its JSON messages. A fresh unit that cannot be mapped gives None; a compiled one counts only when it maps
        exactly and is otherwise left out, which keeps the audit strict. A deps/ file maps to its own <stem>.d; an uplifted file (target/<profile>/<name>, a hard link of its
        deps/ unit, written once per Cargo run) maps by inode; failing that, to every dep-info of the crate (strict)."""
        infos=set();inodes={}
        for line in messages.read_text(errors="replace").splitlines():
            if not line.startswith("{"):continue
            value=json.loads(line)
            if not isinstance(value,dict)or value.get("reason")!="compiler-artifact"or value.get("fresh")is not fresh:continue
            kind=value.get("target")or{}
            if "custom-build"in(kind.get("kind")or[]):continue
            crate=kind.get("name").replace("-","_")if isinstance(kind.get("name"),str)else None
            for name in value.get("filenames")or[]:
                if not isinstance(name,str)or not name.startswith("/output/target/")or ".."in name.split("/"):
                    if fresh:return None
                    continue
                file=target/name.removeprefix("/output/target/")
                if file.parent.name=="deps":
                    stem=file.name
                    for suffix in (".rlib",".rmeta",".so",".a"):
                        if stem.endswith(suffix):stem=stem[:-len(suffix)].removeprefix("lib");break
                    info=file.parent/(stem+".d")
                    if info.is_symlink()or not info.is_file():
                        if fresh:return None
                        continue
                    infos.add(info);continue
                deps=file.parent/"deps"
                if deps not in inodes:
                    inodes[deps]=Executor.inode_map(deps,True)
                linked=inodes[deps].get((file.lstat().st_dev,file.lstat().st_ino))if file.is_file()and not file.is_symlink()else None
                info=linked.with_name(linked.name.removeprefix("lib").split(".")[0]+".d")if linked is not None else None
                if info is not None and info.is_file()and not info.is_symlink():infos.add(info);continue
                if not fresh:continue
                variants={p for p in deps.glob((crate or"")+"-*.d")if p.is_file()and not p.is_symlink()}if crate else set()
                if not variants:return None
                infos|=variants
        return infos
    def warm_check_audit(self,job,output,name):
        """True when no unit Cargo reported fresh names a file this check changed (the false-pass case: a changed file
        that kept an old mtime), units an earlier compile of this same check built from its source aside. False: the caller drops the folder and reruns that compile cold. A check without a
        folder passes; a message file that cannot be read or mapped never claims a pass it cannot prove."""
        own=self.__dict__.get("warm_check_owners",{}).get(job["job_id"])
        if own is None:return True
        record=job["warm_check_target"];messages=output/"cargo-messages"/(name+".json");stale=[]
        try:
            if messages.is_symlink()or not messages.is_file():raise ValueError("messages missing")
            infos=self.warm_check_infos(output/"target",messages)
            if infos is None:raise ValueError("a fresh unit without its dep-info")
            # Built earlier in this check: the captured source does not change during it, so fresh is right for them
            # (12-21 f1a9834c: compile:core built webagent_chat, compile:stable then reported that unit fresh).
            built=own.setdefault("built",set())
            for info in sorted(infos-built):
                names=set()
                for row in info.read_text().replace(chr(92)+chr(10)," ").splitlines():
                    if not row.lstrip().startswith("#")and ":"in row:names.update(shlex.split(row.split(":",1)[1]))
                hit=sorted(({self.local_dependency(n)for n in names}-{None})&own["changed"])
                if hit:stale.append({"unit":info.name,"files":hit[:5]})
            built|=self.warm_check_infos(output/"target",messages,fresh=False)
        except (OSError,ValueError)as error:
            own["audit"]="unreadable";record.update(audit="unreadable",audit_error=(type(error).__name__+": "+str(error))[:200]);return False
        record.setdefault("audited",{})[name]={"fresh_units":len(infos)}
        if stale:
            own["audit"]="stale_fresh_unit";record.update(audit="stale_fresh_unit",stale_units=stale[:10]);return False
        record["audit"]="passed"
        return True
    def warm_check_drop(self,job,output,reason):
        """Give up the folder after a failed audit: its target is deleted, the marker cleared, and this check carries
        on cold in a new empty output/target (the caller reruns the compile)."""
        own=self.__dict__.get("warm_check_owners",{}).pop(job["job_id"],None)
        if own is None:return
        shutil.rmtree(output/"target",ignore_errors=True);(output/"target").mkdir()
        with self.target_lock():
            if self.warm_read(own["folder"]/"in-use.json").get("job_id")==job["job_id"]:(own["folder"]/"in-use.json").unlink(missing_ok=True)
        job["warm_check_target"].update(returned="discarded",return_reason=reason,reran_cold=True)
    def warm_check_compile(self,job,application,output,argv,recipe,name,timeout):
        """One server compile of a combined check: warm when the check owns a folder, audited, and rerun cold once when
        the audit fails. Without a folder it is exactly self.phase(..., argv, ...)."""
        if job["job_id"]not in self.__dict__.get("warm_check_owners",{}):
            return self.phase(job,"compile_test","engine",application,output,argv,recipe,timeout)
        try:log=self.phase(job,"compile_test","engine",application,output,self.warm_check_argv(job,argv,name),recipe,timeout)
        except Exception as error:
            # A compile error leaves sound units; the messages still prove what Cargo called fresh up to there.
            if Executor.warm_trusted_failure(error)and self.warm_check_audit(job,output,name):raise
            if not Executor.warm_trusted_failure(error):self.warm_check_return(job,error);raise
            self.warm_check_drop(job,output,"audit_"+job["warm_check_target"].get("audit","failed"))
            return self.phase(job,"compile_test","engine",application,output,argv,recipe,timeout)
        if self.warm_check_audit(job,output,name):
            return log+"Warm check folder "+job["warm_check_target"]["folder"]+": freshness audit passed for "+name+".\n"
        self.warm_check_drop(job,output,"audit_"+job["warm_check_target"].get("audit","failed"))
        return self.phase(job,"compile_test","engine",application,output,argv,recipe,timeout)
    def warm_check_tests(self,job,output,messages_name):
        """Before any test runs: copy the test executables and service binaries out of the target (retain_test_manifest,
        from the test build's own messages), hand the folder back, and leave a fresh output/target holding only the
        service binaries (target/debug) and target/tmp, as the sidekick's replay does. Returns {file: directory} of the
        executables to run, or None: then the tests run as before against the kept target and the folder is never kept
        (marked seen by tests)."""
        own=self.__dict__.get("warm_check_owners",{}).get(job["job_id"])
        if own is None:return None
        record=job["warm_check_target"]
        try:
            messages=output/"cargo-messages"/(messages_name+".json")
            if messages.is_symlink()or not messages.is_file():raise ValueError("test build messages missing")
            shutil.copyfile(messages,output/"test-artifacts.json")
            artifacts=output/"artifacts"
            if artifacts.exists():shutil.rmtree(artifacts)
            artifacts.mkdir()
            manifest=self.retain_test_manifest(output,artifacts)
            metadata=self.metadata_receipt(output/"dependency-metadata.json")
            directories={p.get("id"):posixpath.dirname(p.get("manifest_path",""))for p in metadata.get("packages",[])if p.get("source")is None}
            runner={}
            for row in manifest["tests"]:
                directory=directories.get(row.get("package_id"),"")
                if not directory.startswith("/build")or ".."in directory.split("/"):raise ValueError("test package directory")
                runner[row["file"]]=directory
        except (OSError,ValueError,KeyError)as error:
            own["seen_by_tests"]=True;record.update(tests="in_target",tests_reason=(type(error).__name__+": "+str(error))[:200])
            return None
        # Handed back (or, when it cannot be kept, deleted) before any test process starts.
        self.warm_check_return(job,None)
        support=[manifest["support"],*manifest.get("additional_support",[])]
        debug=output/"target"/"debug";debug.mkdir(parents=True,exist_ok=True);(output/"target"/"tmp").mkdir(exist_ok=True)
        for item in support:
            destination=output/item["destination"];shutil.copyfile(artifacts/item["file"],destination);destination.chmod(0o555)
        record["tests"]="copied_executables";record["test_executables"]=len(runner)
        return runner
    @staticmethod
    def warm_check_test_argv(runner,argv):
        """test_run_argv's cargo test as the run cargo would make: each test executable, from its package directory,
        with the filter (before --) and the harness options (after --). It stops at the first failing executable, as
        cargo test does, unless argv has --no-fail-fast: then every one runs and the first failure's code ends it."""
        rest=list(argv[4:]);keep_going="--no-fail-fast"in rest
        if keep_going:rest.remove("--no-fail-fast")
        args=rest[:rest.index("--")]+rest[rest.index("--")+1:]if "--"in rest else rest
        export='export LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"'
        runs=["cd "+shlex.quote(directory)+" && /output/artifacts/"+file+" "+shlex.join(args)for file,directory in sorted(runner.items())]
        lines=["code=0",export,*("("+run+") || code=$?"for run in runs),"exit $code"]if keep_going else["set -e",export,*runs]
        return ["sh","-c","\n".join(lines)]
    def warm_check_return(self,job,error=None):
        """Give the folder back after a sound end, or delete it; then clear the marker. No-op unless this check owns a
        folder; runs once. Never kept: a folder a test could have written, a failed audit, a failure that is not a
        compile error (warm_trusted_failure), a target below the disk floor. Order as warm_target_return: synced,
        records written, renamed into the folder, marker removed last."""
        owners=self.__dict__.get("warm_check_owners",{});own=owners.get(job["job_id"])
        if own is None:return
        folder=own["folder"];target=own["output"]/"target";record=job["warm_check_target"];reason=None;started=time.monotonic()
        try:
            if own["seen_by_tests"]:reason="seen_by_tests"
            elif own["audit"]!="passed":reason="audit_"+own["audit"]
            elif error is not None and not self.warm_trusted_failure(error):reason="failure_not_trusted"
            elif "sources"not in own:reason="not_prepared"
            elif target.is_symlink()or not target.is_dir():reason="target_missing"
            if reason is None:
                os.sync()
                inventory=self.warm_inventory(target);size=sum(inventory.values())
                if shutil.disk_usage(folder).free-int(self.tuning("disk_min_free_bytes",5*1024**3))<0:reason="disk_below_floor"
            with self.target_lock():
                if self.warm_read(folder/"in-use.json").get("job_id")!=job["job_id"]:reason=reason or"marker_changed"
                elif reason is None and (folder/"target").exists():reason="folder_occupied"
                if reason is None:
                    self.warm_write(folder/"sources.json",own["sources"])
                    self.warm_write(folder/"state.json",{"recipe":self.compiler_recipe(),"created_at":own["created_at"],"builds":own["builds"]+1,
                        "last_job_id":job["job_id"],"last_task_id":job.get("task_id"),"returned_at":time.time(),"size_bytes":size})
                    self.warm_write(folder/"inventory.json",{"files":inventory})
                    os.rename(target,folder/"target");self.warm_sync_folder(folder)
                    record.update(returned="adopted",builds=own["builds"]+1,size_bytes=size)
                if self.warm_read(folder/"in-use.json").get("job_id")==job["job_id"]:(folder/"in-use.json").unlink(missing_ok=True);self.warm_sync_folder(folder)
            if reason is not None:
                record.update(returned="discarded",return_reason=reason)
                if not target.is_symlink()and target.is_dir():shutil.rmtree(target,ignore_errors=True)
        except (OSError,ValueError)as failure:
            record.update(returned="error",return_error=(type(failure).__name__+": "+str(failure))[:300])
        finally:
            owners.pop(job["job_id"],None);record["return_seconds"]=round(time.monotonic()-started,3)
    def retain_engine(self,job,blob,dependencies,hashes,log=None):
        """Publish a content-addressed cache receipt only after tests, source and every output are verified."""
        files=self.runner.execution_entries(blob);inputs={}
        for name in dependencies:
            relative=self.local_dependency(name)
            if relative is not None:
                if relative not in files:raise ValueError("Compiled local input absent from captured source")
                inputs[relative]=hashlib.sha256(files[relative][1]).hexdigest()
        value={"recipe":self.compiler_recipe(),"rust_inputs":self.rust_inputs(files),"compiled_inputs":inputs,
            "artifacts":hashes,"job_id":job["job_id"],"release_mode":job.get("release_mode","dev")}
        if log is not None:value.update(test_proof=self.test_proof(blob,job),test_log=log[-1024*1024:])
        if not inputs:raise ValueError("Compiled input closure missing")
        key=hashlib.sha256(json.dumps({k:v for k,v in value.items()if k not in {"job_id","artifacts","test_proof","test_log"}},sort_keys=True).encode()).hexdigest()
        cache=Path(self.config["state_root"])/"engine-artifacts";cache.mkdir(mode=0o700,exist_ok=True)
        temporary=cache/(key+".new-"+uuid.uuid4().hex);temporary.write_text(json.dumps(value));temporary.chmod(0o600);os.replace(temporary,cache/(key+".json"))

    @staticmethod
    def collect_runtime_artifacts(application,output,artifacts,legacy_automation,context_components=False,profile="release"):
        """Copy the fixed core closure and only the reviewed recipe's optional legacy distribution.

        The extracted Automation ability is built by the existing standalone plugin builder.
        Missing mandatory outputs remain fatal; stale Cargo outputs never add a package.
        """
        binaries=[name for name in BINARIES if context_components or name not in NEW_CONTEXT_BINARIES]+(["webagent-automation"]if legacy_automation else[])
        for name in binaries:
            destination=artifacts/name
            shutil.copyfile(output/"target"/profile/name,destination);destination.chmod(0o555)
        packages=[("outbound_notifications","webagent-outbound-notifications")]
        if legacy_automation:packages.insert(0,("automation","webagent-automation"))
        for package,binary in packages:
            folder=artifacts/"modules"/package;folder.mkdir(parents=True)
            shutil.copyfile(artifacts/binary,folder/binary)
            for path in(application/"src/plugin_packages"/package).iterdir():
                if path.name in {"package.json","tool-schemas.json"}or path.name.startswith("page."):
                    if path.is_symlink()or not path.is_file():raise ValueError("Invalid module distribution asset")
                    shutil.copyfile(path,folder/path.name)

    def validate_compiler_recipe(self,blob):
        """Accept only the two reviewed test/build recipes and reject inconsistent extraction inputs.

        Returns whether this captured application still builds the legacy Automation binary.
        Tests, locked compilation and stable/live equivalence recipes are unchanged.
        """
        files=self.runner.execution_entries(blob);text=files["v3/Dockerfile"][1].decode()
        start=text.index("FROM rust:");end=text.index("FROM debian:",start)
        recipe=hashlib.sha256(text[start:end].encode()).hexdigest()
        if recipe in {COMPILER_STAGE_SHA256,CONTEXT_COMPILER_STAGE_SHA256}:return True
        if recipe not in {EXTRACTED_AUTOMATION_COMPILER_STAGE_SHA256,CONTEXT_EXTRACTED_AUTOMATION_COMPILER_STAGE_SHA256,SHARED_RELEASE_CONTEXT_COMPILER_STAGE_SHA256,PARALLEL_COMPILER_STAGE_SHA256,MOLD_COMPILER_STAGE_SHA256,MOVED_ABILITIES_COMPILER_STAGE_SHA256,NO_UI_COMPILER_STAGE_SHA256}:
            raise ValueError("Compiler Dockerfile recipe changed; migrate the reviewed attributable engine recipe")
        cargo=tomllib.loads(files["v3/Cargo.toml"][1].decode())
        if any(target.get("name")=="webagent-automation"for target in cargo.get("bin",[]))or "v3/src/plugin_packages/automation/main.rs"in files:
            raise ValueError("Extracted Automation recipe still has a legacy root binary")
        return False
    def context_component_recipe(self,blob):
        """Select the additional mandatory outputs from exact reviewed source, never stale binaries."""
        text=self.runner.execution_entries(blob)["v3/Dockerfile"][1].decode()
        stage=text[text.index("FROM rust:"):text.index("FROM debian:",text.index("FROM rust:"))]
        return hashlib.sha256(stage.encode()).hexdigest()in {CONTEXT_COMPILER_STAGE_SHA256,CONTEXT_EXTRACTED_AUTOMATION_COMPILER_STAGE_SHA256,SHARED_RELEASE_CONTEXT_COMPILER_STAGE_SHA256,PARALLEL_COMPILER_STAGE_SHA256,MOLD_COMPILER_STAGE_SHA256,MOVED_ABILITIES_COMPILER_STAGE_SHA256,NO_UI_COMPILER_STAGE_SHA256}

    def test_pass_key(self,blob,row,runtime_digest,support):
        """One test executable's pass identity: its exact bytes, the helper programs it can start,
        every non-Rust workspace file a test may read at runtime, and the test environment proof
        (toolchain, compiler, kernel, identities, threads) without the whole-source digest."""
        proof={k:v for k,v in self.test_proof(blob).items()if k!="source_sha256"}
        body=json.dumps({"binary":row["sha256"],"runtime":runtime_digest,"support":support,"proof":proof},sort_keys=True)
        return hashlib.sha256(body.encode()).hexdigest()

    @staticmethod
    def runtime_inputs_digest(application):
        """Digest of every workspace file: tests read them at runtime, so any change reruns all. Rust sources too (#871): a
        guard test reads other crates' sources, and its own program stays the same when those change. Leaving them out
        had saved nothing: no build_deploy of the last 31 skipped a program (2027-01-02)."""
        digest=hashlib.sha256()
        for path in sorted(p for p in application.rglob("*")if p.is_file()and not p.is_symlink()):
            name=path.relative_to(application).as_posix()
            if name.startswith(("target/",".git/")):continue
            digest.update(name.encode()+b"\0"+hashlib.sha256(path.read_bytes()).digest())
        return digest.hexdigest()

    def test_selection(self,job,blob,application,output,manifest,run_all=False):
        """The suite command (order: suite_script): the doctests and each package's test executables from its directory
        as `cargo test` runs them, skipping any whose pass key already passed (run_all: none are skipped).
        Without the Cargo metadata to place an executable, the whole workspace suite runs as before."""
        threads="--test-threads="+str(self.tuning("test_threads",TEST_THREADS))
        full={"argv":["cargo","test","--workspace","--locked","--offline","--",threads],"skipped":[],"run":[]}
        metadata_path=output/"dependency-metadata.json"
        if not metadata_path.is_file():return full
        metadata=self.metadata_receipt(metadata_path)
        directories={p.get("id"):posixpath.dirname(p.get("manifest_path",""))for p in metadata.get("packages",[])if p.get("source")is None}
        support=sorted(item.get("sha256","")for item in [manifest.get("support")or{},*manifest.get("additional_support",[])])
        runtime=self.runtime_inputs_digest(application)
        ledger=Path(self.config["state_root"])/"test-pass-ledger"
        if ledger.is_symlink():raise ValueError("Test pass ledger symlink")
        ledger.mkdir(mode=0o700,exist_ok=True)
        run,skipped=[],[]
        for row in self.affected_rows(job,manifest.get("tests",[]),metadata):
            directory=directories.get(row.get("package_id"),"")
            if not directory.startswith("/build")or ".."in directory.split("/")or not re.fullmatch(r"tests/[a-z0-9_]+-[a-f0-9]{16}",row.get("file","")):
                if(job.get("affected_tests")or{}).get("scope")=="affected":job["affected_tests"]={"scope":"full","reason":"a test program could not be placed"}
                return full
            key=self.test_pass_key(blob,row,runtime,support)
            entry={"file":row["file"],"directory":directory,"key":key}
            (skipped if not run_all and (ledger/(key+".json")).is_file()else run).append(entry)
        job["test_selection"]={"run":len(run),"skipped":len(skipped),"runtime_inputs_sha256":runtime}
        return {"argv":self.suite_script(run,skipped,threads,retry_first_tests(job),always_tests(job)),"skipped":skipped,"run":run}
    @staticmethod
    def suite_script(run,skipped,threads,first=(),always=()):
        """The suite: doctests, then each test executable. first (a retry of a failed release, retry_first_tests):
        before anything else, run those tests alone in the executable that lists them, so a retry still broken
        fails within seconds; the full suite then runs exactly as without them. always (a release ahead of its tests, always_tests):
        the top-level program runs the tests with these parts in their names first, then all its others, and the doctests
        follow the other programs: compiling them takes longer than those, and the release need not wait for them."""
        export='export LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"'
        doctests="cargo test --workspace --locked --offline --doc -- "+threads
        script=["set -e",*([]if always else[doctests]),export]
        if first and run:
            entries=" ".join(shlex.quote(entry["directory"]+"|"+entry["file"])for entry in run)
            script=["set -e",export,
                "retry_first() { for e in "+entries+"; do d=${e%%|*}; f=${e#*|}; "
                "if /output/artifacts/$f --list 2>/dev/null | grep -Fxq \"$1: test\"; then "
                "(cd \"$d\" && /output/artifacts/$f --exact \"$1\" --test-threads=1) || "
                "{ echo \"Retry: $1 still fails (it failed in the previous release of this task)\"; exit 101; }; return 0; fi; done; "
                "echo \"Retry: $1 is no longer a test; skipped\"; }",
                *("retry_first "+shlex.quote(name)for name in first),
                *([]if always else[doctests])]
        # Lane steps last: in lanes their markers print last (sidekick_suite_argv).
        order=sorted(run,key=lambda entry:Executor.lane_step(entry["file"]))
        for entry in [*order,None]:
            if always and(entry is None or Executor.lane_step(entry["file"]))and doctests not in script:script.append(doctests)
            if entry is None:break
            program="/output/artifacts/"+entry["file"]+" "
            parts=[" ".join(always)+" "+threads," ".join("--skip "+name for name in always)+" "+threads]if always and Executor.lane_step(entry["file"])else[threads]
            script.append("cd "+shlex.quote(entry["directory"])+" && "+" && ".join(program+part for part in parts))
        for entry in skipped:
            script.append("echo "+shlex.quote("skipped "+entry["file"].removeprefix("tests/")+": identical executable and inputs already passed"))
        return ["sh","-c","\n".join(script)]
    def early_suite_argv(self,output,rows,job=None):
        """The suite script test_selection(run_all=True) will give once the manifest exists, built from the test
        compile's own list so the sidekick can start before the executables reach this server."""
        threads="--test-threads="+str(self.tuning("test_threads",TEST_THREADS))
        full=["cargo","test","--workspace","--locked","--offline","--",threads]
        metadata_path=output/"dependency-metadata.json"
        if not metadata_path.is_file():return full
        metadata=self.metadata_receipt(metadata_path)
        directories={p.get("id"):posixpath.dirname(p.get("manifest_path",""))for p in metadata.get("packages",[])if p.get("source")is None}
        run=[]
        for row in sorted(self.affected_rows(job,rows,metadata),key=lambda r:r["file"]):
            directory=directories.get(row.get("package_id"),"")
            if not directory.startswith("/build")or ".."in directory.split("/")or not re.fullmatch(r"tests/[a-z0-9_]+-[a-f0-9]{16}",row["file"]):return full
            run.append({"file":row["file"],"directory":directory})
        return self.suite_script(run,[],threads,retry_first_tests(job or{}),always_tests(job or{}))
    @staticmethod
    def sidekick_test_rows(metadata):
        """The test executables (profile.test) of the test compile, as manifest rows: file, package and target path."""
        rows={}
        for line in metadata.read_text().splitlines():
            value=json.loads(line)
            executable=value.get("executable")if value.get("reason")=="compiler-artifact"else None
            if not executable or (value.get("profile")or{}).get("test")is not True:continue
            name=Path(executable).name
            if not executable.startswith("/output/target/debug/")or ".."in Path(executable).parts or not re.fullmatch(r"[a-z0-9_]+-[a-f0-9]{16}",name):raise ValueError("Sidekick test executable identity")
            rows["tests/"+name]={"file":"tests/"+name,"package_id":value.get("package_id"),"source":executable.removeprefix("/output/")}
        return list(rows.values())

    # --- Test-skip shadow mode (README "Test-skip shadow mode"): record only, nothing is skipped by it ---
    @staticmethod
    def trace_paths(text):
        """One executable's trace log as {workspace path relative to /build: kinds}; r opened, s checked, d listed."""
        paths={}
        for line in text.splitlines():
            kind,_,path=line.partition(" ")
            if kind not in("r","s","d"):continue
            path=posixpath.normpath(path)
            if path!="/build"and not path.startswith("/build/"):continue
            relative=path.removeprefix("/build").lstrip("/")
            paths.setdefault(relative,set()).add(kind)
        return {path:"".join(sorted(kinds))for path,kinds in paths.items()}
    @staticmethod
    def trace_fingerprint(application,relative,kinds,cache):
        """What a traced path holds now: its bytes, its listing when listed, or that it is absent."""
        key=(relative,bool(set(kinds)&{"d","r"}))
        if key in cache:return cache[key]
        path=Path(application)/relative if relative else Path(application)
        try:
            if path.is_symlink():value="link:"+os.readlink(path)
            elif path.is_file():value="file:"+hashlib.sha256(path.read_bytes()).hexdigest()
            # A directory opened (openat + fdopendir, as walkdir, ignore and glob do) or listed counts by its listing.
            elif path.is_dir():value="dir:"+hashlib.sha256("\n".join(sorted(os.listdir(path))).encode()).hexdigest()if set(kinds)&{"d","r"}else"dir"
            else:value="absent"
        except OSError as error:value="error:"+type(error).__name__
        cache[key]=value;return value
    @staticmethod
    def step_seconds(text,steps):
        """Seconds each step's tests reported ("finished in"), from the output between its marker and the one before."""
        seconds={};start=0
        for match in re.finditer("^"+re.escape(SUITE_MARK)+r"(\S+)$",text,re.M):
            if match[1]in steps and match[1]not in seconds:
                seconds[match[1]]=round(sum(float(x)for x in re.findall(r"finished in ([0-9.]+)s",text[start:match.start()])),3)
                start=match.end()
        return seconds
    def shadow_identity(self,blob,sha256,support):
        """The narrow key's fixed part: executable bytes, helper programs and the environment proof without the
        whole-source digest; the files it read are added per path."""
        proof={k:v for k,v in self.test_proof(blob).items()if k not in("source_sha256","executor_sha256")}
        proof["environment_version"]=SHADOW_ENV_VERSION
        return hashlib.sha256(json.dumps({"binary":sha256,"support":support,"proof":proof},sort_keys=True).encode()).hexdigest()
    @staticmethod
    def trace_archive(path):
        """{executable step: trace log text} from the suite's test-trace.tar, or None when the run was not traced."""
        try:
            if not path.is_file()or path.is_symlink():return None
            logs={};enabled=False;total=0
            with tarfile.open(path)as tar:
                for member in tar:
                    if not member.isfile():continue
                    total+=member.size
                    if total>SHADOW_TRACE_BYTES:return None
                    name=member.name.removeprefix("./")
                    if name=="test-trace/.enabled":enabled=True;continue
                    found=re.fullmatch(r"test-trace/([a-z0-9_]+-[a-f0-9]{16})\.log",name)
                    if found:logs["tests/"+found[1]]=tar.extractfile(member).read().decode("utf-8","replace")
            return logs if enabled else None
        except (OSError,tarfile.TarError,ValueError):return None
    def test_skip_shadow(self,job,blob,application,output,selection,manifest,text,first_done,passed):
        """Record what the narrower pass key would have skipped in this run, and how each executable did.

        would_skip: an earlier traced pass of the same executable, helpers and environment proof read files that
        all hold the same bytes, listings and existence now. outcome: passed, failed, failed_then_passed_on_rerun
        or not_run. A would_skip whose executable failed is a wrong skip. Only a fully passing traced run records
        the files each executable read. Never raises; never changes what runs or what the release decides."""
        root=Path(self.config["state_root"])/"test-skip-shadow";index=root/"index"
        index.mkdir(parents=True,exist_ok=True)
        rows={row.get("file"):row for row in manifest.get("tests",[])}
        support=sorted(item.get("sha256","")for item in [manifest.get("support")or{},*manifest.get("additional_support",[])])
        order=[Executor.suite_step(line)for line in(selection["argv"][2].split("\n")if selection["argv"][:2]==["sh","-c"]else[])]
        order=[step for step in order if step and step!="doctests"]
        failed=None if first_done is None else next((step for step in order if step not in first_done),None)
        seconds=Executor.step_seconds(text or"",order+["doctests"])
        traces=Executor.trace_archive(output/"test-trace.tar")if passed else None
        cache={};entries=[];wrong=[];pending=[]
        for entry in selection.get("run",[]):
            step=entry["file"];row=rows.get(step)or{}
            identity=self.shadow_identity(blob,row.get("sha256"),support)
            record=index/(identity+".json");would=False
            try:earlier=json.loads(record.read_text())if record.is_file()else None
            except (OSError,ValueError):earlier=None
            if earlier is None:reason="no earlier traced pass of this executable, helpers and environment"
            else:
                changed=[path for path,seen in earlier["paths"].items()
                         if Executor.trace_fingerprint(application,path,seen["kinds"],cache)!=seen["fingerprint"]]
                would=not changed
                reason=("unchanged since job %s; %d files read"%(earlier.get("job_id","?")[:8],len(earlier["paths"]))if would
                        else"%d of %d files read changed (first: %s)"%(len(changed),len(earlier["paths"]),changed[0][:120]))
            if first_done is None:outcome="passed"if passed else"not_run"
            elif step in first_done:outcome="passed"
            elif step==failed:outcome="failed_then_passed_on_rerun"if passed else"failed"
            else:outcome="passed"if passed else"not_run"
            entries.append({"file":step,"would_skip":would,"reason":reason[:200],"outcome":outcome,"seconds":seconds.get(step)})
            if would and outcome.startswith("failed"):wrong.append({"file":step,"outcome":outcome})
            pending.append((step,record,outcome))
        # Written only after every entry was judged: two entries with one identity (the same executable bytes)
        # must not judge each other on this run's own trace (proof run aba506b0).
        for step,record,outcome in pending:
            if traces is not None and step in traces and outcome=="passed":
                paths=Executor.trace_paths(traces[step])
                value={"job_id":job["job_id"],"at":time.time(),"file":step,"paths":{path:{"kinds":kinds,"fingerprint":Executor.trace_fingerprint(application,path,kinds,cache)}for path,kinds in paths.items()}}
                temporary=record.with_name(".%s.%d.%s.new"%(record.name,os.getpid(),uuid.uuid4().hex[:8]))
                temporary.write_text(json.dumps(value,sort_keys=True));os.replace(temporary,record)
        held=sorted(index.glob("*.json"),key=lambda path:path.stat().st_mtime)
        for old in held[:-SHADOW_INDEX_KEEP]:old.unlink(missing_ok=True)
        skipped=[e for e in entries if e["would_skip"]]
        summary={"traced":traces is not None,"executables":len(entries),"would_skip":len(skipped),
                 "would_save_seconds":round(sum(e["seconds"]or 0 for e in skipped),3),"wrong_skips":wrong,
                 "existing_rule_skipped":len(selection.get("skipped",[])),"suite_passed":passed}
        line={"job_id":job["job_id"],"at":round(time.time(),3),"release_mode":job.get("release_mode","dev"),**summary}
        with open(root/"ledger.jsonl","a")as ledger:ledger.write(json.dumps(line,sort_keys=True)+"\n")
        job["test_skip_shadow"]={**summary,"entries":entries}
        return job["test_skip_shadow"]
    def shadow_switch_path(self):
        return Path(self.config["state_root"])/"coordination"/"test-skip-shadow.json"
    def shadow_on(self,job):
        """Whether this job's suite is traced and recorded. The live switch (buildctl test-skip-shadow, read at each
        job start, no restart) wins: on for every job, or only for the tasks it names; without it, the installed
        setting scheduler.test_skip_shadow (default off). Decided once per job, so its suite and record agree."""
        if "test_skip_shadow_on"not in job:
            try:live=json.loads(self.shadow_switch_path().read_text())
            except (OSError,ValueError):live=None
            if isinstance(live,dict)and isinstance(live.get("enabled"),bool):
                on=live["enabled"]or job.get("task_id")in(live.get("tasks")or[])
            else:on=self.tuning("test_skip_shadow",False)is True
            job["test_skip_shadow_on"]=on
        return job["test_skip_shadow_on"]
    def record_test_skip_shadow(self,job,blob,application,output,selection,manifest,text,first_done,passed):
        """test_skip_shadow when it is on for this job; any error is recorded on the job and nothing else changes."""
        if not self.shadow_on(job)or job.get("test_rg_missing")or not selection or selection["argv"][:2]!=["sh","-c"]or not manifest:return None
        try:return self.test_skip_shadow(job,blob,application,output,selection,manifest,text,first_done,passed)
        except PermissionError:raise
        except Exception as error:
            job["test_skip_shadow"]={"error":(type(error).__name__+": "+str(error))[:300]};return None

    def record_test_passes(self,job,selection):
        """After the whole suite passed, remember each executable that ran so an identical one is skipped."""
        if job.get("test_rg_missing"):return
        ledger=Path(self.config["state_root"])/"test-pass-ledger"
        for entry in selection["run"]:
            path=ledger/(entry["key"]+".json")
            # Unique per writer: jobs finishing at once can record the same pass.
            temporary=path.with_name(".%s.%d.%s.new"%(path.name,os.getpid(),uuid.uuid4().hex[:8]))
            temporary.write_text(json.dumps({"job_id":job["job_id"],"file":entry["file"],"at":time.time()}))
            os.replace(temporary,path)

    def retain_test_manifest(self,output,artifacts):
        """Retain Cargo-attested tests and exact debug support; never substitute optimized binaries."""
        metadata=output/"test-artifacts.json"
        if metadata.is_symlink()or not metadata.is_file()or metadata.stat().st_size>32*1024*1024:raise ValueError("Cargo test metadata identity")
        tests=[];support=None;additional_support=[];official_records={};folder=artifacts/"tests";folder.mkdir()
        for line in metadata.read_text().splitlines():
            if len(line)>1024*1024:raise ValueError("Cargo test metadata line bound")
            value=json.loads(line)
            if value.get("reason")!="compiler-artifact"or not value.get("executable"):continue
            target=value["target"];executable=value["executable"]
            test=value.get("profile",{}).get("test")is True
            official=not test and target.get("name")in SERVICE_SOURCES and SERVICE_SOURCES[target["name"]]==target.get("src_path") and target.get("kind")==["bin"]
            if not test and not official:continue
            expected="/output/target/debug/"
            if not executable.startswith(expected)or ".."in Path(executable).parts:raise ValueError("Cargo test executable escaped fixed target")
            source=output/"target/debug"/executable.removeprefix(expected)
            if source.is_symlink()or not source.is_file():raise ValueError("Cargo test executable identity")
            with source.open("rb")as stream:
                if stream.read(4)!=b"\x7fELF":raise ValueError("Cargo test executable identity")
            if test:
                name=source.name
                if not re.fullmatch(r"[a-z0-9_]+-[a-f0-9]{16}",name):raise ValueError("Cargo test executable name")
                destination=folder/name;record={"file":"tests/"+name,"package_id":value["package_id"],"target_name":target["name"],"source_path":target["src_path"],"kind":target["kind"]};tests.append(record)
            else:
                binary=target["name"];destination=artifacts/"test-support/debug"/binary;destination.parent.mkdir(parents=True,exist_ok=True)
                record={"file":"test-support/debug/"+binary,"destination":"target/debug/"+binary,"package_id":value["package_id"],"source_path":target["src_path"],"profile":"debug"}
                if binary in official_records:
                    with source.open("rb")as stream:source_hash=hashlib.file_digest(stream,"sha256").hexdigest()
                    if official_records[binary]!=record or source_hash!=self.file_sha256(destination):raise ValueError("Repeated official service provenance changed")
                    continue
                official_records[binary]=record.copy()
                if binary=="webagent-context-service":support=record
                else:additional_support.append(record)
            shutil.copyfile(source,destination);destination.chmod(0o555);record["sha256"]=self.file_sha256(destination)
        if not support or not any(item["target_name"]=="service"and item["kind"]==["test"]and item["source_path"]=="/build/crates/context-service/tests/service.rs"and item["package_id"]==support["package_id"]for item in tests):raise ValueError("Official service integration/support provenance missing")
        manifest={"schema_version":1,"tests":sorted(tests,key=lambda item:item["file"]),"support":support,"additional_support":additional_support}
        (artifacts/"test-manifest.json").write_text(json.dumps(manifest,sort_keys=True)+"\n")
        return manifest
    def test_manifest(self,artifacts):
        """Reject incomplete, changed or provenance-mismatched retained test closures before replay."""
        value=self.metadata_receipt(artifacts/"test-manifest.json")
        if value.get("schema_version")!=1 or not value.get("tests")or not isinstance(value.get("support"),dict):raise ValueError("Retained test manifest incomplete")
        support=value["support"]
        if support.get("file")!="test-support/debug/webagent-context-service"or support.get("destination")!="target/debug/webagent-context-service"or support.get("profile")!="debug"or support.get("source_path")!="/build/crates/context-service/src/main.rs":raise ValueError("Retained support provenance invalid")
        if not any(item.get("target_name")=="service"and item.get("kind")==["test"]and item.get("source_path")=="/build/crates/context-service/tests/service.rs"and item.get("package_id")==support.get("package_id")for item in value["tests"]):raise ValueError("Retained integration provenance missing")
        extra=value.get("additional_support",[])
        if not isinstance(extra,list)or len(extra)>len(SERVICE_SOURCES)-1:raise ValueError("Service support inventory incomplete")
        seen=set()
        for item in extra:
            binary=item.get("destination","").removeprefix("target/debug/")
            source=SERVICE_SOURCES.get(binary)
            if binary=="webagent-context-service"or binary in seen or source is None or item.get("file")!="test-support/debug/"+binary or item.get("destination")!="target/debug/"+binary or item.get("profile")!="debug"or item.get("source_path")!=source:raise ValueError("Service support provenance invalid")
            seen.add(binary)
            related=[test for test in value["tests"]if test.get("kind")==["test"]and test.get("source_path","").startswith(source.split("/src/")[0]+"/tests/")]
            if related and not all(test.get("package_id")==item.get("package_id")for test in related):raise ValueError("Service integration provenance invalid")
        for binary,source in SERVICE_SOURCES.items():
            if binary=="webagent-context-service":continue
            if any(test.get("kind")==["test"]and test.get("source_path","").startswith(source.split("/src/")[0]+"/tests/")for test in value["tests"])and binary not in seen:raise ValueError("Service support inventory incomplete")
        support_files={item["file"]for item in [support,*extra]}
        # Each folder is hashed once, every file in it from its own bytes. Hashing the whole folder for each of its 102
        # files took 36.9 s, twice in every release that reuses a build (12-21 ea410210); once takes under 2 s.
        folders={}
        def recorded(path):
            if path.parent not in folders:folders[path.parent]=self.artifact_hashes(path.parent)
            return folders[path.parent].get(path.name)
        names=[]
        for item in [*value["tests"],support,*extra]:
            name=item.get("file","")
            if name in names or not(name in support_files or re.fullmatch(r"tests/[a-z0-9_]+-[a-f0-9]{16}",name)):raise ValueError("Retained test path invalid")
            names.append(name);path=artifacts/name
            if path.is_symlink()or not path.is_file()or path.stat().st_nlink!=1 or not item.get("sha256")or recorded(path)!=item["sha256"]:raise ValueError("Retained test output changed")
        if {p.relative_to(artifacts).as_posix()for p in (artifacts/"tests").iterdir()}!={item["file"]for item in value["tests"]}:raise ValueError("Retained test manifest inventory mismatch")
        return value
    @staticmethod
    def linked_test_binary(manifest):
        """The retained unit-test executable of the root app binary, in its default (linked) features."""
        found=[item["file"]for item in manifest["tests"]if item.get("target_name")=="webagent-v3"and item.get("kind")==["bin"]and item.get("source_path")=="/build/src/main.rs"]
        if len(found)!=1:raise ValueError("Linked root test binary missing")
        return "/output/artifacts/"+found[0]
    @staticmethod
    def restore_test_support(output,artifacts,manifest):
        """Restore only attested debug support at Cargo's fixed integration-test executable path."""
        debug=output/"target/debug";debug.mkdir(parents=True,exist_ok=True)
        for item in [manifest["support"],*manifest.get("additional_support",[])]:
            target=output/item["destination"];shutil.copyfile(artifacts/item["file"],target);target.chmod(0o555)
    def attest_release_base(self,job,blob):
        """Re-attest the deferred publication rebase before expensive work; optional on non-broker runners."""
        attest=getattr(self.runner,"attest_release_base",None)
        if attest is not None:attest(job,blob)
    @staticmethod
    def base_test_directory(application,row):
        """The /build-relative package directory used to run a retained test executable."""
        source=str(row.get("source_path")or"")
        if not source.startswith("/build/"):return""
        path=application/source.removeprefix("/build/")
        for parent in [path.parent,*path.parents]:
            if parent==application.parent:break
            if (parent/"Cargo.toml").is_file():
                try:relative=parent.relative_to(application)
                except ValueError:return""
                return""if relative.as_posix()=="."else relative.as_posix()
        return""
    BASE_TEST_SCRIPT=r'''set -u
export LD_LIBRARY_PATH="$(rustc --print target-libdir)${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
mkdir -p /output/base-compare
# DEADLINE (epoch seconds, optional): past it a test is stopped and named TIMEOUT, never FAILED.
run() {
  if [ -z "${DEADLINE:-}" ]; then "$@"; return; fi
  left=$((DEADLINE - $(date +%s)))
  [ "$left" -gt 0 ] || return 124
  timeout -k 1 "$left" "$@"
}
for b in /output/artifacts/tests/*; do
  [ -x "$b" ] || continue
  base=$(basename "$b")
  run "$b" --list > "/output/base-compare/$base.list" 2>/dev/null || true
done
for name in "$@"; do
  found=0
  for b in /output/artifacts/tests/*; do
    [ -x "$b" ] || continue
    base=$(basename "$b")
    if grep -Fxq "$name: test" "/output/base-compare/$base.list"; then
      found=1
      dir=$(cat "/output/base-compare-dirs/$base" 2>/dev/null || true)
      if [ -n "$dir" ]; then
        (cd "/build/$dir" && run "$b" --exact "$name" --test-threads=1) > "/output/base-compare/current.log" 2>&1
      else
        run "$b" --exact "$name" --test-threads=1 > "/output/base-compare/current.log" 2>&1
      fi
      code=$?
      if [ $code -eq 0 ] && grep -Fq "test $name ... ok" "/output/base-compare/current.log"; then
        echo "BASE_TEST_PASSED $name"
      elif [ -n "${DEADLINE:-}" ] && [ "$(date +%s)" -ge "$DEADLINE" ]; then
        echo "BASE_TEST_TIMEOUT $name"
      else
        echo "BASE_TEST_FAILED $name"
      fi
      break
    fi
  done
  [ $found -eq 1 ] && continue
  if [ -n "${DEADLINE:-}" ] && [ "$(date +%s)" -ge "$DEADLINE" ]; then echo "BASE_TEST_TIMEOUT $name"; else echo "BASE_TEST_MISSING $name"; fi
done
exit 0
'''
    def rerun_failed_tests_alone(self,job,failed_tests,application,output,artifacts):
        """Run each failing Rust test once more on its own (one thread) in the candidate's own
        test executables. A test that passes alone is reported flaky; the job still fails.
        Best effort and bounded: missing evidence returns unavailable, never changes the failure."""
        failed_tests=list(dict.fromkeys(failed_tests or []))[:BASE_TEST_COMPARE_LIMIT]
        result={"status":"unavailable","tests":{},"flaky":[],"reason":""}
        if not failed_tests:result["reason"]="no failing Rust test names";return result
        if job.get("revoked") or job.get("cancel_request"):result["reason"]="job is revoked; rerun skipped";return result
        try:
            manifest=self.test_manifest(artifacts)
            self.restore_test_support(output,artifacts,manifest)
            dirs=output/"base-compare-dirs";dirs.mkdir(parents=True,exist_ok=True)
            for row in manifest.get("tests",[]):
                file=str(row.get("file")or"")
                if not file.startswith("tests/")or"/"in file.removeprefix("tests/"):continue
                (dirs/file.removeprefix("tests/")).write_text(self.base_test_directory(application,row))
            logs=self.phase(job,"test","test",application,output,["sh","-c",self.BASE_TEST_SCRIPT,"rerun-alone",*failed_tests],
                            "engine:rust1.90:rerun-alone",BASE_TEST_RUN_SECONDS)
        except Exception as error:
            result["reason"]=("rerun failed: "+(getattr(error,"log",None)or str(error)))[:220];return result
        outcomes={}
        for line in logs.splitlines():
            match=re.match(r"^BASE_TEST_(PASSED|FAILED|MISSING) (.+)$",line)
            if match and match[2]in failed_tests:outcomes[match[2]]={"PASSED":"passed","FAILED":"failed","MISSING":"unknown"}[match[1]]
        result["tests"]={name:outcomes.get(name,"unknown")for name in failed_tests}
        result["flaky"]=[name for name in failed_tests if result["tests"][name]=="passed"]
        result.update(status="rerun",reason="")
        return result
    def source_without_the_change(self,job):
        """(source, files): what this release would be without its own changes, and the other files that moved since the
        published release it started from (admitted_base.tar; base.tar is what the task was written on). Code the job
        changed has the published bytes. A live file counts as frozen in the candidate, live edits included; one the
        change edits goes back to what its author started from, and when somebody else edited it live as well, no saved
        version is without only this change: refused. All refusals are ValueError in words for the release's owner."""
        state=Path(self.config["state_root"]);folder=state/job["job_id"];blobs={}
        # _rebase_after_ui moves a release onto a newer one but keeps the first admitted_base.tar: refused, not guessed.
        for name,recorded in(("admitted_base.tar","base_inputs_sha256"),("candidate.tar","inputs_sha256")):
            if not(folder/name).is_file():raise ValueError("the saved source of this release is gone")
            blobs[name]=(folder/name).read_bytes()
            if self.runner.execution_source_digest_blob(blobs[name])!=job.get(recorded):
                raise ValueError("another release went live while this one was built, and what it was moved onto is not saved for this")
        published,candidate=(self.runner.execution_entries(blob)for blob in blobs.values())
        own=set(job.get("changed_paths")or());live=self.runner.execution_live(candidate)
        body=lambda files,name:files.get(name,(0,None))[1]
        edits={}  # live file -> (before, after) of every task in this release that changed it
        for part in job.get("merge_members")or[job["job_id"],*(job.get("batch_members")or[])]:
            if not all((state/part/name).is_file()for name in("base.tar","task.tar")):raise ValueError("the saved source of this release is gone")
            before,after=(self.runner.execution_entries((state/part/name).read_bytes())for name in("base.tar","task.tar"))
            for name in set(before)|set(after):
                if live(name)and body(before,name)!=body(after,name):edits.setdefault(name,[]).append((before,after))
        files={}
        for name in set(published)|set(candidate)|set(edits):
            if name in edits:
                (before,after),*more=edits[name]
                if more or body(after,name)!=body(candidate,name):
                    raise ValueError("somebody else also edited a file of this change: "+name.removeprefix("v3/"))
                source=before
            else:source=published if name in own and not live(name)else candidate
            if name in source:files[name]=source[name]
        moved=sorted(name for name in set(published)|set(files)if body(published,name)!=body(files,name))
        return self.runner.execution_archive(files),moved
    def kept_tests_built_from_other(self,blob,mode,moved):
        """The live files that alone keep a finished build's tests from standing for `blob`: they were compiled in with
        other bytes. Empty when no kept build is that close."""
        files=self.runner.execution_entries(blob);rust=self.rust_inputs(files);moved=set(moved);found=[]
        for path in(Path(self.config["state_root"])/"engine-artifacts").glob("*.json"):
            try:value=json.loads(path.read_text())
            except(OSError,ValueError):continue
            if value.get("recipe")!=self.compiler_recipe()or value.get("rust_inputs")!=rust or value.get("release_mode","dev")!=mode:continue
            other=sorted(name for name,sha in value["compiled_inputs"].items()if name not in files or hashlib.sha256(files[name][1]).hexdigest()!=sha)
            if other and set(other)<=moved:found.append(other)
        return min(found,key=len,default=[])
    def compare_failed_tests_to_base(self,job,failed_tests,root,extract):
        """Does each failing Rust test also fail without this release's change? Best effort, within
        BASE_TEST_COMPARE_SECONDS, never compiling: only the kept tests of an earlier build with exactly that source
        answer. Otherwise `reason` says in plain words why not; the release's own failure never changes.
        One pass proves nothing about a test that fails only sometimes: a test that passed when run again alone is not
        compared, and "caused by this task" also needs that second failure (rust_test_rerun)."""
        again=(job.get("rust_test_rerun")or{}).get("tests")or{}
        named=list(dict.fromkeys(failed_tests or []))[:BASE_TEST_COMPARE_LIMIT];failed_tests=[name for name in named if again.get(name)!="passed"]
        result={"status":"unavailable","published":{},"tests":{},"reason":""}
        def unavailable(reason):
            result["status"]="unavailable";result["reason"]=reason[:300];return result
        if not named:return result
        if not failed_tests:return unavailable("run again alone it passed, so it fails only sometimes")
        if job.get("revoked") or job.get("cancel_request"):return unavailable("the release was cancelled")
        started=time.monotonic();deadline=started+BASE_TEST_COMPARE_SECONDS
        late="it took longer than its limit of %d seconds"%BASE_TEST_COMPARE_SECONDS
        temporary=root/("published-base-"+uuid.uuid4().hex)
        base_source=temporary/"source";base_output=temporary/"output"
        try:
            try:base_blob,moved=self.source_without_the_change(job)
            except(OSError,ValueError)as error:return unavailable(str(error))
            result["published"]={"source_sha256":job["base_inputs_sha256"]};result["live_changed"]=[name.removeprefix("v3/")for name in moved][:20]
            base_app_blob=self.runner.execution_application_blob(base_blob)
            # A fast and a full dev build make their test programs the same way, so either answers; a stable one does not.
            mode=job.get("release_mode","dev");modes=[mode]if mode=="stable"else[mode,"light"if mode=="dev"else"dev"]
            temporary.mkdir(parents=True);base_output.mkdir(parents=True);cached=None
            for kept in modes:
                cached=cached or self.cached_engine(base_app_blob,base_output,kept,deadline)
            if time.monotonic()>=deadline:return unavailable(late)
            if not cached:
                other=min(filter(None,(self.kept_tests_built_from_other(base_app_blob,kept,moved)for kept in modes)),key=len,default=[])
                other=[name.removeprefix("v3/")for name in other]
                if other:
                    result["suspect_live"]=other[:20]
                    return unavailable("the kept tests were built before a settings file was edited live, and that edit may be the cause: "+", ".join(other[:5]))
                return unavailable("no finished build of the source without this change is kept, and it is not compiled just for this")
            artifacts,old=cached
            extract(base_source,base_app_blob);base_application=base_source/"v3"
            manifest=self.test_manifest(artifacts);self.restore_test_support(base_output,artifacts,manifest)
            result["artifacts"]="cached";result["source_job_id"]=old.get("job_id")
            dirs=base_output/"base-compare-dirs";dirs.mkdir(parents=True,exist_ok=True)
            for row in manifest.get("tests",[]):
                file=str(row.get("file")or"")
                if not file.startswith("tests/")or"/"in file.removeprefix("tests/"):continue
                (dirs/file.removeprefix("tests/")).write_text(self.base_test_directory(base_application,row))
            left=deadline-time.monotonic()
            if left<=1:return unavailable(late)
            # The script stops itself at DEADLINE, so tests already run keep their answer; phase_deadline also ends the
            # wait for a place and the container's start, which otherwise have limits of their own (minutes).
            context=getattr(self.runner,"job_context",None)
            try:
                if context is not None:context.phase_deadline=deadline
                logs=self.phase(job,"test","test",base_application,base_output,
                                ["sh","-c","DEADLINE=%d\n"%int(time.time()+left)+self.BASE_TEST_SCRIPT,"base-compare",*failed_tests],
                                "engine:rust1.90:base-compare",left)
            finally:
                if context is not None:context.phase_deadline=None
            outcomes={}
            for line in logs.splitlines():
                match=re.match(r"^BASE_TEST_(PASSED|FAILED|MISSING|TIMEOUT) (.+)$",line)
                if match and match[2]in failed_tests:
                    outcomes[match[2]]=match[1]
            result["tests"]={name:{"PASSED":"passed","FAILED":"failed"}.get(outcomes.get(name),"unknown")for name in failed_tests}
            single=[name for name in failed_tests if result["tests"][name]=="passed"and again.get(name)!="failed"]
            for name in single:result["tests"][name]="unknown"
            passed=[name for name in failed_tests if result["tests"][name]=="passed"]
            failed=[name for name in failed_tests if result["tests"][name]=="failed"]
            unknown=[name for name in failed_tests if result["tests"][name]=="unknown"]
            result["passed"]=passed;result["failed"]=failed;result["unknown"]=unknown
            if single and not passed and not failed:
                return unavailable("it passes without this change, but was not run a second time with it, so it may fail only sometimes")
            if not passed and not failed:
                return unavailable(late if "TIMEOUT"in outcomes.values()else"the failing tests do not exist without this change")
            if passed and not failed and not unknown:verdict="caused_by_task"
            elif failed and not passed and not unknown:verdict="pre_existing"
            else:verdict="mixed"
            result.update(status="compared",verdict=verdict)
            return result
        except Exception as error:
            if time.monotonic()>=deadline:return unavailable(late)
            return unavailable("the comparison itself failed: "+(getattr(error,"log",None)or str(error))[:220])
        finally:
            shutil.rmtree(temporary,ignore_errors=True)
    def engine(self,job,blob,extract,digest,defer_tests=False):
        """_engine; a failure before its tests settle gives the warm target back or discards it (warm_target_return).
        A release first joins an early release job for the same inputs (README "Early release work"; a hook the broker
        sets): it only waits. What is reused is decided by _engine's own evidence checks, as for any other record."""
        join=getattr(self.runner,"early_release_join",None)if job.get("operation")=="build_deploy"else None
        joined=join(job,digest(self.runner.execution_application_blob(blob)))if callable(join)else None
        try:
            value=self._engine(job,blob,extract,digest,defer_tests)
            if joined is None:return value
            def result():
                try:return value[1].result()
                finally:joined()
            if defer_tests:return value[0],types.SimpleNamespace(result=result)
            joined();return value
        except BaseException as error:
            if joined is not None:joined()
            self.warm_target_return(job,error);raise
    def _engine(self,job,blob,extract,digest,defer_tests=False):
        """Compile/test once, retain input attestations and produce the complete existing image artifact set.

        With defer_tests the second value is a handle whose result() returns the log: a replay of
        retained tests, or on a dev compile the test half still running, then runs beside packaging, and
        verified.json and the compiler cache entry exist only after result() passed."""
        job["artifact_component"]="engine"
        context_blob=blob;self.attest_release_base(job,context_blob)
        blob=self.runner.execution_application_blob(blob);legacy_automation=self.validate_compiler_recipe(blob)
        root=Path(self.config["state_root"])/"execution"/job["job_id"];source=root/"source";output=root/"output"
        if (root/"verified.json").exists():
            receipt=json.loads((root/"verified.json").read_text())
            if receipt["inputs_sha256"]!=digest(blob):raise ValueError("Artifact source changed")
            if self.artifact_hashes(output/"artifacts")!=receipt["artifacts"]:raise ValueError("Retained artifact changed")
            if receipt.get("test_proof")!=self.test_proof(blob,job):raise ValueError("Retained verification recipe/environment changed; reconcile through a successor")
            return output/"artifacts",(Executor.finished(receipt["log"])if defer_tests else receipt["log"])
        job.pop("compile_reused",None)  # from an earlier run of this job; this one may compile (#567)
        job["compiler_recipe"]=self.compiler_recipe()
        blob=self.runner.execution_application_blob(blob)
        root.mkdir(parents=True,exist_ok=True);extract(source,blob);application=source/"v3";output.mkdir(exist_ok=True)
        stable_release=job.get("release_mode")=="stable";job["cargo_incremental"]=not stable_release
        light_release=job.get("release_mode")=="light";profile=live_profile(job.get("release_mode","dev"))
        cached=self.cached_engine(blob,output,job.get("release_mode","dev"))
        if cached:
            artifacts,old=cached;logs="Verified compiler artifacts reused; locked Rust tests previously passed on identical compiled inputs.\n"
            manifest=self.test_manifest(artifacts)
            self.restore_test_support(output,artifacts,manifest)
            reused_tests=old.get("test_proof")==self.test_proof(blob)and isinstance(old.get("test_log"),str)
            if self.early_release_job(job):
                # Nothing to add: the release finds this record itself (and replays the tests when it has no test proof).
                raise EarlyReleaseUnused("a finished build of these inputs is already kept (job "+old["job_id"][:8]+")")
            job["compile_reused"]=old["job_id"]  # no compile follows, so checks need not wait for one (#567)
            def verify(logs):
                if reused_tests:
                    job["test_reuse"]={"source_job_id":old["job_id"],"binding":old["test_proof"],"decision":"reused_completed_workspace_suite"}
                    logs="Exact source, toolchain and fixture proof matched; complete workspace test evidence reused from "+old["job_id"]+".\n"+old["test_log"]
                else:
                    logs+=self.focused_tests(job,application,output,retained=artifacts)
                    binaries=sorted((artifacts/"tests").iterdir())
                    for binary in binaries:
                        if not re.fullmatch(r"[a-z0-9_]+-[a-f0-9]{16}",binary.name):raise ValueError("Cached test executable name invalid")
                    replay="";done=[];sidekick=self.sidekick(job);state={}
                    if sidekick:
                        try:
                            self.sidekick_claim(job,sidekick,state)
                            replay=self.sidekick_replay(job,application,output,artifacts,manifest,sidekick,state);done=[b.name for b in binaries]
                        except PermissionError:
                            self.sidekick_release(sidekick,job,"cancelled");raise
                        except Exception as error:
                            final=self.sidekick_note(job,sidekick,error,state,"suite"if state.get("held")else"claim",mode="replay")
                            self.sidekick_release(sidekick,job,"fallback")
                            if final and not self.sidekick_recheck(job,application,output,state):raise
                            replay=state.get("partial","");done=[name.removeprefix("tests/")for name in state.get("done")or[]]
                            logs+="Broker sidekick did not finish the replay ("+job["sidekick"]["reason"][:200]+"); "+("its failing tests passed when re-run here (a false alarm); "if job["sidekick"].get("recheck")=="passed"else"")+("kept %d, the rest replay here.\n"%len(done)if done else"it replays here.\n")
                        else:
                            self.sidekick_outcome(sidekick);self.sidekick_release(sidekick,job,"passed")
                    # A program passes by its exit code, as in the suite that first ran it. Counting "test result:" lines
                    # refused every replay once a program without that line existed (12-24, job a4569bc4).
                    replay+=self.replay_here(job,application,output,[b.name for b in binaries if b.name not in done])
                    logs+=replay
                    counts=Executor.suite_totals(logs)
                    job["suite_counts"]={"passed":counts[0],"failed":counts[1],"ignored":counts[2]}
                if self.runner.execution_source_digest(source)!=self.runner.execution_source_digest_blob(blob):
                    raise ValueError("Cached tests changed candidate source")
                logs=logs.replace("locked Rust tests previously passed on identical compiled inputs.","current candidate ran retained tests from identical compiled inputs.")
                if self.artifact_hashes(artifacts)!=old["artifacts"]:raise ValueError("Retained test run changed verified compiler artifacts")
                if not reused_tests:self.retain_engine(job,blob,[name.removeprefix("v3/")for name in old["compiled_inputs"]],old["artifacts"],logs)
                receipt={"inputs_sha256":digest(blob),"artifacts":old["artifacts"],"log":logs,"reused_from":old["job_id"],"test_proof":self.test_proof(blob,job)}
                temporary=root/"verified.new";temporary.write_text(json.dumps(receipt));os.replace(temporary,root/"verified.json")
                if not (artifacts/"stable/smoke.json").is_file():raise ValueError("Retained optimized linked smoke proof missing")
                job["linked_stable"]=json.loads((artifacts/"stable/smoke.json").read_text())
                job["optimized_mode_equivalence"]=json.loads((artifacts/"stable/mode-equivalence.json").read_text())
                job["compiler_artifact_reuse"]=old["job_id"]
                try:
                    rust_digest=self.verification_source(blob)
                    proof_store=Path(self.config["state_root"])/"equivalence-proofs"/(rust_digest[:16])
                    if not (proof_store/"mode-equivalence.json").is_file() and (artifacts/"stable"/"mode-equivalence.json").is_file():
                        proof_store.mkdir(parents=True,exist_ok=True)
                        (proof_store/"mode-equivalence.json").write_text((artifacts/"stable"/"mode-equivalence.json").read_text())
                except (OSError,ValueError,json.JSONDecodeError):
                    pass
                job["linker_proof"]=self.metadata_receipt(artifacts/"stable/linker-proof.json")
                return logs
            if defer_tests and not reused_tests:return artifacts,self.background(lambda:verify(logs),"engine-tests")
            logs=verify(logs)
            return artifacts,(Executor.finished(logs)if defer_tests else logs)
        cargo=output/"cargo";cargo.mkdir(exist_ok=True)
        inputs=digest(blob);before=self.runner.execution_source_digest(source)
        # What this execution compiles, for later seeds (compiled_inputs_sha256): candidate.tar may be rewritten.
        temporary=output/"compiled-inputs.new";temporary.write_text(json.dumps({"inputs_sha256":inputs}));os.replace(temporary,output/"compiled-inputs.json")
        # RELEASE CRITICAL PATH item 3 (12-20): the dependency step comes first (it never writes output/target; the
        # sidekick needs its Cargo key and registry), so the sidekick's test half starts before the server's own
        # target is prepared (seed copy up to 2.37 GB, snapshots: 244 s in 7d7b1e05). The half writes nothing into
        # this output folder until target_ready is set (wait_target): a fetch during the seed copy would fail the
        # copy or its hash check, or be overwritten by the previous job's test executables.
        early_run=self.early_release_job(job)
        logs=self.dependencies(job,application,output,prepare=True)
        sidekick=self.sidekick(job)
        if early_run and not sidekick:raise EarlyReleaseUnused("the sidekick is off or paused")
        target_ready=threading.Event()
        def prepare_target():
            """The server's own compile target: the seed copy, then the snapshots (or the stable clean)."""
            nonlocal logs
            # With scheduler.warm_target_in_place the warm target moves in instead of a seeded copy (off: today's seed).
            seeded=self.early_target_take(job,output)if early_run else self.warm_target_take(job,output)or self.seed_cargo_cache(job,blob,output)
            seeded=self.warm_target_prepare(job,blob,source,output,seeded)
            if seeded and stable_release:logs+=self.phase(job,"dependency","dependency",application,output,["cargo","clean","--package","webagent-v3"],"engine:rust1.90:clean-root",600)
            else:logs+=self.dependency_snapshot(job,application,output);logs+=self.workspace_snapshot(job,application,output)
            self.attest_release_base(job,context_blob)
        # The release compile reads a verified private copy that no test container mounts (tests mount
        # the application writable); the post-suite digest check still applies.
        linked_source=root/"linked-source"
        def release_inputs():
            if linked_source.exists():shutil.rmtree(linked_source)
            shutil.copytree(source,linked_source,symlinks=True)
            if self.runner.execution_source_digest(linked_source)!=before:raise ValueError("Compile source copy differs from captured inputs")
            self.attest_release_base(job,context_blob)
            # Cargo holds the package-cache lock of its CARGO_HOME for a whole build, so a shared home
            # made the suite and this compile take turns. The compile mounts its own offline copy at
            # the same /output/cargo path, keeping registry source paths (and fingerprints) unchanged.
            release_cargo=output/"cargo-release";shutil.rmtree(release_cargo,ignore_errors=True);shutil.copytree(cargo,release_cargo,symlinks=True)
            return release_cargo
        # B4: a dev release with deferred tests finishes the compile (live smoke, artifacts, metadata, linker
        # proof) as soon as the compile and the linked proof are done, on the compile's own private source and
        # Cargo copies (no test container mounts them), so packaging starts beside the tests still running.
        # Nothing is recorded before the tests pass: the compiler cache entry and verified.json wait in the
        # deferred result, and host.build writes the checkpoint and image receipts only after it.
        early_wanted=defer_tests and not stable_release
        def release(release_cargo):
            # live_recipe() stays byte-identical (snapshot keys bind it); --timings is added only to the run here.
            argv,_=with_timings(self.live_recipe(stable_release,job["cargo_incremental"],
                boundaries=not stable_release and declared_feature(application,DEV_BOUNDARY_FEATURE),light=light_release),"compile_release")
            argv=self.warm_argv(job,argv,"compile_release")
            compiled=False
            try:
                # Compiled ahead on the sidekick for exactly these inputs (scheduler.sidekick.compile_ahead "on"): adopt it.
                ahead_source=self.runner.execution_compile_digest(source)if not stable_release and not light_release and not early_run and self.ahead_mode()in("on","observe")else None
                adopted=None if early_run else self.ahead_adopt(job,ahead_source,application,output,legacy_automation)
                if adopted is not None:compiled=True;return adopted
                if early_run:self.early_compile_wait(job)
                started=time.monotonic()
                result=self.phase(job,"compile_release","engine",linked_source/"v3",output,argv,"engine:rust1.90:release",cargo_home=release_cargo)
                compiled=True
                # "observe": compare the sidekick's result with this compile's; records only.
                if not early_run:self.ahead_observe(job,ahead_source,application,output,legacy_automation,time.monotonic()-started)
                return result
            finally:
                self.record_timings(job,output,"compile_release")
                # A finished compile keeps both copies for the early finish, which removes them.
                if not(compiled and early_wanted):
                    shutil.rmtree(linked_source,ignore_errors=True)
                    shutil.rmtree(release_cargo,ignore_errors=True)
        watch=SuiteWatch()if defer_tests and always_tests(job)else None
        state={"target_ready":target_ready,**({"watch":watch}if watch is not None else{})};test_failure=None;core_log,core_error="",None;suite_output="";selection=None
        side_threads=self.tuning("suite_side_threads",SUITE_SIDE_THREADS)
        def note_fallback(error):
            step="claim"if not state.get("held")else"suite"if state.get("selection")else"compile"
            return self.sidekick_note(job,sidekick,error,state,step,failed_step=step)
        if sidekick:
            try:self.sidekick_claim(job,sidekick,state)
            except PermissionError:raise
            except Exception as error:
                if early_run:
                    self.sidekick_release(sidekick,job,"fallback")
                    raise EarlyReleaseUnused("the sidekick was not free: "+self.sidekick_reason(error)[:200])from error
                note_fallback(error);self.sidekick_release(sidekick,job,"fallback")
                logs+="Broker sidekick not used ("+job["sidekick"]["reason"][:200]+"); the test half runs here.\n"
                sidekick=None
        def local_test_half():
            """compile_test, manifest and focused checks here; their logs go to state."""
            shutil.rmtree(output/"artifacts/tests",ignore_errors=True);(output/"artifacts/test-manifest.json").unlink(missing_ok=True)
            compile_argv,_=with_timings(COMPILE_TEST_ARGV if stable_release else DEV_COMPILE_TEST_ARGV,"compile_test")
            try:state["logs"]=state.get("logs","")+self.phase(job,"compile_test","engine",application,output,compile_argv,"engine:rust1.90:compile_test")
            finally:self.record_timings(job,output,"compile_test")
            self.warm_messages(job,output/"test-artifacts.json")
            artifacts=output/"artifacts";artifacts.mkdir(exist_ok=True)
            state["manifest"]=self.retain_test_manifest(output,artifacts)
            state["logs"]+=self.focused_tests(job,application,output,fresh_tests=artifacts)
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Focused tests changed captured application inputs")
        if sidekick:
            def half_work():
                try:result=self.sidekick_test_half(job,blob,application,output,sidekick,state)
                except PermissionError:raise
                except Exception as error:
                    if early_run:self.early_half_failed(job,sidekick,state,error,note_fallback)
                    # Finish here at once, beside the release compile that is still running (once this server's
                    # own target is prepared: the local steps below write into it).
                    final=note_fallback(error);self.sidekick_release(sidekick,job,"fallback");self.wait_target(job,state)
                    if final and not self.sidekick_recheck(job,application,output,state):raise
                    state["logs"]=state.get("logs","")+"Broker sidekick did not finish ("+job["sidekick"]["reason"][:200]+"); "+("its failing tests passed when re-run here (a false alarm); "if job["sidekick"].get("recheck")=="passed"else"")+"the rest of the test half runs here.\n"
                    if state.get("manifest")is None:state.pop("logs",None);local_test_half();state["logs"]="Broker sidekick did not finish ("+job["sidekick"]["reason"][:200]+"); the test half runs here.\n"+state["logs"]
                    if state.get("proof")is None:state["logs"]+=self.linked_reference(job,application,output,state)
                    selection=state.get("selection")or self.test_selection(job,blob,application,output,state["manifest"]);state["selection"]=selection
                    done=state.get("done")or[]
                    if done:state["logs"]+="Kept %d suite step(s) the sidekick passed; the rest run here.\n"%len(done)
                    return state.get("partial","")+self.phase(job,"test","test",application,output,self.suite_remainder(selection,done)if done else selection["argv"],"engine:rust1.90:test")
                self.sidekick_outcome(sidekick);self.sidekick_release(sidekick,job,"passed")
                return result
            half_done=threading.Event()
            def half_run():
                try:return half_work()
                finally:half_done.set()
            # The whole test half runs on the sidekick while this server prepares its target and compiles.
            half=self.background(half_run,"sidekick-tests")
            def stop_tests():
                # Stop the sidekick's work, then let its thread finish before this job's folders are reused.
                state.setdefault("target_failed",not target_ready.is_set());target_ready.set()
                self.sidekick_release(sidekick,job,"cancelled")
                try:half.result()
                except BaseException:pass
            try:
                prepare_target();target_ready.set()
                release_cargo=release_inputs();live_log=release(release_cargo)
            except BaseException:
                stop_tests();raise
            def linked_ready():
                # The linked proof comes from the test half: wait for it, or for the half to end without one.
                while state.get("proof")is None and not half_done.wait(1):pass
                return state.get("proof")is not None
            def join_tests():
                nonlocal suite_output,test_failure,logs,selection,core_log,core_error
                try:suite_output=half.result()
                except PermissionError:
                    self.sidekick_release(sidekick,job,"cancelled");raise
                except Exception as error:
                    if not Executor.suite_test_failure(error):raise
                    test_failure=error;suite_output=""
                logs+=state.pop("logs","")
                selection=state.get("selection")
                core_log,core_error=state.get("core")or("",ValueError("Core features check did not finish on the sidekick"))
                if core_error is not None and test_failure is None and not Executor.compiler_failure(core_error):
                    # It never finished there (a fallback, a kill, a lost container): the check here decides. A compile
                    # error is the compiler's own verdict and stands (K2; 12-21: c69000fe failed the same E0433 again here,
                    # 143 s after the sidekick's 31 s).
                    core_log,core_error=self.core_check(job,application,output)
        else:
            prepare_target();target_ready.set()
            local_test_half();logs+=state.pop("logs","")
            logs+=self.linked_reference(job,application,output,state)
            # The full suite runs beside the live (deployed) release compile.
            release_cargo=release_inputs()
            selection=self.test_selection(job,blob,application,output,state["manifest"])
            # Step markers show which executables passed, so a failure can be re-run alone (local_recheck).
            argv,steps=self.sidekick_suite_argv(selection,side_threads,self.shadow_on(job))
            if watch is not None:watch.needed=Executor.gate_steps(steps)
            suite=self.background(lambda:self.watched(watch,lambda:self.phase(job,"test","test",application,output,argv,"engine:rust1.90:test")),"phase-test")
            # A stable release ran the core-features check inside its test compile; a dev one runs it beside the suite.
            core=None if stable_release else self.background(lambda:self.watched_core(watch,job,application,output),"core-check")
            def join_suite():
                nonlocal suite_output,test_failure,core_log,core_error
                try:
                    try:suite_output=suite.result()
                    except Exception as error:
                        if not Executor.suite_test_failure(error):raise
                        test_failure=error;suite_output=""
                finally:
                    if core is not None:core_log,core_error=core.result()
            stop_tests=join_suite
            try:live_log=release(release_cargo)
            except BaseException:
                join_suite();raise
            def linked_ready():return True
            def join_tests():
                nonlocal suite_output,test_failure
                join_suite()
                if test_failure is not None:
                    # The steps that passed before the first test failure, for the test-skip shadow record.
                    state["shadow_first"]=self.sidekick_partial(getattr(test_failure,"log",None)or str(test_failure),steps)[1]
                if test_failure is not None and steps:
                    try:suite_output,test_failure=self.local_recheck(job,application,output,selection,steps,test_failure),None
                    except PermissionError:raise
                    except Exception as again:
                        if not Executor.suite_test_failure(again):raise
                        test_failure=again
        stable=output/"stable"
        def mold_proof(app,cargo_home=None,files=True):
            """Both linker comments; with files also the packaged Mold (a fast release made that before its images)."""
            script=mold_script(state["linked"],profile)+("\n"+MOLD_FILES_SCRIPT if files else"")
            return self.phase(job,"engine_metadata","dependency",app,output,["sh","-c",script],"engine:rust1.90:mold-proof",60,cargo_home=cargo_home)
        def mold_files(app,cargo_home):
            return self.phase(job,"engine_metadata","dependency",app,output,["sh","-c",MOLD_FILES_SCRIPT],"engine:rust1.90:mold-files",60,cargo_home=cargo_home)
        def compare_modes():
            """The live and the linked program gave the same prepared results."""
            proof=state["proof"];live_proof=self.live_smoke(self.smoke_artifact(stable/"live-smoke-result.json"),proof)
            job["optimized_mode_equivalence"]={"status":"passed","linked":proof,"live":live_proof,"linked_profile":"debug"}
            (stable/"mode-equivalence.json").write_text(json.dumps(job["optimized_mode_equivalence"],sort_keys=True)+"\n")
        def linked_proofs(artifacts,compiled_inputs):
            """What the artifacts say about the linked program: its smoke, and the linker of both programs (mold_proof)."""
            linked=state["linked"];shutil.copytree(stable,artifacts/"stable")
            # Built-input attestation for UI rebases now names the deployed (live) closure.
            job["linked_stable"]={"mode":"linked","profile":"debug","compiled_inputs":compiled_inputs,"smoke":state["proof"],"deployed":False}
            (artifacts/"stable/smoke.json").write_text(json.dumps(job["linked_stable"],sort_keys=True)+"\n")
            comments={}
            for mode in ("linked","live"):
                body=(output/(mode+"-comment.txt")).read_bytes()
                if len(body)>32768 or not re.search(rb"\bmold 1\.10\.1\b",body):raise ValueError("Optimized "+mode+" root ELF lacks required Mold linker comment")
                comments[mode]=body.decode("utf-8","strict")
            job["linker_proof"]={"compiler_recipe":self.compiler_recipe(),"comments":comments,
                "linked_sha256":hashlib.sha256((output/linked.removeprefix("/output/")).read_bytes()).hexdigest(),"linked_profile":"debug","linked_binary":linked,
                "live_sha256":hashlib.sha256((artifacts/"webagent-v3").read_bytes()).hexdigest(),"mold_sha256":MOLD_SHA256}
            (artifacts/"stable/linker-proof.json").write_text(json.dumps(job["linker_proof"],sort_keys=True)+"\n")
        # A fast release's images do not wait for the linked program, which the test build makes: late holds the proofs
        # that need it until the tests have ended, or until just before it goes live ahead of them (prove). They come
        # before the artifacts are attested, kept or deployed.
        late=None;proving=threading.Lock()
        def finish_compile(base,cargo_home,registry):
            """The steps after the compile that complete and attest its artifacts, reading the source tree at base
            (the captured source, or the compile's private copy); returns (artifacts, dependencies, log)."""
            nonlocal late
            app=base/"v3";text=live_log;with_linked=state.get("proof")is not None
            if not with_linked:stable.mkdir(exist_ok=True)
            # RELEASE CRITICAL PATH (12-20): the core metadata reads only the source and the Cargo home, and the linker
            # proof only the two binaries that exist by now, so both containers run beside the live smoke instead of
            # one after another after it (317 s for 60 s of container work in job 7d7b1e05). They write different
            # files from it (core-metadata.json, *-comment.txt, compiler/); a job's phases may overlap.
            side={"metadata":self.background(lambda:self.phase(job,"engine_metadata","dependency",app,output,["sh","-c",METADATA_SCRIPT],"engine:rust1.90:metadata",cargo_home=cargo_home),"engine-metadata")}
            side["mold"]=self.background(lambda:(mold_proof if with_linked else mold_files)(app,cargo_home),"mold-proof")
            try:
                live_text=self.phase(job,"live_smoke","test",app,output,self.smoke_recipe("live",profile=profile),"engine:rust1.90:live-smoke",90)
            finally:
                # Both side containers end before anything reads their files or the folders are reused; a failure is
                # reported after the live smoke's own (cancel and lease errors first).
                done={}
                for key,handle in side.items():
                    try:done[key]=("",handle.result())
                    except BaseException as error:done[key]=(error,None)
                # A cancel or lease error stops the release whatever else failed (it replaces a live smoke error).
                for key in side:
                    if isinstance(done[key][0],PermissionError):raise done[key][0]
            for key in side:
                if done[key][0]!="":raise done[key][0]
            text+=live_text
            if with_linked:compare_modes()
            getattr(self.runner,"resource_progress",lambda _:None)(job)
            if self.runner.execution_source_digest(base)!=before:raise ValueError("Compilation changed application inputs")
            artifacts=output/"artifacts";artifacts.mkdir(exist_ok=True)
            self.collect_runtime_artifacts(app,output,artifacts,legacy_automation,self.context_component_recipe(blob),profile)
            # Preserve the offline optimization registry independently of optional abilities.
            target=artifacts/"optimization-cargo/registry";target.parent.mkdir()
            shutil.copytree(registry,target)
            units=self.warm_units(job,output)
            dependencies=self.compiler_dependencies(output/"target",units)
            metadata=self.metadata_receipt(output/"core-metadata.json")
            core=self.core_dependencies(metadata,output/"target",profile,units)
            (artifacts/"core-inputs.txt").write_text("\n".join(sorted(core))+"\n")
            files=self.runner.execution_entries(blob);compiled_inputs={}
            for name in core:
                relative=self.local_dependency(name)
                if relative is None:continue
                if relative not in files:raise ValueError("Compiled input absent from captured source")
                compiled_inputs[relative]=hashlib.sha256(files[relative][1]).hexdigest()
            if "v3/src/main.rs"not in compiled_inputs:raise ValueError("Live root dependency attestation missing")
            if "v3/src/main.rs"not in {self.local_dependency(name)for name in dependencies}:raise ValueError("Compiler dependency attestation missing")
            # The API image copies the packaged Mold, so it belongs to what a fast release's images are made from.
            if hashlib.sha256((output/"compiler/mold").read_bytes()).hexdigest()!=MOLD_SHA256:raise ValueError("Packaged Mold executable differs from compiler")
            shutil.copytree(output/"compiler",artifacts/"compiler");text+=done["mold"][1]
            if with_linked:linked_proofs(artifacts,compiled_inputs)
            else:late=compiled_inputs
            return artifacts,dependencies,text
        early=None;early_error=None
        if early_wanted:
            try:
                if light_release or linked_ready():
                    started=time.time()
                    artifacts,dependencies,text=finish_compile(linked_source,release_cargo,release_cargo/"registry")
                    early=(artifacts,dependencies,text,self.artifact_hashes(artifacts,tests=not light_release))
                    job["early_packaging"]={"decision":"beside_tests","finished_at":round(time.time(),3),"seconds":round(time.time()-started,3)}
                else:job["early_packaging"]={"decision":"after_tests","reason":"the test half ended without the linked proof"}
            except PermissionError:
                stop_tests();raise
            except Exception as error:
                # Reported after the tests, in the usual order (a suite failure first).
                early_error=error;job["early_packaging"]={"decision":"failed","reason":str(error)[:200]}
            finally:
                shutil.rmtree(linked_source,ignore_errors=True);shutil.rmtree(release_cargo,ignore_errors=True)
        def late_proofs():
            """The proofs a fast release's early finish left out, once; its artifacts are bound again with them."""
            nonlocal late,early
            with proving:
                if late is None:return
                artifacts,dependencies,text,hashes=early
                if self.artifact_hashes(artifacts,tests=False)!=hashes:raise ValueError("Compiled artifacts changed while the tests ran")
                text+=mold_proof(application,files=False);compare_modes();linked_proofs(artifacts,late);late=None
                early=(artifacts,dependencies,text,self.artifact_hashes(artifacts,tests=False))
        def prove():
            """Whether the release may go live ahead of its last tests: everything but them is proven."""
            if early is None or not linked_ready():return False
            if late is None and self.artifact_hashes(early[0],tests=not light_release)!=early[3]:raise ValueError("Compiled artifacts changed while the tests ran")
            late_proofs();return True
        def finish():
            """(artifacts, dependencies, hashes) once the suite ended: the early finish checked again, or the usual order."""
            nonlocal logs
            if early_error is not None:raise early_error
            if self.runner.execution_source_digest(source)!=before:raise ValueError("Tests left changed application inputs")
            if early is None:
                artifacts,dependencies,text=finish_compile(root/"source",None,cargo/"registry");hashes=self.artifact_hashes(artifacts)
            else:
                if light_release:late_proofs()
                artifacts,dependencies,text,hashes=early
                if self.artifact_hashes(artifacts,tests=not light_release)!=hashes:raise ValueError("Compiled artifacts changed while the tests ran")
                if light_release:
                    # The test build ended after the compile, so the units it read are inputs of this release too.
                    dependencies=set(dependencies)|set(self.compiler_dependencies(output/"target",self.warm_units(job,output)))
                    hashes=self.artifact_hashes(artifacts)
            logs+=text
            return artifacts,dependencies,hashes
        def settle():
            """settle_work, then the warm target goes back to its slot or is discarded (no-op when not owned). Old
            targets are deleted beside the rest of the release: nothing in it waits for that."""
            try:value=settle_work()
            except BaseException as error:
                self.warm_target_return(job,error);raise
            self.warm_target_return(job)
            # This build passed; older targets that can no longer seed a build are dead weight (4+ GB each).
            self.background(lambda:self.prune_execution_targets(job),"prune-targets")
            return value
        def settle_work():
            """Join the tests, then attest, retain and record; nothing is kept with a test proof before they pass."""
            nonlocal logs
            join_tests();joined=time.monotonic()
            # Record only: what a narrower pass key would have skipped, and how each executable did.
            self.record_test_skip_shadow(job,blob,application,output,selection,state.get("manifest"),suite_output,state.get("shadow_first"),test_failure is None)
            logs+=core_log
            # A suite failure is reported first; otherwise a failed core-features check fails the release here.
            if core_error is not None and test_failure is None:raise core_error
            if test_failure is not None and any(state.get(key)is None for key in ("manifest","linked","proof")):raise test_failure
            logs+=suite_output
            if test_failure is None:
                counts=Executor.suite_totals(suite_output)
                if not any(counts)and not selection["skipped"]:raise ValueError("Suite executed no tests")
                job["suite_counts"]={"passed":counts[0],"failed":counts[1],"ignored":counts[2]}
                self.record_test_passes(job,selection)
            if test_failure is not None:
                # Tests ran and failed: keep the compile for reuse, with no test proof, so a retry or the next
                # job with the same inputs skips compiling but still runs every test (cached_engine replays them).
                # Anything going wrong here still reports the test failure itself.
                try:
                    # A compile whose core-features check did not pass is never kept: a reuse would skip that check.
                    if core_error is not None:raise ValueError("Core features check did not pass")
                    artifacts,dependencies,hashes=finish()
                    self.retain_engine(job,blob,dependencies,hashes,None)
                    job["compile_kept"]={"decision":"kept_without_test_proof"}
                except Exception as error:
                    job["compile_kept"]={"decision":"not_kept","reason":str(error)[:200]}
                try:
                    report=test_failure_report(getattr(test_failure,"log",None)or str(test_failure))
                    names=list(dict.fromkeys(getattr(test_failure,"failed_tests",None)or report.get("failed_tests")or[]))
                    if job.get("compile_kept",{}).get("decision")=="kept_without_test_proof":
                        job["rust_test_rerun"]=self.rerun_failed_tests_alone(job,names,application,output,artifacts)
                    job["rust_test_base"]=self.compare_failed_tests_to_base(job,names,root,extract)
                except Exception as error:
                    job["rust_test_base"]={"status":"unavailable","tests":{},
                        "reason":("the comparison itself failed: "+str(error))[:300]}
                raise test_failure
            artifacts,dependencies,hashes=finish()
            self.retain_engine(job,blob,dependencies,hashes,logs)
            receipt={"inputs_sha256":inputs,"artifacts":hashes,"log":logs,"test_proof":self.test_proof(blob,job)}
            temporary=root/"verified.new";temporary.write_text(json.dumps(receipt));os.replace(temporary,root/"verified.json")
            job["after_tests"]={"engine_seconds":round(time.monotonic()-joined,3)}
            return logs
        if early is not None:
            tests=self.background(settle,"engine-tests")
            if watch is not None:tests.watch,tests.prove=watch,prove
            return early[0],tests
        logs=settle()
        return output/"artifacts",(Executor.finished(logs)if defer_tests else logs)
    @staticmethod
    def finished(value):
        """A result() handle for work that already completed."""
        return types.SimpleNamespace(result=lambda:value)
    @staticmethod
    def runtime_python_modes(dockerfile):
        """Normalize only baked runtime scripts; frozen source and private modes stay intact."""
        # The worker.py and promote.py forms are accepted until every open task's Dockerfile has dropped them.
        lines=dockerfile.splitlines()
        source=next((s for s in ("COPY v3/sandbox.py /opt/v3/","COPY v3/sandbox.py v3/promote.py /opt/v3/","COPY v3/worker.py v3/sandbox.py v3/promote.py /opt/v3/")
                     if s in lines or s.replace("COPY ","COPY --chmod=0755 ",1)in lines),"COPY v3/sandbox.py /opt/v3/")
        normalized=source.replace("COPY ","COPY --chmod=0755 ",1)
        if lines.count(source)+lines.count(normalized)!=1:
            raise ValueError("Reviewed runtime Python COPY contract required")
        return dockerfile.replace(source,normalized)

    @staticmethod
    def light_stacks(dockerfile):
        """Unoptimised code needs the deeper thread stacks the tests run with (test_stack_env): the default 2 MB overflow.
        As an image default it reaches every replaced container and leaves with the next full release's image."""
        changed,count=re.subn(r"^ENTRYPOINT ",LIGHT_STACK_ENV+"\nENTRYPOINT ",dockerfile,flags=re.M)
        if not count:raise ValueError("Runtime image has no entry point to set up for a fast release")
        return changed
    def package(self,blob,artifacts,entries,role=None,destination=None,recipe_transform=None,deep_stacks=False):
        """Stream the runtime stage's declared artifact closure; retained tests stay only in the compiler cache.
        deep_stacks: the image of a fast release (light_stacks)."""
        files=entries(blob);dockerfile=files["v3/Dockerfile"][1].decode()
        prefixes=None
        if role is not None:
            if role not in {"api","loop","browser"}:raise ValueError("Fixed packaging role required")
            stages=list(re.finditer(r"^FROM .+ AS ([a-z_]+)$",dockerfile,re.M))
            selected=next((i for i,value in enumerate(stages)if value[1]==role),None)
            if selected is None:raise ValueError("Runtime image stage unavailable")
            stage=dockerfile[stages[selected].end():stages[selected+1].start()if selected+1<len(stages)else len(dockerfile)]
            prefixes=[]
            for line in stage.splitlines():
                if not line.startswith("COPY --from=tested_builder "):continue
                parts=shlex.split(line)
                if len(parts)!=4:raise ValueError("Unsupported artifact COPY contract")
                name=parts[2]
                if name.startswith("/out/"):
                    relative=name[len("/out/"):].rstrip("/")
                    if not re.fullmatch(r"[A-Za-z0-9_./-]+",relative)or ".."in Path(relative).parts:raise ValueError("Unsafe runtime artifact")
                    if not(artifacts/relative).exists():raise ValueError("Required runtime artifact missing")
                    prefixes.append(relative)
            if not prefixes:raise ValueError("Runtime artifact closure missing")
        marker="FROM debian:bookworm-slim"
        start=dockerfile.index("FROM rust:");end=dockerfile.index(marker,start)
        if recipe_transform is not None:
            dockerfile=recipe_transform(dockerfile,role)
        else:
            dockerfile=dockerfile[:start]+"FROM "+("scratch"if role=="loop"else RUST)+" AS tested_builder\nCOPY scheduler-out /out\n"+dockerfile[end:]
        dockerfile=self.runtime_python_modes(dockerfile)
        if deep_stacks:dockerfile=self.light_stacks(dockerfile)
        files["v3/Dockerfile"]=(0o644,dockerfile.encode())
        stream=io.BytesIO()if destination is None else Path(destination).open("xb")
        try:
            archive=tarfile.open(fileobj=stream,mode="w")
            with archive:
                for name,(mode,body)in sorted(files.items()):
                    member=tarfile.TarInfo(name);member.mode=mode;member.size=len(body);archive.addfile(member,io.BytesIO(body))
                for path in sorted(artifacts.rglob("*")):
                    if path.is_symlink():raise ValueError("Artifact symlink")
                    if path.is_file():
                        relative=path.relative_to(artifacts).as_posix()
                        if prefixes is not None and not any(relative==name or relative.startswith(name+"/")for name in prefixes):continue
                        member=tarfile.TarInfo("scheduler-out/"+relative);member.mode=path.stat().st_mode&0o777;member.size=path.stat().st_size
                        with path.open("rb")as body:archive.addfile(member,body)
            if destination is None:return stream.getvalue()
            stream.flush();os.fsync(stream.fileno())
            Path(destination).chmod(0o600)
            return Path(destination)
        finally:stream.close()


def shadow_summary(state_root,limit=None):
    """The test-skip shadow ledger summed: releases seen, executables that would have been skipped, the seconds
    that would have been saved, and every wrong skip (would_skip, then the executable failed) with its job."""
    path=Path(state_root)/"test-skip-shadow"/"ledger.jsonl";rows=[]
    if path.is_file():
        for line in path.read_text().splitlines():
            try:rows.append(json.loads(line))
            except ValueError:continue
    if limit:rows=rows[-limit:]
    wrong=[{"job_id":row["job_id"],**item}for row in rows for item in row.get("wrong_skips",[])]
    return {"releases":len(rows),"traced_releases":sum(1 for row in rows if row.get("traced")),
            "executables_run":sum(row.get("executables",0)for row in rows),
            "would_skip":sum(row.get("would_skip",0)for row in rows),
            "would_save_seconds":round(sum(row.get("would_save_seconds",0)for row in rows),1),
            "wrong_skips":len(wrong),"wrong_skip_list":wrong[-50:],
            "first_at":rows[0]["at"]if rows else None,"last_at":rows[-1]["at"]if rows else None}


def shadow_switch(state_root,action,task=None,reason=""):
    """The live test-skip shadow switch (README "Test-skip shadow mode"): on, off, task TASK (on for that task's
    jobs only, others as before), clear (back to the installed setting), or status. Read at each job start."""
    path=Path(state_root)/"coordination"/"test-skip-shadow.json"
    try:value=json.loads(path.read_text())
    except (OSError,ValueError):value={}
    if action=="status":return {"switch":value or None,"path":str(path)}
    if action=="clear":path.unlink(missing_ok=True);return {"switch":None}
    if action=="task":
        if not isinstance(task,str)or not re.fullmatch(r"[A-Za-z0-9._-]{1,80}",task):raise ValueError("task id required")
        value={"enabled":value.get("enabled",False)is True,"tasks":sorted(set(value.get("tasks")or[])|{task})}
    elif action=="on":value={"enabled":True,"tasks":value.get("tasks")or[]}
    elif action=="off":value={"enabled":False,"tasks":[]}
    else:raise ValueError("action is on, off, task, clear or status")
    value.update(changed_at=time.time(),reason=str(reason)[:200])
    path.parent.mkdir(parents=True,exist_ok=True)
    temporary=path.with_name(".%s.%d.%s.new"%(path.name,os.getpid(),uuid.uuid4().hex[:8]))
    temporary.write_text(json.dumps(value,sort_keys=True));os.replace(temporary,path)
    return {"switch":value}

def main(argv):
    """The helper process of Executor.take_kept_output: request on stdin, one JSON answer on stdout."""
    if argv!=["take-kept-output"]:raise SystemExit("usage: executor.py take-kept-output")
    request=json.load(sys.stdin)
    try:answer={"result":Executor(None,None,{}).check_and_copy_kept_output(Path(request["source"]),Path(request["destination"]),request["artifacts"])}
    except ValueError as error:answer={"refused":str(error)}
    print(json.dumps(answer))
if __name__=="__main__":main(sys.argv[1:])
