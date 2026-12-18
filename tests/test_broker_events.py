"""Broker steward event log: storage, job transitions, the root spool, and the board and claim writers."""
import importlib.util,json,os,tempfile,types,unittest,unittest.mock
from pathlib import Path
SERVICE=Path(__file__).parents[1]/"build-service"
def load(name):
    spec=importlib.util.spec_from_file_location("events_test_"+name,SERVICE/(name+".py"))
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
ownership=load("ownership")
scheduler=load("scheduler")

class EventLogTests(unittest.TestCase):
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup)
        self.now=[1000.0]
        self.log=ownership.EventLog(Path(self.dir.name)/"events.sqlite",clock=lambda:self.now[0])
    def test_reads_newest_first_with_filters_and_pages(self):
        first=self.log.record("job_created",task="t1",session_name="Chat",session_id="s1",job="j1",detail={"operation":"build_deploy"})
        self.now[0]=1001;self.log.record("claim_waited",task="t2",detail={"holders":[{"task_id":"t1"}]})
        self.now[0]=1002;self.log.record("job_terminal",task="t1",job="j1",detail={"status":"completed"})
        page=self.log.read(limit=2)
        self.assertEqual([e["kind"]for e in page["events"]],["job_terminal","claim_waited"])
        self.assertEqual((page["has_more"],page["next_offset"],page["retention_days"]),(True,2,30))
        rest=self.log.read(limit=2,offset=2)
        self.assertEqual((rest["events"][0]["id"],rest["events"][0]["session_name"],rest["has_more"],rest["next_offset"]),(first,"Chat",False,None))
        self.assertEqual(rest["events"][0]["detail"],{"operation":"build_deploy"})
        self.assertEqual([e["kind"]for e in self.log.read(task="t1")["events"]],["job_terminal","job_created"])
        self.assertEqual(len(self.log.read(kind="claim_waited")["events"]),1)
        self.assertEqual(len(self.log.read(since=1001.5)["events"]),1)
        self.assertEqual(len(self.log.read(job="j1")["events"]),2)
        self.assertEqual(len(self.log.read(session_id="s1")["events"]),1)
    def test_unknown_kinds_record_nothing_and_bad_reads_are_refused(self):
        self.assertIsNone(self.log.record("made_up"))
        self.assertEqual(self.log.read()["events"],[])
        for bad in ({"limit":0},{"limit":201},{"offset":-1},{"since":"yesterday"},{"kind":""},{"task":"x"*201}):
            with self.subTest(bad),self.assertRaises(ValueError):self.log.read(**bad)
    def test_an_oversized_detail_keeps_a_bounded_head(self):
        self.log.record("install_refused",detail={"holders":["x"*40000]})
        detail=self.log.read()["events"][0]["detail"]
        self.assertTrue(detail["truncated"]);self.assertLess(len(detail["head"]),ownership.EVENT_DETAIL_BYTES)
    def test_prune_drops_only_events_past_retention_at_most_hourly(self):
        self.log.record("broker_restart")
        self.now[0]=1000+31*86400;self.log.record("broker_restart")
        self.assertEqual(self.log.prune(),1)
        self.assertEqual(len(self.log.read()["events"]),1)
        self.now[0]+=60;self.log.record("broker_restart",at=1.0)
        self.assertEqual(self.log.prune(),0)
    def test_a_storage_failure_never_raises(self):
        with unittest.mock.patch.object(self.log,"connect",side_effect=OSError("disk full")):
            self.assertIsNone(self.log.record("broker_restart"))

class JobEventTests(unittest.TestCase):
    @staticmethod
    def kinds(jobs,seen=None):
        out=[]
        for job in jobs:
            events,seen=ownership.job_events(seen,job);out.append([k for k,_ in events])
        return out
    def test_a_release_logs_created_queued_stages_and_terminal_once_each(self):
        jobs=[{"status":"queued","phase":"queued","waiting_reason":"behind job x"},
              {"status":"queued","phase":"queued","waiting_reason":"behind job x"},
              {"status":"running","phase":"building_api"},
              {"status":"running","phase":"building_api"},
              {"status":"running","phase":"recreating"},
              {"status":"completed","phase":"finished"}]
        self.assertEqual(self.kinds(jobs),[["job_created","job_queued"],[],["stage_start"],[],["stage_end","stage_start"],["stage_end","job_terminal"]])
        events,_=ownership.job_events(None,jobs[0])
        self.assertEqual(events[1][1],{"waiting_reason":"behind job x"})
    def test_revocation_and_decision_waits_are_logged(self):
        jobs=[{"status":"running","phase":"building_api"},
              {"status":"running","phase":"building_api","revoked":True,"revoke_reason":"lease expired"},
              {"status":"needs_decision","phase":"awaiting_ui_test_decision","revoked":True}]
        self.assertEqual(self.kinds(jobs),[["job_created","stage_start"],["job_revoked"],["stage_end","job_status"]])
        events,_=ownership.job_events(ownership.job_snapshot(jobs[0]),jobs[1])
        self.assertEqual(events[0][1]["reason"],"lease expired")
    def test_a_seeded_restart_logs_only_what_recovery_changes(self):
        job={"status":"running","phase":"building_api"}
        seen=ownership.job_snapshot(job)
        self.assertEqual(ownership.job_events(seen,job)[0],[])
        self.assertEqual(self.kinds([{**job,"status":"interrupted"}],seen),[["stage_end","job_terminal"]])

