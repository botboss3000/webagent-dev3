"""12-21: an install found no gap while checks started non-stop (page-tests-faster waited 27 min), and a page release
queued during group C's install published before group C's own release, which then failed. Now a pending install holds
new starts, and while a broker install is live and uncommitted other tasks' releases wait for its release."""
import json,tempfile,threading,time,types,unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures

host=fixtures.host


def broker(state=None,jobs=None,owners=()):
    folder=Path(tempfile.mkdtemp())
    fake=types.SimpleNamespace(_stopped_check_held=lambda job:None,maintenance_file=folder/"maintenance.json",jobs=jobs or {},work={})
    if state is not None:fake.maintenance_file.write_text(json.dumps(state))
    fake._maintenance=lambda:host.Broker._maintenance(fake)
    fake._install_hold=lambda:host.Broker._install_hold(fake)
    fake._install_owner_times=lambda:owners
    fake._install_wait_fits=lambda job:host.Broker._install_wait_fits(fake,job);fake._start_order=host.Broker._start_order
    fake.wakes=[];fake._wake_queue_at=fake.wakes.append
    fake._queue_pause=lambda task=None:host.Broker._queue_pause(fake,task)
    return fake


class QueuePauseTests(unittest.TestCase):
    """12-30: an install's resume ended an operator's pause (maintenance drain) with the next change still to install."""
    def test_a_pause_holds_checks_until_its_time_except_for_named_tasks(self):
        until=time.time()+600
        fake=broker({"drained":False,"task_id":None,"pause":{"until":until,"allow_tasks":["mine"],"session":"Speed"}})
        self.assertIn("paused until",host.Broker._check_held(fake,{"task_id":"other"}))
        self.assertIn("Speed",host.Broker._check_held(fake,{"task_id":None}))
        self.assertIsNone(host.Broker._check_held(fake,{"task_id":"mine"}))
        self.assertEqual(set(fake.wakes),{until})  # the queue looks again by itself when it ends
        fake=broker({"drained":False,"task_id":None,"pause":{"until":time.time()-1,"allow_tasks":[],"session":None}})
        self.assertIsNone(host.Broker._check_held(fake,{"task_id":"other"}))
    def test_the_pause_request_is_bounded_and_defaults_to_the_live_setting(self):
        new=lambda **args:host.Broker._new_queue_pause(args,{"session_name":"Speed"})
        with patch.dict(host.CONFIG,{"scheduler":{"queue_pause_minutes":30}}):
            self.assertAlmostEqual(new()["until"],time.time()+1800,delta=5)
        self.assertAlmostEqual(new(minutes=5)["until"],time.time()+300,delta=5)
        self.assertEqual(new(minutes=5,allow_tasks=["a"])["allow_tasks"],["a"])
        for bad in ({"minutes":0},{"minutes":1441},{"minutes":True},{"minutes":5,"allow_tasks":"a"},{"minutes":5,"allow_tasks":[""]}):
            with self.assertRaises(ValueError):new(**bad)


