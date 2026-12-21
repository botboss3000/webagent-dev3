"""12-21: runtime dependency bases expire after package_cache_max_age_seconds (7 days) and nothing refreshed them, so a
release failed at the expiry every week until someone ran prepare_dependency_cache by hand. The broker now refreshes
them before they expire (dependency_refresh_tick), and a release that meets expired bases refreshes and continues.
Every test reads a real cache folder whose state.json holds aged rows."""
import importlib.util,json,tempfile,threading,time,types,unittest,uuid
from pathlib import Path
from unittest.mock import Mock
import test_admin_build as fixtures

host=fixtures.host
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("refresh_cache",ROOT/"build-service/packaging_cache.py")
packaging=importlib.util.module_from_spec(spec);spec.loader.exec_module(packaging)
spec=importlib.util.spec_from_file_location("refresh_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
DOCKERFILE=(ROOT/"Dockerfile").read_text()
DAY=86400
BLOB=fixtures.context()


def real_cache(days_old,scheduler=None,missing=()):
    """A PackagingCache over a real folder whose state.json says the current api/loop bases are days_old."""
    folder=Path(tempfile.mkdtemp());(folder/"apt_prefetch.py").write_bytes(b"helper")
    cache=object.__new__(packaging.PackagingCache)
    cache.config={"service_dir":str(folder),"scheduler":{"package_cache_enabled":True,"package_cache_max_age_seconds":7*DAY,**(scheduler or {})}}
    cache.entries=lambda blob,validate:{"v3/Dockerfile":(0o644,DOCKERFILE.encode())}
    cache.validate=None;cache.folder=folder;cache.manifest=folder/"state.json";cache.guard=threading.RLock();cache.preparation_guard=threading.Lock()
    bases={}
    for role,recipe in cache.recipes(b"",1).items():
        if role in missing:continue
        bases[recipe["key"]]={"key":recipe["key"],"role":role,"created_at":time.time()-days_old*DAY}
    cache.manifest.write_text(json.dumps({"version":1,"generation":1,"bases":bases}))
    return cache


class RuntimeAgeTests(unittest.TestCase):
    def test_the_age_comes_from_the_real_state_file(self):
        self.assertAlmostEqual(real_cache(6.5).runtime_age(b"")/DAY,6.5,places=2)
        self.assertLess(real_cache(0.1).runtime_age(b""),DAY)
        self.assertIsNone(real_cache(1,missing=("api",)).runtime_age(b""))
    def test_pinned_dependency_stages_never_count(self):
        # voice is pinned by its own recipe and does not age out (as check() already rules)
        cache=real_cache(1)
        state=json.loads(cache.manifest.read_text())
        for row in state["bases"].values():
            if row["role"]not in packaging.ROLES:row["created_at"]=0
        cache.manifest.write_text(json.dumps(state))
        self.assertLess(cache.runtime_age(b""),2*DAY)


class RefreshTickTests(unittest.TestCase):
    def broker(self,cache,jobs=None,drained=False,settings=None,outcome=None):
        submitted=[]
        fake=types.SimpleNamespace(package_cache=cache,lock=threading.RLock(),jobs=jobs or {},active_jobs=set(),active=None,
            job_cancellations={},_maintenance=lambda:{"drained":drained},_current_release_blob=lambda:BLOB,
            _merge_settings=lambda:dict({"package_cache_auto_refresh":True,"package_cache_refresh_after_seconds":6*DAY},**(settings or {})),
            _save=lambda job:None,pool=None)
        def submit(fn,job,blob,event):
            submitted.append(job)
            if outcome is not None:fn(job,blob,event)  # run the preparation now (outcome sets its end state)
        fake.pool=types.SimpleNamespace(submit=submit)
        def prepare(job,blob,event):
            job.update(status=outcome or "completed",reason="registry unreachable"if outcome=="failed"else"")
            fake.active_jobs.discard(job["job_id"])  # as the real preparation does when it ends
        fake._prepare_dependency_cache_job=prepare
        fake._refresh_record=lambda value=None:host.Broker._refresh_record(fake,value)
        fake._auto_refresh_job=lambda job,blob,event:host.Broker._auto_refresh_job(fake,job,blob,event)
        fake.submitted=submitted
        return fake
    def test_bases_older_than_six_days_are_refreshed_when_the_broker_is_idle(self):
        fake=self.broker(real_cache(6.2))
        identity=host.Broker.dependency_refresh_tick(fake)
        self.assertIsNotNone(identity);(job,)=fake.submitted
        self.assertEqual((job["job_id"],job["dependency_refresh"],job["claim_free"],job["status"]),(identity,True,True,"running"))
        self.assertIn("6.2 days old",job["summary"]);self.assertIn(identity,fake.active_jobs)
    def test_missing_bases_are_prepared(self):
        fake=self.broker(real_cache(1,missing=("loop",)))
        self.assertIsNotNone(host.Broker.dependency_refresh_tick(fake));self.assertIn("missing",fake.submitted[0]["summary"])
    def test_nothing_starts_when_fresh_busy_drained_or_switched_off(self):
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(2))))
        busy={"r":{"status":"queued"}}
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),jobs=busy)))
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),drained=True)))
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),settings={"package_cache_auto_refresh":False})))


