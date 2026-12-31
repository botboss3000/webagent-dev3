"""12-21: after group E's broker install a queued release waited 27 min, far past the 300 s release grace: holds that end
by a clock were only looked at again when a request or a finished job ran the queue. Now each such hold schedules a
wake at its end, the broker's 60 s tick runs the queue too, the owner gets reminder notes, the Builds page shows the
uncommitted install, and an install nothing releases is reverted after 60 min (was 3 h)."""
import importlib.util,json,shutil,tempfile,threading,time,types,unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures

host=fixtures.host
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("install_wake_lifecycle",ROOT/"build-service/lifecycle.py")
lifecycle=importlib.util.module_from_spec(spec);spec.loader.exec_module(lifecycle)


def scheduler(**values):
    return {"scheduler":{**host.CONFIG.get("scheduler",{}),**values}}


def bind(fake,*names):
    for name in names:setattr(fake,name,types.MethodType(getattr(host.Broker,name),fake))
    return fake


class Queue:
    """A broker with the real hold, wake and waiting code and a queue pass that starts what nothing holds."""
    def __init__(self,owners=(),maintenance=None):
        self.folder=Path(tempfile.mkdtemp())
        self.fake=types.SimpleNamespace(lock=threading.RLock(),jobs={},work={},stopping=False,state=self.folder,
                                        maintenance_file=self.folder/"maintenance.json")
        if maintenance is not None:self.fake.maintenance_file.write_text(json.dumps(maintenance))
        self.fake._install_owner_times=lambda:owners
        self.fake._save=lambda job:None
        self.passes=[];self.started=threading.Event()
        self.fake._start_next=self.start_next
        bind(self.fake,"_maintenance","_install_hold","_release_held","_wake_queue_at","queue_tick","_waiting")
    def start_next(self):
        self.passes.append(time.time())
        with self.fake.lock:
            for job in self.fake.jobs.values():
                if job["status"]!="queued":continue
                reason=self.fake._release_held(job)
                if reason:self.fake._waiting(job,reason)
                else:job.update(status="running",started_at=time.time());self.started.set()
    def close(self):
        timer=self.fake.__dict__.get("_queue_wake")
        if timer is not None:timer.cancel()
        shutil.rmtree(self.folder,ignore_errors=True)


class QueueWakeTests(unittest.TestCase):
    def test_a_release_starts_when_the_install_grace_ends_without_a_request(self):
        """Install lands, its owner never finishes: at grace + 1 s the other task's queued release starts by itself."""
        grace=0.5;installed=time.time()
        queue=Queue(owners=(("owner-task",installed),));self.addCleanup(queue.close)
        queue.fake.jobs["j"]={"job_id":"j","task_id":"page-task","operation":"ui_deploy","status":"queued"}
        with patch.dict(host.CONFIG,scheduler(install_release_grace_seconds=grace)):
            queue.start_next()  # the request that queued it
            job=queue.fake.jobs["j"]
            self.assertEqual(job["status"],"queued")
            self.assertIn("waits until",job["waiting_reason"]);self.assertIn("owner-task",job["waiting_reason"])
            self.assertGreaterEqual(job["waiting_checked_at"],installed)
            self.assertTrue(queue.started.wait(5),"nothing ran the queue when the grace ended")
        self.assertEqual(len(queue.passes),2)  # the request, then the timer: no second request
        self.assertGreaterEqual(job["started_at"],installed+grace+1.0)
        self.assertLess(job["started_at"],installed+grace+3.0)

    def test_the_reason_is_stable_while_the_hold_is_and_each_pass_is_stamped(self):
        queue=Queue(owners=(("owner-task",time.time()),));self.addCleanup(queue.close)
        job={"job_id":"j","task_id":"page-task","operation":"ui_deploy","status":"queued"};queue.fake.jobs["j"]=job
        saves=[];queue.fake._save=saves.append
        with patch.dict(host.CONFIG,scheduler(install_release_grace_seconds=300)):
            queue.start_next();first=job["waiting_checked_at"];time.sleep(0.01);queue.start_next()
        self.assertEqual(len(saves),1)  # saved (and logged) only when the text changed
        self.assertGreater(job["waiting_checked_at"],first)
        self.assertEqual(job["waiting_since"],first)

    def test_a_held_install_wakes_the_queue_when_its_hold_lapses(self):
        since=time.time()-60
        queue=Queue(maintenance={"drained":False,"held":True,"task_id":"x","since":since});self.addCleanup(queue.close)
        with patch.dict(host.CONFIG,scheduler(park_after_minutes=15)):
            self.assertEqual(queue.fake._install_hold(),"x")
        self.assertEqual(queue.fake._queue_wake_at,since+15*60+300)

    def test_one_timer_keeps_the_earliest_deadline(self):
        queue=Queue();self.addCleanup(queue.close);now=time.time()
        queue.fake._wake_queue_at(now+100);queue.fake._wake_queue_at(now+50);queue.fake._wake_queue_at(now+200)
        self.assertEqual(queue.fake._queue_wake_at,now+50);self.assertTrue(queue.fake._queue_wake.is_alive())

    def test_the_tick_runs_the_queue_only_while_something_waits(self):
        queue=Queue();self.addCleanup(queue.close)
        self.assertFalse(queue.fake.queue_tick());self.assertEqual(queue.passes,[])
        queue.fake.jobs["j"]={"job_id":"j","task_id":"t","operation":"ui_deploy","status":"queued"}
        self.assertTrue(queue.fake.queue_tick());self.assertEqual(len(queue.passes),1)
        queue.fake.stopping=True;self.assertFalse(queue.fake.queue_tick())
        queue.fake.stopping=False;queue.fake._start_next=lambda:1/0
        with patch.object(host,"broker_log"):self.assertFalse(queue.fake.queue_tick())

    def test_the_broker_minute_tick_runs_the_queue(self):
        source=(ROOT/"build-service/host.py").read_text()
        self.assertIn('call_labelled, "queue_tick", broker.queue_tick',source)