class InstallHoldTests(unittest.TestCase):
    def test_a_hold_names_its_task_and_lapses(self):
        self.assertIsNone(host.Broker._install_hold(broker()))
        self.assertEqual(host.Broker._install_hold(broker({"drained":False,"held":True,"task_id":"group-c-install","since":time.time()})),"group-c-install")
        self.assertIsNone(host.Broker._install_hold(broker({"drained":False,"held":True,"task_id":"x","since":time.time()-3600})))
        self.assertIsNone(host.Broker._install_hold(broker({"drained":True,"held":True,"task_id":"x","since":time.time()})))  # a drain rules instead
    def test_an_install_drain_holds_other_tasks_new_checks_until_it_ends(self):
        """12-22: checks started during an install's drain kept pushing the install back."""
        check=lambda task:host.Broker._check_held(fake,{"job_id":"c","task_id":task,"operation":"check"})
        fake=broker({"drained":True,"task_id":"installing","since":time.time()})
        self.assertIn("held by the broker install of task installing",check("other-task"))
        self.assertIsNone(check("installing"))  # the installing task's own checks still run
        # An operator's drain naming no task holds no checks, as before.
        fake=broker({"drained":True,"task_id":None})
        self.assertIsNone(check("other-task"))
        # Every install end (success, failure, timeout) resumes: the held check may start then.
        fake=broker({"drained":False,"task_id":None})
        self.assertIsNone(check("other-task"))
        # The pending hold before the drain still holds them.
        fake=broker({"drained":False,"held":True,"task_id":"installing","since":time.time()})
        self.assertIn("broker install pending",check("other-task"))
    def test_a_held_install_holds_other_releases_but_not_its_own(self):
        fake=broker({"drained":False,"held":True,"task_id":"owner-task","since":time.time()})
        self.assertIn("broker install pending",host.Broker._release_held(fake,{"job_id":"j","task_id":"other-task"}))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"j","task_id":"owner-task"}))
    def test_a_live_uncommitted_install_releases_first(self):
        now=time.time()
        # Within the grace after the install: other releases wait for its owner to finish.
        fake=broker(owners=(("owner-task",now-60),))
        self.assertIn("owner-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task","operation":"ui_deploy"}))
        self.assertEqual(fake.wakes,[now-60+300])  # the grace ends by the clock: the queue looks again then (12-21)
        # Past the grace with no release of the owner queued: others run (the unreleased limit still reverts it later).
        fake=broker(owners=(("owner-task",now-3600),))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        # The owner's release (any kind, plugin_deploy too) queued or running: others wait for it.
        fake=broker(jobs={"r":{"task_id":"owner-task","operation":"plugin_deploy","status":"queued"}},owners=(("owner-task",now-3600),))
        self.assertIn("owner-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"r","task_id":"owner-task"}))
    def test_stacked_install_owners_release_oldest_first_and_never_wait_for_each_other(self):
        """12-23: two installs, both releases queued: each waited for the other and the whole queue stopped."""
        now=time.time()
        jobs={k:{"job_id":k,"task_id":k+"-task","operation":"host_service_deploy","status":"queued"}for k in("old","new")}
        fake=broker(jobs=jobs,owners=(("old-task",now-900),("new-task",now-60)))
        self.assertIsNone(host.Broker._release_held(fake,jobs["old"]))
        self.assertIn("old-task",host.Broker._release_held(fake,jobs["new"]))
        self.assertIn("old-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        del jobs["old"]
        self.assertIsNone(host.Broker._release_held(fake,jobs["new"]))
    def test_the_install_owners_release_of_any_kind_goes_first(self):
        first={"owner-task"}
        older={"operation":"ui_deploy","task_id":"page-task","created_at":1}
        owner={"operation":"plugin_deploy","task_id":"owner-task","created_at":2}
        self.assertLess(host.Broker._start_order(owner,first),host.Broker._start_order(older,first))


class QuickReleaseTests(unittest.TestCase):
    """12-24: a pending install kept every release waiting while it waited for long checks; one short page or plugin
    release may run beside them."""
    def setUp(self):
        self.now=time.time();self.jobs={}
        def past(count,seconds,**kind):
            for _ in range(count):
                n=str(len(self.jobs));self.jobs[n]={"job_id":n,"status":"completed","started_at":100.,"finished_at":100.+seconds,**kind}
        past(6,300,operation="plugin_deploy");past(4,60,operation="ui_deploy");past(6,900,operation="build_deploy")
        past(6,1200,operation="check",check_task="test");past(6,60,operation="check",check_task="fmt")
        self.add("long",status="running",operation="check",check_task="test",started_at=self.now-600)
        self.fake=broker({"drained":False,"held":True,"task_id":"installing","since":self.now-10},self.jobs)
    def add(self,name,status="queued",operation="plugin_deploy",**more):
        self.jobs[name]={"job_id":name,"task_id":name+"-task","isolated":True,"status":status,"operation":operation,
                         "created_at":len(self.jobs),**more};return self.jobs[name]
    def held(self,job):return host.Broker._release_held(self.fake,job)
    def test_one_short_release_starts_beside_the_wait(self):
        first,second=self.add("first"),self.add("second")
        self.assertIsNone(self.held(first));self.assertIn("broker install pending",self.held(second))
        fits=self.fake._install_wait_fits(first);self.assertEqual((fits["usual_seconds"],fits["install"]),(300,"installing"))
        self.assertAlmostEqual(fits["wait_left_seconds"],600,delta=2)
        # Started, and then ended: the install lets no second one start, whatever became of the first.
        for status in("running","failed"):
            first.update(status=status,started_at=self.now,install_wait_start=fits)
            self.assertIn("broker install pending",self.held(second))
        # The next install lets one start again.
        self.fake.maintenance_file.write_text(json.dumps({"drained":False,"held":True,"task_id":"installing","since":self.now-5}))
        self.assertIsNone(self.held(second))
    def test_a_release_that_could_lengthen_the_wait_stays_held(self):
        job=self.add("first");self.jobs["long"]["started_at"]=self.now-950  # 250 s usually left, the release needs 300
        self.assertIn("broker install pending",self.held(job))
        self.jobs["long"]["started_at"]=self.now-3600  # already past its usual time: unknown when it ends
        self.assertIn("broker install pending",self.held(job))
        self.jobs["long"].update(started_at=self.now,check_task="fmt")
        self.assertIn("broker install pending",self.held(job))
        del self.jobs["long"];self.assertIn("broker install pending",self.held(job))
    def test_the_installs_own_limit_counts(self):
        self.fake.maintenance_file.write_text(json.dumps({"drained":False,"held":True,"task_id":"installing","since":self.now-700}))
        self.assertIn("broker install pending",self.held(self.add("first")))  # 200 s until it drains
    def test_only_a_page_or_plugin_release_of_known_length_and_never_out_of_order(self):
        build=self.add("build",operation="build_deploy",queue_key=0);self.assertIn("broker install pending",self.held(build))
        page=self.add("page",operation="ui_deploy");self.assertIn("broker install pending",self.held(page))  # four finished: unknown
        self.assertIn("broker install pending",self.held(self.add("plugin")))  # behind the page release
        del self.jobs["page"],self.jobs["build"]
        self.assertIsNone(self.held(self.jobs["plugin"]))
    def test_never_beside_an_install_that_is_not_released_yet(self):
        job=self.add("first");self.fake._install_owner_times=lambda:(("other-install",self.now-3600),)
        self.assertIn("broker install pending",self.held(job))


class QuickReleaseStartTests(unittest.TestCase):
    """Through the real start path: two queued page releases, a long check running, an install waiting for its gap."""
    def scene(self,paths=("README.md","src/peer.rs"),drift=False):
        f=self.f=fixtures.BuildTests("test_dashboard_is_admin_scoped_and_reports_confirmed_milestones");f.setUp();self.addCleanup(f.doCleanups)
        def end():
            f.broker.shutdown()
            for left in range(50,-1,-1):  # a job's thread may still write its last records into the folder
                try:f.temp.cleanup();return
                except OSError:
                    if not left:raise
                    time.sleep(.1)
        self.addCleanup(end);b=self.b=f.broker;b.active="held";jobs=[]
        for n,path in enumerate(paths):
            task=f.call("v3_build_work",dict(action="begin",task_id="quick-task-%d"%n,summary="quick",mode="isolated"))
            target=Path(task["workspace_path"],path);target.parent.mkdir(parents=True,exist_ok=True);target.write_text("changed %d"%n)
            digest=f.call("v3_build_work",dict(action="status",task_id="quick-task-%d"%n))["own"][0]["workspace_inputs_sha256"]
            jobs.append(b.jobs[f.call("v3_build_work",dict(action="finish",task_id="quick-task-%d"%n,expected_inputs_sha256=digest))["job_id"]])
        now=time.time()
        for job in jobs:job["operation"]="plugin_deploy"
        for n in range(6):
            for operation,seconds in(("plugin_deploy",60),("check",3000)):
                key="%s-%d"%(operation,n);b.jobs[key]={"job_id":key,"operation":operation,"status":"completed","created_at":1,"started_at":100.,"finished_at":100.+seconds}
        b.jobs["long"]={"job_id":"long","operation":"check","status":"running","created_at":1,"started_at":now}
        b.maintenance_file.write_text(json.dumps({"drained":False,"held":True,"task_id":"installer","since":now}))
        def paused(job,*_args,**_more):job.update(status="needs_decision");b._save(job);return False
        with patch.object(b,"_sync_job",paused)if drift else patch.object(b,"stopping",False):self.pass_()
        return jobs
    def pass_(self):
        self.b.active=None;self.b._start_next()
        end=time.time()+5
        while self.b.active and time.time()<end:time.sleep(.01)
    def test_only_one_starts_and_its_saved_record_says_so(self):
        first,second=self.scene();self.pass_()
        self.assertNotEqual("queued",first["status"]);self.assertEqual("queued",second["status"])
        self.assertIn("broker install pending",second["waiting_reason"])
        saved=json.loads((Path(self.b.state)/(first["job_id"]+".json")).read_text())
        self.assertEqual(("installer",60),(saved["install_wait_start"]["install"],saved["install_wait_start"]["usual_seconds"]))
    def test_one_that_stops_for_a_decision_counts(self):
        first,second=self.scene(drift=True);self.pass_()
        self.assertEqual("needs_decision",first["status"]);self.assertIn("install_wait_start",first);self.assertEqual("queued",second["status"])
    def test_one_with_broker_test_files_waits(self):
        first,second=self.scene(paths=("tests/test_new.py","README.md"));self.pass_()
        self.assertEqual(["queued"]*2,[first["status"],second["status"]]);self.assertNotIn("install_wait_start",first)
        self.assertIn("broker install pending",first["waiting_reason"])
        # Its files are not read again at every queue pass; the next install looks at it afresh.
        with patch.object(host.release,"candidate",side_effect=AssertionError("prepared again"))as prepared:
            self.pass_();self.pass_();prepared.assert_not_called()
        now=time.time();self.b.maintenance_file.write_text(json.dumps({"drained":False,"held":True,"task_id":"installer","since":now}))
        self.assertIsNotNone(self.b._install_wait_fits(first))
    def test_one_resumed_after_a_decision_waits_and_keeps_its_candidate(self):
        first,second=self.scene(paths=("tests/test_new.py","README.md"));del first["install_wait_refused"];first["sync_resume"]=True
        self.pass_();self.assertEqual("queued",first["status"]);self.assertTrue(first["sync_resume"])
        # The install began while this very pass had it in hand.
        (Path(self.b.state)/first["job_id"]/"admitted_base.tar").write_bytes((Path(self.b.state)/first["job_id"]/"base.tar").read_bytes())
        (Path(self.b.state)/first["job_id"]/"candidate.tar").write_bytes((Path(self.b.state)/first["job_id"]/"task.tar").read_bytes())
        with patch.object(self.b,"_release_held",lambda job,owners=None:None if job is first else"held"):self.pass_()
        self.assertEqual("queued",first["status"]);self.assertTrue(first["sync_resume"])


class MaintenanceHoldTests(unittest.TestCase):
    def test_hold_and_resume_through_the_broker(self):
        fixture=fixtures.BuildTests("test_dashboard_is_admin_scoped_and_reports_confirmed_milestones");fixture.setUp()
        operator={**fixture.trusted,"local_caller":True}
        held=fixture.call("build_service_maintenance",{"action":"hold","task_id":"owner-task"},trusted=operator)
        self.assertEqual((held["drained"],held.get("held"),held["task_id"]),(False,True,"owner-task"))
        self.assertEqual(fixture.broker._install_hold(),"owner-task")
        resumed=fixture.call("build_service_maintenance",{"action":"resume","task_id":"owner-task"},trusted=operator)
        self.assertFalse(resumed.get("held"));self.assertIsNone(fixture.broker._install_hold())


if __name__=="__main__":unittest.main()