class RetryAndTriggerTests(RefreshTickTests):
    def test_a_failing_refresh_is_retried_hourly_and_reported_once_after_three_failures(self):
        cache=real_cache(6.5);fake=self.broker(cache,outcome="failed");lines=[]
        original=host.broker_log;host.broker_log=lines.append
        try:
            self.assertIsNotNone(host.Broker.dependency_refresh_tick(fake))
            self.assertIsNone(host.Broker.dependency_refresh_tick(fake))  # within the retry hour: no storm
            for attempt in range(3):
                record=json.loads((cache.folder/"auto-refresh.json").read_text())
                record["last_attempt_at"]-=3601;(cache.folder/"auto-refresh.json").write_text(json.dumps(record))
                self.assertIsNotNone(host.Broker.dependency_refresh_tick(fake))
        finally:host.broker_log=original
        record=json.loads((cache.folder/"auto-refresh.json").read_text())
        self.assertEqual((record["consecutive_failures"],record["last_outcome"],record["reported"]),(4,"failed",True))
        failures=[line for line in lines if "failed" in line and "times in a row" in line]
        self.assertEqual(len(failures),1);self.assertIn("registry unreachable",failures[0])
        # A success resets the count.
        fake=self.broker(cache,outcome="completed");record["last_attempt_at"]=0;(cache.folder/"auto-refresh.json").write_text(json.dumps(record))
        host.Broker.dependency_refresh_tick(fake)
        self.assertEqual(json.loads((cache.folder/"auto-refresh.json").read_text())["consecutive_failures"],0)
    def test_at_the_end_of_a_release_queued_builds_do_not_stop_it_but_another_preparation_does(self):
        busy={"r":{"status":"queued"},"c":{"status":"running","operation":"check"}}
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),jobs=busy)))
        self.assertIsNotNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),jobs=busy),after_release=True))
        preparing={"p":{"status":"running","claim_free":True}}
        self.assertIsNone(host.Broker.dependency_refresh_tick(self.broker(real_cache(6.5),jobs=preparing),after_release=True))


class RestartTests(unittest.TestCase):
    def test_a_broker_restart_during_a_refresh_ends_it_with_a_plain_reason(self):
        state=Path(tempfile.mkdtemp())/"jobs";state.mkdir()
        # The exact record the tick creates, mid-preparation, written as the broker keeps it on disk.
        fake=RefreshTickTests.broker(self,real_cache(6.5));identity=host.Broker.dependency_refresh_tick(fake)
        receipt=dict(fake.submitted[0],phase="preparing_runtime_base_api")
        (state/(identity+".json")).write_text(json.dumps(receipt))
        broker=host.Broker(state,fixtures.FakeRunner())  # starts, with the receipt on disk
        job=broker.jobs[identity]
        self.assertEqual(job["status"],"cancelled");self.assertIn("not replayed",job["reason"])
        self.assertNotIn(identity,broker.active_jobs);self.assertNotEqual(job.get("phase"),"queued_check")
        self.assertEqual(json.loads((state/(identity+".json")).read_text())["status"],"cancelled")