def watcher(owners,state,jobs=None,work=None):
    notes=[]
    fake=types.SimpleNamespace(lock=threading.RLock(),state=state,jobs=jobs or {},work=work or {},
                               scheduler=types.SimpleNamespace(board=types.SimpleNamespace(call=notes.append)),
                               _lifecycle=lambda:lifecycle,_install_owner_times=lambda:owners,event_owner=host.Broker.event_owner)
    return bind(fake,"_uncommitted_installs","_install_reminders","_install_incidents"),notes


class ReminderTests(unittest.TestCase):
    def setUp(self):
        self.state=Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree,self.state);(self.state/"coordination").mkdir()
        config=patch.dict(host.CONFIG,{**scheduler(install_release_grace_seconds=300),"service_dir":"/releases/r1abcdef99"})
        config.start();self.addCleanup(config.stop)

    def test_the_owner_is_reminded_at_grace_end_and_at_15_minutes_once_each(self):
        at=1000.0;fake,notes=watcher((("owner-task",at),),self.state)
        self.assertEqual(fake._install_reminders(at+299),[])
        self.assertEqual(fake._install_reminders(at+301),["owner-task"])
        self.assertEqual(notes[0]["to_task"],"owner-task")
        self.assertIn("your broker install r1abcdef is live and uncommitted for 5 min; finish owner-task",notes[0]["text"])
        self.assertIn("reverted automatically 60 min after",notes[0]["text"])
        self.assertEqual(fake._install_reminders(at+500),[])
        self.assertEqual(fake._install_reminders(at+901),["owner-task"]);self.assertIn("for 15 min",notes[1]["text"])
        # Every top-level JSON file is read as a job receipt at startup.
        self.assertEqual(list(self.state.glob("*.json")),[])
        # A restarted broker keeps what it sent.
        again,more=watcher((("owner-task",at),),self.state)
        self.assertEqual(again._install_reminders(at+1200),[]);self.assertEqual(more,[])

    def test_a_late_start_sends_only_the_latest_age(self):
        at=1000.0;fake,notes=watcher((("owner-task",at),),self.state)
        self.assertEqual(fake._install_reminders(at+1000),["owner-task"]);self.assertEqual(len(notes),1)
        self.assertEqual(fake._install_reminders(at+1100),[])

    def test_no_reminder_while_the_owners_release_runs(self):
        at=1000.0;jobs={"r":{"task_id":"owner-task","operation":"host_service_deploy","status":"running"}}
        fake,notes=watcher((("owner-task",at),),self.state,jobs=jobs)
        self.assertEqual(fake._install_reminders(at+400),[]);self.assertEqual(notes,[])
        jobs["r"]["status"]="parked"  # it failed: the next pass reminds
        self.assertEqual(fake._install_reminders(at+460),["owner-task"])

    def test_no_reminder_while_the_release_is_ordered(self):
        at=1000.0;work={"k":{"task_id":"owner-task","install_release":{"state":"pending"}}}
        fake,notes=watcher((("owner-task",at),),self.state,work=work)
        self.assertEqual(fake._install_reminders(at+400),[]);self.assertEqual(notes,[])
        del work["k"]["install_release"]  # the order ended without a release
        self.assertEqual(fake._install_reminders(at+460),["owner-task"])

    def test_the_builds_page_shows_the_uncommitted_install_and_its_age(self):
        at=1000.0;work={"k":{"task_id":"owner-task","summary":"x [origin=claude-code; session=Group E]"}}
        fake,_=watcher((("owner-task",at),),self.state,work=work)
        self.assertEqual(fake._install_incidents(at+200),{})
        found=list(fake._install_incidents(at+720).values())
        self.assertEqual(len(found),1);incident=found[0]
        self.assertEqual((incident["rule"],incident["task"],incident["session_name"],incident["since"]),
                         ("install_uncommitted","owner-task","Group E",at))
        self.assertIn("live and uncommitted for 12 min",incident["summary"])
        self.assertEqual((incident["detail"]["age_seconds"],incident["detail"]["limit_seconds"]),(720,3600))
        self.assertEqual(found[0]["key"],list(fake._install_incidents(at+780))[0])  # one incident, its age updated


