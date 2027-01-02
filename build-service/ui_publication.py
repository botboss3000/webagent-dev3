"""Prepare immutable UI candidates concurrently, serializing only admitted publication effects."""
import itertools
import json
import math
import os
from pathlib import Path
import re
import shutil
import time
import uuid
import threading
import contextlib

class PublicationWaitTimeout(TimeoutError):
    """Pre-effect publication admission can resume through the existing decision lane."""

UI_TEST_AT=re.compile(r"test at (?:file://)?(\S+?):\d+:\d+")
UI_FAILED_TEST=re.compile(r"^test at (?:file://)?(\S+?):\d+:\d+\n\u2716 (.+?) \(\d+(?:\.\d+)?ms\)$",re.M)
UI_HISTORY_JOBS=40
# Phases of a job whose UI tests passed and whose publication is imminent or under way.
PUBLISHING_PHASES=frozenset({"installing_prepared_assets","switching_ui"})
# Preparations of one release when its base keeps changing: from which one on it has its own turn, and the most.
OWN_TURN_ATTEMPT=3
MAX_ATTEMPTS=10

def tested_peer(jobs,job_id):
    """Another running job that finished its UI tests and is about to publish, else None.

    Testing against the live base while such a peer is about to change it only produces
    results the post-test base check throws away (a full re-run each time)."""
    for other in jobs.values():
        if other.get("job_id")==job_id or other.get("status")!="running":continue
        wait=other.get("publication_wait")or{}
        if other.get("phase")in PUBLISHING_PHASES or(other.get("phase")=="waiting_publication"
                and wait.get("purpose")=="publication"and "state"not in wait):
            return {"job_id":other["job_id"],"task_id":other.get("task_id"),"phase":other["phase"]}
    return None

def failing_fixtures(text,tests,strict=True):
    """Selected fixture files named by node's failing-tests summary; None whenever any doubt remains."""
    if "failing tests:"not in text:return None
    found=set()
    for path in UI_TEST_AT.findall(text.rsplit("failing tests:",1)[1]):
        path=path.removeprefix("/candidate/");path=path if path.startswith("v3/")else "v3/"+path
        if path not in tests:
            if strict:return None
            continue
        found.add(path)
    return sorted(found)or None

def failing_tests(text):
    """(file, test name) pairs from node's failing-tests summary; None whenever any doubt remains."""
    if "failing tests:"not in text:return None
    tail=text.rsplit("failing tests:",1)[1]
    found=UI_FAILED_TEST.findall(tail)
    if not found or len(found)!=tail.count("test at "):return None
    norm=lambda path:(lambda p:p if p.startswith("v3/")else "v3/"+p)(path.removeprefix("/candidate/"))
    return sorted({(norm(path),name)for path,name in found})



def with_rest(result,rest):
    """The result of a page-test selection of which a part ran on its own afterwards (ui_unfinished)."""
    merged={**rest,**result,"tests":sorted({*result["tests"],*rest["tests"]}),"reused":False}
    for key in("fixtures","file_results"):merged[key]={**(rest.get(key)or{}),**(result.get(key)or{})}
    for key in("executed_tests","reused_tests","waived","rerun_files"):
        rows=[*(result.get(key)or[]),*(row for row in rest.get(key)or[]if row not in(result.get(key)or[]))]
        if rows or key in result or key in rest:merged[key]=rows
    if "passed_with_waivers"in(result.get("status"),rest.get("status")):merged["status"]="passed_with_waivers"
    return merged