class SpoolTests(unittest.TestCase):
    def test_each_root_writer_leaves_a_file_the_broker_records_then_deletes(self):
        for name in ("lifecycle","docker_retention","artifact_prune"):
            with self.subTest(name),tempfile.TemporaryDirectory()as state:
                spool=Path(state)/"coordination/events-spool";spool.mkdir(parents=True)
                load(name).steward_spool(state,"timer_heartbeat",{"timer":"docker-disk-guard","tree":"k"*64})
                files=os.listdir(spool)
                self.assertEqual(len(files),1);self.assertRegex(files[0],ownership.SPOOL_NAME.pattern)
                log=ownership.EventLog(Path(state)/"coordination/events.sqlite")
                self.assertEqual(log.ingest(spool,resolve=lambda d:{"task":"task-"+d["tree"][:4],"job":"ignored"}),1)
                event=log.read()["events"][0]
                self.assertEqual((event["kind"],event["task"],event["job"],event["detail"]["timer"]),("timer_heartbeat","task-kkkk",None,"docker-disk-guard"))
                self.assertEqual(os.listdir(spool),[])
    def test_the_writer_never_follows_a_linked_folder_and_never_raises(self):
        with tempfile.TemporaryDirectory()as state,tempfile.TemporaryDirectory()as elsewhere:
            (Path(state)/"coordination").mkdir();os.symlink(elsewhere,Path(state)/"coordination/events-spool")
            writer=load("lifecycle").steward_spool
            writer(state,"install_done",{})
            writer(Path(state)/"missing","install_done",{})
            self.assertEqual(os.listdir(elsewhere),[])
    def test_ingest_drops_unknown_kinds_bad_files_and_links_without_recording(self):
        with tempfile.TemporaryDirectory()as state:
            spool=Path(state)/"spool";spool.mkdir()
            (spool/"1-0000000000000001.json").write_text(json.dumps({"kind":"steward_action","detail":{}}))
            (spool/"2-0000000000000002.json").write_text("{not json")
            target=Path(state)/"target.json";target.write_text(json.dumps({"kind":"install_done","detail":{}}))
            os.symlink(target,spool/"3-0000000000000003.json")
            (spool/".4-0000000000000004.tmp").write_text("{}")
            log=ownership.EventLog(Path(state)/"events.sqlite")
            self.assertEqual(log.ingest(spool),0)
            self.assertEqual(log.read()["events"],[])
            self.assertEqual(os.listdir(spool),[".4-0000000000000004.tmp"])
            self.assertTrue(target.exists())

class SchedulerWriterTests(unittest.TestCase):
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup)
        self.logged=[]
        def log_event(kind,item=None,detail=None):self.logged.append((kind,(item or{}).get("task_id"),detail))
        self.broker=types.SimpleNamespace(work_dir=Path(self.dir.name),work={},jobs={},log_event=log_event)
        self.s=scheduler.Scheduler(self.broker,{"runtime_root":str(Path(self.dir.name)/"runtime/build")})
    def test_board_posts_and_removals_are_logged_on_the_target_task(self):
        self.broker.work["k"*64]={"task_id":"holder-task","key":"k"*64}
        self.s.board._call=lambda request:{"id":"n1"}
        self.s.board.call({"action":"post","to_task":"holder-task","from_task":"waiter-task","author":"x","text":"please"})
        self.s.board.call({"action":"remove","id":"n1","kind":"resolve","author":"x"})
        self.s.board.call({"action":"list","task":"holder-task"})
        self.assertEqual([(k,t)for k,t,_ in self.logged],[("note_posted","holder-task"),("note_cleared",None)])
        self.assertEqual((self.logged[0][2]["note_id"],self.logged[0][2]["from_task"]),("n1","waiter-task"))
    def test_a_failing_event_log_never_fails_the_board_call(self):
        def broken(*args,**kwargs):raise RuntimeError("log down")
        self.broker.log_event=broken
        self.s.board._call=lambda request:{"id":"n2"}
        self.assertEqual(self.s.board.call({"action":"post","to_task":"t","text":"x"}),{"id":"n2"})
    def test_claims_log_requested_granted_waited_with_holders_and_released(self):
        a,b="a"*64,"b"*64
        self.broker.work.update({a:{"task_id":"task-alpha","key":a},b:{"task_id":"task-beta","key":b}})
        store=self.s.store
        store.begin(a,"owner-a","task-alpha","req-begin-a");store.begin(b,"owner-b","task-beta","req-begin-b")
        store.acquire(a,"owner-a",0,1,["module:workspace"],"req-acq-a")
        self.assertFalse(store.acquire(b,"owner-b",0,1,["module:workspace"],"req-acq-b")["acquired"])
        store.release_scopes(a,"owner-a",1,1,["module:workspace"],"done","req-rel-a")
        self.assertEqual([(k,t)for k,t,_ in self.logged],[("claim_requested","task-alpha"),("claim_granted","task-alpha"),
            ("claim_requested","task-beta"),("claim_waited","task-beta"),("claim_released","task-alpha")])
        self.assertEqual(self.logged[3][2]["holders"][0]["task_id"],"task-alpha")
        self.assertEqual(self.logged[4][2],{"via":"release_scopes","scopes":["module:workspace"],"count":1})

if __name__=="__main__":unittest.main()
