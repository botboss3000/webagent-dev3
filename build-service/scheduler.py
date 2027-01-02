"""Broker integration for durable ownership and verified agent completion.

Ownership is separate from immutable source generations and release receipts.
Config: protected build-service.json -> scheduler.mode and orphan_after_seconds.
"""
import collections,hashlib,importlib.util,json,os,re,stat,subprocess,threading,time,uuid
from pathlib import Path

# Every caller on the broker's local socket (Claude Code, Codex, OpenCode on the T480) shares this
# identity; it keys tasks and authorizes operator actions. host.py sets it from build-service.json
# scheduler.local_operator ("codex-local" until it is switched to "t480"). Task keys hash it, so
# switch only while no local task is open; judging an existing job's owner accepts both names.
LOCAL_OPERATOR="codex-local"
LOCAL_OPERATORS={"codex-local","t480"}
HARNESSES={"claude-code","codex","opencode"}

def claim_issues_again(item):
    """Send the task's `begin` issue event once more (README "Issue work attempts"): a reopened task's attempts may have
    lapsed, and added numbers were never claimed. "begun" keeps that an earlier begin was applied, so an abandon still
    sends `ended`. The app skips entries the task already holds."""
    if "begin" in (item.get("issue_events") or ()):
        item["issue_events"]=[e for e in item["issue_events"]if e not in {"begin","begun"}]+["begun"]

def operator_origin(user_id,summary):
    """Display origin: t480[/harness] for the local operator (harness from the summary's origin=), else v3."""
    if user_id not in LOCAL_OPERATORS:return"v3"
    found=re.search(r"\borigin=([a-z-]{1,20})",str(summary or"")[:260])
    return"t480/"+found.group(1)if found and found.group(1)in HARNESSES else"t480"
def never_started(job):
    """Whether a job did nothing yet: no effect, no stage and no log line. A restart cancels such a job.
    Waiting phases (queued, queued_check, ...) and admitted count as not started."""
    observed=(job.get("execution_observation")or{}).get("events")
    return not(job.get("effects_started")or job.get("execution_history")or job.get("phase_history")or observed
               or not(job.get("phase")in(None,"admitted")or str(job.get("phase")).startswith("queued")))
def live_effect(job):
    """Whether a job may have changed something live that nobody reconciled: effects began and it did not
    complete, unless an operator confirmed it never went live (not-installed checks the served files) or
    adopted the served release as the queue base (adopt; a checkout promotion conflict may remain)."""
    return(bool(job.get("effects_started"))and job.get("status")!="completed"and not job.get("operator_not_installed_at")
           and not job.get("operator_adopted_at")and not never_installed(job))
# The phases recorded with (or just before) effects_started: the first live install step of each lane.
EFFECT_PHASES=frozenset({"installing_prepared_assets","switching_ui","stopping_loop"})
def never_installed(job):
    """A failed job whose recorded phases never reached a live install step changed nothing live, even if
    its effects flag was set (a deploy-gate hold, such as the build audit, fails the job before installing).
    Such a task's claims follow the failed-release rules, so it can be abandoned or reopened at once."""
    history=job.get("phase_history")or[]
    return(job.get("status")=="failed"and bool(history)
           and not any(isinstance(row,dict)and row.get("phase")in EFFECT_PHASES for row in history))
# Release dependencies whose live bytes moved since a release, ignoring embedded docs a later broker-only release changed.
def dependency_moves(closure,files,active,later_jobs):
    """Closure paths that differ between the release and live source and so block its closeout.

    A later completed broker release (host_service_deploy) changes broker files plus updated docs; a
    docs path it changed is excused, also when this release changed the same doc, since the released
    bytes are already built and a doc cannot alter what this release compiled. Any other moved path
    still blocks."""
    excused=set()
    for later in later_jobs:
        if later.get("operation")=="host_service_deploy":
            excused.update(p for p in later.get("changed_paths")or[]if p.startswith("v3/docs/"))
    return sorted(n for n in closure if files.get(n)!=active.get(n)and n not in excused)

def unstarted_interruption(job):
    """An interrupted job that changed nothing live: a restart marks a job uncertain once its deployment
    effects begin, so an interrupted non-deploy job without effects stopped before deployment (or before
    it started at all). It counts as failed without effects: its task may reopen or end. Its receipt
    stays as written."""
    return job.get("status")=="interrupted"and job.get("operation")!="deploy"and not job.get("effects_started")
# Merged releases (build-service/README.md "Merged releases"). When the build slot frees, the oldest queued Rust
# release heads a group and other already-checked queued releases with disjoint paths join it: one compile, one
# test run, one deploy for the merged source; each member keeps its own job, commit, receipt and rollback point.
# Settings scheduler.merge_queued_releases (default false) and merge_max_members (1-6, default 4) are read at each
# decision. A member record names only its group, never another member, and carries only its own paths and outcome.
MERGE_QUIET_PHASES=frozenset({"batched_waiting","rebuilding_after_merge"})
MERGE_MAX_ROUNDS=3
MERGE_PER_SESSION=2
MERGE_GROUP_OWNER="broker-merge"
# A release carrying any of these builds alone: its own parked, retry, rebuild or decision path stays as it is.
MERGE_BLOCKERS=("audit_resume","packaging_resume","legacy_image_proof","retry_of","rebuild","sync_resume",
    "sync_ack_digest","prepared_publication","batch_parent","batch_members","cancel_request","revoked","build_alone",
    "rebuild_on_resume")
# How the refusal of an idle task's heartbeat begins; buildctl beat() ends its loop on it.
HEARTBEAT_ENDED="This task is no longer kept alive"

class MergeMemberLost(PermissionError):
    """Members of a merged build whose own lease or task authority no longer holds (cancelled, revoked, expired)."""
    def __init__(self,job_ids):
        super().__init__("a merged release member lost its authority");self.job_ids=list(job_ids)
class MergeRegroup(Exception):
    """A merged build stops before any effect because members left it (a pause for their own decision)."""
    def __init__(self,job_ids,reason):
        super().__init__(reason);self.job_ids=list(job_ids)
def merge_policy(scheduler):
    """(on, max_members) from scheduler settings; anything not exactly valid reads as off."""
    if not isinstance(scheduler,dict):return False,1
    size=scheduler.get("merge_max_members",4)
    if type(size)is not int or not 1<=size<=6:return False,1
    return scheduler.get("merge_queued_releases")is True and size>1,size
def merge_light_size(scheduler):
    """scheduler.merge_light_max_members (default 2, 1-4): the most members of a merged build that holds a release
    admitted on the lighter route (a passed compile check). 1, or any invalid value, turns that route off."""
    size=(scheduler or{}).get("merge_light_max_members",2)if isinstance(scheduler,dict)else 1
    return size if type(size)is int and 1<=size<=4 else 1
def merge_unchecked_size(scheduler):
    """scheduler.merge_unchecked_max_members (default 2, 1-6): the most members of a merged build that holds a release
    without passed check evidence, unless that exact set passed its ahead-of-time check (then merge_max_members applies).
    The merged build runs the whole suite either way. 1, or any invalid value, makes
    such releases build alone."""
    size=scheduler.get("merge_unchecked_max_members",2)if isinstance(scheduler,dict)else 1
    return size if type(size)is int and 1<=size<=6 else 1
# The workspace's shared build files (README "Merged releases", scheduler.merge_shared_build_files): when the switch is
# on they leave the disjoint-path test, and a release changing one joins only if its draft applies cleanly onto the
# merged candidate so far (release.candidate merges Cargo.lock per package and Cargo.toml by lines). Crate manifests
# (crates/*/Cargo.toml) stay strictly disjoint.
MERGE_SHARED_PATHS=frozenset({"v3/Cargo.lock","v3/Cargo.toml"})
def merge_shared_paths(scheduler):
    return MERGE_SHARED_PATHS if isinstance(scheduler,dict)and scheduler.get("merge_shared_build_files")is True else frozenset()
def rust_path(path):
    """A release path that feeds the Rust build: crate or root source, Cargo files, build.rs."""
    p=path[3:]if path.startswith("v3/")else path
    return p.endswith(".rs")or p.split("/")[-1]in("Cargo.toml","Cargo.lock","build.rs")or p.startswith(("src/","crates/"))

def merge_route(job):
    """Which check admitted a release to merged builds: "test" (a full check=test or ui_test), "compile" (the lighter
    route: a passed compile check on the exact inputs) or "unchecked" (no passed check on them)."""
    evidence=job.get("check_evidence")or{}
    if not evidence:return"unchecked"
    return evidence.get("route")or("compile"if evidence.get("check_task")=="check"else"test")
def merge_member(job):
    return isinstance(job.get("merge"),dict)
def merge_strike(task_id,jobs):
    """The newest merged build that failed because of this task's release (merge_blamed, set when the failure is pinned on
    it), or None. finish puts it on the task's next release as merge_strike."""
    blamed=[job for job in jobs if job.get("merge_blamed")and job.get("task_id")==task_id]
    return max(blamed,key=lambda job:job.get("finished_at")or 0)["merge_blamed"]if blamed else None
def merge_quiet(job):
    """A merge member waiting in or for a merged build: no notice, no late or stalled check-in."""
    return merge_member(job)and job.get("phase")in MERGE_QUIET_PHASES and job.get("status")in("queued","running")
# Fast releases (README "Fast releases"): the app's own code is built unoptimised.
FAST_ROUTE_TABLE="src/api/credential_routes.rs"
FAST_SHARED_FILES=frozenset({"Cargo.toml","Cargo.lock","build.rs","Dockerfile","Dockerfile.dockerignore","deploy.sh"})
DATABASE_LAYOUT=re.compile(rb"\b(?:CREATE|ALTER|DROP)\s+(?:UNIQUE\s+|VIRTUAL\s+|TEMP(?:ORARY)?\s+)?(?:TABLE|INDEX|TRIGGER|VIEW)\b|\buser_version\b",re.I)
def fast_lane_paths(paths,risky,route_additions):
    """Why a release of these files must take the full route, or None. risky: its high-risk files (audit.HIGH_RULES)."""
    paths=[p[3:]if p.startswith("v3/")else p for p in paths]
    shared=next((p for p in paths if p.split("/")[-1]in FAST_SHARED_FILES),None)
    if shared:return"it changes a shared build file ("+shared+")"
    if any(p.startswith("build-service/")for p in paths):return"it changes the broker"
    held=next((p for p in risky if p!=FAST_ROUTE_TABLE or not route_additions),None)
    return"it changes a high-risk file ("+held+")"if held else None
def fast_lane_change(path,before,after):
    """Why this file's change (bytes, None when absent) needs the full route, or None."""
    path=path[3:]if path.startswith("v3/")else path
    old,new=(before or b"").splitlines(),(after or b"").splitlines()
    rest=iter(new)
    if path==FAST_ROUTE_TABLE and not all(line in rest for line in old):  # every old line is still there, in its order
        return"it changes or removes lines of the route table ("+path+")"
    was,now=collections.Counter(old),collections.Counter(new)
    if path.endswith((".rs",".sql"))and DATABASE_LAYOUT.search(b"\n".join([*(was-now),b"",*(now-was)])):
        return"it changes the database layout ("+path+")"
    return None
def merge_cohort(job):
    return(job.get("merge")or{}).get("cohort")
def merge_checked(job,unchecked=1):
    """Whether a release's check state lets it merge: passed evidence, or none while unchecked (merge_unchecked_size)
    is over 1 and no check failed on exactly these inputs (evidence_choice.failed_check, set by finish). A release whose
    task was already to blame for a failed merged build (merge_strike, set by finish) needs the full tests."""
    if job.get("merge_strike")and merge_route(job)!="test":return False
    return(job.get("check_evidence")or{}).get("status")=="passed"or(
        unchecked>1 and not job.get("check_evidence")and not(job.get("evidence_choice")or{}).get("failed_check"))
def merge_eligible(job,unchecked=1):
    """Whether a queued release may join a merged build, judged on its own record."""
    return(job.get("operation")=="build_deploy"and job.get("isolated")is True and job.get("status")=="queued"
        and merge_checked(job,unchecked)
        and not(job.get("merge")or{}).get("alone")and not any(job.get(key)for key in MERGE_BLOCKERS)
        and(not job.get("audit_id")or job.get("audit_passed")is True or job.get("audit_skipped")is True))
def merge_ineligible_reason(job,unchecked=1):
    """Why merge_eligible(job, unchecked) is false, in words for a receipt, or None when it is eligible."""
    if job.get("operation")!="build_deploy"or job.get("isolated")is not True:return"it is not an isolated release"
    if job.get("status")!="queued":return"it is not queued"
    if not merge_checked(job,unchecked):
        if job.get("merge_strike")and merge_route(job)!="test":
            return("its task made merged build "+str(job["merge_strike"])[:8]+" fail; it merges again once check=test passes on "
                "these inputs (finish --if-checked)")
        why=(job.get("evidence_choice")or{}).get("reason")
        return"it has no passed check evidence"+(": "+why if why else" (finish with if_checked after a passing check=check, check=test or full ui_test)")
    if(job.get("merge")or{}).get("alone"):return"it builds alone after a merged build failed"
    if job.get("audit_id")and job.get("audit_passed")is not True and job.get("audit_skipped")is not True:return"its pre-build audit has not passed yet"
    blocker=next((key for key in MERGE_BLOCKERS if job.get(key)),None)
    return"it is a "+blocker.replace("_"," ")+" release, which always builds alone"if blocker else None
def merge_select(head,queued,size,session_of,paths_of,admit=lambda job:True,light=1,shared=frozenset(),fits=lambda job,members:True,unchecked=1,same_files=False):
    """The head, then queued releases in queue order that fit: eligible, same cohort, at most MERGE_PER_SESSION per
    session, changed paths disjoint from every member's, size members at most. paths_of(job) gives a job's own changed
    paths, or nothing when it cannot join now; admit(job) runs the broker's per-job checks. Nobody is waited for.
    light (merge_light_size) caps a group that holds any member admitted on the compile route; 1 keeps such releases
    out of merged builds (a compile-route head then builds alone). unchecked (merge_unchecked_size) does the same for
    a release without a passed check, and a compile check never allows fewer members than no check. shared (merge_shared_paths) are paths several members
    may change; a release changing one that a member already changes joins only if fits(job, members) (its draft
    applies onto the merged candidate of members without a conflict); otherwise only that release stays out."""
    limits={"test":size,"compile":max(light,unchecked),"unchecked":unchecked}
    cap=min(size,limits.get(merge_route(head),size))
    if cap<2:return[head]
    head_paths=paths_of(head)
    if not head_paths:return[head]
    members=[head];used=set(head_paths)-shared;touched=set(head_paths)&shared;sessions={session_of(head):1}
    for job in queued:
        if len(members)>=cap:break
        if job is head or not merge_eligible(job,unchecked)or merge_cohort(job)!=merge_cohort(head):continue
        # One build is either fast or full, so a fast release shares it only with fast ones.
        if job.get("release_mode","dev")!=head.get("release_mode","dev"):continue
        # A bumped job (README "Manual queue order") is not pulled straight back into another head's build until it
        # has started once as head or alone (bump_hold); members of one bumped build (shared cohort) still regroup.
        if job.get("bump_hold")and merge_cohort(job)is None:continue
        joined=min(cap,limits.get(merge_route(job),size))
        if len(members)+1>joined:continue
        session=session_of(job)
        if sessions.get(session,0)>=MERGE_PER_SESSION or not admit(job):continue
        paths=paths_of(job)
        # same_files: a path a member already changes is no obstacle while both changes apply without a conflict.
        overlap=set(paths or())&(used-shared)
        # Cargo.lock and the root manifest keep their own switch (merge_shared_build_files).
        if not paths or overlap and(not same_files or overlap&MERGE_SHARED_PATHS):continue
        if(overlap or touched.intersection(paths))and not fits(job,members):continue
        members.append(job);used.update(set(paths)-shared);touched.update(set(paths)&shared)
        sessions[session]=sessions.get(session,0)+1;cap=joined
    return members
def merge_crates(entries):
    """The workspace crates of a release candidate ({archive path: (mode, bytes)}): {package: {"dir", "deps" (local
    dependency packages), "targets" (lib, bin and integration-test names, as test executables are named)}}."""
    import tomllib
    manifests={}
    for name,value in entries.items():
        if name.startswith("v3/")and name.endswith("/Cargo.toml")and"/target/"not in name:
            try:manifests[name]=tomllib.loads(value[1].decode())
            except(UnicodeDecodeError,tomllib.TOMLDecodeError):continue
    shared={}
    for key,value in((manifests.get("v3/Cargo.toml")or{}).get("workspace")or{}).get("dependencies",{}).items():
        if isinstance(value,dict)and"path"in value:shared[key]=value.get("package",key)
    crates={}
    for name,data in manifests.items():
        package=data.get("package")
        if not isinstance(package,dict)or not isinstance(package.get("name"),str):continue
        folder=name[:-len("/Cargo.toml")];sections=[data]+[v for v in(data.get("target")or{}).values()if isinstance(v,dict)]
        deps=set()
        for section in sections:
            for kind in("dependencies","dev-dependencies","build-dependencies"):
                for key,value in(section.get(kind)or{}).items():
                    if isinstance(value,dict)and"path"in value:deps.add(value.get("package",key))
                    elif isinstance(value,dict)and value.get("workspace")is True and key in shared:deps.add(shared[key])
        targets={(data.get("lib")or{}).get("name")or package["name"].replace("-","_")}
        targets.update(t.get("name")for kind in("bin","test")for t in data.get(kind)or[]if isinstance(t,dict)and t.get("name"))
        targets.update(path[len(folder)+len("/tests/"):-3]for path in entries
                       if path.startswith(folder+"/tests/")and path.endswith(".rs")and path.count("/")==folder.count("/")+2)
        crates[package["name"]]={"dir":folder,"deps":deps,"targets":{t.replace("-","_")for t in targets if t}}
    return crates
def merge_package_of(path,crates):
    """The workspace crate a changed path compiles into (its deepest crate folder), or None for non-Rust files."""
    if not(path.endswith(".rs")or path.rsplit("/",1)[-1]in("Cargo.toml","build.rs")):return None
    found=[name for name,crate in crates.items()if path.startswith(crate["dir"]+"/")]
    return max(found,key=lambda name:len(crates[name]["dir"]),default=None)
def merge_failed_packages(text,failed_step,crates):
    """Workspace crates a merged build's failure names: `could not compile` lines, the source file of each compiler
    error, and the crate of the failing test executable (failed_step: tests/<target>-<hash>)."""
    found=set();text=text or"";error=False
    for line in text.splitlines():
        stripped=line.strip()
        named=re.search(r"could not compile `([A-Za-z0-9_.-]+)`",stripped)
        if named:
            if named[1]in crates:found.add(named[1])
            continue
        if re.match(r"(error|warning)(\[[A-Z]+[0-9]+\])?: ",stripped):error=stripped.startswith("error")
        at=re.match(r"--> (\S+?):\d+:\d+",stripped)
        if at and error:
            path=at[1].removeprefix("/build/")
            package=None if path.startswith("/")else merge_package_of("v3/"+path,crates)
            if package:found.add(package)
            error=False
    stem=re.fullmatch(r"tests/([a-z0-9_]+)-[a-f0-9]{16}",failed_step or"")
    if stem:
        owners=[name for name,crate in crates.items()if stem[1]in crate["targets"]]
        if len(owners)==1:found.add(owners[0])
    return found