# Prepare private candidates and serialize exact source/index publication. Config: build-service/scheduler-defaults.json -> concurrent_ui_preparation, max_ui_preparations.
class UIPublication:
    """Keep stale preparation outside publication; host authorization owns every effect."""
    def __init__(self,broker,release,validate,context,asset_root,policy,scrub=lambda text:text):
        """Bind preparation and recovery to this protected host's fixed release authority."""
        self.broker=broker;self.release=release;self.validate=validate
        self.context=context;self.assets=asset_root;self.policy=policy;self.scrub=scrub
        self.wait_timeout=300.;self.holder=None;self.line={};self.arrivals=itertools.count()
        self.turn=None  # the job the other releases let publish first (_admit)

    def enabled(self,job):
        """Existing queued generations retain their admitted release contract."""
        return bool(job.get("isolated")and job.get("publication_policy_version")==1 and self.broker.scheduler.config.get("scheduler",{}).get("concurrent_ui_preparation",False))

    def runtime(self):
        """Capture retained consumer identities without serializing credentials or configuration."""
        return {role:{"id":value["Id"],"image":value["Image"],"pid":value.get("State",{}).get("Pid")}for role,name in zip(("api","loop"),self.broker.publication_targets)for value in [self.broker.runner.inspect(name)]}

    def cancelled(self,job):
        """Check cancellation without holding a publication or authority lock."""
        event=self.broker.job_cancellations.get(job["job_id"])
        if self.broker.stopping or job.get("revoked")or(event is not None and event.is_set())or job.get("lease_until",float("inf"))<=time.time():
            raise PermissionError("Publication wait cancelled or authorization expired")

    def wait_for(self,job,resource,probe,timeout=None,owner=None,purpose="publication"):
        """Poll a nonblocking acquisition up to timeout (None: wait_timeout; infinite: until it is free, or the job is
        cancelled or its lease ends); never wait while holding host authority."""
        if getattr(self.broker.lock,"_is_owned",lambda:False)():raise RuntimeError("Publication acquisition while broker authority lock is held")
        timeout=self.wait_timeout if timeout is None else timeout
        started=time.monotonic();since=time.time();last=0.;waiting=False;outcome="failed"
        try:
            while True:
                self.cancelled(job)
                if probe():outcome="acquired";return
                waiting=True;now=time.monotonic()
                if now-started>=timeout:outcome="timed_out";raise PublicationWaitTimeout("Publication wait timed out: "+resource)
                if now-last>=1:
                    blocker=owner()if owner else None
                    with self.broker.lock:
                        self.broker._batch_lease(job)
                        job["phase"]="waiting_publication"
                        job["publication_wait"]={"resource":resource,"owner":blocker,"purpose":purpose,"reason":"Publication serialization"if resource=="deploy_lock"else"Waiting for a tested release to publish"if resource=="tested_candidate"else"Boot supervisor or publication effect lease", "since":since,**({"deadline_at":since+timeout}if math.isfinite(timeout)else{}),"elapsed_seconds":round(now-started,3),"state":"waiting"}
                        self.broker._save(job)
                    last=now
                time.sleep(min(.1,max(0,timeout-(time.monotonic()-started))))
        except PermissionError:
            outcome="cancelled";raise
        finally:
            if waiting:
                with self.broker.lock:
                    value=job.get("publication_wait",{"resource":resource,"since":since,"purpose":purpose})
                    value={**value,"state":outcome,"elapsed_seconds":round(time.monotonic()-started,3)}
                    job["publication_wait"]=value
                    job.setdefault("publication_wait_history",[]).append(dict(value));job["publication_wait_history"]=job["publication_wait_history"][-16:]
                    self.broker._save(job)

    def acquire(self,job,purpose="publication"):
        """Take the publication lock in order, without taking the broker lock across lock acquisition.

        First come, first served (#1065: it went to whichever waiter polled first), except that a Rust release ready to
        publish counts as having come wait_timeout/2 earlier than it did (12-20: its tests cost the most). So a release that
        came more than that before it still goes first, and nobody waits for good. The line is kept in memory: a waiter that
        ends leaves it, and a restart starts a new one.

        The wait itself has no limit (#1059: a docs release gave up after 300 s and stayed paused until somebody resumed
        it, while the release ahead was only closing out its members). A cancel, a revoke, the end of its
        lease or a broker stop ends it. One longer than STALL_SECONDS is reported with its holder (host.idle_seconds)."""
        acquired=False;entry=object()
        ready=purpose=="publication"and job.get("operation")=="build_deploy"
        place=(time.monotonic()-(self.wait_timeout/2 if ready else 0),next(self.arrivals),job["job_id"])
        again=getattr(self.broker.deploy_lock,"_is_owned",lambda:False)()  # this thread holds it already: waiting in line would never end
        def held_back(why,name):
            """Whether a waiter lets another job's own turn go first: it then counts for nobody in the line."""
            turn=self.turn;return why=="publication"and turn not in(None,name)
        def first():return min((spot for spot,why in list(self.line.values())if not held_back(why,spot[2])),default=None)
        def probe():
            nonlocal acquired
            if not again and(held_back(purpose,job["job_id"])or first()!=place):return False
            acquired=self.broker.deploy_lock.acquire(blocking=False);return acquired
        def owner():
            if held_back(purpose,job["job_id"]):return{"job_id":self.turn}
            ahead=first();return dict(self.holder)if self.holder else{"job_id":ahead[2]}if ahead not in(None,place)else None
        self.line[entry]=(place,purpose)
        try:
            self.wait_for(job,"deploy_lock",probe,timeout=math.inf,owner=owner,purpose=purpose)
            self.cancelled(job)
            self.holder={"job_id":job["job_id"],"thread_id":threading.get_ident(),"since":time.time()}
        except BaseException:
            if acquired:self.broker.deploy_lock.release()
            raise
        finally:del self.line[entry]

    def await_tested_peer(self,job):
        """Start a preparation attempt only after a tested peer has published (bounded).

        On timeout the attempt proceeds as before; the post-test base check stays the gate."""
        def owner():
            with self.broker.lock:return tested_peer(self.broker.jobs,job["job_id"])
        try:self.wait_for(job,"tested_candidate",lambda:owner()is None,timeout=self.wait_timeout*2,owner=owner,purpose="await_tested_candidate")
        except PublicationWaitTimeout:pass

    @contextlib.contextmanager
    def capture(self,job):
        self.acquire(job,"capture_publication_base")
        try:yield
        finally:self.release_locks(None)

    def admit(self,job,blob,tested_runtime=False):
        try:
            try:return self._admit(job,blob,tested_runtime)
            finally:
                with self.broker.lock:
                    if self.turn==job["job_id"]:self.turn=None
        except TimeoutError as error:
            if not isinstance(error,PublicationWaitTimeout)and not getattr(error,"recoverable_admission",False):raise
            with self.broker.lock:
                job.update(status="needs_decision",phase="waiting_publication_base",reason=str(error)+"; no publication effects started; resume this durable job after contention settles")
                self.broker._save(job)
            return None

    def _admit(self,job,blob,tested_runtime=False):
        """Return with publication and boot-effect locks held only for a current prepared candidate.

        A base that changed during the preparation means another try on the new one. From OWN_TURN_ATTEMPT on, the other
        releases let this job publish first, so the next try is not overtaken again (#938: a page release passed its
        tests three times, then paused for a person)."""
        clock=time.monotonic;started=clock();job.setdefault("preparation",{})
        for attempt in range(1,MAX_ATTEMPTS+1):
            with self.broker.lock:
                if attempt>=OWN_TURN_ATTEMPT and self.turn is None:self.turn=job["job_id"]
            # With its own turn the tested peer waits for this job, so this job must not wait for the peer.
            if job.get("operation")!="host_service_deploy"and self.turn!=job["job_id"]:self.await_tested_peer(job)
            with self.capture(job):
                with self.broker.lock:self.broker._batch_lease(job)
                error=self.broker._unresolved_release_error(job["job_id"])
                if error:raise error
                live=self.broker._current_release_blob();base=self.validate(live)[0]
                revision=self.broker.runner.current_asset_id();runtime=self.runtime()
            blob=self.broker._rebase_after_ui(job,blob,tested_runtime=tested_runtime,live_blob=live)
            if self.validate(self.release.snapshot(Path(job["release_root"]),self.context,self.validate))[0]!=job["inputs_sha256"]:
                raise ValueError("Preparation source changed")
            self.broker._phase(job,"preparing_ui")
            folder=self.assets/"preparation-attempts"/job["job_id"]/str(uuid.uuid4())
            index_started=clock()
            destination=self.broker.runner.stage_assets(blob,job["job_id"],asset_root=folder,base_release_id=revision)
            indexed=clock()-index_started
            host_only=job.get("operation")=="host_service_deploy"
            validation_started=clock()
            if not host_only:
                try:
                    self.broker.runner.validate_ui(job["job_id"],job.get("changed_paths",()),root=destination,
                        baseline=job.get("operation")=="plugin_deploy")
                except Exception:
                    # A coordinated backend switch may temporarily remove a consumer.
                    # Retry only when the exact captured publication/runtime binding changed.
                    with self.capture(job):
                        stale=(self.broker.runner.current_asset_id()!=revision or
                               self.validate(self.broker._current_release_blob())[0]!=base or self.runtime()!=runtime)
                    if stale:continue
                    raise
            validated=0.0 if host_only else clock()-validation_started
            self.release.verify_publication(destination,destination.name)
            evidence=self.policy.dependencies(self.release.entries(blob,self.validate),job.get("changed_paths",()))
            evidence["runtime_images"]=dict(job.get("images",{}))if tested_runtime else{role:identity["image"]for role,identity in runtime.items()}
            if host_only:
                # Installed broker bytes do not alter served UI assets. Preserve the
                # dependency fingerprint while declaring the UI suite inapplicable.
                evidence.update(tests=[],conservative=False)
            test_started=clock()
            if not host_only:self.broker._phase(job,"frontend_tests")
            if host_only:
                test_result={"status":"not_required","tests":[],"reason":"host-only broker candidate leaves UI assets unchanged"}
            else:
                with self.broker.host_phase(job,"frontend_tests"):
                    test_result=self.frontend_tests(job,destination,evidence,attempt,revision)
                if test_result is None:return None
            with self.broker.lock:
                job.setdefault("ui_verification_history",[]).append({"attempt":attempt,"base_release_id":revision,"result":test_result})
                job["ui_test_evidence"]=test_result
                if test_result.get("reused"):
                    # Every fixture's result came from earlier jobs: the stage time is lookup, not a run.
                    sources=sorted({row.get("reused_from")for row in (test_result.get("fixtures")or{}).values()if row.get("reused_from")})
                    for timing in reversed(job.get("phase_timings")or[]):
                        if timing.get("phase")=="frontend_tests":timing["reused_from"]=sources[:5]or["earlier job"];break
                job["preparation"]["frontend_tests_seconds"]=clock()-test_started
                job["preparation"].update(attempts=attempt,source_preparation_seconds=indexed,validation_seconds=validated,
                    total_seconds=clock()-started,dependency_sha256=evidence["sha256"],
                    conservative_validation=evidence["conservative"],required_tests=evidence["tests"])
                job["prepared_assets"]=str(destination);self.broker._save(job)
            self.broker._phase(job,"waiting_publication")
            wait_started=clock();self.acquire(job);guard=None;held=True
            try:
                entering=self.broker.boot_effect_lease(job=job);entering.__enter__();guard=entering
                if self.broker.runner.current_asset_id()!=revision or self.validate(self.broker._current_release_blob())[0]!=base or self.runtime()!=runtime:
                    with self.broker.lock:
                        job["preparation"].setdefault("stale_attempts",[]).append({"attempt":attempt,"reason":"Published base, asset pointer or runtime changed","captured_release_id":revision,"observed_release_id":self.broker.runner.current_asset_id(),"at":time.time()})
                        self.broker._save(job)
                    closing=guard;guard=None;held=False
                    self.release_locks(closing);continue
                with self.broker.lock:self.broker._batch_lease(job)
                error=self.broker._unresolved_release_error(job["job_id"])
                if error:raise error
                if not self.broker._sync_job(job,live,blob,job.get("changed_paths",())):
                    closing=guard;guard=None;held=False
                    self.release_locks(closing);return None
                if self.validate(self.release.snapshot(Path(job["release_root"]),self.context,self.validate))[0]!=job["inputs_sha256"]:
                    raise ValueError("Frozen preparation source changed")
                self.release.verify_publication(destination,job["job_id"],job["inputs_sha256"])
                before=self.broker.state/job["job_id"]/"publication-base.tar"
                if before.is_symlink():raise ValueError("Publication baseline symlink")
                if before.exists()and before.read_bytes()!=live:raise ValueError("Prepared publication intent needs reconciliation")
                if not before.exists():
                    fd=os.open(before,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
                    with os.fdopen(fd,"wb")as stream:stream.write(live);stream.flush();os.fsync(stream.fileno())
                    fd=os.open(before.parent,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
                    try:os.fsync(fd)
                    finally:os.close(fd)
                with self.broker.lock:
                    job["asset_previous"]=revision;job["consumer_before"]=runtime;job["preparation"]["runtime_before"]=runtime
                    job["preparation"].update(publication_wait_seconds=clock()-wait_started,publication_lock_at=time.time())
                    # Installing the final immutable revision is durable publication intent.
                    job.update(phase="installing_prepared_assets",effects_started=True)
                    self.broker._save(job)
                self.release.install_prepared_assets(self.assets,job["job_id"],destination,job["inputs_sha256"])
                job["prepared_publication"]=True
                return blob,guard
            except BaseException:
                if held:self.release_locks(guard)
                raise
        with self.broker.lock:
            job.update(status="needs_decision",phase="waiting_publication_base",reason="Publication inputs changed during %d preparation attempts; resume it with buildctl decide TASK proceed --sync-digest DIGEST, or cancel it"%MAX_ATTEMPTS)
            self.broker._save(job)
        return None

    def prewarm(self,job,blob,rerun=False):
        """Run the candidate's selected UI fixtures beside the Rust build, or for a check ui_test.

        Passing fixtures are recorded by exact input hash, so the publication-time run reuses them
        and reruns only fixtures whose inputs the later rebase changed. That run stays the gate.
        rerun (check ui_test, not a probe): like the release stage, failing files run once more
        alone; a pass then reads passed with rerun/rerun_files/first_failure (marked FLAKY)."""
        selection=job.get("ui_test_selection")or{}
        files=selection.get("files")or[]
        # An explicit check selection adds its files to the changed paths so they are selected with
        # their inputs, then runs only them; the result says partial and lists what it skipped.
        evidence=self.policy.dependencies(self.release.entries(blob,self.validate),[*job.get("changed_paths",()),*files])
        skipped=[]
        if files:
            skipped=[t for t in evidence["tests"]if t not in files]
            if set(files)-set(evidence["tests"]):raise ValueError("Not UI fixtures: "+", ".join(sorted(set(files)-set(evidence["tests"]))))
            evidence={**evidence,"tests":[t for t in evidence["tests"]if t in files],"test_names":selection.get("names")or[]}
        if not evidence["tests"]:return None
        folder=self.assets/"preparation-attempts"/job["job_id"]/("early-"+uuid.uuid4().hex)
        try:
            self.release.extract(folder,blob,self.validate)
            # The fixture container runs as another user; this private scratch copy keeps source
            # modes (some owner-only), so make it readable as staged publication assets are.
            for path in [folder,*folder.rglob("*")]:
                if not path.is_symlink():path.chmod(0o755 if path.is_dir()else path.stat().st_mode&0o777|0o444)
            arguments={**evidence,"runtime_images":{},"ui_waivers":self.broker.task_ui_waivers(job)}
            def lease(tests):
                # The check's lease covers one run; each further run gets its own budget only when it starts.
                budget=getattr(self.broker.runner,"ui_test_timeout",lambda tests,job=None:900)(tests,job)
                job["lease_until"]=max(job.get("lease_until",0),time.time()+budget+120)
            def run(tests):
                try:return self.broker.runner.validate_selected_tests(job["job_id"],folder,{**arguments,"tests":tests})
                except RuntimeError as error:
                    failed=failing_fixtures(str(error),tests)if rerun else None
                    if failed is None:raise
                    lease(failed)
                    # A second failure propagates with its own output.
                    try:again=self.broker.runner.validate_selected_tests(job["job_id"],folder,{**arguments,"tests":failed})
                    except TimeoutError as unadmitted:
                        # The rerun never got its turn (#567): the first failure stands.
                        if getattr(unadmitted,"recoverable_admission",False):raise error from unadmitted
                        raise
                    left=getattr(error,"ui_unfinished",None)or[]
                    result={**again,"status":"passed","tests":[t for t in tests if t not in left],"rerun":True,"rerun_files":failed,"first_failure":self.scrub(str(error))[-4000:]}
                    if not left:return result
                    # The time ran out before these files had a run: only the failing ones were rerun above.
                    lease(left);return with_rest(result,run(left))
            result=run(arguments["tests"])
            return {**result,"partial":True,"skipped_tests":skipped}if files else result
        finally:shutil.rmtree(folder,ignore_errors=True)

    def frontend_tests(self,job,destination,evidence,attempt,revision):
        """Run selected fixtures; rerun only failing files once, then pause a build_deploy or ui_deploy for a decision.

        Returns None after a durable needs_decision pause. No lock is held here and no effect has started.
        """
        run=self.broker.runner.validate_selected_tests;tests=evidence["tests"]
        # Waived tests still run; only a failure of exactly those tests is let through, and reported.
        evidence={**evidence,"ui_waivers":self.broker.task_ui_waivers(job)}
        override=job.get("ui_test_override")or{}
        # An acceptance covers only the exact candidate and failing files it was granted for.
        accepted=sorted(override["files"])if override.get("inputs_sha256")==job["inputs_sha256"]and override.get("files")and set(override["files"])<=set(tests)else[]
        # A retry of a failed release runs the page tests that failed last time first (R1): a still-broken retry
        # fails within seconds and takes today's failure path; the full selection then runs as before.
        first=[t for t in (job.get("retry_failed_first")or{}).get("ui")or[]if t in tests and t not in accepted]
        required=[t for t in tests if t not in accepted]
        try:
            if first:
                try:run(job["job_id"],destination,{**evidence,"tests":first})
                except RuntimeError as error:
                    # Only the first ones ran: everything else still has to.
                    error.ui_unfinished=[t for t in required if t not in first or t in(getattr(error,"ui_unfinished",None)or[])];raise
            result=run(job["job_id"],destination,{**evidence,"tests":required})
        except RuntimeError as error:
            files=failing_fixtures(str(error),tests)
            if files is None:raise
            with self.broker.lock:
                job.setdefault("ui_verification_history",[]).append({"attempt":attempt,"base_release_id":revision,"result":{"status":"failed","tests":files,"output_tail":self.scrub(str(error))[-4000:]}})
                self.broker._save(job)
            try:
                rerun=run(job["job_id"],destination,{**evidence,"tests":files})
            except RuntimeError as again:
                failed=failing_fixtures(str(again),files)
                if failed is None or job.get("operation")not in {"build_deploy","ui_deploy"}:raise
                # A release beside its tests pauses only once they have passed: resuming needs what they prove.
                getattr(self.broker,"_tests_settled",lambda job:None)(job)
                with self.broker.lock:
                    job.pop("ui_test_override",None)
                    job["ui_test_failure"]={"files":failed,"attempts":2,"output_tail":self.scrub(str(again))[-4000:],"at":time.time(),"inputs_sha256":job["inputs_sha256"],"history":self.history(failed)}
                    job.setdefault("ui_verification_history",[]).append({"attempt":attempt,"base_release_id":revision,"rerun":True,"files":files,"result":{"status":"failed","tests":failed}})
                    job.update(status="needs_decision",phase="awaiting_ui_test_decision",
                        reason="UI tests failed twice: "+", ".join(failed)+"; "+(next((l.strip()[:200]+"; " for l in str(again).splitlines() if l.strip().startswith("\u2716")),""))
                        +"no deployment effects started; fix them, or accept exactly these files with a reason when they are unrelated (build_work accept_ui_failure)")
                    self.broker._save(job)
                return None
            with self.broker.lock:
                job.setdefault("ui_verification_history",[]).append({"attempt":attempt,"base_release_id":revision,"rerun":True,"files":files,"result":rerun})
            left=getattr(error,"ui_unfinished",None)or[]
            result={**rerun,"status":"passed","tests":[t for t in tests if t not in left],"rerun":True,"rerun_files":files}
            if left:
                # The time ran out before these files had a run: only the failing ones were rerun above.
                rest=self.frontend_tests(job,destination,{**evidence,"tests":left},attempt,revision)
                if rest is None:return None
                result=with_rest(result,rest)
        if accepted:result={**result,"status":"accepted_override","tests":tests,"accepted_files":accepted,"override_reason":override["reason"]}
        return result

    def history(self,files):
        """Per-file pass/fail counts over recent finished receipts, for operator judgement only."""
        counts={f:{"passed":0,"failed":0}for f in files}
        jobs=sorted((j for j in self.broker.jobs.values()if j.get("status")in {"completed","failed"}),key=lambda j:j.get("finished_at",0))[-UI_HISTORY_JOBS:]
        for job in jobs:
            failed=set()
            for entry in job.get("ui_verification_history",()):
                if entry.get("result",{}).get("status")=="failed":failed.update(entry["result"].get("tests",()))
            failed.update(failing_fixtures(job.get("reason",""),set(files),strict=False)or ())
            final=job.get("ui_test_evidence",{})
            passed=(set(final.get("tests",()))-set(final.get("accepted_files",()))-{w["test"]for w in final.get("waived",())if w.get("outcome")=="failed"}
                    if final.get("status")in {"passed","accepted_override","passed_with_waivers"}else set())
            for f in files:
                if f in failed:counts[f]["failed"]+=1
                if f in passed:counts[f]["passed"]+=1
        return {"jobs":len(jobs),"files":counts}

    def run(self,job,blob,locked):
        """Use the shared coordinator while preserving host-owned activation and source promotion."""
        admitted=self.admit(job,blob)
        if admitted is None:return
        blob,guard=admitted;acquired=time.monotonic()
        try:
            locked(job,blob)
        finally:
            try:
                with self.broker.lock:
                    job["preparation"]["publication_lock_seconds"]=time.monotonic()-acquired
                    self.broker._save(job)
            finally:
                try:self.release_locks(guard)
                finally:getattr(self.broker,"_after_publication_work",lambda job:None)(job)

    def release_locks(self,guard):
        """A failed receipt write or boot lease cleanup must not strand publication."""
        try:
            if guard is not None:guard.__exit__(None,None,None)
        finally:
            self.holder=None
            self.broker.deploy_lock.release()

    recovery_actions={"discard_prepared_release","restore_failed_ui","restore_backend_predecessor","restore_captured_backend","accept_unhealthy_predecessor","complete_unhealthy_host_release","recover_backend_api_bind","complete_activated_release"}

    def legacy_recovery_binding(self,job,folder):
        """Recover old UI receipts using their recorded container IDs/images and exact predecessor."""
        import hashlib
        before=self.broker._current_release_blob()
        current=self.runtime();recorded=job.get("consumer_before",{})
        if set(recorded)!={"api","loop"}or any({k:current[role][k]for k in ("id","image")}!=recorded[role]for role in recorded):
            raise ValueError("Legacy runtime receipt binding changed")
        bound=job.get("legacy_recovery_runtime",current)
        if current!=bound:raise ValueError("Legacy recovery runtime changed")
        predecessor=job.get("asset_previous")
        manifest=self.release.verify_publication(self.assets/"releases"/predecessor,predecessor,job["base_inputs_sha256"])
        if self.validate(before)[0]!=manifest["candidate_sha256"]:raise ValueError("Legacy predecessor source changed")
        baseline=folder/"publication-base.tar"
        if not baseline.exists():
            fd=os.open(baseline,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
            with os.fdopen(fd,"wb")as stream:stream.write(before);stream.flush();os.fsync(stream.fileno())
            fd=os.open(folder,os.O_RDONLY|os.O_DIRECTORY)
            try:os.fsync(fd)
            finally:os.close(fd)
        job["legacy_recovery_runtime"]=bound;self.broker._save(job)
        return bound

    def backend_predecessor_capture(self,folder):
        """Read the private pre-effect capture without exposing configuration values."""
        import stat
        fd=os.open(folder/"container-config.json",os.O_RDONLY|os.O_NOFOLLOW)
        with os.fdopen(fd,"rb")as stream:
            info=os.fstat(stream.fileno())
            if not stat.S_ISREG(info.st_mode)or info.st_nlink!=1 or info.st_uid!=os.geteuid()or info.st_mode&0o022 or info.st_size>8*1024**2:
                raise ValueError("Invalid private predecessor capture")
            raw=stream.read(8*1024**2+1)
        if len(raw)>8*1024**2:raise ValueError("Private predecessor capture exceeds bounds")
        captured=json.loads(raw)
        if not isinstance(captured,dict)or set(captured)!={"api","loop"}:
            raise ValueError("Invalid private predecessor capture")
        return captured

    def backend_predecessor_binding(self,job,folder,recorded,previous,require_healthy=True):
        """Certify already-restored original containers; never recreate or adopt candidate binaries.

        Process IDs may change during restoration. Container IDs, immutable images,
        Config and HostConfig must match the private pre-effect capture exactly.
        A recovery retry additionally pins its post-restoration process generation.
        Without require_healthy (accept_unhealthy_predecessor) health and process
        generation are not required: a crash-looping predecessor changes PID on
        every restart, but its identity and configuration still bind it.
        No private configuration is returned or interpolated into errors.
        """
        if job.get("operation")!="build_deploy" or job.get("publication_policy_version")!=1:
            raise ValueError("Reviewed backend publication required")
        if not isinstance(recorded,dict)or set(recorded)!={"api","loop"}:
            raise ValueError("Predecessor runtime receipt required")
        captured=self.backend_predecessor_capture(folder)
        current=self.runtime()
        for role,name in zip(("api","loop"),self.broker.publication_targets):
            old=captured[role];live=self.broker.runner.inspect(name)
            if any(old.get(key)!=recorded[role].get(field)or live.get(key)!=old.get(key)
                   for key,field in (("Id","id"),("Image","image"))):
                raise ValueError("Original predecessor container required")
            if any(key not in old or live.get(key)!=old[key]for key in ("Config","HostConfig")):
                raise ValueError("Predecessor container configuration changed")
            if require_healthy and not self.broker.runner.healthy(name,recorded[role]["image"]):
                raise ValueError("Restored predecessor unhealthy")
        if not require_healthy:return current
        if self.runtime()!=current or previous and previous.get("runtime")!=current:
            raise ValueError("Restored predecessor process generation changed")
        return current

    def restore_captured_backend(self,job,folder,recorded,digest,request_id):
        """Restore only captured identities; reconcile every effect from a durable intent.

        Failed replacements are quarantined, never deleted. Names are discovery
        handles; mutations target exact Docker IDs to fence concurrent replacement.
        """
        import hashlib,re
        if job.get("operation")!="build_deploy"or job.get("publication_policy_version")!=1:
            raise ValueError("Captured backend publication required")
        if not isinstance(recorded,dict)or set(recorded)!={"api","loop"}:raise ValueError("Predecessor runtime receipt required")
        captured=self.backend_predecessor_capture(folder);runner=self.broker.runner
        fingerprint=hashlib.sha256(json.dumps(captured,sort_keys=True,separators=(",",":")).encode()).hexdigest()
        previous=job.get("publication_recovery")or{}
        plan=previous.get("restore")
        if plan and plan["capture_sha256"]!=fingerprint:raise ValueError("Captured predecessor binding changed")
        if previous.get("runtime"):
            return self.backend_predecessor_binding(job,folder,recorded,previous)
        roles={};observed={}
        for role,name in zip(("api","loop"),self.broker.publication_targets):
            old=captured[role];backup=name+"-pre-build-"+job["job_id"];failed=name+"-failed-build-"+job["job_id"]
            staged=name+"-candidate-build-"+job["job_id"]
            if job.get("rollback",{}).get(role)!=backup:raise ValueError("Captured rollback name changed")
            if not re.fullmatch(r"[a-f0-9]{64}",old.get("Id",""))or old.get("Id")!=recorded[role].get("id")or old.get("Image")!=recorded[role].get("image"):
                raise ValueError("Captured predecessor identity changed")
            values={n:runner.inspect_recovery(n)for n in (name,backup,failed,staged)}
            originals=[(n,v)for n,v in values.items()if v and v.get("Id")==old["Id"]]
            if len(originals)!=1 or originals[0][0]not in {name,backup}:raise ValueError("Exact captured predecessor unavailable")
            old_name,live=originals[0]
            if any(key not in old or live.get(key)!=old[key]for key in ("Image","Config","HostConfig")):
                raise ValueError("Captured predecessor configuration changed")
            if live.get("State",{}).get("Status")not in {"running","exited","created"}:raise ValueError("Captured predecessor state requires reconciliation")
            if values[backup]and values[backup]["Id"]!=old["Id"]:raise ValueError("Rollback name occupied by another container")
            replacements=[v for n,v in values.items()if v and v["Id"]!=old["Id"]]
            if len(replacements)>1:raise ValueError("Ambiguous failed replacement")
            candidate=replacements[0]if replacements else None
            if candidate:
                labels=candidate.get("Config",{}).get("Labels")or{}
                certified=job.get("candidate_containers",{}).get(role)==candidate.get("Id")
                marked=all(labels.get(k)==v for k,v in {"webagent.release.job":job["job_id"],"webagent.release.role":role,"webagent.release.instance":self.broker.runner.source_config["instance"]}.items())
                if candidate.get("Image")!=job.get("images",{}).get(role)or not(certified or marked)or not re.fullmatch(r"[a-f0-9]{64}",candidate.get("Id","")):
                    raise ValueError("Unrecognized replacement container; explicit reconciliation required")
                if candidate.get("State",{}).get("Status")not in {"running","restarting","exited","created"}:raise ValueError("Failed replacement state requires reconciliation")
            value={"id":old["Id"],"image":old["Image"],"failed_name":failed,"candidate_id":candidate["Id"]if candidate else None}
            if plan and plan["roles"].get(role)!=value:raise ValueError("Captured restoration identities changed")
            roles[role]=value;observed[role]=(name,backup,failed,staged,values,old_name,candidate)
        runner.preflight_deploy_images({role:value["image"]for role,value in roles.items()},job["job_id"])
        if plan is None:
            job["publication_recovery"]={"digest":digest,"request_id":request_id,"action":"restore_captured_backend","done":False,
                "restore":{"capture_sha256":fingerprint,"roles":roles,"milestones":[]}}
            self.broker._save(job)
        recovery=job["publication_recovery"]
        def effect(role,operation,identity,call):
            recovery["restore"]["intent"]={"role":role,"operation":operation,"container_id":identity};self.broker._save(job)
            call()
            recovery["restore"]["milestones"].append({"role":role,"operation":operation,"container_id":identity})
            recovery["restore"].pop("intent",None);self.broker._save(job)
        # All roles/configurations are checked before the first mutation.
        for role,(name,backup,failed,staged,values,old_name,candidate)in observed.items():
            if candidate and candidate["State"]["Status"]in {"running","restarting"}:
                effect(role,"stop_failed",candidate["Id"],lambda v=candidate:runner.stop(v["Id"]))
            if candidate and any(values[n]and values[n]["Id"]==candidate["Id"]for n in (name,staged)):
                effect(role,"quarantine_failed",candidate["Id"],lambda v=candidate,n=failed:runner.rename(v["Id"],n))
            if old_name==backup:
                effect(role,"restore_name",roles[role]["id"],lambda v=roles[role],n=name:runner.rename(v["id"],n))
        predecessor=job["asset_previous"]
        if runner.current_asset_id()==job["job_id"]:
            effect("assets","restore_pointer",None,lambda:runner.activate_assets(predecessor))
        elif runner.current_asset_id()!=predecessor:raise ValueError("Active pointer advanced during restoration")
        # Start both before checking either: API readiness depends on loop heartbeat.
        for role,name in zip(("api","loop"),self.broker.publication_targets):
            value=runner.inspect_recovery(name)
            if not value or value["Id"]!=roles[role]["id"]:raise ValueError("Restored identity changed before start")
            if value["State"]["Status"]!="running":effect(role,"start_predecessor",value["Id"],lambda v=value:runner.start(v["Id"]))
        bound=self.backend_predecessor_binding(job,folder,recorded,None)
        recovery["runtime"]=bound;self.broker._save(job)
        return bound

    def recover(self,request,args):
        """Reconcile durable intent with exact effects before admitting another publication."""
        if set(args)!={"action","task_id","job_id","request_id"}or args.get("action")not in self.recovery_actions:
            raise ValueError("Exact release recovery arguments required")
        import hashlib
        import re
        if not isinstance(args["request_id"],str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",args["request_id"]):raise ValueError("Stable recovery request_id required")
        trusted=request["trusted"];workspace=request["workspace"]
        if not trusted.get("local_caller"):raise PermissionError("Operator recovery required")
        digest=hashlib.sha256(json.dumps(args,sort_keys=True,separators=(",",":")).encode()).hexdigest()
        with self.broker.deploy_lock,self.broker.boot_effect_lease(),self.broker.lock:
            self.broker._incoming_lease(trusted)
            if not self.broker._maintenance_allowed(trusted,args):raise PermissionError("Build service drained for another task")
            # The local operator may discard a revoked chat's never-activated release on its behalf:
            # its owner cannot (recovery needs a local caller) and an unresolved uncertain release
            # stops every later deployment. _reconcile still proves the predecessor is active and
            # the runtime and checkout are unchanged before anything is recorded.
            # The same holds for a release that went live before its last tests and was stopped: it is only taken back.
            unconfirmed=(args["action"]=="restore_captured_backend"and bool((self.broker.jobs.get(args["job_id"])or{}).get("unconfirmed")))
            operator=((args["action"]=="discard_prepared_release"or unconfirmed)and trusted.get("user_id")in("codex-local","t480")
                      and workspace==self.broker.local_workspace)
            item=self.broker.scheduler.item(args,trusted,workspace,administrator=operator)
            job=self.broker.jobs.get(args["job_id"])
            if not job or item.get("job_id")!=job["job_id"]:raise PermissionError("Owned latest release required")
            if not(self.broker._owned(job,trusted,workspace)or(operator and job.get("revoked"))):raise PermissionError("Owned latest release required")
            previous=job.get("publication_recovery")
            # An unfinished captured restore whose predecessor never became healthy may be
            # settled by accept_unhealthy_predecessor; every other request stays exact.
            settles=(args["action"]=="accept_unhealthy_predecessor"and previous is not None
                     and previous.get("action")=="restore_captured_backend"and not previous.get("done"))
            if previous and previous["digest"]!=digest and not settles:raise ValueError("Release recovery already has a different request")
            if previous and previous.get("done"):return previous["result"]
            discard=args["action"]=="discard_prepared_release"
            # A cancellation after durable intent but before activation must remain
            # discardable after restart. Other revoked candidates stay fenced.
            if (job["status"]!="uncertain" or not job.get("effects_started")
                    or (job.get("revoked") and not discard and not unconfirmed)
                    or job["job_id"] in self.broker.active_jobs):
                raise ValueError("Inactive uncertain publication intent required")
            if not operator:
                state=self.broker.scheduler.ensure(item,trusted,workspace)
                self.broker.scheduler.store.assert_owned(item["key"],state["owner"],job["ownership_epoch"],[])
            result=self._reconcile(job,args,digest)
            self.broker._start_next()
            return result

    def auto_restore_args(self,job):
        """The exact operator request an automatic restore uses; an operator resumes a partial one with it."""
        return {"action":"restore_captured_backend","task_id":job.get("task_id"),"job_id":job["job_id"],"request_id":"auto-restore-"+job["job_id"]}

    def auto_restore_backend(self,job):
        """Restore the captured predecessor from the failed job's own thread, which still owns the release."""
        import hashlib
        args=self.auto_restore_args(job)
        digest=hashlib.sha256(json.dumps(args,sort_keys=True,separators=(",",":")).encode()).hexdigest()
        with self.broker.deploy_lock,self.broker.lock:
            # One live ahead of its last tests is taken back also after its authority ended (a stop, a cancel).
            if not job.get("effects_started")or(job.get("revoked")and not job.get("unconfirmed"))or job.get("publication_recovery"):
                raise ValueError("Unrecovered uncertain publication intent required")
            return self._reconcile(job,args,digest)

    def _reconcile(self,job,args,digest):
        """Reconcile one owned, inactive uncertain publication; callers hold the publication locks."""
        import re
        previous=job.get("publication_recovery")
        discard=args["action"]=="discard_prepared_release"
        folder=self.broker.state/job["job_id"]
        legacy=job.get("publication_policy_version",0)==0 and job["operation"]=="ui_deploy" and args["action"]=="restore_failed_ui"
        bound=self.legacy_recovery_binding(job,folder)if legacy else job.get("preparation",{}).get("runtime_before")
        restore=args["action"]=="restore_captured_backend"
        unhealthy=args["action"]=="accept_unhealthy_predecessor"
        unhealthy_host=args["action"]=="complete_unhealthy_host_release"
        backend=restore or unhealthy or args["action"]=="restore_backend_predecessor"
        bind_recovery=args["action"]=="recover_backend_api_bind"
        def runtime_bound():
            # Unhealthy consumers may be crash-looping, so only their identities bind them. A
            # discard binds the same way: it already proves the active pointer and checkout are
            # unchanged, a restart of the same container publishes nothing, and a replaced
            # container (new id or image) is still refused.
            current=self.runtime()
            if not(unhealthy or unhealthy_host or discard):return current==bound
            identity=lambda value:{role:{k:v for k,v in item.items()if k!="pid"}for role,item in value.items()}
            return identity(current)==identity(bound)
        if backend and not restore:bound=self.backend_predecessor_binding(job,folder,bound,previous,require_healthy=not unhealthy)
        elif not restore and not bind_recovery and(not bound or not runtime_bound()):raise ValueError("Runtime binding changed; explicit runtime reconciliation required")
        folder=self.broker.state/job["job_id"]
        baseline=folder/"publication-base.tar"
        if baseline.is_symlink()or not baseline.is_file():raise ValueError("Durable publication baseline required")
        before=baseline.read_bytes();candidate=(folder/"candidate.tar").read_bytes()
        if self.validate(before)[0]!=job["base_inputs_sha256"]or self.validate(candidate)[0]!=job["inputs_sha256"]:raise ValueError("Recovery source binding changed")
        if self.validate(self.broker._current_release_blob())[0]!=job["base_inputs_sha256"]:raise ValueError("A newer release receipt exists; use a compensating release")
        if unhealthy_host:
            # A host-only release that activated while the retained consumers were already
            # unhealthy: it replaced no container, so complete it without consumer health.
            if (job["operation"]!="host_service_deploy"or not job.get("hot_assets")or job.get("publication_policy_version")!=1
                    or job.get("phase")not in {"switching_ui","checking_ui","promoting_checkout"}):
                raise ValueError("Activated host-only release required")
            self.broker._lease(job)
            self.broker.scheduler.assert_job(job)
            if self.broker.runner.current_asset_id()!=job["job_id"]:raise ValueError("Active pointer advanced; cannot complete this activation")
            self.release.verify_publication(self.assets/"releases"/job["job_id"],job["job_id"],job["inputs_sha256"])
            job["publication_recovery"]={"digest":digest,"request_id":args["request_id"],"action":args["action"],"done":False}
            self.broker._save(job)
            self.broker.runner.verify_ui(job.get("changed_paths",()))
            self.broker.runner.promote_checkout(before,candidate,job.get("changed_paths",()),self.broker._task_base(job))
            if not runtime_bound()or self.broker.runner.current_asset_id()!=job["job_id"]or not self.broker.runner.checkout_matches(candidate,job.get("changed_paths",())):
                raise ValueError("Activated release effects need reconciliation")
            job["synchronization"]=self.broker._sync_report(candidate,candidate,job.get("changed_paths",()))
            if job["synchronization"]["total"]:raise ValueError("Checkout synchronization changed")
            result={"job_id":job["job_id"],"status":"completed","effects_reconciled":True,"activation_replayed":False,"source_promoted":True,"consumers_unhealthy":True}
            job.update(status="completed",phase="finished",finished_at=time.time(),effects_reconciled_at=time.time(),
                       reason="Host-only release activated and promoted; retained consumers were already unhealthy and were not replaced")
            job["publication_recovery"].update(done=True,result=result)
            self.broker._save(job)
            return result
        if args["action"]=="complete_activated_release":
            # Complete only the exact already-active, reviewed UI snapshot.
            # This does not activate again, rebuild, or adopt a different runtime.
            template_only=all(path.startswith(("v3/ui/","v3/web/"))or path=="v3/config/chat.json"for path in job.get("changed_paths",()))
            if job["operation"]not in {"ui_deploy","plugin_deploy"}or not template_only or not job.get("hot_assets")or job.get("publication_policy_version")!=1 or job.get("phase")not in {"switching_ui","checking_ui","promoting_checkout"}:
                raise ValueError("Retained-runtime activated UI recovery required")
            self.broker._lease(job)
            self.broker.scheduler.assert_job(job)
            if self.broker.runner.current_asset_id()!=job["job_id"]:raise ValueError("Active pointer advanced; cannot complete this activation")
            active_root=self.assets/"releases"/job["job_id"]
            self.release.verify_publication(active_root,job["job_id"],job["inputs_sha256"])
            job["publication_recovery"]={"digest":digest,"request_id":args["request_id"],"action":args["action"],"done":False}
            self.broker._save(job)
            self.broker.runner.verify_ui(job.get("changed_paths",()))
            for role,name in zip(("api","loop"),self.broker.publication_targets):
                if not self.broker.runner.healthy(name,bound[role]["image"]):raise ValueError("Recovered consumer unhealthy")
            if job["operation"]=="plugin_deploy":
                # UI JSON templates use the plugin lane; retain its consumer
                # adoption and engine-mode proof even though no executable changed.
                job["consumer_adoption"]=self.broker.runner.verify_plugin_adoption(job["job_id"])
                job["engine_execution_modes"]=self.broker.runner.engine_execution_modes(job["job_id"],boot_wait=self.broker.boot_read_seconds())
            # Checked promotion preflights all paths and tolerates exact before/after
            # bytes after a partial promotion; unrelated checkout bytes are preserved.
            self.broker.runner.promote_checkout(before,candidate,job.get("changed_paths",()),self.broker._task_base(job))
            if self.runtime()!=bound or self.broker.runner.current_asset_id()!=job["job_id"]or not self.broker.runner.checkout_matches(candidate,job.get("changed_paths",())):
                raise ValueError("Activated release effects need reconciliation")
            job["synchronization"]=self.broker._sync_report(candidate,candidate,job.get("changed_paths",()))
            if job["synchronization"]["total"]:raise ValueError("Checkout synchronization changed")
            result={"job_id":job["job_id"],"status":"completed","effects_reconciled":True,"activation_replayed":False,"source_promoted":True}
            job.update(status="completed",phase="finished",finished_at=time.time(),effects_reconciled_at=time.time(),reason="Exact active source/index and retained consumers verified; source promotion reconciled")
            job["publication_recovery"].update(done=True,result=result)
            self.broker._save(job)
            return result
        if args["action"]=="recover_backend_api_bind":
            if (job.get("operation")!="build_deploy" or job.get("publication_policy_version")!=1
                    or job.get("phase")!="checking_ui" or not isinstance(job.get("images"),dict)
                    or set(job["images"])!={"api","loop"}):
                raise ValueError("Exact uncertain backend API check required")
            if self.broker.runner.current_asset_id()!=job["job_id"]:
                raise ValueError("Candidate asset pointer is not active")
            if not self.broker.runner.checkout_matches(before,job.get("changed_paths",())):
                raise ValueError("Checkout effects need reconciliation")
            captured=self.backend_predecessor_capture(folder)
            api,loop=self.broker.publication_targets
            current_api=self.broker.runner.inspect(api)
            current_loop=self.broker.runner.inspect(loop)
            expected_ports=captured["api"].get("HostConfig",{}).get("PortBindings")
            if not isinstance(expected_ports,dict) or not expected_ports:
                raise ValueError("Recorded API port binding required")
            live_ports=(current_api.get("NetworkSettings") or {}).get("Ports")
            bound=live_ports==expected_ports
            previous_recovery=job.get("publication_recovery")
            resumed=(previous_recovery and previous_recovery.get("action")==args["action"]
                     and current_api.get("State",{}).get("Status")=="running" and bound)
            if current_api.get("Image")!=job["images"]["api"]:
                raise ValueError("Candidate API image changed")
            if current_loop.get("Image")!=job["images"]["loop"] or not self.broker.runner.healthy(loop,job["images"]["loop"]):
                raise ValueError("Candidate loop changed or unhealthy")
            if not resumed:
                if current_api.get("State",{}).get("Status") not in {"exited","running"}:
                    raise ValueError("Candidate API state cannot be recovered")
                job["publication_recovery"]={"digest":digest,"request_id":args["request_id"],"action":args["action"],"done":False}
                self.broker._save(job)
                if current_api.get("State",{}).get("Status")=="running":
                    self.broker.runner.stop(api)
                self.broker.runner.remove(api)
                self.broker.runner.create(api,job["images"]["api"],captured["api"],job["release_root"])
                self.broker.runner.start(api)
            recovered_api=self.broker.runner.inspect(api)
            if (recovered_api.get("NetworkSettings") or {}).get("Ports")!=expected_ports:
                raise ValueError("Candidate API port binding unavailable after recovery")
            if not self.broker.runner.healthy(api,job["images"]["api"]):
                raise ValueError("Candidate API remains unhealthy after exact bind recovery")
            self.broker.runner.verify_ui(job.get("changed_paths",()))
            self.broker.runner.promote_checkout(before,candidate,job.get("changed_paths",()),self.broker._task_base(job))
            if (not self.broker.runner.checkout_matches(candidate,job.get("changed_paths",()))
                    or self.broker.runner.current_asset_id()!=job["job_id"]
                    or not self.broker.runner.healthy(api,job["images"]["api"])):
                raise ValueError("Candidate recovery effects need reconciliation")
            result={"job_id":job["job_id"],"status":"completed","effects_reconciled":True,
                    "api_recreated":not resumed,"source_promoted":True}
            job.update(status="completed",phase="finished",finished_at=time.time(),effects_reconciled_at=time.time(),
                       reason="Exact candidate API recovered after transient bind failure; source promoted")
            job["publication_recovery"].update(done=True,result=result)
            self.broker._save(job)
            return result
        predecessor=job.get("asset_previous")
        if not predecessor:raise ValueError("Verified predecessor required")
        self.release.verify_publication(self.assets/"releases"/predecessor,predecessor)
        active=self.broker.runner.current_asset_id()
        discard=args["action"]=="discard_prepared_release"
        if backend:
            if active not in {job["job_id"],predecessor}:raise ValueError("Active pointer advanced; use a compensating release")
            changed=list(job.get("changed_paths",()))
            if restore and hasattr(self.broker.runner,"restore_settings"):
                # Settings promoted before the start go back first, for the automatic and the operator restore
                # alike. A failure is recorded and never blocks the container restore: only files that still hold
                # exactly this job's recorded promoted bytes are left out of the checkout check below.
                try:job["settings_restored"]=self.broker.runner.restore_settings(job["job_id"])
                except Exception as error:job["settings_restore_error"]=str(error)[:300]
                try:left=set(self.broker.runner.promoted_settings_left(job["job_id"]))
                except Exception:left=set()  # unknown: the checkout check below decides, as before
                changed=[path for path in changed if path not in left]
                if left:job["settings_left_promoted"]=sorted(left)
            if not self.broker.runner.checkout_matches(before,changed):raise ValueError("Checkout effects need reconciliation")
            self.release.verify_publication(self.assets/"releases"/job["job_id"],job["job_id"],job["inputs_sha256"])
            if restore:
                bound=self.restore_captured_backend(job,folder,bound,digest,args["request_id"])
                active=self.broker.runner.current_asset_id()
        elif discard:
            if active!=predecessor:raise ValueError("Prepared release is active or publication advanced")
            if not self.broker.runner.checkout_matches(before,job.get("changed_paths",())):raise ValueError("Checkout effects need reconciliation")
        else:
            host_only=job["operation"]=="host_service_deploy"and job.get("hot_assets")and job.get("publication_policy_version")==1
            if not host_only and(job["operation"]!="ui_deploy"or any(not path.startswith(("v3/ui/","v3/web/","v3/tools/","v3/brand/"))for path in job.get("changed_paths",()))):raise ValueError("Only retained-runtime UI or installed-host activation can be restored")
            # A retry may observe the pointer already restored by this same durable intent.
            if active!=job["job_id"]and not(previous and active==predecessor):raise ValueError("Active pointer advanced; use a compensating release")
            if not legacy:self.release.verify_publication(self.assets/"releases"/job["job_id"],job["job_id"],job["inputs_sha256"])
        job["publication_recovery"]={**(job.get("publication_recovery")or{}),"digest":digest,"request_id":args["request_id"],"action":args["action"],"done":False}
        if backend:job["publication_recovery"]["runtime"]=bound
        self.broker._save(job)
        if backend:
            if not runtime_bound():raise ValueError("Restored predecessor process generation changed")
            if active==job["job_id"]:self.broker.runner.activate_assets(predecessor)
        elif not discard:
            # Only current==failed may be replaced; the serialized coordinator fences other writers.
            if active==job["job_id"]:self.broker.runner.activate_assets(predecessor)
            self.broker.runner.promote_checkout(candidate,before,job.get("changed_paths",()))
        self.broker.runner.verify_ui(job.get("changed_paths",()))
        for role,name in zip(("api","loop"),self.broker.publication_targets):
            if not unhealthy and not self.broker.runner.healthy(name,bound[role]["image"]):raise ValueError("Recovered consumer unhealthy")
        if backend and not runtime_bound():raise ValueError("Restored predecessor process generation changed")
        if self.broker.runner.current_asset_id()!=predecessor or not self.broker.runner.checkout_matches(before,job.get("changed_paths",())):raise ValueError("Recovery effects not reconciled")
        result={"job_id":job["job_id"],"status":"failed","effects_reconciled":True,"restored_release_id":predecessor}
        reason="Unsuccessful release reconciled to its exact predecessor; candidate and evidence retained"
        if unhealthy:
            # The predecessor is in place but unhealthy, so the next release can repair it.
            result["predecessor_unhealthy"]=True;reason+="; restored predecessor is unhealthy and needs a repairing release"
        job.pop("unconfirmed",None)
        job.update(status="failed",phase="publication_reconciled",effects_started=False,effects_reconciled_at=time.time(),reason=reason)
        job["publication_recovery"].update(done=True,result=result);self.broker._save(job)
        return result

    def rollback_preview(self,request,args):
        """Prepare an inverse patch on a fresh isolated task; normal claims and publication still apply."""
        if set(args)!={"action","task_id","release_job_id"}or not request["trusted"].get("local_caller"):
            raise ValueError("Operator rollback preview requires a target release and isolated task")
        import difflib
        with self.broker.deploy_lock,self.broker.lock:
            self.broker._incoming_lease(request["trusted"])
            item=self.broker.scheduler.item(args,request["trusted"],request["workspace"])
            target=self.broker.jobs.get(args["release_job_id"],{})
            if item["status"]!="open"or item.get("mode")!="isolated":raise ValueError("Open isolated rollback task required")
            if target.get("status")!="completed"or target.get("operation")!="ui_deploy"or target.get("batch_members"):
                raise ValueError("Successful individual UI release required")
            folder=self.broker.state/target["job_id"];before=folder/"publication-base.tar"
            if before.is_symlink()or not before.is_file():raise ValueError("Receipt-bound publication predecessor unavailable")
            before=before.read_bytes();after=(folder/"candidate.tar").read_bytes()
            if self.validate(before)[0]!=target["base_inputs_sha256"]or self.validate(after)[0]!=target["inputs_sha256"]:raise ValueError("Rollback receipt source mismatch")
            snapshot=self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent)
            baseline=(Path(item["workspace_path"]).parent/"baseline.tar").read_bytes()
            if self.validate(snapshot)[0]!=self.validate(baseline)[0]:raise ValueError("Rollback task must have no pending edits")
            merged,changed=self.release.compensating_candidate(before,after,snapshot,target.get("changed_paths",()),self.validate)
            current=self.release.entries(snapshot,self.validate);wanted=self.release.entries(merged,self.validate);patches=[]
            for path in changed:
                if not path.startswith(("v3/ui/","v3/web/","v3/tools/","v3/brand/")):raise ValueError("Only UI source can use this rollback preview")
                old=current.get(path);new=wanted.get(path)
                if old==new:continue
                logical=path.removeprefix("v3/")
                a=old[1].decode("utf-8","strict")if old else ""
                b=new[1].decode("utf-8","strict")if new else ""
                header="diff --git a/"+logical+" b/"+logical+"\n"
                if old is None:header+="new file mode "+format(new[0]|0o100000,"o")+"\n"
                elif new is None:header+="deleted file mode "+format(old[0]|0o100000,"o")+"\n"
                elif old[0]!=new[0]:header+="old mode "+format(old[0]|0o100000,"o")+"\nnew mode "+format(new[0]|0o100000,"o")+"\n"
                diff="".join(difflib.unified_diff(a.splitlines(True),b.splitlines(True),fromfile="a/"+logical if old else "/dev/null",tofile="b/"+logical if new else "/dev/null"))
                # Git requires an explicit marker for the final unterminated line.
                diff="".join(line if line.endswith("\n")else line+"\n\\ No newline at end of file\n"for line in diff.splitlines(True))
                patches.append(header+diff)
            patch="".join(patches)
            if not patch or len(patch.encode())>2*1024*1024:raise ValueError("Rollback patch empty or exceeds checked-patch bound")
            return {"task_id":item["task_id"],"release_job_id":target["job_id"],"expected_inputs_sha256":self.validate(snapshot)[0],"patch":patch,"changed_paths":changed,"publication_required":True}