class UnreleasedLimitTests(unittest.TestCase):
    def test_the_default_is_60_minutes_and_the_old_frozen_default_reads_as_it(self):
        reviewed=json.loads((ROOT/"build-service/scheduler-defaults.json").read_text())
        self.assertEqual(reviewed["install_safety"]["unreleased_limit_seconds"],3600)
        self.assertEqual(lifecycle.install_safety({})["unreleased_limit_seconds"],3600)
        self.assertEqual(lifecycle.install_safety({"install_safety":{"unreleased_limit_seconds":10800}})["unreleased_limit_seconds"],3600)
        self.assertEqual(lifecycle.install_safety({"install_safety":{"unreleased_limit_seconds":7200}})["unreleased_limit_seconds"],7200)

    def test_an_install_writes_the_new_default_over_the_old(self):
        value={"instance":"development","scheduler":{"park_after_minutes":15,"install_safety":{"unreleased_limit_seconds":10800,"rollback_min_tasks":2}}}
        written=lifecycle.superseded_written(value)
        self.assertEqual(written["scheduler"]["install_safety"],{"unreleased_limit_seconds":3600,"rollback_min_tasks":2})
        self.assertEqual(written["scheduler"]["park_after_minutes"],15)
        self.assertEqual(value["scheduler"]["install_safety"]["unreleased_limit_seconds"],10800)  # the input is left alone
        chosen={"scheduler":{"install_safety":{"unreleased_limit_seconds":7200}}}
        self.assertIs(lifecycle.superseded_written(chosen),chosen)
        self.assertEqual(lifecycle.superseded_written({"scheduler":{}}),{"scheduler":{}})

    def test_at_the_limit_the_owner_is_told_and_the_install_reverts(self):
        root=Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree,root)
        (root/"coordination").mkdir();install_root=root/"install";install_root.mkdir()
        for age,asked in ((3599,False),(3601,True)):
            installed=time.time()-age
            (install_root/"install-lineage.json").write_text(json.dumps([{"release":"r1","tree":"tx","at":installed}]))
            (root/lifecycle.ROLLBACK_REQUEST).unlink(missing_ok=True);(root/"install-reminders.json").unlink(missing_ok=True)
            fake,notes=watcher((),root,work={"tx":{"task_id":"task-x","status":"open"}})
            bind(fake,"_install_tasks","_install_owner_times")
            with patch.dict(host.CONFIG,{"install_root":str(install_root),"service_dir":"/releases/r1",
                                         **scheduler(install_release_grace_seconds=300)}):
                host.Broker._install_watch(fake)
            self.assertEqual((root/lifecycle.ROLLBACK_REQUEST).exists(),asked)
            reverted=[n for n in notes if "being reverted" in n["text"]]
            reminded=[n for n in notes if "live and uncommitted for" in n["text"]]
            self.assertEqual([n["to_task"] for n in reminded],["task-x"])  # the 15 min reminder, once
            self.assertEqual([n["to_task"] for n in reverted],["task-x"] if asked else [])
            if asked:
                request=json.loads((root/lifecycle.ROLLBACK_REQUEST).read_text())
                self.assertEqual((request["task"],request["kind"]),("task-x","own_release"))
                self.assertIn("within 60 min",request["why"])


if __name__=="__main__":unittest.main()