def merge_attribute(failed,own_paths,crates):
    """The one member a failure is pinned on, else None. failed: failing crates; own_paths: {job_id: own changed paths}.
    A member whose changed crates failed is pinned; if none changed them, the member whose changed crates they
    depend on is pinned. Either rule pins only when exactly one member qualifies."""
    if not failed:return None
    changed={jid:{p for p in(merge_package_of(path,crates)for path in paths)if p}for jid,paths in own_paths.items()}
    direct=[jid for jid,packages in changed.items()if packages&failed]
    if direct:return direct[0]if len(direct)==1 else None
    closure=set();stack=list(failed)
    while stack:
        for dep in crates.get(stack.pop(),{}).get("deps",()):
            if dep not in closure:closure.add(dep);stack.append(dep)
    through=[jid for jid,packages in changed.items()if packages&closure]
    return through[0]if len(through)==1 else None
_TEST_FN=re.compile(r"^([ \t]*)(?:pub(?:\([a-z]+\))? +)?(?:async +)?fn +(\w+)",re.M)
def merge_functions(text):
    """{name: set of bodies} of a Rust file's functions, each cut at the closing brace on its own indentation (rustfmt)."""
    found={}
    for at in _TEST_FN.finditer(text):
        end=text.find("\n"+at[1]+"}",at.end())
        found.setdefault(at[2],set()).add(text[at.start():end if end>=0 else len(text)])
    return found
def merge_changed_functions(base,task,paths):
    """Names of the functions a release adds or rewrites in its changed Rust files. base, task: archive entries."""
    names=set()
    for path in paths:
        if not path.endswith(".rs")or path not in task:continue
        before,after=(merge_functions(files[path][1].decode("utf-8","replace"))if path in files else{}for files in(base,task))
        names.update(name for name,bodies in after.items()if bodies-before.get(name,set()))
    return names
def merge_attribute_tests(failing,changed):
    """The one member that adds or rewrites every failing test (12-23: 071f244b was split although one member alone added
    the test that failed), else None. failing: test paths; changed: {job_id: function names} (merge_changed_functions)."""
    owners=set()
    for test in failing or():
        mine=[jid for jid,names in changed.items()if str(test).rsplit("::",1)[-1]in names]
        if len(mine)!=1:return None
        owners.add(mine[0])
    return owners.pop()if len(owners)==1 else None
# Tests that compare the source with a fixed list or count: a correct change still fails them until the list is updated
# (12-23: three releases in one evening). (changed path patterns, cargo test filter, what to do)
GUARD_TESTS=(
    (("v3/src/api/credential_routes.rs","v3/src/api/route_guard_table.rs","v3/src/api/mod.rs","v3/src/api/embed.rs"),
     "widget_credentials_reach_only_allowlisted_routes","a new or removed route: is the public chat widget meant to reach it? then update the expected number"),
    (("v3/src/api/*","v3/crates/modules/chat/host/*","v3/crates/modules/extensions/host/*"),
     "every_new_run_reaches_a_reserving_writer","code that starts a run: it must reserve the person's limit first; then add the file to the list"),
    (("v3/config/*",),"every_live_setting_is_described_or_excluded_with_a_reason","a new or renamed setting needs a description or a reason"),
    (("v3/abilities/*.tool.json","v3/crates/modules/worker/*"),"worker_tools_accept_exactly_their_declared_arguments","tool arguments must match their declaration"),
)
def guard_tests(paths):
    """The fixed-list tests a release's changed paths can break, for a quick run before it is handed in."""
    import fnmatch
    return[{"test":test,"why":why}for patterns,test,why in GUARD_TESTS if any(fnmatch.fnmatchcase(p,pattern)for p in paths for pattern in patterns)]
def merge_error_files(text):
    """The source file (archive path) of each compiler error in a merged build's output: the first `-->` location after
    an `error` line, as merge_failed_packages reads it; warnings and help locations are not counted."""
    import posixpath
    found=set();error=False
    for line in(text or"").splitlines():
        stripped=line.strip()
        if re.match(r"(error|warning)(\[[A-Z]+[0-9]+\])?: ",stripped):
            error=stripped.startswith("error")and"could not compile"not in stripped and"aborting due to"not in stripped
        at=re.match(r"--> (\S+?):\d+:\d+",stripped)
        if at and error:
            path=at[1].removeprefix("/build/")
            if not path.startswith("/"):found.add(posixpath.normpath("v3/"+path))
            error=False
    return found
def merge_attribute_files(files,own_paths):
    """File-level attribution (planner-approved 12-20, after FIRST MERGE 1148968f): when the crate rule pins no one, a
    compile failure whose every error file was changed by exactly one member, the same one, pins that member."""
    owners=set()
    for path in files:
        changed=[jid for jid,paths in own_paths.items()if path in paths]
        if len(changed)!=1:return None
        owners.add(changed[0])
    return owners.pop()if len(owners)==1 else None
def merge_excerpt(text,kind,failed,crates,limit=8000,files=None,hidden=()):
    """A pinned member's own share of a merged build's failure output: the compiler errors in its failing crates, or
    the failing test executable's failure section. Never other crates' diagnostics or other members' paths."""
    lines=(text or"").splitlines();kept=[]
    if kind=="test":
        start=next((i for i,line in enumerate(lines)if line.strip()=="failures:"),None)
        if start is not None:
            end=next((i for i in range(start,len(lines))if lines[i].startswith("test result: FAILED")),len(lines)-1)
            kept=lines[start:end+1]
    else:
        block=[]
        def close():
            at=next((re.match(r"\s*--> (\S+?):\d+:\d+",line)for line in block if re.match(r"\s*--> ",line)),None)
            path=at[1].removeprefix("/build/")if at else""
            if block and at and not path.startswith("/")and merge_package_of("v3/"+path,crates)in failed and(
                    files is None or __import__("posixpath").normpath("v3/"+path)in files):kept.extend(block)
        for line in lines:
            stripped=line.strip()
            if re.match(r"(error|warning)(\[[A-Z]+[0-9]+\])?: ",stripped)or not stripped:
                close();block=[]
                if stripped.startswith("error")and"could not compile"not in stripped and"aborting due to"not in stripped:block=[line]
            elif block:block.append(line)
        close()
    # A kept block may point elsewhere (help notes): never a line naming a file another member changed.
    names=[path.removeprefix("v3/")for path in hidden if path]
    kept=[line for line in kept if not any(name in line for name in names)]
    return"\n".join(kept)[-limit:]
def merge_split(job_ids):
    """Bisect order: the first half (older releases) builds first, the second half on top of it."""
    half=(len(job_ids)+1)//2
    return list(job_ids[:half]),list(job_ids[half:])
# Manual queue order (build-service/README.md "Manual queue order"). A job's place is its queue_key: by default its
# age, hot UI operations QUEUE_HOT_LEAD seconds ahead (the order before manual moves existed); a move or a bump
# stores a key between its new neighbours on the job record, so the order survives broker restarts. The release of
# a live uncommitted broker install still goes first whatever the keys (Broker._start_order).
QUEUE_PLACES=("front","back","before","after")
QUEUE_HOT_LEAD=1e10
QUEUE_MOVES_KEPT=20
def queue_key(job,hot):
    """A job's place in the queue: its stored queue_key, else its age with hot operations ahead."""
    key=job.get("queue_key")
    if type(key)in(int,float)and key==key:return float(key)
    return float(job.get("created_at")or 0)-(QUEUE_HOT_LEAD if job.get("operation")in hot else 0)
def queue_keys(place,keys,index=None,count=1,now=0.):
    """count ascending keys for jobs placed at place among the other queued jobs' keys (ascending, queue order);
    index is the target's position for before and after. back also goes behind jobs queued later than now.
    None when no key fits strictly between the neighbours (renumber the queue first)."""
    if place=="front":lo,hi=None,(keys[0]if keys else None)
    elif place=="back":lo,hi=max(keys[-1]if keys else now,now),None
    elif place=="before":lo,hi=(keys[index-1]if index else None),keys[index]
    else:lo,hi=keys[index],(keys[index+1]if index+1<len(keys)else None)
    if lo is None and hi is None:return[now+n for n in range(count)]
    if lo is None:return[hi-count+n for n in range(count)]
    if hi is None:return[lo+1+n for n in range(count)]
    step=(hi-lo)/(count+1);found=[lo+step*(n+1)for n in range(count)]
    return found if all(a<b for a,b in zip([lo]+found,found+[hi]))else None
def queue_spread(keys,gap,count=1):
    """New keys for all jobs (ascending) so that count keys fit between keys[gap] and keys[gap+1]: only a window of
    jobs around the gap is respaced, evenly between the nearest keys outside it (or past the ends), so no job
    passes another and none crosses into the hot tier. Returns (keys, free slot keys)."""
    n=len(keys);a,b=gap,gap+1
    while True:
        width=b-a+1+count
        lo=keys[a-1]if a>0 else keys[0]-width-1
        hi=keys[b+1]if b+1<n else keys[-1]+width+1
        slots=[lo+(hi-lo)*(k+1)/(width+1)for k in range(width)]
        if all(x<y for x,y in zip([lo]+slots,slots+[hi])):
            mine=gap-a+1
            new=keys[:a]+slots[:mine]+slots[mine+count:]+keys[b+1:]
            return new,slots[mine:mine+count]
        if a==0 and b==n-1:raise ValueError("queue keys cannot be spread")
        grow=b-a+1;a,b=max(0,a-grow),min(n-1,b+grow)
def queue_passed(before,after,moved):
    """Job IDs that were ahead of moved in before (queue order) and are behind it in after."""
    if moved not in after:return[]
    ahead=set(before[:before.index(moved)])if moved in before else set()
    return[key for key in after[after.index(moved)+1:]if key in ahead]
def sibling(name):
    """Load the exact paired installed implementation, never a model-selected path."""
    spec=importlib.util.spec_from_file_location("build_scheduler_"+name,Path(__file__).with_name(name+".py"))
    value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value);return value
ownership=sibling("ownership")
# A new broker module reaches a release only through the NEXT install (the running installer's file list copies the
# files; 12-21 cc2b8b55 crashed at every start on this import): without it record retention is simply unavailable.
try:retention=sibling("retention")
except FileNotFoundError:retention=None
# Kept for recovery (host.py PINNED_JOB); its task record is never trimmed.
PINNED_JOB="4f605f3b-4444-4447-a511-3a9d4b9677df"
# Blocker board: notes sessions leave on each other's broker tasks live in the standalone board
# service (board_host.py), so they work while the broker is down. The broker forwards note and
# notes, vouches for the author's task and session, and reports its open tasks so notes on ended
# tasks are archived. Wait cycles stay here: they need the live queue and claims.
class BoardClient:
    def __init__(self,socket_path,call=None):
        self.socket_path=socket_path;self.last_push=0.
        self._call=call or self._socket_call
        # Called with (request, result) after each successful board call; the scheduler logs steward events with it.
        self.on_event=None
    def _socket_call(self,request):
        # Loaded on first use: the release that introduces board_host.py is installed by the previous
        # installer, which does not copy it yet, and the broker must still start without it.
        if not Path(__file__).with_name("board_host.py").is_file():raise ValueError("Board service not installed yet")
        if not hasattr(self,"_board_host"):self._board_host=sibling("board_host")
        return self._board_host.call(self.socket_path,request)
    def call(self,request):
        try:result=self._call(request)
        except OSError as error:raise ValueError("Board service unavailable: "+str(error)[:120])
        if self.on_event:
            try:self.on_event(request,result)
            except Exception:pass  # noqa: BLE001 - the event log is evidence only
        return result
    def notes(self,label,limit=10,archived=False):
        """Open (or archived) notes on one task; never consumes notices. None when the board is away."""
        try:return self._call({"action":"list","task":label,"limit":limit,"archived":archived})
        except (OSError,ValueError):return None
    def push(self,live,every=60):
        """Report open tasks at most once a minute; a board outage only delays clean-up."""
        if time.time()-self.last_push<every:return
        self.last_push=time.time()
        try:self._call({"action":"tasks","live":live})
        except (OSError,ValueError):pass

class Conflict(ValueError):
    """Preserve machine-readable blockers through the broker transport."""
    def __init__(self,details):
        """Preserve bounded structured blockers through the broker error transport."""
        self.details={"kind":"ownership_conflict","next_step":"The request is queued and the task keeps its draft and claims. Call wait with no job_id to be told when the claims are granted, then repeat this call; the blocking task has been told on its board; send it your own note (blockers[].note_with) if you need it to give way.",**details};super().__init__(ownership.canonical(self.details))
ARGUMENT_HINTS={"recover":"recover takes task_id, expected_revision and expected_epoch (from reservations); take_over with task_id needs neither"}
def unsupported_arguments(action,extra):
    """Name what was refused and, where known, what the action takes."""
    text="Unsupported scheduler arguments"+(": "+", ".join(sorted(extra))if extra else": action "+str(action))
    return ValueError(text+("; "+ARGUMENT_HINTS[action]if action in ARGUMENT_HINTS else""))
# Source reservations and completion. Config: build-service/scheduler-defaults.json -> mode, orphan_after_seconds; protected installation overrides at broker restart.

# Check kinds that compile no Rust: they run beside any Rust work and take no Rust check slot.
RUST_FREE_CHECKS=frozenset({"python_test","ui_test","dependencies","runtime_readability","fmt"})
def rust_check(job):
    """A check that compiles the Rust workspace in its own output folder."""
    return job.get("operation")=="check"and job.get("check_task")not in RUST_FREE_CHECKS

def audit_load(jobs,active,now):
    """(count, longest wait in seconds) of the queued jobs that need the build slot or a Rust check place. A job that
    waits only for its own audit is not waiting for either."""
    waits=[now-(job.get("queue_created_at")or job.get("created_at")or now)for job in jobs
           if job.get("status")=="queued"and job.get("job_id")not in active
           and(job.get("operation")in("build","build_deploy")or rust_check(job))
           and not job.get("check_group")  # it runs with other checks now
           and not str(job.get("waiting_reason")or"").startswith("waits for the build audit")]
    return len(waits),max(waits,default=0)