class MidRefreshTests(unittest.TestCase):
    def test_a_release_checking_its_bases_during_a_refresh_still_finds_the_current_ones(self):
        cache=real_cache(6.5);seen={}
        cache.config["instance"]="development"
        layout={"manifest_digest":"m","config_digest":"c","diff_ids":[],"bytes":1}
        state=json.loads(cache.manifest.read_text())
        for row in state["bases"].values():row.update(layout)
        cache.manifest.write_text(json.dumps(state))
        cache.context=lambda path,recipe:path.write_bytes(b"context")
        class Packager:
            def __enter__(self):return "builder"
            def __exit__(self,*args):return False
        def command(argv,stdin=None,timeout=0):
            destination=Path(next(a for a in argv if a.startswith("type=oci")).split("dest=",1)[1])
            (destination/"blobs/sha256").mkdir(parents=True)
            # The refresh is under way: a release reads its bases now.
            seen.setdefault("mid",cache.ready(b""))
            return "built\n"
        cache.runner=types.SimpleNamespace(job_context=types.SimpleNamespace(),command=command,executor=types.SimpleNamespace(packager=lambda job,role:Packager()))
        cache.broker=types.SimpleNamespace(_phase=lambda job,phase:None,_resource_progress=lambda job:None)
        original=packaging.verify_layout;packaging.verify_layout=lambda *a,**k:layout
        try:
            before=json.loads(cache.manifest.read_text())["generation"]
            cache._prewarm({"job_id":"refresh"},b"",refresh=True)
            after=json.loads(cache.manifest.read_text())["generation"]
            self.assertIn("api",seen["mid"])  # the current generation's bases, mid-refresh
            self.assertEqual(after,before+1)  # switched once every base was ready
            self.assertLess(cache.runtime_age(b""),60)
        finally:packaging.verify_layout=original


class ReleaseRefreshTests(unittest.TestCase):
    def preflight(self,cache,scheduler=None):
        runner=types.SimpleNamespace(compiler_runtime=lambda job:{"image":"sha256:"+"1"*64},package_cache=cache,resource_progress=lambda job:None,
            retain_image=lambda reference,job_id:None,command=lambda argv,timeout=15:"sha256:"+"2"*64,
            execution_entries=lambda blob:{"v3/Dockerfile":(0o644,DOCKERFILE.encode())})
        worker=executor.Executor(runner,None,{"state_root":"/nonexistent","scheduler":scheduler or {}})
        job={"job_id":str(uuid.uuid4())}
        return worker,job
    def test_a_release_that_meets_expired_bases_refreshes_and_continues(self):
        cache=real_cache(8)
        refreshed=[]
        def prewarm(job,blob,refresh=False):
            refreshed.append(refresh)
            state=json.loads(cache.manifest.read_text())
            for row in state["bases"].values():row["created_at"]=time.time()
            cache.manifest.write_text(json.dumps(state))
        cache.prewarm=prewarm;cache.verify_consumption=Mock(return_value="consumed\n")
        layout={"manifest_digest":"m","config_digest":"c","diff_ids":[],"bytes":1}
        original=packaging.verify_layout;packaging.verify_layout=lambda *a,**k:layout
        try:
            state=json.loads(cache.manifest.read_text())
            for row in state["bases"].values():row.update(layout)
            cache.manifest.write_text(json.dumps(state))
            worker,job=self.preflight(cache)
            worker.preflight_packaging(job,b"")
        finally:packaging.verify_layout=original
        self.assertEqual(refreshed,[True]);cache.verify_consumption.assert_called_once()
        self.assertEqual(job["dependency_auto_refresh"]["reason"],"expired");self.assertIn("seconds",job["dependency_auto_refresh"])
        self.assertIn("api",job["dependency_bases"])
    def test_a_release_that_meets_a_running_refresh_waits_for_it_instead_of_refreshing_again(self):
        cache=real_cache(8);cache.preparation_guard=threading.Lock()
        layout={"manifest_digest":"m","config_digest":"c","diff_ids":[],"bytes":1}
        state=json.loads(cache.manifest.read_text())
        for row in state["bases"].values():row.update(layout)
        cache.manifest.write_text(json.dumps(state))
        cache.prewarm=Mock();cache.verify_consumption=Mock()
        cache.preparation_guard.acquire()
        def finish_running_refresh():
            time.sleep(0.3);state=json.loads(cache.manifest.read_text())
            for row in state["bases"].values():row["created_at"]=time.time()
            cache.manifest.write_text(json.dumps(state));cache.preparation_guard.release()
        threading.Thread(target=finish_running_refresh,daemon=True).start()
        original=packaging.verify_layout;packaging.verify_layout=lambda *a,**k:layout
        try:
            worker,job=self.preflight(cache);worker.preflight_packaging(job,b"")
        finally:packaging.verify_layout=original
        cache.prewarm.assert_not_called();self.assertTrue(job["dependency_auto_refresh"]["waited_for_running_refresh"])
    def test_switched_off_or_another_cache_problem_still_stops_the_release(self):
        cache=real_cache(8);cache.prewarm=Mock()
        worker,job=self.preflight(cache,{"package_cache_auto_refresh":False})
        with self.assertRaisesRegex(ValueError,"run build_work prepare_dependency_cache"):worker.preflight_packaging(job,b"")
        cache.prewarm.assert_not_called()
        cache=real_cache(1,missing=("api",));cache.prewarm=Mock()
        worker,job=self.preflight(cache)
        with self.assertRaisesRegex(ValueError,"run build_work prepare_dependency_cache"):worker.preflight_packaging(job,b"")
        cache.prewarm.assert_not_called()