def audit_busy(settings,count,longest):
    """Why the broker counts as backed up (scheduler.audit_timing), or None."""
    if count>=settings["busy_waiting_jobs"]:return"%d builds and checks wait (limit %d)"%(count,settings["busy_waiting_jobs"])
    if count and longest>=settings["busy_wait_minutes"]*60:return"a build or check has waited %d min (limit %d)"%(longest//60,settings["busy_wait_minutes"])
    return None
def audit_timing(settings,count,longest,busy_at,now):
    """("early" or "late", why) for a build audit about to be timed: early while the broker is backed up, and until it
    has not been for calm_minutes (busy_at: when it last was, None when it was not since the broker started)."""
    if settings["mode"]!="auto":return settings["mode"],"the audit_timing mode is "+settings["mode"]
    busy=audit_busy(settings,count,longest)
    if busy:return"early","the broker is backed up: "+busy
    if busy_at is not None and now-busy_at<settings["calm_minutes"]*60:
        return"early","the broker was backed up %d min ago (calm after %d)"%((now-busy_at)//60,settings["calm_minutes"])
    return"late","the broker is not backed up"

class JournalIndex:
    """Pending scheduler journal records (path -> (task_key, request_id)), shared by every Scheduler of the process."""
    RESCAN_SECONDS=60
    def __init__(self):
        self.lock=threading.Lock();self.folder=None;self.scanned=0.;self.pending={}
        # A scan runs outside the broker lock (12-21 group J), so writes land while it reads: write_record's notes
        # made during a scan are replayed onto its result, and a request written between scans is never lost.
        self.scan_lock=threading.Lock();self.scanning=False;self.during=[]
    def fresh(self,folder):
        with self.lock:return self.folder==str(folder)and time.monotonic()-self.scanned<self.RESCAN_SECONDS
    def filled(self,folder):
        """Whether a completed scan of folder backs the index (any age: write_record keeps it current)."""
        with self.lock:return self.folder==str(folder)
    def load(self,folder,pending):
        """A saved index (Scheduler._load_saved_index): fills it without ending a scan in progress."""
        with self.lock:
            if self.folder!=str(folder):self.folder=str(folder);self.scanned=0.;self.pending=dict(pending)
    def begin_scan(self):
        with self.lock:self.scanning=True;self.during=[]
    def refill(self,folder,pending):
        with self.lock:
            pending=dict(pending)
            for path,entry in self.during:
                if entry is None:pending.pop(path,None)
                else:pending[path]=entry
            self.folder=str(folder);self.scanned=time.monotonic();self.pending=pending;self.scanning=False;self.during=[]
    def note(self,path,value):
        """write_record's update: a record becomes or stops being pending."""
        with self.lock:
            if self.scanning:
                self.during.append((str(path),(value.get("task_key"),value.get("request_id"))if isinstance(value,dict)and value.get("state")=="pending"else None))
            if self.folder!=str(path.parent):return
            if isinstance(value,dict)and value.get("state")=="pending":self.pending[str(path)]=(value.get("task_key"),value.get("request_id"))
            else:self.pending.pop(str(path),None)
    def first_pending(self,key,except_path=None):
        """The same answer as the full scan: the first pending record of key in file-name order."""
        with self.lock:matches=sorted(p for p,(task_key,_)in self.pending.items()if task_key==key)
        for path in matches:
            if except_path is not None and Path(path)==Path(except_path):continue
            with self.lock:entry=self.pending.get(path)
            if entry:return entry[1]
        return None


JOURNAL_INDEX=JournalIndex()


class Scheduler:
    """Derive authority and scope from the broker; caller assertions never certify a release."""
    actions={"create","resources","pause","resume","priority","reconcile","increase_memory","reservations","reserve","heartbeat","continue","acceptance","complete","handoff","takeover_preview","takeover","recover","reconcile_acquisition","clear_pending_requests","reconcile_continuation","reopen","rebase","note","notes","note_remove","pending_requests"}
    def __init__(self,broker,config):
        """Load reviewed coordination policy and open its private durable ownership store."""
        self.broker=broker;self.config=config
        policy=config.get("scheduler",{})
        self.mode=policy.get("mode","observe")
        self.full_pass_at=0.;self.retention_last=0.;self.retention_thread=None
        self.refresh_policy()
        self.last_trim=0.
        self.store=ownership.Ownership(broker.work_dir/"ownership.sqlite")
        # The board's socket sits beside the broker's runtime folder (board_host.paths).
        self.board=BoardClient(Path(config.get("runtime_root","/tmp/webagent-runtime/build")).parent/"board"/"board.sock")
        # Steward event log writers (docs/broker-steward.md): board notes, claims and wait cycles.
        self.board.on_event=self.board_event
        self.log_claims()
        self.cycles_seen={}
        try:self.close_interrupted_heartbeats()
        except Exception:pass  # never block startup; such a record then needs the usual recovery
        try:self.reconcile_pending()
        except Exception:pass  # same: an unsettled record stays pending and its refusal names it
    def refresh_policy(self):
        """Take the time limits from the settings, at start and after a live change (Broker.adopt_settings)."""
        policy=self.config.get("scheduler",{})
        self.orphan_after=policy.get("orphan_after_seconds",300)
        # Requests run the non-essential housekeeping parts at most this often; the 60 s tick always runs them.
        self.housekeeping_full_seconds=policy.get("housekeeping_full_seconds",30)
        # park_after_minutes is the broker's one waiting limit: a failed release keeps its claims that long too.
        self.failure_grace=policy.get("park_after_minutes",15)*60
        self.closeout_grace=policy.get("closeout_grace_seconds",604800)
        self.registry_retention=policy.get("registry_retention_seconds",604800)
        self.registry_keep=policy.get("registry_keep_finished",200)
        self.registry_high_water=policy.get("registry_high_water",800)
        # Record retention (retention.py), 0 = off: at most one run a day, on its own thread outside the lock.
        self.retention_days=policy.get("retention_days",0)

    def steward_log(self,kind,item=None,detail=None):
        """Log one steward event through the broker, when it keeps an event log."""
        log=getattr(self.broker,"log_event",None)
        if callable(log):log(kind,item=item,detail=detail)
    def board_event(self,request,result):
        """Log each board note the broker posts or clears, naming the task it is on."""
        action=request.get("action")
        if action=="post":
            target=next((i for i in self.broker.work.values()if i.get("task_id")==request.get("to_task")),None)
            note=result if isinstance(result,dict)else{}
            self.steward_log("note_posted",target,{"to_task":request.get("to_task"),"note_id":note.get("id"),"from_task":request.get("from_task"),
                "from_session":request.get("session"),"author":request.get("author"),"text":str(request.get("text")or"")[:300]})
        elif action=="remove":
            self.steward_log("note_cleared",None,{"note_id":request.get("id"),"kind":request.get("kind"),"author":request.get("author"),"reason":str(request.get("reason")or"")[:300]})
    CLAIM_CALLS=("acquire","release_scopes","release_frozen_scopes","release_deployed_scopes","retire")
    def log_claims(self):
        """Wrap the claim store's acquire and release calls so each logs a steward event; the store itself is unchanged."""
        def scopes(values):
            values=list(values or [])
            return {"scopes":values[:50],"count":len(values)}
        for name in self.CLAIM_CALLS:
            original=getattr(self.store,name)
            def logged(*args,_name=name,_original=original,**kwargs):
                item=self.broker.work.get(args[0]if args else kwargs.get("task"))
                if _name=="acquire":self.steward_log("claim_requested",item,scopes(args[4]if len(args)>4 else kwargs.get("scopes")))
                result=_original(*args,**kwargs)
                if _name=="acquire"and result.get("acquired"):self.steward_log("claim_granted",item,scopes(result["task"]["scopes"]))
                elif _name=="acquire":
                    self.steward_log("claim_waited",item,{**scopes(result["task"]["requested"]),"holders":[{"task_id":b.get("label"),"session":self.session(b.get("task_id")),
                        "state":b.get("state"),"scopes":list(b.get("scopes")or[])[:50]}for b in result.get("blockers",[])]})
                elif _name=="retire":self.steward_log("claim_released",item,{"via":_name,"scopes":"all","reason":str(args[1]if len(args)>1 else kwargs.get("reason")or"")[:300]})
                else:self.steward_log("claim_released",item,{"via":_name,**scopes(args[4]if len(args)>4 else kwargs.get("scopes"))})
                return result
            setattr(self.store,name,logged)
    def log_wait_cycles(self,tasks=None):
        """Log each wait cycle (tasks queued behind each other) once when it appears or changes. tasks: a
        tasks_snapshot() read once by housekeeping."""
        seen={}
        for key,item in list(self.broker.work.items()):
            if item.get("mode")!="isolated":continue
            try:
                if not(tasks[key]if tasks is not None else self.store.get(key))["requested"]:continue
                cycles=self.broker.wait_cycles(key)
            except Exception:continue  # noqa: BLE001 - evidence only
            if not cycles:continue
            seen[key]=ownership.canonical(cycles)
            if self.cycles_seen.get(key)!=seen[key]:self.steward_log("wait_cycle",item,{"cycles":cycles})
        self.cycles_seen=seen
    @staticmethod
    def owner(trusted,workspace):
        """Caller identity is sealed by Unix-peer or Rust transport, not model arguments."""
        return ownership.canonical([trusted["user_id"],workspace])
    def ensure(self,item,trusted,workspace):
        """Register unclassified legacy tasks only on explicit interaction; do not infer completion."""
        key=item["key"];owner=self.owner(trusted,workspace)
        try:value=self.store.get(key)
        except ValueError:value=self.store.begin(key,owner,item["task_id"],"scheduler-begin-"+key[:48])
        if value["owner"]!=owner:raise PermissionError("Logical task owner changed")
        # An orphan release retires the claims and raises the store epoch; the same owner's recover
        # continues at that epoch, so the cached copy follows it (another owner was refused above).
        if item.get("ownership_epoch")!=value["epoch"]and value["epoch"]>item.get("ownership_epoch",-1):
            item["ownership_epoch"]=value["epoch"];self.broker._save_work()
        return value
    def task_jobs(self,item):
        return [j for j in self.broker.jobs.values()if j.get("ownership_id")==item["key"]or(j.get("task_id")==item["task_id"]and j.get("user_id")==item.get("user_id")and j.get("workspace")==item.get("workspace"))]
    def settled(self,item):
        """No job of the task can still run, and none left an unreconciled deployment effect."""
        return not self.unsettled(item)
    def jobs_by_task(self):
        """task_jobs for many tasks from one pass over all jobs; each scan of its own held the lock 20.5 s (#563, 12-24)."""
        owned,named={},{}
        for place,j in enumerate(list(self.broker.jobs.values())):
            owned.setdefault(j.get("ownership_id"),[]).append((place,j))
            named.setdefault((j.get("task_id"),j.get("user_id"),j.get("workspace")),[]).append((place,j))
        def jobs(item):
            found=dict(owned.get(item["key"],()));found.update(named.get((item["task_id"],item.get("user_id"),item.get("workspace")),()))
            return[found[place]for place in sorted(found)]
        return jobs
    def unsettled(self,item,jobs=None):
        """The task's jobs that can still run or left an unreconciled deployment effect; jobs are the task's when known."""
        return[j for j in(self.task_jobs(item)if jobs is None else jobs)
               if not(j.get("status")in {"failed","cancelled","stale","completed"}or unstarted_interruption(j)or j.get("operator_adopted_at"))
               or live_effect(j)]
    def failed_release(self,item):
        """A closed task whose latest release failed before any deployment effect; it may reopen for a fix."""
        job=self.broker.jobs.get(item.get("job_id"))or{}
        return item.get("mode")=="isolated"and item.get("status")=="closed"and(job.get("status")in {"failed","cancelled","stale"}or unstarted_interruption(job))and self.settled(item)
    def adopted_release(self,item):
        """A closed task whose latest release an operator adopted while its checkout promotion conflicted; it may be
        abandoned to free its claims (the served release stays as it is)."""
        job=self.broker.jobs.get(item.get("job_id"))or{}
        return(item.get("mode")=="isolated"and item.get("status")=="closed"and job.get("status")!="completed"
               and bool(job.get("operator_adopted_at"))and self.settled(item))
    def closeout_failed(self,item):
        """A closed task whose latest release completed but whose commit-and-release closeout failed, so it still
        holds its claims; abandon retries that closeout."""
        job=self.broker.jobs.get(item.get("job_id"))or{}
        return(item.get("mode")=="isolated"and item.get("status")=="closed"and job.get("status")=="completed"
               and(job.get("rebuild_closeout")or{}).get("status")=="failed"and self.settled(item))
    def promoted_release(self,item):
        """A closed task whose latest release completed and promoted its source, so nothing is left to reconcile."""
        job=self.broker.jobs.get(item.get("job_id"))or{}
        return(item.get("mode")=="isolated"and item.get("status")=="closed"and job.get("status")=="completed"
               and job.get("operation")not in{"check","deploy"}and job.get("checkout_promotion")!="conflicted"
               and not job.get("operator_not_installed_at")
               and self.release_synchronized(job)and self.settled(item))
    def closeout_unfinished(self,item):
        """A promoted release whose commit-and-release closeout never finished, so it holds claims no action can retry."""
        job=self.broker.jobs.get(item.get("job_id"))or{}
        return self.promoted_release(item)and(job.get("rebuild_closeout")or{}).get("status")not in{"complete","failed"}
    def settle(self):
        """Closed tasks never keep queued requests. A failed release keeps its claims for the grace window so
        its owner can reopen, fix and resubmit; once that ends or the heartbeat lapses, every claim drops.
        Abandoned tasks keep nothing. Claims of a completed release wait for its commit and release_claims,
        or expire closeout_grace after a failed closeout. A promoted release whose closeout never finished cannot be
        retried by any action, so once its task is orphaned, or failure_grace ends, its claims are freed and the reason
        recorded.
        Any other orphan keeps its claims until its owner or an administrator takes it over or abandons it;
        only a claim row with no work record (nothing can resume it) is freed."""
        rows={r["id"]:r for r in self.store.list(open_only=True)if r["scopes"]or r["requested"]}
        for item in list(self.broker.work.values()):
            value=rows.get(item.get("key"))
            if value is None or item.get("mode")!="isolated"or item["status"]=="open"or not self.settled(item):continue
            if item.get("acquisition_refresh"):continue
            if item["status"]=="abandoned":
                self.store.retire(item["key"],"Abandoned task keeps no claims or queued requests",abandon=True)
            elif not value["scopes"]:
                self.store.retire(item["key"],"Closed task keeps no queued requests")
            elif self.failed_release(item):
                job=self.broker.jobs[item["job_id"]]
                # A parked release that expired frees its claims at once (host._resume_parked sets park_expired).
                if job.get("park_expired"):
                    self.store.retire(item["key"],"Parked release "+job["job_id"][:8]+" expired before its build audit decided")
                elif value["state"]=="orphaned"or self.store.clock()-job.get("finished_at",job.get("created_at",0))>self.failure_grace:
                    self.store.retire(item["key"],"Failed release "+job["job_id"][:8]+" was not reopened within the grace window")
            elif self.closeout_failed(item):
                # A failed closeout may be retried (abandon) for closeout_grace; after that its claims expire
                # with the reason recorded, so a stale hold never blocks other work indefinitely.
                job=self.broker.jobs[item["job_id"]]
                if self.store.clock()-job.get("finished_at",job.get("created_at",0))>self.closeout_grace:
                    reason=("Closeout of release "+job["job_id"][:8]+" failed for over "+str(self.closeout_grace//86400)
                            +" days; claims freed automatically")
                    item["closeout_waived"]={"by":"broker","reason":reason,"closeout":job.get("rebuild_closeout")}
                    self.broker._save_work()
                    self.store.retire(item["key"],reason)
                    self.broker.closeout_let_go(job)
            elif any(job["job_id"]==item.get("job_id")for job in list(getattr(self.broker,"_closeouts_cut_off",()))):
                continue  # the broker finishes this one right after its start (resume_closeouts)
            elif self.closeout_unfinished(item):
                # A closeout that never finished (the job ended before it ran, or it stopped part-way) cannot be
                # retried by abandon; an orphaned task would hold its claims forever without this branch.
                job=self.broker.jobs[item["job_id"]]
                if value["state"]=="orphaned"or self.store.clock()-job.get("finished_at",job.get("created_at",0))>self.failure_grace:
                    reason=("Promoted release "+job["job_id"][:8]+" never finished its closeout; claims freed automatically")
                    item["closeout_waived"]={"by":"broker","reason":reason,"closeout":job.get("rebuild_closeout")}
                    self.broker._save_work()
                    self.store.retire(item["key"],reason)
            elif self.promoted_release(item):
                # A completed promoted release with a complete closeout has nothing left to reconcile:
                # no action could free these claims, so the broker retires them and records why.
                job=self.broker.jobs[item["job_id"]]
                reason=("Promoted release "+job["job_id"][:8]+" completed and its closeout is complete; claims freed automatically")
                item["claims_freed"]={"by":"broker","reason":reason}
                self.broker._save_work()
                self.store.retire(item["key"],reason)
        # An orphan with no work record can never resume, so its claims go at once.
        items={i.get("key")for i in self.broker.work.values()}
        for key,value in rows.items():
            if value["state"]=="orphaned"and key not in items:
                self.store.retire(key,"Orphaned claim row has no work record")
    def maybe_retention(self,now=None):
        """Start the daily record retention run when scheduler.retention_days is set; never under the broker lock:
        housekeeping only starts the thread, which reads and deletes in short SQLite transactions of its own."""
        now=time.time()if now is None else now
        if not self.retention_days or now-self.retention_last<86400:return None
        if retention is None:return None  # module not installed yet (it arrives with the next install)
        if self.retention_thread is not None and self.retention_thread.is_alive():return None
        self.retention_last=now
        self.retention_thread=threading.Thread(target=self.run_retention,name="record-retention",daemon=True)
        self.retention_thread.start();return self.retention_thread
    def run_retention(self):
        """One retention run; its result (counts, removed, first-run backup) is kept in coordination/retention-backup."""
        work=self.broker.work_dir;journal=work/"scheduler-requests";backup=work/"retention-backup"
        try:
            result=retention.plan(work/"ownership.sqlite",journal,work.parent,self.retention_days)
            cache=self.__dict__.setdefault("_journal_states",{})
            done=retention.apply(result,work/"ownership.sqlite",journal,backup,forget=lambda p:cache.pop(p,None))
            report={"at":time.time(),"days":self.retention_days,"counts":result["counts"],"removed":done}
        except Exception as error:  # noqa: BLE001 - retention is housekeeping; a failure only leaves records in place
            report={"at":time.time(),"error":str(error)[:500]}
        try:backup.mkdir(mode=0o700,exist_ok=True);(backup/"last-run.json").write_text(json.dumps(report,indent=1))
        except OSError:pass
        return report
    def trim_registry(self):
        """Hourly, or at once above the high-water mark: forget finished tasks that nothing on disk still uses.
        Both registries refuse new tasks at 1,000 rows. A task goes only when its record holds no claim, its
        work item is closed or abandoned with every job settled, and its source tree and job artifacts are
        already pruned. The newest finished tasks stay for history; above the high-water mark age is ignored."""
        rows={r["id"]:r for r in self.store.list()}
        full=max(len(rows),len(self.broker.work))>=self.registry_high_water
        now=self.store.clock()
        if not full and now-self.last_trim<3600:return []
        self.last_trim=now;idle=self.store.idle();state=self.broker.state
        finished=[];jobs_of=self.jobs_by_task()
        for key,value in rows.items():
            if value["state"]in {"owned","validating"}or value["scopes"]or value["requested"]:continue
            item=self.broker.work.get(key)
            if item is None:
                # Records of an unknown task are leftovers unless they finished normally.
                if value["state"]not in {"complete","abandoned","waiting","orphaned"}:continue
            else:
                if value["state"]not in {"complete","abandoned"}or item.get("status")not in {"closed","abandoned"}:continue
                jobs=jobs_of(item)
                if self.unsettled(item,jobs):continue
                if item.get("job_id")==PINNED_JOB or(self.broker.work_dir/"trees"/key).exists():continue
                if any((state/j["job_id"]).exists()for j in jobs if j.get("job_id")):continue
            finished.append(key)
        finished.sort(key=lambda k:idle.get(k,0),reverse=True)
        chosen=[k for k in finished[self.registry_keep:]if full or now-idle.get(k,now)>=self.registry_retention][:200]
        # A task whose build audit still asks the user something: the question closes now, and the task goes at a later
        # trim, so its chat is still known while the app marks the question closed there (#760).
        audits={k:(self.broker.work.get(k)or{}).get("audit_id")for k in chosen}
        if any(audits.values()):
            try:
                closed=self.broker.audit.close_forgotten({a for a in audits.values()if a})
                chosen=[k for k in chosen if audits[k]not in closed]
            except Exception as error:  # noqa: BLE001 - the audit poll closes a question left behind
                print("Closing forgotten tasks' audit questions failed: "+type(error).__name__,flush=True)
        if not chosen:return []
        removed=self.store.prune(chosen)
        dropped=[k for k in removed if self.broker.work.pop(k,None)is not None]
        if dropped:self.broker._save_work()
        return removed
    def origin(self,key):
        """Display origin of a task's owner; see operator_origin."""
        item=self.broker.work.get(key)or{}
        return operator_origin(item.get("user_id"),item.get("summary"))
    def session(self,key):
        """The owning session's name: the latest chat title, else session=<name> in the summary, else its session ID."""
        item=self.broker.work.get(key)or{}
        provenance=item.get("provenance")or{}
        name=provenance.get("session_name")
        if name:return name
        if(item.get("session_details")or{}).get("name"):return item["session_details"]["name"]
        match=re.search(r"session=([^;\]]{1,80})",item.get("summary","")[:601])
        if match:return match.group(1).strip()
        return "session "+str(provenance["session_id"])[:8] if provenance.get("session_id") else None
    def retention_allowed(self,key):
        """Keep registered task source until explicit verified agent completion; old clearances do not release claims."""
        try:value=self.store.get(key)
        except ValueError:return self.mode!="enforce"
        return value["state"]=="complete"

    def components(self,item):
        """Derive conflicts from the owned tree's declarations: write ownership follows edited paths only."""
        root=Path(item["workspace_path"])
        # No installed compiler list here (12-23): Components never read it, yet fetching it ran a docker exec on the
        # application container inside the broker lock on every apply, finish and check, and an unreadable manifest
        # (a container mid-swap) refused the request. The release closeout's dependency check reads it where it is used.
        return ownership.Components(root,(),self.config.get('scheduler',{}).get('ui_file_reservations',False))
    def waiter_changes(self,item):
        """Compare application source to its sealed baseline; never modify either source or inspection data."""
        tree=Path(item["workspace_path"]).parent
        baseline=self.broker.scheduler_entries((tree/"baseline.tar").read_bytes())
        current=self.broker.scheduler_entries(self.broker.scheduler_task_snapshot(tree))
        return sorted(p for p in set(baseline)|set(current)if p.startswith("v3/")and not p.startswith("v3/data/")and baseline.get(p)!=current.get(p))

    def require_clean_waiter(self,item,value):
        """Reject an edited waiting draft before acquiring claims that require a source refresh."""
        if value["state"]=="waiting"and value["requested"]and not item.get("rebuild")and self.waiter_changes(item):
            raise ValueError("Waiting task contains edits; preserve and replan before acquiring current source")

    # Operator recovery preserves a dirty draft and compensates its exact committed acquisition; authority, ownership and retry bindings are invariants.
    def reconcile_acquisition(self,args,trusted,workspace):
        """Compensate one committed, pre-refresh edited-waiter acquisition without changing its draft.

        Operator-only recovery binds the exact original request, committed receipt,
        current ownership CAS and source digest. It releases only that acquisition's
        claims, fences its epoch and settles both journals through durable retry.
        Original SQLite acquisition evidence and all source/baseline bytes remain.
        """
        required={"action","task_id","reserve_request","expected_inputs_sha256","expected_revision","expected_epoch","request_id"}
        if not trusted.get("local_caller")or set(args)!=required:
            raise PermissionError("Exact local-operator acquisition recovery required")
        original=args["reserve_request"]
        if not isinstance(original,dict)or set(original)!={"action","task_id","paths","expected_revision","expected_epoch","request_id"}or original["action"]!="reserve"or original["task_id"]!=args["task_id"]:
            raise ValueError("Exact original reserve request required")
        if type(args["expected_revision"])is not int or type(args["expected_epoch"])is not int or not isinstance(args["expected_inputs_sha256"],str)or not re.fullmatch(r"[a-f0-9]{64}",args["expected_inputs_sha256"]):
            raise ValueError("Current source and ownership binding required")
        with self.broker.lock:
            self.broker._incoming_lease(trusted)
            item=self.item(args,trusted,workspace);owner=self.owner(trusted,workspace);key=item["key"]
            path=self.journal_path(owner,args["request_id"],"acquisition-recovery-"+key)
            original_path=self.journal_path(owner,original["request_id"],key)
            digest=hashlib.sha256(ownership.canonical([owner,args]).encode()).hexdigest()
            def read_journal(p):
                """Read bounded existing broker evidence without following a substituted journal."""
                import stat
                fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
                try:
                    meta=os.fstat(fd)
                    if not stat.S_ISREG(meta.st_mode)or meta.st_nlink!=1 or meta.st_size>1024*1024:raise ValueError("Invalid acquisition recovery journal")
                    with os.fdopen(fd,"rb",closefd=False)as stream:return json.loads(stream.read(1024*1024+1))
                finally:os.close(fd)
            record=read_journal(path)if path.exists()or path.is_symlink()else None
            if record:
                if record["digest"]!=digest:raise ValueError("Request ID reused")
                if record["state"]=="done":return record["result"]
            previous=read_journal(original_path)
            original_digest=hashlib.sha256(ownership.canonical([owner,original]).encode()).hexdigest()
            if previous["task_key"]!=key or previous["request_id"]!=original["request_id"]or previous["digest"]!=original_digest:
                raise ValueError("Original acquisition binding differs")
            transition="action-"+hashlib.sha256(ownership.canonical([owner,key,original["request_id"]]).encode()).hexdigest()
            acquisition=self.store.receipt(transition)
            before=previous["value"]
            if not acquisition or acquisition.get("acquired")is not True or before["state"]!="waiting"or not before["requested"]or before["scopes"]or before["owner"]!=owner:
                raise ValueError("Committed empty-waiter acquisition required")
            committed=acquisition["task"]
            if committed["id"]!=key or committed["owner"]!=owner or not committed["scopes"]:
                raise ValueError("Committed acquisition identity differs")
            release_token="acquisition-release-"+hashlib.sha256(ownership.canonical([owner,key,args["request_id"]]).encode()).hexdigest()[:40]
            released=self.store.receipt(release_token)
            if previous["state"]!="pending"and not(previous["state"]=="rejected"and previous.get("reconciled_by")==args["request_id"]and released is not None):
                raise ValueError("Matching pending acquisition required")
            pending=self.pending(key,except_path=path)
            if pending not in (original["request_id"],None)or(pending is None and released is None):
                raise ValueError("Another scheduler transition requires recovery")
            if item.get("status")!="open"or item.get("job_id"):
                raise ValueError("Unpublished open draft required")
            if any(j.get("ownership_id")==key and j["status"]in {"queued","running","needs_decision","uncertain","interrupted"}for j in self.broker.jobs.values()):
                raise ValueError("Reconcile execution and active reviews before acquisition recovery")
            refresh=item.get("acquisition_refresh")
            if refresh!={"revision":committed["revision"]}and not(released is not None and refresh is None):
                raise ValueError("Matching pre-refresh acquisition required")
            folder=self.broker.work_dir/"acquisitions"/key/str(committed["revision"])
            if folder.is_symlink()or(folder.exists()and any(folder.iterdir())):
                raise ValueError("Acquisition filesystem effects require separate reconciliation")
            tree=Path(item["workspace_path"]).parent
            source=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
            binding={"source_sha256":source,"baseline_sha256":hashlib.sha256((tree/"baseline.tar").read_bytes()).hexdigest(),
                     "original_digest":original_digest,"acquisition_sha256":hashlib.sha256(ownership.canonical(acquisition).encode()).hexdigest()}
            if source!=args["expected_inputs_sha256"]or not self.waiter_changes(item):
                raise ValueError("Preserved edited draft source differs")
            if record:
                if record["binding"]!=binding:raise ValueError("Acquisition recovery source changed")
            else:
                current=self.store.get(key)
                if current["revision"]!=args["expected_revision"]or current["epoch"]!=args["expected_epoch"]or any(current[k]!=committed[k]for k in ["id","owner","epoch","generation","scopes","requested"]):
                    raise ValueError("Stale acquisition ownership binding")
                record={"digest":digest,"state":"pending","request_id":args["request_id"],"task_key":key,"binding":binding}
                self.write_record(path,record)
            if released is None:
                self.broker._incoming_lease(trusted)
                released=self.store.release_scopes(key,owner,args["expected_revision"],args["expected_epoch"],committed["scopes"],"Reconcile committed edited-waiter acquisition; preserve draft and original receipt",release_token)
            current=self.store.get(key)
            if any(current[k]!=released[k]for k in ["id","owner","epoch","generation","scopes","requested"])or current["scopes"]:
                raise ValueError("Released acquisition changed before reconciliation")
            item.pop("acquisition_refresh",None)
            item.update(ownership_epoch=current["epoch"],ownership_revision=current["revision"])
            item.pop("ownership_inputs_sha256",None);self.broker._save_work()
            if self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))!=source or hashlib.sha256((tree/"baseline.tar").read_bytes()).hexdigest()!=binding["baseline_sha256"]:
                raise ValueError("Draft changed during acquisition reconciliation")
            self.write_record(original_path,{**previous,"state":"rejected","error":"Committed acquisition explicitly reconciled and released; replan in a fresh task","reconciled_by":args["request_id"]})
            result={"task":current,"released_scopes":committed["scopes"],"source_preserved":True,**binding,"original_request_id":original["request_id"]}
            self.write_record(path,{**record,"state":"done","result":result})
            self.broker._start_next()
            return result

    def refresh_waiter(self,item,value):
        """A queued writer starts from current published code while preserving its old draft for recovery."""
        pending=item.get("acquisition_refresh")
        if pending is None:
            return
        tree=Path(item["workspace_path"]).parent
        folder=self.broker.work_dir/"acquisitions"/item["key"]/str(pending["revision"]);folder.mkdir(parents=True,exist_ok=True)
        captured=folder/"candidate.tar";prepared=folder/"prepared";archive=folder/"previous"
        if not captured.exists():
            baseline=self.broker.scheduler_entries((tree/"baseline.tar").read_bytes())
            old=self.broker.scheduler_entries(self.broker.scheduler_task_snapshot(tree))
            changed=[p for p in set(baseline)|set(old)if p.startswith("v3/")and not p.startswith("v3/data/")and baseline.get(p)!=old.get(p)]
            # A rebuild's tree is rewritten from the checkout on every press, so its partial writes are not edits.
            if changed and not item.get("rebuild"):raise ValueError("Waiting task contains edits; preserve and replan before acquiring current source")
            # Pin the same read-only inspection snapshot; it never becomes an application build input.
            live=self.broker.scheduler_preserve_inspection(self.broker._current_release_blob(),tree)
            captured.write_bytes(live)
        blob=captured.read_bytes()
        fresh=tree.exists()and(tree/"baseline.tar").is_file()and(tree/"baseline.tar").read_bytes()==blob
        if not fresh:
            if not prepared.exists():
                if not tree.exists()and not archive.exists():raise ValueError("Acquisition source requires reconciliation")
                old_tree=tree if tree.exists()else archive
                old=self.broker.scheduler_entries(self.broker.scheduler_task_snapshot(old_tree))
                temporary=folder/"preparing"
                if temporary.exists():
                    import shutil
                    shutil.rmtree(temporary)
                self.broker.scheduler_extract(temporary,blob)
                (temporary/"baseline.tar").write_bytes(blob);temporary.rename(prepared)
            if self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(prepared))!=self.broker.scheduler_digest(blob):
                raise ValueError("Prepared acquisition source changed")
            if tree.exists():
                if archive.exists():raise ValueError("Acquisition archive requires reconciliation")
                tree.rename(archive)
            prepared.rename(tree)
        item["base_inputs_sha256"]=self.broker.scheduler_digest(blob);item.pop("acquisition_refresh",None)
        item["acquisition_revision"]=pending["revision"];self.broker._save_work()
    def mark_waiter_refresh(self,item,previous,current):
        """Journal the refresh before replacing any task tree, retaining a stable retry revision."""
        if previous["state"]=="waiting"and previous["requested"]and item.get("acquisition_revision")!=current["revision"]:
            item["acquisition_refresh"]={"revision":current["revision"]};self.broker._save_work()
        self.refresh_waiter(item,current)

    def reserve(self,item,trusted,workspace,paths,request=None,expected=None,patch=None):
        """Acquire before edits; failed expansion returns concrete blockers without changing source."""
        value=self.ensure(item,trusted,workspace);self.refresh_waiter(item,value);scopes=self.components(item).scopes(paths,patch)if patch is not None else self.components(item).scopes(paths)
        self.require_clean_waiter(item,value)
        if value["state"]not in {"waiting","owned"}:
            self.store.assert_owned(value["id"],value["owner"],item["ownership_epoch"],scopes)
            return value
        if set(scopes)<=set(value["scopes"]):
            self.store.assert_owned(value["id"],value["owner"],item["ownership_epoch"],scopes);return value
        revision=value["revision"]if expected is None else expected
        token=request or"reserve-"+hashlib.sha256(ownership.canonical([value["id"],revision,scopes]).encode()).hexdigest()[:48]
        result=self.store.acquire(value["id"],value["owner"],revision,item["ownership_epoch"],scopes,token)
        if not result["acquired"]:
            blockers=[{**b,"session":self.session(b["task_id"]),"origin":self.origin(b["task_id"]),
                       "note_with":{"action":"note","task_id":item["task_id"],"target_task_id":b["label"],"reason":"..."}}for b in result["blockers"]]
            self.announce_wait(item,blockers,result["task"]["requested"]);raise Conflict({**result,"blockers":blockers})
        self.mark_waiter_refresh(item,value,result["task"])
        return result["task"]
    WAIT_NOTE="Automatic: task {waiter} (session \"{session}\") is queued behind this task for {scopes}. Finish normally if you are close; otherwise release or hand over what it needs."
    def announce_wait(self,item,blockers,wanted):
        """Tell each blocking task once per claim set, including after a resolve, until that set changes."""
        for b in blockers:
            try:
                # Only the claims that make this task wait: advisory ones (paths, module:general) are shown nowhere as blocking.
                held=b.get("scopes",[])
                scopes=", ".join(([x for x in wanted if any(ownership.blocking_overlap(x,s)for s in held)]or wanted)[:6])or"its claims"
                text=self.WAIT_NOTE.format(waiter=item["task_id"],session=self.session(item["key"]),scopes=scopes)[:1000]
                seen=False
                for archived in (False,True):
                    history=self.board.notes(b["label"],200,archived=archived)
                    if history is None:continue
                    if any(n.get("from_task")==item["task_id"]and n.get("text")==text for n in history.get("notes",[])):
                        seen=True;break
                if seen:continue
                self.board.call({"action":"post","author":self.author(item),"verified":True,"to_task":b["label"],"from_task":item["task_id"],
                                 "session":self.session(item["key"]),"text":text})
            except Exception:pass  # noqa: BLE001 - advice only; the queued request stands
    def notify_waiters(self,label,scopes,reason):
        """Tell tasks queued on released paths that the claims are free and they can retry."""
        released=set(scopes or ())
        if not released:return
        for waiter in list(self.broker.work.values()):
            if waiter.get("task_id")==label or waiter.get("status")=="abandoned":continue
            try:value=self.store.get(waiter["key"])
            except ValueError:continue
            if value["state"]!="waiting"or not value["requested"]:continue
            overlap=sorted({r for r in value["requested"]for s in released if ownership.scope_overlap(r,s)})
            if not overlap:continue
            text=("Automatic: task "+label+" released claims ("+", ".join(sorted(released)[:6])+"); your queued request for "
                  +", ".join(overlap[:6])+" can be retried with build_work wait or by sending it again. "
                  +("Reason: "+str(reason))[:200])[:1000]
            try:
                history=self.board.notes(waiter["task_id"],200)
                if history and any(n.get("text")==text for n in history.get("notes",[])):continue
                self.board.call({"action":"post","author":"broker","verified":True,"to_task":waiter["task_id"],"text":text})
            except Exception:pass  # noqa: BLE001 - notification only; the release stands
    def guard(self,item,trusted,workspace,paths,request,patch=None):
        """Enforced writes require ownership; observe mode records no implicit conflicting claims."""
        if self.mode!="enforce":return
        if item.get("mode")!="isolated":raise ValueError("Legacy shared work must be reconciled into an isolated task")
        self.housekeeping(full=False)
        if self.pending(item["key"]):raise ValueError("Scheduler transition requires exact-request recovery before editing")
        value=self.reserve(item,trusted,workspace,paths,patch=patch)
        scopes=self.components(item).scopes(paths,patch)if patch is not None else self.components(item).scopes(paths)
        self.store.assert_owned(value["id"],value["owner"],item["ownership_epoch"],scopes)
        item["ownership_revision"]=value["revision"]
    def edited(self,item,trusted,workspace,request):
        """Invalidate acceptance after a checked source edit; repeated applies return existing receipts."""
        if self.mode!="enforce":return
        value=self.store.get(item["key"])
        current=self.store.edited(value["id"],self.owner(trusted,workspace),value["revision"],item["ownership_epoch"],"edit-"+hashlib.sha256(ownership.canonical([item["key"],request]).encode()).hexdigest()[:48])
        item["source_generation"]=current["generation"];item["ownership_revision"]=current["revision"];self.broker._save_work()
    def submit(self,item,trusted,workspace,paths,inputs):
        """Direct operator patches also require derived claims before any build is admitted."""
        if self.mode!="enforce":return
        value=self.reserve(item,trusted,workspace,paths)
        # SQLite is the freshness authority; the work-file marker may be lost or
        # cleared after a claim release. Never reuse a prior epoch's receipt ID.
        binding={"inputs_sha256":inputs,"epoch":value["epoch"],"generation":value["generation"]}
        current=value
        if value["evidence"].get("submission")!=binding:
            token="submit-v2-"+hashlib.sha256(ownership.canonical(
                [item["key"],value["owner"],value["revision"],value["epoch"],inputs]).encode()).hexdigest()[:48]
            current=self.store.submitted(value["id"],value["owner"],value["revision"],
                                         item["ownership_epoch"],inputs,token)
        item["source_generation"]=current["generation"];item["ownership_revision"]=current["revision"]
        item["ownership_inputs_sha256"]=inputs;self.broker._save_work()
    def list(self,trusted,workspace,administrator=False,offset=0,limit=20,task_id=None,paths=None,housekeeping=True):
        """Expose reservation metadata only; private source, evidence bodies and chat text stay private.

        A task_id selects that task's rows with complete scope lists; paths narrows to holders
        or waiters for those paths; the unfiltered inventory hides claimless waiting rows,
        but shows an administrator the suspended ones (the Builds page's Paused cards)."""
        if type(offset)is not int or type(limit)is not int or not 0<=offset<=1000 or not 1<=limit<=50:raise ValueError("Bounded reservation page required")
        if task_id is not None and(not isinstance(task_id,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",task_id)):raise ValueError("Bounded task ID required")
        filtered=None
        if paths is not None:
            if not isinstance(paths,list)or not 1<=len(paths)<=128 or any(not isinstance(p,str)or not p or len(p)>240 for p in paths):raise ValueError("paths takes 1 to 128 source paths")
            filtered=set()
            for path in paths:
                source=ownership.source_path(path)
                filtered.add("path:"+source)
        if housekeeping:self.housekeeping(full=False)
        rows=self.store.list(open_only=True)
        result=[]
        now=self.store.clock();work=self.broker.work
        for r in rows:
            if r["state"]in {"complete","abandoned"}:continue
            if(task_id is None and filtered is None and r["state"]=="waiting"and not r["scopes"]and not r["requested"]
               and not(administrator and r["id"]in work and self.broker._suspended(work[r["id"]]))):continue
            result.append({k:r[k]for k in ["id","label","state","revision","epoch","generation","heartbeat","created","scopes","requested"]}|{"session":self.session(r["id"]),"origin":self.origin(r["id"]),"owned_by_caller":r["owner"]==self.owner(trusted,workspace),"idle_seconds":int(now-r["heartbeat"])})
        if task_id is not None:result=[r for r in result if r["label"]==task_id or r["id"]==task_id]
        if filtered is not None:
            def touches(row):
                return any(ownership.scope_overlap(scope,target)for target in filtered for scope in row["scopes"]+row["requested"])
            result=[r for r in result if touches(r)]
        # A queued task names what holds it up and how to clear it; nothing is ever released automatically.
        full={r["id"]:r for r in rows};now=self.store.clock()
        behind={}
        for w in rows:
            # An owned task keeps its claims while it queues for more, so any open request counts.
            if w["state"]not in {"waiting","owned"}or not w["requested"]:continue
            with self.store.transaction()as db:
                for b in self.store.blockers(w,w["requested"],db):behind[b["task_id"]]=behind.get(b["task_id"],0)+1
        for r in result:
            if behind.get(r["id"]):r["waiting_behind"]=behind[r["id"]]
            if r["owned_by_caller"]:
                queued=next((i.get("queued_patch")for i in self.broker.work.values()if i.get("key")==r["id"]),None)
                if queued:r["queued_patch"]={"request_id":queued["request_id"],"paths":queued["paths"],"fits":(queued.get("fit")or{}).get("fits")}
            if r["state"]not in {"waiting","owned"}or not r["requested"]:continue
            with self.store.transaction()as db:blocking=self.store.blockers(full[r["id"]],r["requested"],db)
            r["blocked_by"]=[{"task":b["label"],"session":self.session(b["task_id"]),"state":b["state"],
                "idle_seconds":int(now-full[b["task_id"]]["heartbeat"])if b["task_id"]in full else None,
                "clear_with":"build_work take_over or abandon with task_id "+b["label"]}for b in blocking]
            if r["owned_by_caller"]:
                # A claim-wait notice names exactly which requested paths it holds and which are
                # still blocked, so a partial grant is never reported as the whole request.
                with self.store.transaction()as db:
                    status=[]
                    for scope in r["requested"]:
                        held=scope in full[r["id"]]["scopes"]
                        blockers=[]if held else self.store.blockers(full[r["id"]],[scope],db)
                        status.append({"scope":scope,"granted":held,
                            "blocked_by":[{"task":b["label"],"session":self.session(b["task_id"]),"state":b["state"]}for b in blockers]})
                r["requested_status"]=status
        # The caller's own tasks name the server-issued session IDs of the same user's open tasks linked to them
        # (a shared draft path, a blocker or a waiter), so the app can tell a coordination message by ID.
        for r in result:
            if not r["owned_by_caller"]:continue
            mine=full[r["id"]];own={s for s in mine["scopes"]if s.startswith("path:")};linked=set()
            with self.store.transaction()as db:
                if mine["requested"]:linked|={b["task_id"]for b in self.store.blockers(mine,mine["requested"],db)}
                for w in rows:
                    if w["id"]==r["id"]or w["state"]in {"complete","abandoned"}:continue
                    if own&{s for s in w["scopes"]if s.startswith("path:")}:linked.add(w["id"])
                    elif w["requested"]and any(b["task_id"]==r["id"]for b in self.store.blockers(w,w["requested"],db)):linked.add(w["id"])
            sessions=set()
            for key in linked:
                item=next((i for i in self.broker.work.values()if i.get("key")==key),None)
                sid=((item or{}).get("provenance")or{}).get("session_id")
                if item and sid and item.get("user_id")==trusted.get("user_id"):sessions.add(sid)
            r["linked_sessions"]=sorted(sessions)
        legacy=[{"task_id":i["task_id"],"state":"legacy_review_required"}for i in self.broker.work.values()if i.get("mode")=="isolated"and i.get("status")!="abandoned"and not any(r["id"]==i["key"]for r in rows)]
        total=len(result);paged=result[offset:offset+limit]
        for r in paged:
            for key in ("scopes","requested"):
                if task_id is None and len(r[key])>32:
                    r[key+"_count"]=len(r[key]);r[key]=r[key][:32];r[key+"_truncated"]=True
                    r[key+"_notice"]=f"{key} truncated to 32 of {r[key+'_count']}; use reservations with task_id or takeover_preview for the full list"
        return {"mode":self.mode,"tasks":paged,"total":total,"offset":offset,"next_offset":offset+len(paged)if offset+len(paged)<total else None,"legacy":legacy[:20]if administrator else [r for r in legacy if any(i["task_id"]==r["task_id"]and self.broker._owned(i,trusted,workspace)for i in self.broker.work.values())]}
    def item(self,args,trusted,workspace,administrator=False):
        """Normal actions require the sealed owner; takeover uses an explicitly administrative lookup."""
        label=args.get("task_id")
        if not isinstance(label,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",label):raise ValueError("Bounded task ID required")
        if administrator:
            task_key=args.get("task_key")
            if task_key is not None and(not isinstance(task_key,str)or not re.fullmatch(r"[a-f0-9]{64}",task_key)):raise ValueError("Exact takeover task key required")
            if re.fullmatch(r"[a-f0-9]{64}",label):
                # The 64-hex key is an exact identity too, as takeover_preview shows it.
                found=[i for i in self.broker.work.values()if i["key"]==label]
                if not found:raise ValueError("Takeover task identity is missing or ambiguous")
                return found[0]
            found=[i for i in self.broker.work.values()if i["task_id"]==label and(task_key is None or i["key"]==task_key)]
            if len(found)!=1:raise ValueError("Takeover task identity is missing or ambiguous")
            return found[0]
        # The exact 64-hex key that status and takeover_preview show names one registered
        # task; the caller/workspace namespace is still enforced below.
        if re.fullmatch(r"[a-f0-9]{64}",label)and label in self.broker.work:
            item=self.broker.work[label]
            if item.get("user_id")!=trusted["user_id"]or item.get("workspace")!=workspace:raise PermissionError("Task key is outside this caller namespace")
            if args.get("task_key")is not None and args["task_key"]!=label:raise PermissionError("Task key is outside this caller namespace")
            return item
        key=hashlib.sha256(ownership.canonical([trusted["user_id"],workspace,label]).encode()).hexdigest()
        if key not in self.broker.work:raise ValueError("Owned source task required")
        if args.get("task_key")is not None and args["task_key"]!=key:raise PermissionError("Task key is outside this caller namespace")
        return self.broker.work[key]
    @staticmethod
    def release_synchronized(job):
        """Synchronized, or past checkout drift the build neither changed nor overwrote: that belongs to the checkout,
        not the task; promoted bytes and the commit are still verified. No acknowledgement is asked for, as at admission
        (_sync_job): 12-24 a settings edit made while 6e609553 ran left it committed with its claims held. The report
        is recomputed after deployment without the job's paths, so its own files are looked for here (bytes or executable
        bit); a list that is not whole counts as one of them."""
        sync=job.get("synchronization")or{}
        if sync.get("status")=="synchronized":return True
        files=sync.get("files")or[]
        return(sync.get("status")=="drift"and sync.get("affected")==0 and sync.get("promotion_conflicts")==0
            and sync.get("total")==len(files)>0 and not{"v3/"+f["path"]for f in files}&set(job.get("changed_paths")or()))
    def verified(self,item,args,*,deployment_only=False):
        """Verify terminal publication, current promoted bytes and exact Git history before acceptance."""
        job=self.broker.jobs.get(args.get("job_id"))
        if not job or job.get("task_id")!=item["task_id"]or job.get("user_id")!=item["user_id"]or job.get("workspace")!=item["workspace"]or job["status"]!="completed"or job.get("batch_parent")or not self.release_synchronized(job):
            raise ValueError("Current synchronized completed release required")
        if item.get("job_id")!=job["job_id"]or item["status"]!="closed":raise ValueError("Latest source generation must be published")
        if any(j.get("task_id")==item["task_id"]and j["status"]in {"queued","running","uncertain","needs_decision"}for j in self.broker.jobs.values()):
            raise ValueError("Task has unresolved execution")
        # Documentation and Code Index maintenance have an independent lifecycle.
        receipt=Path(self.broker.state)/job["job_id"]/"candidate.tar"
        # The broker's already validated archive reader binds paths to the release snapshot.
        files=self.broker.scheduler_entries(receipt.read_bytes())
        promoted={};base_files=None
        source=self.broker.runner.source
        commit=args.get("commit")
        if not isinstance(commit,str)or not re.fullmatch(r"[a-f0-9]{40}",commit):raise ValueError("Verified release commit required")
        def git(*command):
            """Inspect exact committed objects without changing the shared checkout."""
            result=subprocess.run(["git","-C",str(source),*command],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=10)
            if result.returncode:raise ValueError("Release commit verification rejected")
            return result.stdout
        git("merge-base","--is-ancestor",commit,"HEAD")
        committed=set(git("diff-tree","--root","--no-commit-id","--name-only","-r",commit).decode().splitlines())
        released=job.get("write_claim_release",{})
        historical=bool(released and released.get("commit")==commit and released.get("release_id")==job["job_id"] and released.get("generation")==job.get("source_generation"))
        # Likewise when a failed closeout already committed exactly these files: what moved since cannot change that (#698).
        made=getattr(self.broker,"release_commit_made",None)
        historical=historical or bool(made and made(job)==commit)
        def inherited(relative,data,mode):
            """The commit's parent already held these bytes and executable bit: another writer committed them first."""
            parent=subprocess.run(["git","-C",str(source),"show",commit+"^:"+relative],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=10)
            entry=git("ls-tree",commit,"--",relative).split(None,1)
            return parent.returncode==0 and parent.stdout==data and bool(entry) and not(int(entry[0],8)^mode)&0o100
        earlier=False
        for archive in job.get("changed_paths",[]):
            if not archive.startswith("v3/"):raise ValueError("Read-only shared asset change")
            relative=ownership.source_path(archive);expected=files.get(archive)
            data=None if expected is None else expected[1]
            path=source/relative
            actual=None if path.is_symlink()or not path.exists()else path.read_bytes()
            # A shared file a later committed release (or the live committer) changed too: accepted by the close-out's
            # own rule (host._shared_change_explained: the checkout is the committed copy plus this release's change,
            # once). The commit must then hold the checkout's bytes, which an earlier commit already did (12-22:
            # memory-wipe-on committed, then stranded its claims here on docs/security-spec.md).
            # The executable-bit comparison below is skipped for such a path: shared files are documents and settings.
            shared=(not historical and actual!=data and not path.is_symlink()
                    and self.broker._shared_change_explained(job,archive,actual))
            if not historical and actual!=data and not shared:raise ValueError("Promoted source changed after release")
            result=subprocess.run(["git","-C",str(source),"show",commit+":"+relative],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=10)
            if(result.stdout if result.returncode==0 else None)!=(actual if shared else data):raise ValueError("Commit bytes differ from release")
            if shared:
                earlier=True;promoted[relative]=hashlib.sha256(actual).hexdigest();continue
            if relative not in committed and data is None:
                # A released deletion of a file git never tracked has nothing to commit (the checkout lacks it, checked
                # above); an uncommitted deletion of a path git ever tracked is still refused.
                if git("log","-1","--format=%H",commit,"--",relative).strip():raise ValueError("Release path absent from selected commit: "+relative+" (released deletion of a path git tracked, not committed in "+commit[:12]+")")
            elif relative not in committed:
                # A content-identical released path (e.g. a mode-only rewrite) has nothing to commit.
                if base_files is None:base_files=self.broker.scheduler_entries((Path(self.broker.state)/job["job_id"]/"base.tar").read_bytes())
                prior=base_files.get(archive)
                # Same rule as release.source_differs: bytes plus the executable bit.
                if data is None or prior is None or prior[1]!=data or (prior[0]^expected[0])&0o100:
                    # A live config/** save the live committer committed before this commit: the commit
                    # holds the released bytes (checked above) and its parent already held them too.
                    if data is None or not inherited(relative,data,expected[0]):raise ValueError("Release path absent from selected commit: "+relative+" (not in "+commit[:12]+" and its parent lacks the released bytes)")
                    earlier=True
            promoted[relative]=None if data is None else hashlib.sha256(data).hexdigest()
        # Still bound to this release: an earlier writer's paths count only when the commit commits a released path.
        if earlier and not committed.intersection(promoted):raise ValueError("Release path absent from selected commit: "+commit[:12]+" commits none of the released paths (all were committed earlier by another writer)")
        acceptance=args.get("acceptance")
        if not isinstance(acceptance,list)or not 1<=len(acceptance)<=32 or any(not isinstance(a,dict)or set(a)!={"check","passed"}or not isinstance(a["check"],str)or not 1<=len(a["check"])<=200 or a["passed"]is not True for a in acceptance):
            raise ValueError("Bounded explicit acceptance results required")
        if not promoted:raise ValueError("Empty release cannot certify source ownership")
        tree=self.broker.work_dir/"trees"/item["key"]
        # #474: the closeout's request read the tree before the broker lock; here only its fingerprint is taken.
        if tree.exists()and self.broker.scheduler_digest(self.broker._tree_snapshot(tree))!=self.broker.scheduler_digest((Path(self.broker.state)/job["job_id"]/"task.tar").read_bytes()):
            raise ValueError("Source generation changed after submission")
        current=self.store.get(item["key"])
        if "source_generation"in job and job["source_generation"]!=current["generation"]:raise ValueError("Published ownership generation changed")
        active=self.broker.scheduler_entries(self.broker._current_release_blob())
        closure=set()
        if job["operation"]=="build_deploy":
            closure={p for p in files if p.startswith("v3/src/")}
            closure.update({"v3/Cargo.toml","v3/Cargo.lock","v3/build.rs","v3/Dockerfile","v3/sandbox.py"})
            if hasattr(self.broker.runner,"core_compile_inputs"):closure.update(self.broker.runner.core_compile_inputs())
        else:
            for scope in current["scopes"]:
                if scope.startswith("module:ability:"):
                    name=scope.removeprefix("module:ability:")+"/"
                    closure.update(p for p in files if p.startswith("v3/abilities/"+name))
        if not historical:
            later=[j for j in self.broker.jobs.values()if j.get("status")=="completed"and j.get("job_id")!=job["job_id"]and(j.get("finished_at")or 0)>=(job.get("created_at")or 0)]
            moved=dependency_moves(closure,files,active,later)
            if moved:
                raise ValueError("Release dependency changed; revalidate a current generation: "+", ".join(p.removeprefix("v3/")for p in moved[:6])
                                 +" changed after release "+job["job_id"]+". Next: build_work action=abandon broker_id "+item["task_id"]
                                 +" retries this closeout; if it refuses again and the released bytes are committed, an administrator runs build_work action=abandon task_id "+str(job.get("task_id"))+" with a reason naming that commit, which frees the claims (job "+job["job_id"]+").")
        self.broker.scheduler_verify_health()
        checks=job.get("rust_tests",{"status":"not_required"})
        if checks.get("status")not in {"passed","not_required"}:raise ValueError("Release checks incomplete")
        return {"generation":self.store.get(item["key"])["generation"],"release_id":job["job_id"],"inputs_sha256":job["inputs_sha256"],"promoted_hashes":promoted,"checks":[checks],"acceptance":acceptance,"commit":commit}
    def find(self,label):
        """An open task by its label, whoever owns it: notes may address any operator's task."""
        if not isinstance(label,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",label):raise ValueError("Bounded task ID required")
        named=[i for i in self.broker.work.values()if i.get("task_id")==label]
        # A finished task whose uncertain release holds every other release still takes notes: its session must
        # reconcile it, and the board delivers to it while it holds the queue (12-20, release 6dd9d958).
        found=[i for i in named if self.live(i.get("key"))or self.holds_queue(i)]
        if not found and named:
            finished=max(named,key=lambda i:i.get("created_at",0));session=self.session(finished["key"])
            where=(" its session is \""+session+"\"; message that session instead")if session else""
            raise ValueError("Task "+label+" has finished (completed, abandoned or its release submitted); its board takes no new notes."+where)
        if not found:raise ValueError("No open task "+label)
        return max(found,key=lambda i:i.get("created_at",0))
    def holds_queue(self,item,unresolved=None):
        """Whether this task's uncertain release holds the release queue until it is reconciled. unresolved: the
        task IDs of unresolved releases, computed once by a caller looping over every task."""
        if unresolved is not None:return item.get("task_id")in unresolved
        try:return any(j.get("task_id")==item.get("task_id")for j in self.broker._unresolved_releases())
        except Exception:return False  # noqa: BLE001 - reachability only; never refuse a note over it
    def unresolved_tasks(self):
        """The task IDs holding the release queue with an unresolved release (one scan of the jobs)."""
        try:return {j.get("task_id")for j in self.broker._unresolved_releases()}
        except Exception:return set()  # noqa: BLE001 - reachability only
    def tasks_snapshot(self):
        """Every ownership row by ID, read with one connection (the registry holds at most 1,000)."""
        return {r["id"]:r for r in self.store.list()}
    def live(self,key,tasks=None):
        """A task that has not completed or been abandoned keeps its notes. tasks: a tasks_snapshot() a caller
        looping over every task read once, instead of one database connection per task."""
        item=self.broker.work.get(key)
        if item is None or item.get("status")=="abandoned":return False
        if tasks is not None:
            value=tasks.get(key)
            return item.get("status")=="open"if value is None else value["state"]not in {"complete","abandoned"}
        try:return self.store.get(key)["state"]not in {"complete","abandoned"}
        except ValueError:return item.get("status")=="open"
    def author(self,item):
        """How the board names a task's owner: t480/<harness> for local operators, app/<user> for app users."""
        origin=self.origin(item["key"])
        return origin if origin.startswith("t480")else "app/"+str(item.get("user_id"))[:60]
    def path_awareness(self,paths,trusted,workspace,exclude_key=None):
        """Non-blocking holder and waiter labels for the paths a reader is about to work on."""
        result={"held_by":[],"queued":[]}
        normalized=[]
        for path in paths or ():
            try:normalized.append("path:"+ownership.source_path(path))
            except ValueError:continue
        if not normalized:return result
        now=self.store.clock();owner=self.owner(trusted,workspace)
        for item in self.broker.work.values():
            if item.get("key")==exclude_key or item.get("status")!="open":continue
            if not self.broker._owned(item,trusted,workspace)and item.get("workspace")!=workspace:continue
            try:value=self.store.get(item["key"])
            except ValueError:continue
            if value["state"]in {"complete","abandoned"}:continue
            matched=[p for p in normalized if any(ownership.scope_overlap(p,scope)for scope in value["scopes"])]
            if matched:
                result["held_by"].append({"task":item["task_id"],"session":self.session(item["key"]),"state":value["state"],
                    "idle_seconds":int(now-value["heartbeat"]),"paths":sorted({p[5:]for p in matched})})
            waiting=[p for p in normalized if any(ownership.scope_overlap(p,scope)for scope in value["requested"])]
            if waiting:
                result["queued"].append({"task":item["task_id"],"session":self.session(item["key"]),"state":value["state"],
                    "idle_seconds":int(now-value["heartbeat"]),"paths":sorted({p[5:]for p in waiting})})
        return result
    def board_action(self,args,trusted,workspace):
        """note: post reason from the caller's own task_id onto target_task_id (default: itself).
        notes: read a task's open notes (any operator's) with its one-time notices and wait cycles;
        archived reads the archive. note_remove: retract, resolve or clear (with a reason) one note.
        request_id is accepted and ignored: the in-app build_work tool adds one to every call."""
        action=args["action"]
        if action=="notes":
            if set(args)-{"action","task_id","target_task_id","request_id","archived","limit"}:raise ValueError("notes takes task_id, optional target_task_id, archived and limit")
            # target_task_id reads another task's board; the in-app tool always names its own task_id.
            label=args.get("target_task_id")or args.get("task_id")
            if not isinstance(label,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",label):raise ValueError("Bounded task ID required")
            value=self.board.call({"action":"list","task":label,"archived":args.get("archived") is True,"limit":args.get("limit",10),"notices":True})
            live=[i for i in self.broker.work.values()if i.get("task_id")==label and self.live(i.get("key"))]
            return {"task_id":label,**value,"cycles":self.broker.wait_cycles(live[0]["key"])if live else[]}
        author=self.item(args,trusted,workspace)
        if action=="note_remove":
            if set(args)-{"action","task_id","note_id","kind","reason","request_id"}:raise ValueError("note_remove takes task_id, note_id, kind and reason")
            try:
                return self.board.call({"action":"remove","author":self.author(author),"id":args.get("note_id"),"kind":args.get("kind"),
                                        **({"reason":args["reason"]}if args.get("reason")is not None else{})})
            except ValueError as error:
                # The broker often resolves its own automatic notes first; removing one twice changes nothing.
                if not str(error).startswith("No open note"):raise
                return {"archived":args.get("note_id"),"kind":args.get("kind"),"already_closed":True,
                        "note":"This note is no longer open (already resolved, cleared or ended with its task); nothing to do."}
        # Common names for the note text are accepted so a near-miss call posts instead of failing.
        text=[k for k in("notes","text","message")if k in args]
        if text and"reason"not in args:args={**{k:v for k,v in args.items()if k not in text[:1]},"reason":args[text[0]]}
        if set(args)-{"action","task_id","target_task_id","reason","request_id"}:raise ValueError("note takes broker_id (yours), target_task_id and reason")
        target=self.find(args.get("target_task_id")or author["task_id"])
        note=self.board.call({"action":"post","author":self.author(author),"verified":True,"to_task":target["task_id"],
                              "from_task":author["task_id"],"session":self.session(author["key"]),"text":args.get("reason")})
        return {"status":"posted","note":note}
    def housekeeping(self,full=True):
        """Keep authorized delegated execution active; orphaned source never becomes available automatically.

        Every pass runs what a claim decision depends on: leases of running jobs, lapsed owners, settled claims and
        contested orphan claims. full=False (a guarded request or a listing) adds the rest (registry trim, wait-cycle
        log, retention, board, queued patch fits) at most once per scheduler.housekeeping_full_seconds; the 60 s tick
        always runs it. Before 12-21 every guarded request ran the whole pass under the broker lock (6-20 s each)."""
        self.broker._renew_queued()  # first: the ownership renewal below covers only jobs whose lease holds
        if self.mode!="enforce":return
        self.store.touch_many([(job["ownership_id"],self.owner({"user_id":job["user_id"]},job["workspace"]),job["ownership_epoch"])
                               for job in list(self.broker.jobs.values())
                               if job.get("ownership_id")and job["status"]in {"queued","running"}and not job.get("revoked")
                               and job.get("lease_until",0)>time.time()])
        # Scope holders get a 30-minute floor: local checks and commit close-out make no broker call.
        self.store.orphan(self.orphan_after,max(self.orphan_after,1800))
        self.settle()
        # One read of the tasks table per pass, not one connection per task in each of the loops below: three
        # loops over ~750 tasks opened ~2,200 SQLite connections per 60 s tick and held the broker lock 8-17 s
        # (12-21). The second read follows release_orphan_claims, which changes rows.
        self.release_orphan_claims(self.tasks_snapshot())
        now=time.monotonic()
        if not full and now-self.full_pass_at<self.housekeeping_full_seconds:return
        self.full_pass_at=now
        self.trim_registry();tasks=self.tasks_snapshot()
        self.log_wait_cycles(tasks);self.maybe_retention();unresolved=self.unresolved_tasks()
        self.board.push([{"label":i["task_id"],"session":self.session(i["key"]),**self.board_owner(i)}for i in list(self.broker.work.values())
                         if self.live(i.get("key"),tasks)or self.holds_queue(i,unresolved)])
        # Dry-run waiting tasks' stored patches once per new release; a failure only delays the note.
        try:self.broker.queued_patch_fits()
        except Exception:pass  # noqa: BLE001 - advice only; housekeeping must keep running
        try:self.broker.overlap_wake_notes(tasks)
        except Exception:pass  # noqa: BLE001 - advice only; housekeeping must keep running
        try:self.broker.stack_upkeep(tasks)
        except Exception:pass  # noqa: BLE001 - logged per task; housekeeping must keep running
    ORPHAN_GRACE=300
    def release_orphan_claims(self,tasks=None):
        """Free contested claims of an unreachable orphaned owner after the delivered notice's window. tasks: a
        tasks_snapshot() read once by housekeeping (a row it lacks is skipped, as a missing task was)."""
        now=self.store.clock()
        for item in list(self.broker.work.values()):
            if item.get("mode")!="isolated":continue
            if tasks is not None:
                value=tasks.get(item["key"])
                if value is None:continue
            else:
                try:value=self.store.get(item["key"])
                except ValueError:continue
            if value["state"]!="orphaned"or not value["scopes"]:
                if value["state"]in {"owned","validating","complete","abandoned","waiting"}and(item.get("orphan_notice")or item.get("orphan_release")):
                    item.pop("orphan_notice",None);item.pop("orphan_release",None);item.pop("builder_state",None);self.broker._save_work()
                continue
            if item.get("orphan_release"):continue
            if self.board_owner(item).get("owner_kind")!="app":continue
            jobs=self.task_jobs(item)
            # A parked release keeps its claims until its own park deadline decides it.
            if any(j.get("status")in {"queued","running","parked","needs_decision","uncertain","interrupted"}and not unstarted_interruption(j)for j in jobs):continue
            # A chat waiting on the user's approval card (often for this task's own finish) is not orphaned (#249).
            if self.approval_open(item):continue
            last_end=max([j.get("finished_at")or j.get("created_at")or 0 for j in jobs]or[0])
            scopes=sorted(value["scopes"])
            notice=item.get("orphan_notice")
            if not notice or notice.get("scopes")!=scopes:
                listed=", ".join(scopes[:6])
                text=("Automatic: task "+item["task_id"]+" lost its heartbeat and still holds claims ("+listed+
                      "). The broker will free contested claims 5 minutes after this notice is delivered (or at once if this chat is stopped, inactive or gone). Reply with build_work action=note or recover the task.")
                try:self.board.call({"action":"post","author":"broker","verified":True,"to_task":item["task_id"],"text":text[:1000]})
                except Exception:continue
                item["orphan_notice"]={"posted_at":now,"scopes":scopes,"text":text[:1000]}
                self.broker._save_work();continue
            # A notice the board archived as superseded (board.automatic_notes_per_task) still counts: read the archive too.
            history=self.board.notes(item["task_id"],200)
            if history is None:continue
            row=next((n for n in history.get("notes",[])if n.get("text")==notice["text"]),None)
            if row is None:row=next((n for n in((self.board.notes(item["task_id"],200,archived=True)or{}).get("notes",[]))
                                     if n.get("text")==notice["text"]and n.get("removal")=="superseded"),None)
            if row is None:continue
            outcome=row.get("outcome");delivered=row.get("delivered_at")
            # A deleted or archived builder chat parks the task for good at once; a stopped or inactive one leaves it
            # unattended after park_after_minutes. Both free every claim and keep the task's files and build.
            state=None
            if outcome in {"gone","archived","deleted"}:ready=True;why="builder chat "+outcome;state="permanently_parked"
            elif outcome in {"stopped","inactive"}:
                ready=now-max(delivered or now,last_end)>=self.failure_grace;why="builder chat "+outcome+" for park_after_minutes";state="unattended"
            elif outcome=="delivered"and delivered:
                ready=now-max(delivered,last_end)>=self.ORPHAN_GRACE;why="no answer within 5 minutes of delivery"
            else:continue
            if not ready:continue
            contested=set()
            for other in self.broker.work.values():
                if other is item or other.get("status")=="abandoned":continue
                try:ov=self.store.get(other["key"])
                except ValueError:continue
                if ov["state"]!="waiting"or not ov["requested"]:continue
                for requested in ov["requested"]:
                    for scope in scopes:
                        if ownership.scope_overlap(requested,scope):contested.add(scope)
            released=scopes if state else sorted(contested)
            if not released:continue
            reason=("Orphaned owner unreachable ("+why+"): released contested claims "+", ".join(released[:6]))[:500]
            token="orphan-"+hashlib.sha256(ownership.canonical([item["key"],value["revision"],released,why]).encode()).hexdigest()[:48]
            try:self.store.release_scopes(value["id"],value["owner"],value["revision"],value["epoch"],released,reason,token)
            except ValueError:continue
            item["orphan_release"]={"by":"broker","reason":reason,"scopes":released,"at":now,"delivery":outcome,"delivered_at":delivered}
            if state:item["builder_state"]={"state":state,"why":why,"at":now}
            self.broker._save_work()
            try:self.board.call({"action":"post","author":"broker","verified":True,"to_task":item["task_id"],
                "text":("Automatic: claims freed from "+item["task_id"]+" because "+why+": "+", ".join(released[:6]))[:1000]})
            except Exception:pass
            self.notify_waiters(item["task_id"],released,reason)
    APPROVAL_HOLD=4*3600
    def approval_open(self,item):
        """Whether the task's newest approval event, by task or by owning session, is a card still open."""
        log=getattr(self.broker,"events",None)
        if log is None or not hasattr(log,"read"):return False
        sid=((item.get("provenance")or{}).get("session_id"))
        for key,value in (("task",item.get("task_id")),("session_id",sid)):
            if not isinstance(value,str)or not value:continue
            try:
                opened=log.read(**{key:value},kind="approval_opened",limit=1)["events"]
                decided=log.read(**{key:value},kind="approval_decided",limit=1)["events"]
            except Exception:continue  # advisory: an unreadable log never blocks claim recovery
            # A card left open for hours is abandoned, not activity: claim recovery resumes after APPROVAL_HOLD.
            if(opened and(not decided or opened[0]["id"]>decided[0]["id"])
               and self.store.clock()-float(opened[0].get("at")or 0)<self.APPROVAL_HOLD):return True
        return False
    def waiting(self,item):
        """The task waits in the queue: it requested claims it does not hold."""
        try:value=self.store.get(item["key"])
        except ValueError:return False
        return value["state"]=="waiting"and bool(value["requested"])
    def board_owner(self,item):
        """The chat a task's notes are delivered to: an in-app (v3) chat by its session ID, else the local harness."""
        origin=self.origin(item["key"])
        return {"owner_kind":"app","owner_session":item.get("workspace")}if origin=="v3"else{"owner_kind":origin}
    def idle_refusal(self,item):
        """Why an open task nobody worked on for a day may not be kept alive by a heartbeat, else None."""
        if item.get("status")!="open":return None
        try:limit=self.broker._leftover_policy()["stale_after_seconds"]
        except (OSError,ValueError):return None  # prune_stale_tasks reports an unreadable policy
        idle=time.time()-max(item.get("last_activity_at")or 0,item.get("created_at")or 0)
        # The rest is read only for an idle task: its jobs, and the claims it still queues for behind other tasks.
        if idle<limit or self.unsettled(item)or self.store.get(item["key"])["requested"]:return None
        return ValueError(HEARTBEAT_ENDED+": nobody has edited or checked it for %d h. Its draft is kept. To go on, call recover "
                          "with this task_id, edit, and start its heartbeat again"%(idle//3600))
    def touch_task(self,args,trusted,workspace):
        """Treat any authenticated call naming the caller's own task as liveness; never revives orphaned or foreign ownership."""
        if self.mode!="enforce"or args.get("action")=="heartbeat":return  # a heartbeat renews by itself, or is refused
        try:key=self.item(args,trusted,workspace)["key"];value=self.store.get(key)
        except (ValueError,PermissionError):return
        # Renew at most once a minute so read-heavy polling does not write SQLite on every call.
        if self.store.clock()-value["heartbeat"]>=60:self.store.touch(key,self.owner(trusted,workspace),value["epoch"])
    def migrate_legacy(self):
        """Derive unfinished legacy claims at cutover; immutable historical generations stay explicitly classified."""
        if self.mode!="enforce":return
        for item in sorted(self.broker.work.values(),key=lambda i:i.get("created_at",0)):
            job=self.broker.jobs.get(item.get("job_id"),{})
            if item.get("mode")!="isolated"or item["status"]=="abandoned":continue
            if item["status"]!="open"and job.get("status")=="completed":continue
            if item.get("scheduler_classified"):continue
            trusted={"user_id":item["user_id"]};value=self.ensure(item,trusted,item["workspace"])
            tree=Path(item["workspace_path"]).parent
            if tree.exists()and(tree/"baseline.tar").exists():
                original=self.broker.scheduler_entries((tree/"baseline.tar").read_bytes())
                latest=self.broker.scheduler_entries(self.broker.scheduler_task_snapshot(tree))
                paths=[p for p in sorted(set(original)|set(latest))if original.get(p)!=latest.get(p)and not p.startswith("inspection/")]
                # Inspection snapshots are outside all source reservation domains.
                paths=[p for p in paths if p.startswith("v3/")and not p.startswith("v3/data/")]
            else:paths=job.get("changed_paths",[])
            if paths:
                scopes=self.components(item).scopes(paths)
                # A tracked orphan/validated generation already fences its owner.
                # Startup must preserve it, not expand or revive its reservations.
                if value["state"]in {"waiting","owned"}and not set(scopes)<=set(value["scopes"]):
                    result=self.store.acquire(value["id"],value["owner"],value["revision"],value["epoch"],scopes,
                        "legacy-"+hashlib.sha256(ownership.canonical([value["id"],value["revision"],scopes]).encode()).hexdigest())
                    value=result["task"]
                elif value["state"]not in {"waiting","owned"}and not set(scopes)<=set(value["scopes"]):
                    item["ownership_scope_review_required"]=True
            item["scheduler_classified"]=True;item["ownership_epoch"]=value["epoch"]
            if job.get("status")in {"queued","running","interrupted","uncertain","needs_decision"}:
                job.update(ownership_id=value["id"],ownership_epoch=value["epoch"],source_generation=value["generation"])
                self.broker._save(job)
        self.broker._save_work();self.housekeeping()

    def job_scopes(self,job):
        """Compute artifact conflicts from reserved component groups, never from job labels alone."""
        # Checks read a captured snapshot and write only their own output folder, so they reserve no
        # source modules or tokens. Rust checks share a counted pool (scheduler.max_rust_checks), enforced in
        # execution_eligible; Python and UI checks compile no Rust and take no slot from it.
        if job.get("operation")=="check":return set()
        # A broker-only release publishes host bytes broker_install already installed and tested: it compiles
        # nothing, so it takes no build slot, token or module scope; the deploy lock still orders its publication.
        if job.get("operation")=="host_service_deploy":return set()
        if job.get("merge_members"):
            # A merged build holds every member's module scopes and the one Rust build token.
            scopes={"execution:rust-build"}
            for member in(self.broker.jobs.get(key)for key in job["merge_members"]):
                if member and member.get("ownership_id"):scopes|=self.job_scopes(member)
            return scopes
        if job.get("ownership_id"):
            value=self.store.get(job["ownership_id"])
            # The advisory docs claim never orders starts: docs merge three-way and docs/index.md is regenerated from live
            # under the deploy lock at publication (12-21: a docs-only release waited a whole build behind ee160cea).
            return {s for s in value["scopes"]if s.startswith("module:")and s!=ownership.ADVISORY_DOCS}|({"execution:rust-build"}if job["operation"]in {"build","build_deploy"}else set())
        # One release compile at a time, beside any checks; this execution token never touches source write claims.
        # Legacy unclassified executable work is conservative until explicit recovery.
        return {"execution:rust-build"}if job["operation"]=="build_deploy"else{"module:legacy-publication"}
    def assert_job(self,job):
        """A revoked/transferred source epoch cannot publish a previously compiled candidate."""
        value=self.store.get(job["ownership_id"]);owner=self.owner({"user_id":job["user_id"]},job["workspace"])
        # Dependency preparation changes no source, so its task may hold no claims (still waiting).
        if job.get("claim_free")is True and value["state"]=="waiting"and value["owner"]==owner and value["epoch"]==job["ownership_epoch"]:return
        self.store.assert_owned(value["id"],owner,job["ownership_epoch"],[])
    def execution_eligible(self,job,active):
        """Independent component work bypasses unrelated blocked work; conflicting artifacts sequence."""
        try:
            scopes=self.job_scopes(job)
            if any(scopes&self.job_scopes(other)for other in active):return False
            if rust_check(job)and sum(map(rust_check,active))>=self.config.get("scheduler",{}).get("max_rust_checks",2):return False
            def writes(value):
                # A check writes no source, so it never waits on another job's path claims.
                if value.get("operation")=="check":return []
                if value.get("merge_members"):return[p for key in value["merge_members"]if key in self.broker.jobs for p in writes(self.broker.jobs[key])]
                return [s[5:]for s in self.store.get(value["ownership_id"])["scopes"]if s.startswith("path:")]if value.get("ownership_id")else []
            paths=writes(job)
            if any(ownership.overlap(a,b)for other in active for a in paths for b in writes(other)):return False
            if paths and all(p.startswith(("ui/","web/"))for p in paths):
                peers=sum(bool(writes(other))and all(p.startswith(("ui/","web/"))for p in writes(other))for other in active)
                if peers>=self.config.get("scheduler",{}).get("max_ui_preparations",1):return False
            if job.get("ownership_id"):self.assert_job(job)
            return True
        except (ValueError,PermissionError):
            return False  # the queue pass names why (_scope_reason)

    # Grant exclusive resources in one queue order: a refused job keeps its scopes reserved, so no later job takes them first and no wait cycle can form.
    def queue_eligible(self,job,active,reserved):
        try:scopes=self.job_scopes(job)
        except (ValueError,PermissionError):scopes=set()
        if reserved.isdisjoint(scopes)and self.execution_eligible(job,active):return True
        reserved|=scopes;return False
    def resource_action(self,args,trusted,workspace):
        """Owners control their own jobs; the existing Builds administrator may inspect/control all."""
        if set(args)-{"action","job_id","phase_id","request_id","expected_revision","priority","memory_bytes","detail","limit","offset"}:
            # broker_id arrives here as task_id: pause, resume and priority act on a job, not a task.
            raise ValueError("Unsupported resource arguments: "+", ".join(sorted(set(args)-{"action","job_id","phase_id","request_id","expected_revision","priority","memory_bytes","detail","limit","offset"}))+
                (". "+args["action"]+" takes job_id (one of your queued or running jobs), not a task" if args.get("action")in {"pause","resume","priority","increase_memory"}else""))
        admin=self.broker.administrator(trusted)
        job=self.broker.jobs.get(args.get("job_id"))
        if args["action"]=="resources":
            if args.get("job_id")and(not job or not(admin or self.broker._owned(job,trusted,workspace))):raise PermissionError("Resource job denied")
            if not args.get("job_id")and not admin:
                result=self.broker.resources.snapshot()
                result["phases"]={n:r for n,r in result["phases"].items()if (j:=self.broker.jobs.get(r["job_id"]))and self.broker._owned(j,trusted,workspace)}
                result["profiles"]={}
            else:
                result=self.broker.resources.snapshot(args.get("job_id"))
            if args.get("job_id"):return result
            detail=args.get("detail")
            if detail not in (None,"phases"):raise ValueError("detail must be phases")
            limit=args.get("limit",20);offset=args.get("offset",0)
            if type(limit)is not int or not 1<=limit<=100 or type(offset)is not int or not 0<=offset<=100000:
                raise ValueError("Bounded resource page required")
            all_phases=result.pop("phases",{})
            active={"admitted","running","parked","waiting_intervention","recovery_required","memory_recovery_required"}
            if detail=="phases":
                rows=sorted(all_phases.values(),key=lambda r:(r.get("started") or 0,str(r.get("phase_id"))))
                page=rows[offset:offset+limit]
                result["phases"]={"entries":page,"total":len(rows),"offset":offset,
                    "next_offset":offset+len(page)if offset+len(page)<len(rows)else None}
            else:
                result["phases"]={n:r for n,r in all_phases.items()if r.get("state")in active}
                result["finished_phases_hidden"]=len(all_phases)-len(result["phases"])
                result["detail_note"]="Running and waiting phases only; pass detail=phases with offset and limit for history."
            result["queued_jobs"]=[{"job_id":j["job_id"],"operation":j.get("operation"),"phase":j.get("phase"),
                "task_id":j.get("task_id")if self.broker._owned(j,trusted,workspace)else None,
                "progress_note":j.get("progress_note")or("Queued")}
                for j in sorted(self.broker.jobs.values(),key=lambda j:self.broker._start_order(j,()))
                if j.get("status")=="queued"][:20]
            return result
        if not job or not(admin or self.broker._owned(job,trusted,workspace)):raise PermissionError("Resource job denied")
        if args["action"]=="increase_memory":
            if not trusted.get("local_caller"):raise PermissionError("Memory controls require operator channel")
            self.broker._lease(job)
            if job.get("ownership_id"):self.assert_job(job)
        return self.broker.resources.control(job,args)
    def journal_path(self,owner,request,namespace):
        """Derive a private recovery record from the sealed caller and exact request."""
        if not isinstance(request,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request):raise ValueError("Stable request ID required")
        folder=self.broker.work_dir/"scheduler-requests";folder.mkdir(mode=0o700,exist_ok=True)
        return folder/(hashlib.sha256(ownership.canonical([owner,namespace,request]).encode()).hexdigest()+".json")
    @staticmethod
    def write_record(path,value):
        """Persist intent before filesystem effects and completion after durable store transitions."""
        temporary=path.with_suffix(".new")
        fd=os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_TRUNC|os.O_NOFOLLOW,0o600)
        with os.fdopen(fd,"w")as stream:
            json.dump(value,stream,separators=(",",":"));stream.flush();os.fsync(stream.fileno())
        os.replace(temporary,path)
        fd=os.open(path.parent,os.O_RDONLY|os.O_DIRECTORY)
        try:os.fsync(fd)
        finally:os.close(fd)
        if path.parent.name=="scheduler-requests"and path.name.endswith(".json"):
            JOURNAL_INDEX.note(path,value)
    def pending(self,key,except_path=None):
        """Fence edits while a previous ownership transition needs exact-request recovery."""
        folder=self.broker.work_dir/"scheduler-requests"
        if not folder.exists():return None
        # The journal holds every request ever made (about 207,000 files); scanning it took the broker lock for
        # each heartbeat. The index is filled by one scan and kept current by write_record, the only writer. Once
        # filled it answers every call: the periodic rescan (journal_rescan) runs on the broker tick and at start,
        # outside the broker lock (12-21 group J: the 60 s rescan inside a heartbeat held the lock 2-37 s).
        if JOURNAL_INDEX.filled(folder)or self._load_saved_index(folder):return JOURNAL_INDEX.first_pending(key,except_path)
        return self._pending_scan(folder,key,except_path)
    def _load_saved_index(self,folder):
        """Before the first fill after a start: the index the last scan saved, corrected by the records changed since
        that scan began (a stat pass, ~0.5 s, instead of parsing ~207,000 records under the broker lock, 30 s; 12-21
        group K). A missing, unreadable or other-folder file returns False and the caller scans."""
        try:
            saved=json.loads((folder.parent/"scheduler-requests.index.json").read_text())
            if saved.get("folder")!=str(folder)or not isinstance(saved.get("since"),(int,float)):return False
            pending={p:tuple(v)for p,v in saved["pending"].items()}
            for entry in os.scandir(folder):
                if entry.name.endswith(".json")and entry.stat().st_mtime>=saved["since"]-2:
                    record=json.loads(Path(entry.path).read_text())
                    if record.get("state")=="pending":pending[entry.path]=(record.get("task_key"),record.get("request_id"))
                    else:pending.pop(entry.path,None)
        except (OSError,ValueError,TypeError,AttributeError,KeyError):return False
        JOURNAL_INDEX.load(folder,pending);return True
    def journal_rescan(self):
        """The periodic full journal scan, called without the broker lock (tick and startup); it notices records
        changed by anything other than write_record. Returns whether it scanned."""
        folder=self.broker.work_dir/"scheduler-requests"
        if not folder.exists():return False
        scanned=not JOURNAL_INDEX.fresh(folder)
        if scanned:self._pending_scan(folder,None)
        if self.__dict__.pop("reconcile_due",False):
            # The startup reconcile found no trusted index; now filled, it reads only the records the index names.
            # Old draft trees a finished rebase left (~36 MB each) are removed after the lock is released.
            drops=[]
            with self.broker.lock:self.reconcile_pending(drops=drops)
            for previous in drops:self.broker._drop_old_base(previous)
        return scanned
    def _indexed_pending(self,folder):
        """The pending record paths the index names, or None (reconcile_due set) when no trusted index is at hand:
        the reconcile and close never read the whole journal (~207,000 records, 47 s), and never under the lock."""
        if JOURNAL_INDEX.filled(folder)or self._load_saved_index(folder):
            with JOURNAL_INDEX.lock:return sorted(JOURNAL_INDEX.pending)
        self.reconcile_due=True;return None
    INTERRUPTED_BEAT_SECONDS=6*3600

    def close_interrupted_heartbeats(self):
        """At startup, close heartbeat records a broker stop left pending (12-21: one interrupted beat refused every
        later request of its task). A heartbeat changes only the lease, so there is nothing to recover: the
        record becomes abandoned and stops fencing the task. Other actions: reconcile_pending."""
        return [r["request_id"]for r in self.reconcile_pending(heartbeats_only=True)]

    def reconcile_pending(self,dry_run=False,backlog=False,heartbeats_only=False,drops=None):
        """Settle journal records a broker stop or fault left pending (#409), and return per record what was (dry_run:
        would be) done. Reads only the records the pending index names (a 207,000-record parse took 47 s at startup;
        without an index it waits for journal_rescan); backlog=True reads every record, outside the broker lock. Decisions: heartbeat -> abandoned; rebase -> done when the
        draft was swapped (the saved work item is finished first), interrupted (nothing swapped; replay is safe) or
        kept pending when unclear; a store action -> done only when its store receipt exists, otherwise kept pending.
        heartbeats_only=True settles heartbeat records alone; otherwise every record, heartbeats included (the deferred
        pass after a startup without an index, and the pending_requests listing). A caller holding the broker lock
        passes a drops list: the old draft trees to remove once it has released the lock; without one they go here."""
        folder=self.broker.work_dir/"scheduler-requests"
        if not folder.exists():return []
        # 12-21: the full scan (stat, read and parse of all ~207,000 records, 47 s) ran inside startup and the install
        # health test timed out (dc5ec0ff); only backlog reads them all.
        try:
            if backlog:paths=sorted((e.path,e.stat().st_mtime)for e in os.scandir(folder)if e.name.endswith(".json"))
            else:
                named=self._indexed_pending(folder)
                if named is None:return []
                paths=[(p,os.stat(p).st_mtime)for p in named if os.path.exists(p)]
        except OSError:return []
        report,later=[],([]if drops is None else drops)
        for name,mtime in paths:
            path=Path(name)
            try:record=json.loads(path.read_text())
            except (OSError,ValueError):continue
            if record.get("state")!="pending":continue
            heartbeat=self.heartbeat_record(record)
            if heartbeats_only and not heartbeat:continue
            decision,update=self.settle_pending(record,dry_run,later)
            report.append({"request_id":record.get("request_id"),"action":"heartbeat"if heartbeat else record.get("action"),
                           "task_key":record.get("task_key"),"age_seconds":int(time.time()-mtime),"decision":decision})
            if update and not dry_run:self.write_record(path,{**record,**update})
        if drops is None:
            for previous in later:self.broker._drop_old_base(previous)
        return report
    def settle_pending(self,record,dry_run,drops=None):
        """(decision, record update or None) for one pending record; dry_run changes nothing."""
        if self.heartbeat_record(record):
            return "abandoned",{"state":"abandoned","error":"Heartbeat interrupted by a broker restart; it changed only the lease"}
        action,rid,key=record.get("action"),record.get("request_id"),record.get("task_key")
        if self.task_ended(key):return "closed: task ended, outcome unknown",dict(self.CLOSED)
        if action=="rebase":
            item=next((i for i in self.broker.work.values()if i.get("key")==key),None)
            if item is None or not item.get("workspace_path"):return "pending: no draft to inspect",None
            rebased,marker=item.get("rebased")or{},item.get("rebase_pending")or{}
            tree=Path(item["workspace_path"]).parent
            staged,previous=tree.parent/(tree.name+".remerge"),tree.parent/(tree.name+".premerge")
            result={"task_id":item.get("task_id"),"status":"rebased","check_evidence":"stale","reconciled":True}
            if rebased.get("request_id")==rid:
                return "done: swapped and saved",{"state":"done","result":{**result,"rebased_onto":rebased.get("rebased_onto")}}
            if marker.get("request_id")==rid and tree.exists()and not staged.exists()and previous.exists():
                if not dry_run:
                    self.broker.finish_rebase(item)
                    if drops is None:self.broker._drop_old_base(previous)
                    else:drops.append(previous)
                return "done: swapped; work item finished",{"state":"done","result":{**result,"rebased_onto":marker.get("onto")}}
            if (tree.exists()and not staged.exists()and not previous.exists()and marker.get("request_id")!=rid
                    and not record.get("marker_first")):
                return ("pending: written by an older broker that swapped the draft before saving the task, so it cannot "
                        "be told whether this rebase already swapped; check the draft and settle it with clear_pending_requests"),None
            if tree.exists()and(staged.exists()or not previous.exists()):
                if not dry_run and marker.get("request_id")==rid:item.pop("rebase_pending",None);self.broker._save_work()
                return "interrupted: nothing swapped; replay is safe",{"state":"interrupted","error":"Rebase interrupted before its draft was swapped; replay the same request"}
            return "pending: draft swap state unclear",None
        if action in {"heartbeat","continue"}:return "pending: needs its own recovery",None
        owner=(record.get("value")or{}).get("owner")
        receipt=self.store.receipt("action-"+hashlib.sha256(ownership.canonical([owner,key,rid]).encode()).hexdigest())
        if receipt is not None:return "done: store receipt found",{"state":"done","result":receipt}
        return "pending: no store receipt",None
    CLOSED={"state":"closed","error":"closed: task ended, outcome unknown"}
    def task_ended(self,key):
        """Whether key's task ended (work item abandoned, or ownership complete/abandoned) holding no claims."""
        item=self.broker.work.get(key)or{}
        try:value=self.store.get(key)
        except ValueError:value=None
        ended=item.get("status")=="abandoned"or(value is not None and value["state"]in{"complete","abandoned"})
        return ended and(value is None or not(value.get("scopes")or value.get("requested")))
    def close_ended(self,key):
        """When a task ends, mark its still-pending journal records closed (kept whole, never done or failed), so a
        task reopened under the same key is not fenced by them. Returns the closed request IDs."""
        if not key or not self.task_ended(key):return []
        if self._indexed_pending(self.broker.work_dir/"scheduler-requests")is None:return []  # closed by the deferred reconcile
        with JOURNAL_INDEX.lock:paths=[p for p,(k,_)in JOURNAL_INDEX.pending.items()if k==key]
        closed=[]
        for name in paths:
            try:record=json.loads(Path(name).read_text())
            except (OSError,ValueError):continue
            if record.get("state")=="pending":self.write_record(Path(name),{**record,**self.CLOSED});closed.append(record.get("request_id"))
        return closed
    def pending_record(self,key,rid):
        """The pending journal record of task key with request rid, parsed, or None when the index names none or it
        cannot be read."""
        with JOURNAL_INDEX.lock:path=next((p for p,(k,r)in JOURNAL_INDEX.pending.items()if k==key and r==rid),None)
        if path is None:return None
        try:record=json.loads(Path(path).read_text())
        except (OSError,ValueError):return None
        return record if isinstance(record,dict)else None
    def pending_refusal(self,key):
        """The refusal for a task fenced by a pending journal record, naming it and the step that clears it (#409)."""
        rid=self.pending(key)
        if not rid:return None
        with JOURNAL_INDEX.lock:path=next((p for p,(k,r)in JOURNAL_INDEX.pending.items()if k==key and r==rid),None)
        detail=""
        try:
            record=json.loads(Path(path).read_text());value=record.get("value")or{}
            detail=" (%s, pending %ds, sent with expected_revision %s and expected_epoch %s)"%(
                record.get("action")or"heartbeat",int(time.time()-Path(path).stat().st_mtime),value.get("revision"),value.get("epoch"))
        except (OSError,ValueError,TypeError):pass
        return ValueError("Previous scheduler request requires recovery: request_id "+str(rid)+detail
            +". Replay the same request unchanged (same request_id and arguments) to finish it; an operator can list "
            "unsettled requests with the pending_requests schedule action")
    @staticmethod
    def heartbeat_record(record):
        """Whether a journal record is a heartbeat: its action when recorded, else (records before 12-21 kept no
        action) its digest recomputed from the heartbeat the broker filled in from the recorded task value."""
        if "action"in record:return record["action"]=="heartbeat"
        value=record.get("value")or{}
        args={"action":"heartbeat","task_id":value.get("label"),"request_id":record.get("request_id"),
              "expected_revision":value.get("revision"),"expected_epoch":value.get("epoch")}
        return hashlib.sha256(ownership.canonical([value.get("owner"),args]).encode()).hexdigest()==record.get("digest")
    def _pending_scan(self,folder,key,except_path=None):
        """The full journal scan (the previous pending()), which also refills JOURNAL_INDEX. One scan at a time."""
        with JOURNAL_INDEX.scan_lock:
            JOURNAL_INDEX.begin_scan();since=time.time()
            try:
                found=self._pending_scan_locked(folder,key,except_path)
                # Saved for the next start (_load_saved_index); no fsync: a torn file only means a full scan.
                with JOURNAL_INDEX.lock:pending={p:list(v)for p,v in JOURNAL_INDEX.pending.items()}
                saved=folder.parent/"scheduler-requests.index.json";temporary=saved.with_suffix(".tmp")
                try:temporary.write_text(json.dumps({"folder":str(folder),"since":since,"pending":pending}));os.replace(temporary,saved)
                except OSError:pass
                return found
            finally:
                with JOURNAL_INDEX.lock:JOURNAL_INDEX.scanning=False
    def _pending_scan_locked(self,folder,key,except_path=None):
        # Journals accumulate for idempotency; reparse only records whose inode, mtime or size changed.
        cache=self.__dict__.setdefault("_journal_states",{})
        entries=sorted((e for e in os.scandir(folder)if e.name.endswith(".json")),key=lambda e:e.name);pending={}
        cache_keys={e.path for e in entries}
        for gone in set(cache)-cache_keys:cache.pop(gone,None)
        for entry in entries:
            info=entry.stat()
            stamp=(info.st_ino,info.st_mtime_ns,info.st_size)
            if cache.get(entry.path,(None,))[0]!=stamp:
                value=json.loads(Path(entry.path).read_text())
                cache[entry.path]=(stamp,value.get("task_key"),value["state"],value.get("request_id"))
            _,task_key,state,request_id=cache[entry.path]
            if state=="pending":pending[entry.path]=(task_key,request_id)
        JOURNAL_INDEX.refill(folder,pending)
        return JOURNAL_INDEX.first_pending(key,except_path)
    def handle(self,args,trusted,workspace):
        """Journal mutations so retries survive both ownership and filesystem transition crashes."""
        self.broker._incoming_lease(trusted)
        action=args.get("action")
        if action=="reconcile_continuation":return self.reconcile_continuation(args,trusted,workspace)
        if action=="reconcile_acquisition":return self.reconcile_acquisition(args,trusted,workspace)
        if action=="create":
            if set(args)-{"action","task_id","summary"}:raise ValueError("Unsupported creation arguments")
            return self.broker.handle({"name":"v3_build_work","arguments":{"action":"begin","task_id":args.get("task_id"),"summary":args.get("summary","Scheduler followup"),"mode":"isolated"},"trusted":trusted,"workspace":workspace})
        if action in {"resources","pause","resume","priority","reconcile","increase_memory"}:
            return self.resource_action(args,trusted,workspace)
        if action in {"note","notes","note_remove"}:return self.board_action(args,trusted,workspace)
        if action=="pending_requests":
            # Read-only: what the startup reconcile would do with each pending journal record (#409).
            if not self.broker.administrator(trusted):raise PermissionError("Administrator required")
            if set(args)-{"action","backlog"}:raise ValueError("pending_requests takes only backlog")
            return {"pending":self.reconcile_pending(dry_run=True,backlog=args.get("backlog")is True)}
        allowed={"action","task_id","task_key","paths","request_id","expected_revision","expected_epoch","job_id","commit","acceptance","target_task_id","reason","offset","limit"}|({"keep_draft","take_live","revert"}if action=="rebase"else set())
        if set(args)-allowed or action not in self.actions:raise unsupported_arguments(action,set(args)-allowed)
        if action in {"reservations","takeover_preview"}:return self._handle(args,trusted,workspace)
        owner=self.owner(trusted,workspace)
        administrative=action=="takeover"and self.broker.administrator(trusted)
        item=self.item(args,trusted,workspace,administrative)
        unfenced=action=="heartbeat"and"expected_revision"not in args and"expected_epoch"not in args
        if unfenced:
            # Every call naming the task already renews liveness, so a heartbeat needs no fence: an omitted
            # pair means the task's current values; the owner check in the store still applies (issue 109).
            current=self.ensure(item,trusted,workspace)
            args={**args,"expected_revision":current["revision"],"expected_epoch":current["epoch"]}
        if action=="heartbeat":
            refusal=self.idle_refusal(item)
            if refusal:raise refusal
            # A heartbeat only renews liveness: the store's own receipt already returns the first result for a
            # replayed request ID and its check() refuses a stale revision or epoch, so it writes no
            # scheduler-requests intent and completion records. Those were two file fsyncs and two fsyncs of a
            # 205k-entry folder under the broker lock, which held it up to 35 s (HEARTBEAT LOCK, 12-21).
            refusal=self.pending_refusal(item["key"])
            if refusal:raise refusal
            value=self.ensure(item,trusted,workspace)
            if unfenced:
                # The broker filled the fence from the current values, so a resend of the same request ID differs
                # only there: it gets the first result instead of "Request ID reused" (12-21, 30 failed beats).
                replay=self.store.receipt("action-"+hashlib.sha256(ownership.canonical([owner,value["id"],args.get("request_id")]).encode()).hexdigest())
                if replay is not None:return replay
            return self._handle(args,trusted,workspace,{"value":value})
        path=self.journal_path(owner,args.get("request_id"),item["key"])
        body=ownership.canonical([owner,args]);digest=hashlib.sha256(body.encode()).hexdigest()
        if path.is_symlink():raise PermissionError("Scheduler request symlink")
        if path.exists():
            record=json.loads(path.read_text())
            if record["digest"]!=digest:raise ValueError("Request ID reused")
            if record["state"]=="done":return record["result"]
            if record["state"]=="rejected":raise ValueError(record["error"])
            # A closed record's task ended before its outcome was known: neither done nor safe to rerun blindly.
            if record["state"]=="closed":raise ValueError("Request "+str(args.get("request_id"))+" belonged to a task that "
                "ended before its outcome was known; it was not run. Send a new request_id")
        else:
            admin=action=="takeover"and self.broker.administrator(trusted)
            item=self.item(args,trusted,workspace,admin);value=self.store.get(item["key"])if admin else self.ensure(item,trusted,workspace)
            refusal=self.pending_refusal(item["key"])
            if refusal:raise refusal
            if type(args.get("expected_revision"))is not int or type(args.get("expected_epoch"))is not int:raise ownership.unfenced(value)
            if value["revision"]!=args["expected_revision"]or value["epoch"]!=args["expected_epoch"]:
                # #404: heartbeats no longer move the revision, so a changed one means the task really changed (claims,
                # owner, state or a new epoch) after the administrator looked at it; that is refused, said plainly.
                if action=="takeover":raise ValueError("This task changed after you opened it: its claims, owner or state are "
                    "different now. Open its Controls again to see it as it is, then take it over.")
                raise ownership.stale(value)
            if action=="continue"and value["state"]not in {"owned","validating"}:raise ValueError("Recover editing ownership before continuation")
            record={"digest":digest,"state":"pending","action":action,"request_id":args["request_id"],"task_key":item["key"],"value":value,"previous_job":item.get("job_id")}
            # A rebase by this broker saves its rebase_pending marker before anything is staged (host._rebased), so with
            # no marker and no staged or old tree nothing was swapped. A record without this mark came from an older
            # broker, which swapped before saving: the reconcile cannot prove that and keeps it pending.
            if action=="rebase":record["marker_first"]=True
            self.write_record(path,record)
        # The original CAS state remains available even when the SQLite mutation already committed.
        try:result=self._handle(args,trusted,workspace,record,path)
        except (ValueError,PermissionError)as error:
            # SQLite transitions are atomic. Filesystem continuations retain pending intent once preparation starts.
            folder=self.broker.work_dir/"continuations"/record["task_key"]/path.stem
            transition="action-"+hashlib.sha256(ownership.canonical([owner,record["task_key"],args["request_id"]]).encode()).hexdigest()
            committed=self.store.receipt(transition)is not None
            prepared=action=="continue"and(folder/"baseline.tar").exists()
            partial=action=="rebase"and(self.broker.work.get(record["task_key"])or{}).get("rebase_pending")
            if not committed and not prepared and not partial:
                self.write_record(path,{**record,"state":"rejected","error":str(error)[:512]})
            raise
        except Exception as error:
            # #409: never 'done' for an effect not known done. A rebase whose swap may be partial (rebase_pending kept)
            # stays pending and fencing; anything else is failed, so a replay of the same request runs it again.
            partial=action=="rebase"and(self.broker.work.get(record["task_key"])or{}).get("rebase_pending")
            fault=(type(error).__name__+": "+str(error).splitlines()[0]if str(error)else type(error).__name__)[:200]
            self.write_record(path,{**record,"state":"pending"if partial else"failed","error":fault})
            raise
        self.write_record(path,{**record,"state":"done","result":result});return result
    def finish_transfer(self,item,destination,result):
        """Fence the old draft and refresh an empty followup to the latest published generation."""
        target=result["task"]
        if destination.get("acquisition_revision")!=target["revision"]:
            destination["acquisition_refresh"]={"revision":target["revision"]};self.broker._save_work()
            self.refresh_waiter(destination,target)
        self.broker.mark_abandoned(item);return result
    def reconcile_continuation(self,args,trusted,workspace):
        """Settle an already switched, unchanged correction baseline; never replay a release."""
        required={"action","task_id","original_request_id","expected_transition_sha256","expected_revision","expected_epoch","request_id"}
        if set(args)!=required or trusted.get("local_caller")is not True:raise PermissionError("Exact operator continuation reconciliation required")
        self.broker._incoming_lease(trusted)
        item=self.item(args,trusted,workspace);key=item["key"];owner=self.owner(trusted,workspace)
        original_path=self.journal_path(owner,args["original_request_id"],key)
        path=self.journal_path(owner,args["request_id"],"continuation-recovery-"+key)
        def read(p):
            fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
            try:
                meta=os.fstat(fd)
                if not stat.S_ISREG(meta.st_mode)or meta.st_nlink!=1 or meta.st_size>1024*1024:raise ValueError("Invalid continuation journal")
                with os.fdopen(fd,"rb",closefd=False)as stream:return json.loads(stream.read(1024*1024+1))
            finally:os.close(fd)
        digest=hashlib.sha256(ownership.canonical([owner,args]).encode()).hexdigest()
        record=read(path)if path.exists()or path.is_symlink()else None
        if record:
            if record["digest"]!=digest:raise ValueError("Continuation recovery request ID reused")
            if record["state"]=="done":return record["result"]
        previous=read(original_path)
        if previous.get("task_key")!=key or previous.get("request_id")!=args["original_request_id"]or previous.get("digest")!=args["expected_transition_sha256"]:
            raise ValueError("Original continuation identity differs")
        if previous.get("state")!="pending"and not(record and previous.get("reconciled_by")==args["request_id"]):raise ValueError("Exact pending continuation required")
        if self.pending(key,except_path=path)not in {args["original_request_id"],None}:raise ValueError("Another scheduler transition requires recovery")
        job=self.broker.jobs.get(previous.get("previous_job"))
        if not job or (job.get("status")!="completed"and not(job.get("status")=="failed"and not live_effect(job)))or job.get("task_id")!=item["task_id"]or job.get("user_id")!=item["user_id"]or job.get("workspace")!=workspace:
            raise ValueError("Completed or pre-effect failed owned generation required")
        if any(j.get("ownership_id")==key and j.get("status")in {"queued","running","interrupted","uncertain","needs_decision"}for j in self.broker.jobs.values()):raise ValueError("Reconcile active execution first")
        if item.get("acquisition_refresh"):raise ValueError("Reconcile active acquisition first")
        folder=self.broker.work_dir/"continuations"/key/original_path.stem
        baseline=folder/"baseline.tar";tree=self.broker.work_dir/"trees"/key
        archive=self.broker.work_dir/"generations"/key/job["job_id"]
        if not baseline.is_file()or not archive.is_dir()or not tree.is_dir()or(folder/"prepared").exists()or(folder/"preparing").exists():raise ValueError("Already switched continuation with preserved archive required")
        blob=baseline.read_bytes();frozen=(self.broker.state/job["job_id"]/"task.tar").read_bytes()
        source=frozen if job["status"]=="failed" else blob
        binding={"baseline_sha256":self.broker.scheduler_digest(blob),"archive_sha256":self.broker.scheduler_digest(frozen),"previous_job":job["job_id"],"archive_baseline_sha256":self.broker.scheduler_digest((archive/"baseline.tar").read_bytes())}
        if (tree/"baseline.tar").read_bytes()!=blob or self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))!=self.broker.scheduler_digest(source)or self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(archive))!=binding["archive_sha256"]:
            raise ValueError("Continuation source or archive changed")
        token="continuation-recovery-"+hashlib.sha256(ownership.canonical([owner,key,args["request_id"]]).encode()).hexdigest()[:40]
        committed=self.store.receipt(token);current=self.store.get(key);old=previous["value"]
        if old["generation"]!=job.get("source_generation"):raise ValueError("Original continuation generation differs")
        if current["owner"]!=owner or old["owner"]!=owner:raise PermissionError("Current continuation owner required")
        if record:
            if record["binding"]!=binding:raise ValueError("Continuation recovery binding changed")
        else:
            if item.get("status")!="closed"or item.get("job_id")!=job["job_id"]:raise ValueError("Closed latest generation required")
            if item.get("base_inputs_sha256")!=binding["archive_baseline_sha256"]:raise ValueError("Archived original baseline differs")
            if type(args["expected_revision"])is not int or type(args["expected_epoch"])is not int or any(current[k]!=old[k]for k in ["revision","epoch","generation","scopes","requested"])or current["revision"]!=args["expected_revision"]or current["epoch"]!=args["expected_epoch"]:
                raise ValueError("Stale continuation ownership binding")
            record={"state":"pending","digest":digest,"task_key":key,"request_id":args["request_id"],"binding":binding}
            self.write_record(path,record)
        if committed is None:
            committed=self.store.recover_continuation(key,owner,args["expected_revision"],args["expected_epoch"],old["generation"],token)
        current=self.store.get(key)
        if any(current[k]!=committed[k]for k in ["owner","epoch","generation","scopes"]):raise ValueError("Recovered ownership changed")
        if job["job_id"]not in item.setdefault("previous_jobs",[]):item["previous_jobs"].append(job["job_id"])
        item.pop("job_id",None);item.pop("inputs_sha256",None);item.pop("ownership_inputs_sha256",None)
        if job["status"]=="failed":claim_issues_again(item)
        item.update(status="open",base_inputs_sha256=binding["baseline_sha256"],source_generation=committed["generation"],ownership_revision=committed["revision"],ownership_epoch=committed["epoch"])
        self.broker._save_work()
        continuation={"task_id":item["task_id"],"status":"open","workspace_path":item["workspace_path"],"ownership":committed}
        self.write_record(original_path,{**previous,"state":"done","result":continuation,"reconciled_by":args["request_id"]})
        result={**continuation,"original_request_id":args["original_request_id"],"reconciliation_request_id":args["request_id"],"source_preserved":True,"deployment_replayed":False,**binding}
        self.write_record(path,{**record,"state":"done","result":result})
        return result

    def continuation(self,item,args,value,record,path,owner,revision,epoch,request):
        """Recoverable generation switch; preserve the old tree and pin the new baseline once."""
        job=self.broker.jobs.get(record["previous_job"])
        if not job or (job["status"]!="completed"and not(job["status"]=="failed"and not live_effect(job))):raise ValueError("Completed or pre-effect failed generation required for correction")
        folder=self.broker.work_dir/"continuations"/item["key"]/path.stem
        folder.mkdir(parents=True,exist_ok=True)
        baseline=folder/"baseline.tar";prepared=folder/"prepared";tree=self.broker.work_dir/"trees"/item["key"]
        archive=self.broker.work_dir/"generations"/item["key"]/job["job_id"]
        if not baseline.exists():
            if item["status"]!="closed"or item.get("job_id")!=job["job_id"]:raise ValueError("Closed latest generation required")
            if tree.exists():
                previous=(Path(self.broker.state)/job["job_id"]/"task.tar").read_bytes()
                if self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))!=self.broker.scheduler_digest(previous):
                    raise ValueError("Retained source generation changed; reconcile before continuation")
            if job["status"]=="failed":
                # Keep unpublished edits against their original merge baseline.
                blob=(tree/"baseline.tar").read_bytes()
            else:
                blob=self.broker.scheduler_preserve_inspection(self.broker._current_release_blob(),tree)
            temporary=baseline.with_suffix(".new");temporary.write_bytes(blob);os.replace(temporary,baseline)
        blob=baseline.read_bytes()
        source=(self.broker.state/job["job_id"]/"task.tar").read_bytes()if job["status"]=="failed"else blob
        fresh=archive.is_dir()and tree.exists()and(tree/"baseline.tar").is_file()and(tree/"baseline.tar").read_bytes()==blob and self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))==self.broker.scheduler_digest(source)
        if not fresh:
            if not prepared.exists():
                temporary=folder/"preparing"
                if temporary.exists():
                    # Only this request's unpublished derived preparation can be replaced after interruption.
                    import shutil
                    shutil.rmtree(temporary)
                self.broker.scheduler_extract(temporary,source);(temporary/"baseline.tar").write_bytes(blob)
                temporary.rename(prepared)
            if self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(prepared))!=self.broker.scheduler_digest(source):
                raise ValueError("Prepared correction source changed")
            if tree.exists():
                if archive.exists():raise ValueError("Both original generation and archive exist; reconcile")
                archive.parent.mkdir(parents=True,exist_ok=True);tree.rename(archive)
            prepared.rename(tree)
        changed=self.store.edited(value["id"],owner,revision,epoch,request)
        if job["job_id"]not in item.setdefault("previous_jobs",[]):item["previous_jobs"].append(job["job_id"])
        item.pop("job_id",None);item.pop("inputs_sha256",None);item.pop("ownership_inputs_sha256",None)
        if job["status"]=="failed":claim_issues_again(item)
        item.update(status="open",base_inputs_sha256=self.broker.scheduler_digest(blob),source_generation=changed["generation"],ownership_revision=changed["revision"])
        self.broker._save_work()
        return {"task_id":item["task_id"],"status":"open","workspace_path":item["workspace_path"],"ownership":changed}

    def _handle(self,args,trusted,workspace,record=None,journal_path=None):
        """CAS actions share the broker's transport and never accept arbitrary commands or cgroup paths."""
        action=args.get("action")
        allowed={"action","task_id","task_key","paths","request_id","expected_revision","expected_epoch","job_id","commit","acceptance","target_task_id","reason","offset","limit"}|({"keep_draft","take_live","revert"}if action=="rebase"else set())
        if set(args)-allowed or action not in self.actions:raise unsupported_arguments(action,set(args)-allowed)
        admin=self.broker.administrator(trusted)
        if action=="reservations":return self.list(trusted,workspace,admin,args.get("offset",0),args.get("limit",20),args.get("task_id"),args.get("paths"))
        takeover=action in {"takeover","takeover_preview"}
        if takeover and not admin:raise PermissionError("Administrator takeover required")
        item=self.item(args,trusted,workspace,takeover)
        if record is not None:value=record["value"]
        elif takeover:value=self.store.get(item["key"])
        else:value=self.ensure(item,trusted,workspace)
        owner=self.owner(trusted,workspace)
        if action=="takeover_preview":
            return {"task":{k:value[k]for k in ["id","label","state","epoch","revision","scopes"]}|{"session":self.session(value["id"]),"origin":self.origin(value["id"])},"jobs":[{"job_id":j["job_id"],"status":j["status"],"effects_started":live_effect(j)}for j in self.broker.jobs.values()if j.get("task_id")==item["task_id"]and j.get("user_id")==item["user_id"]and j.get("workspace")==item["workspace"]]}
        revision=args.get("expected_revision");epoch=args.get("expected_epoch")
        request="action-"+hashlib.sha256(ownership.canonical([owner,value["id"],args.get("request_id")]).encode()).hexdigest()
        if type(revision)is not int or type(epoch)is not int:raise ownership.unfenced(value)
        if action=="clear_pending_requests":
            if set(args)!={"action","task_id","expected_revision","expected_epoch","reason","request_id"}:raise ValueError("Exact pending withdrawal request required")
            # Closed proposals may withdraw a queue request without reviving their lease.
            if item.get("status")!="closed":raise ValueError("Closed terminal task required")
            jobs=[j for j in self.broker.jobs.values()if j.get("ownership_id")==item["key"]or(j.get("task_id")==item["task_id"]and j.get("user_id")==item["user_id"]and j.get("workspace")==item["workspace"]) ]
            if not jobs or any(j.get("status")not in {"cancelled","failed","stale","completed"}and not unstarted_interruption(j)for j in jobs):
                raise ValueError("Reconcile task execution before clearing requests")
            if any(live_effect(j)for j in jobs):
                raise ValueError("Reconcile deployment effects before clearing requests")
            if item.get("acquisition_refresh"):
                raise ValueError("Reconcile task transition before clearing requests")
            return self.store.clear_pending_requests(value["id"],owner,revision,epoch,args.get("reason"),request)
        if action=="reopen":
            wanted={"action","task_id","expected_revision","expected_epoch","request_id"}
            if set(args)!=wanted:
                extra,missing=sorted(map(str,set(args)-wanted)),sorted(wanted-set(args))
                raise ValueError("reopen takes only task_id, expected_revision, expected_epoch and request_id"
                    +("; unexpected: "+", ".join(extra)if extra else"")+("; missing: "+", ".join(missing)if missing else"")
                    +"; current expected_revision %s, expected_epoch %s"%(value["revision"],value["epoch"]))
            with self.broker.lock:
                if not self.failed_release(item):
                    job=self.broker.jobs.get(item.get("job_id"))or{}
                    busy=[]if item.get("status")!="closed"else self.unsettled(item)
                    hint=(f"job {job['job_id'][:8]} is paused for a decision ({job.get('phase')}), not failed; cancel it (buildctl cancel {job['job_id']}) or decide it, then reopen"
                          if job.get("status")=="needs_decision"else
                          "these jobs of the task can still run or left an effect to reconcile: "+", ".join(f"{j['job_id'][:8]} ({j.get('operation')}, {j.get('status')})"for j in busy[:5])+"; cancel them (buildctl cancel JOB) or let them end, then reopen"
                          if busy else
                          f"task is {item.get('status')}, latest job {str(item.get('job_id'))[:8]} is {job.get('status')}; reopen needs a closed task whose release failed or was cancelled before any deployment effect, otherwise begin a new task")
                    raise ValueError("Cannot reopen: "+hint)
                current=self.store.get(value["id"])
                if current["owner"]!=owner:raise PermissionError("Task owner mismatch")
                if current["revision"]!=revision or current["epoch"]!=epoch:raise ownership.stale(current)
                tree=Path(item["workspace_path"]).parent if item.get("workspace_path")else None
                if tree is not None and not tree.exists():
                    # Before the task is marked open: a task opened without its draft cannot be edited or released (#561).
                    swap=any(tree.with_name(tree.name+suffix).exists()for suffix in(".premerge",".remerge"))
                    raise ValueError("Cannot reopen: this task's draft is missing"+(" (a rebase stopped mid-swap; an operator must restore it from its .premerge or .remerge copy)"
                        if swap else"; the cleanup removes a cancelled release's draft after scheduler.cancelled_draft_keep_seconds (8 days by default). Begin a new task and apply the change again"))
                # The tree, baseline and any claims still held stay with the task; the next finish
                # reuses verified compiler artifacts when the Rust inputs are unchanged.
                failed=item.pop("job_id");item.setdefault("failed_jobs",[]).append(failed);claim_issues_again(item)
                item.update(status="open",ownership_epoch=current["epoch"]);self.broker._save_work()
                # Move the reopened draft onto current source so its fix never reverts later releases.
                rebase=self.broker.rebase_draft(item)if item.get("workspace_path")else None
            return {"task_id":item["task_id"],"status":"open","failed_job_id":failed,"state":current["state"],"scopes":current["scopes"],"revision":current["revision"],"epoch":current["epoch"],"rebase":rebase}
        if action=="rebase":
            # Move an open draft onto current source; named files are settled first (rebase_draft).
            groups=("keep_draft","take_live","revert");wanted={"action","task_id","expected_revision","expected_epoch","request_id"}
            if not wanted<=set(args)or set(args)-wanted-set(groups):
                raise ValueError("rebase takes task_id, expected_revision, expected_epoch, request_id and optional keep_draft, take_live, revert path lists"
                    +"; current expected_revision %s, expected_epoch %s"%(value["revision"],value["epoch"]))
            lists={}
            for group in groups:
                paths=args.get(group,[])
                if not isinstance(paths,list)or len(paths)>64 or not all(isinstance(p,str)and p.strip("/")and".."not in p.split("/")for p in paths):
                    raise ValueError(group+" must be a list of up to 64 source paths")
                lists[group]=[p.removeprefix("v3/").strip("/")for p in paths]
            named=[p for paths in lists.values()for p in paths]
            if len(named)!=len(set(named)):raise ValueError("a file may be named in only one of keep_draft, take_live and revert")
            with self.broker.lock:
                if item.get("status")!="open"or not item.get("workspace_path"):
                    raise ValueError("rebase needs an open task with a draft; reopen a closed task whose release failed first")
                if any(j.get("status")in{"queued","running","needs_decision","parked"}for j in self.task_jobs(item)):
                    raise ValueError("a release or check of this task is still active; wait for it or cancel it, then rebase")
                current=self.store.get(value["id"])
                if current["owner"]!=owner:raise PermissionError("Task owner mismatch")
                if current["revision"]!=revision or current["epoch"]!=epoch:raise ownership.stale(current)
                item["rebase_request"]=args["request_id"]  # names the swap in the work item (#409 reconcile)
                try:result=self.broker.rebase_draft(item,**lists)
                finally:item.pop("rebase_request",None)
            return {"task_id":item["task_id"],**result}
        if action=="reserve":
            paths=args.get("paths")
            if not isinstance(paths,list)or not 1<=len(paths)<=128:raise ValueError("Bounded source paths required")
            self.require_clean_waiter(item,value)
            result=self.store.acquire(value["id"],owner,revision,epoch,self.components(item).scopes(paths),request)
            if result["acquired"]:self.mark_waiter_refresh(item,value,result["task"])
            result["workspace_inputs_sha256"]=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))
            return result
        if action=="heartbeat":return self.store.heartbeat(value["id"],owner,revision,epoch,request)
        if action=="recover":
            # Name the effect: recover only revives a lapsed (orphaned) task; otherwise it renews activity.
            before=self.store.get(value["id"])["state"]
            result=self.store.heartbeat(value["id"],owner,revision,epoch,request)
            item["last_activity_at"]=time.time();self.broker._save_work()  # someone took the task up again (idle_refusal)
            effect="revived: "+before+" -> "+result["state"]if before=="orphaned"else"heartbeat renewed only; the task was "+before+" and nothing else changed (a failed release is reopened with reopen)"
            return {**result,"effect":effect}
        if action not in {"continue","reserve","heartbeat","recover"}:
            replay=self.store.receipt(request)
            if replay is not None:
                if action in {"handoff","takeover"}:
                    destination=self.item({"task_id":args.get("target_task_id")},trusted,workspace)
                    return self.finish_transfer(item,destination,replay)
                return replay
        if action=="acceptance":
            evidence=self.verified(item,args)
            return self.store.validate(value["id"],owner,revision,epoch,evidence,request)
        if action=="complete":
            # Recheck promoted paths, health and commit again; recorded acceptance can go stale.
            evidence=value["evidence"]
            self.verified(item,{"job_id":evidence.get("release_id"),"commit":evidence.get("commit"),"acceptance":evidence.get("acceptance")})
            result=self.store.complete(value["id"],owner,revision,epoch,request);self.broker._start_next();return result
        if action=="continue":
            return self.continuation(item,args,value,record,journal_path,owner,revision,epoch,request)
        if action in {"handoff","takeover"}:
            jobs=[j for j in self.broker.jobs.values()if j.get("task_id")==item["task_id"]and j.get("user_id")==item["user_id"]and j.get("workspace")==item["workspace"]and j["status"]in {"queued","running","uncertain","needs_decision"}]
            if jobs:raise ValueError("Cancel safe jobs and reconcile effects before transferring ownership")
            destination=self.item({"task_id":args.get("target_task_id")},trusted,workspace)
            target=self.ensure(destination,trusted,workspace)
            if self.pending(destination["key"]):raise ValueError("Destination transition requires recovery")
            tree=Path(destination["workspace_path"]).parent
            baseline=self.broker.scheduler_entries((tree/"baseline.tar").read_bytes())
            current=self.broker.scheduler_entries(self.broker.scheduler_task_snapshot(tree))
            if baseline!=current:raise ValueError("Empty unchanged followup source required")
            result=self.store.transfer(value["id"],owner,revision,epoch,target["id"],target["owner"],request,administrator=takeover,reason=args.get("reason",""))
            return self.finish_transfer(item,destination,result)
        raise ValueError("Unsupported ownership action")