if __name__=="__main__":unittest.main()


class ClaimWaitTests(unittest.TestCase):
    """A release's packaging never fails because the broker's own dependency refresh holds the BuildKit lock."""
    def cache_with_lock_held(self,jobs):
        cache=real_cache(1);cache.CLAIM_WAIT_SECONDS=0.2;cache.volume="webagent-test-volume";waits=[]
        def command(argv,timeout=0,private_raw=False):
            if argv[:3]==["docker","volume","inspect"]:
                return json.dumps([{"Labels":{"webagent.cache.kind":"packaging-v1","webagent.cache.instance":"development"}}])
            return ""
        cache.runner=types.SimpleNamespace(job_context=types.SimpleNamespace(),command=command)
        cache.broker=types.SimpleNamespace(jobs=jobs,_lease=lambda job:None,_resource_progress=lambda job:waits.append(dict(job.get("resource_waiting")or{})))
        import fcntl,os
        held=os.open(cache.folder/"buildkit.lock",os.O_RDWR|os.O_CREAT,0o600);fcntl.flock(held,fcntl.LOCK_EX)
        def release_later():time.sleep(0.8);fcntl.flock(held,fcntl.LOCK_UN);os.close(held)
        threading.Thread(target=release_later,daemon=True).start()
        return cache,waits
    def test_a_release_waits_past_its_own_limit_while_a_refresh_holds_the_lock(self):
        refresh={"job_id":"refresh","claim_free":True,"status":"running","phase":"preparing_runtime_base_api","lease_until":time.time()+30}
        cache,waits=self.cache_with_lock_held({"refresh":refresh})
        job={"job_id":"release"}
        with cache.claim(job)as volume:self.assertEqual(volume,"webagent-test-volume")
        self.assertEqual(waits[0]["reason"],"dependency_refresh_running");self.assertEqual(waits[0]["owners"][0]["job_id"],"refresh")
        self.assertNotIn("resource_waiting",job)  # cleared once it got the lock
    def test_without_a_refresh_the_wait_keeps_its_limit(self):
        cache,waits=self.cache_with_lock_held({})
        with self.assertRaisesRegex(ValueError,"Persistent package cache busy"):
            with cache.claim({"job_id":"release"}):pass
        self.assertEqual(waits[0]["reason"],"package_cache_busy")


class TasklessJobViewTests(unittest.TestCase):
    """The automatic refresh has no task: the Builds page, status, progress and the monitor read it without error."""
    def test_every_reader_handles_the_automatic_refresh(self):
        import test_admin_build
        fixture=test_admin_build.BuildTests("test_dashboard_is_admin_scoped_and_reports_confirmed_milestones");fixture.setUp()
        self.addCleanup(fixture.tearDown) if hasattr(fixture,"tearDown") else None
        fake=RefreshTickTests.broker(self,real_cache(6.5));host.Broker.dependency_refresh_tick(fake)
        job=dict(fake.submitted[0]);broker=fixture.broker
        broker.jobs[job["job_id"]]=job;broker.active_jobs.add(job["job_id"])
        admin={"user_id":"admin","administrator":True,"session_id":"00000000-0000-0000-0000-000000000000","lease_until":time.time()+30,"access_fingerprint":"a"*64}
        broker._dashboard_cache=None
        view=fixture.call("v3_build_dashboard",trusted=admin,workspace=admin["session_id"])
        (row,)=[j for j in view["jobs"]if j["job_id"]==job["job_id"]]
        self.assertEqual((row["status"],row["operation"]),("running","check"))
        self.assertIn("Automatic refresh of runtime dependency bases",json.dumps(row))
        fixture.call("v3_build_status")  # the operator's status: not its job, so not listed, and no error
        progress=fixture.call("v3_build_progress",{"job_id":job["job_id"]},trusted=admin,workspace=admin["session_id"])
        self.assertEqual(progress.get("status"),"running")
        spec=importlib.util.spec_from_file_location("refresh_buildctl",ROOT/"build-service/buildctl.py")
        buildctl=importlib.util.module_from_spec(spec);spec.loader.exec_module(buildctl)
        # The monitor's listing (what each wake prints): its status line and stage table for this job.
        listing=buildctl.status_line(progress)+"\n"+buildctl.stage_table(progress)
        self.assertIn("running",listing.lower())
        print("Builds page row for the automatic refresh:",json.dumps({k:row.get(k)for k in("status","phase","operation","summary","task_id","session_name")}))
