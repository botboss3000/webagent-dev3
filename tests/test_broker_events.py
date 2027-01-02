"""Broker steward event log: storage, job transitions, the root spool, and the board and claim writers."""
import importlib.util,json,os,sqlite3,tempfile,threading,types,unittest,unittest.mock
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

def ev(at,kind,task=None,session="s1",detail=None,name="Chat"):
    return (at,kind,task,name,session,None,json.dumps(detail or {}))

class DetectorTests(unittest.TestCase):
    N=100000.0
    def detect(self,jobs=(),events=(),beats=(),live=("t1",),busy=False,paused=False):
        return {f["key"]:f for f in ownership.detect(self.N,{},list(jobs),list(events),list(beats),set(live),busy,paused=paused)}
    def test_job_rules_fire_only_past_their_thresholds(self):
        n=self.N
        jobs=[{"job_id":"j1","task":"t1","status":"queued","waiting_reason":"queue held by uncertain release x","queued_since":n-301},
              {"job_id":"j2","task":"t2","status":"queued","queued_since":n-181},
              {"job_id":"j3","task":"t3","status":"running","revoked":True,"revoke_reason":"lease expired","revoked_at":n},
              {"job_id":"j4","task":"t4","status":"running","idle_seconds":901,"phase":"building_api"},
              {"job_id":"j5","task":"t5","status":"queued","waiting_reason":"held","queued_since":n-299},
              {"job_id":"j6","task":"t6","status":"running","idle_seconds":899}]
        found=self.detect(jobs)
        self.assertEqual(sorted(found),["queued_idle:t2","revoked_not_terminal:t3","stage_stalled:t4","wait_other:t1"])
        self.assertEqual(found["wait_other:t1"]["since"],n-301)
        self.assertEqual(self.detect(jobs[1:2],busy=True),{})
        waits=self.detect([{**jobs[3],"held_by":"job h1 (task t9, completed, still closing out)"}])["stage_stalled:t4"]
        self.assertEqual(waits["summary"],"Job j4 has waited 15 minutes for the publication step, held by job h1 (task t9, completed, still closing out)")
    def test_installs_are_one_finding_and_ordinary_queueing_is_none(self):
        n=self.N
        job=lambda k,reason:{"job_id":k,"task":k,"status":"queued","waiting_reason":reason,"queued_since":n-1801}
        found=self.detect([job("j1","broker install pending (task fix-a): new releases wait so the install finds a gap"),
            job("j2","broker install pending (task fix-a): new checks wait so the install finds a gap"),
            job("j3","held by the broker install of task fix-a: starts by itself once the install ends"),
            job("j4","waits for the release of task fix-b, whose broker install is live and uncommitted"),
            job("j5","waits for a free build slot (the Rust build token or the check pool is in use)"),
            job("j6","waits until no release build runs"),
            job("j7","waits: the last 2 build slots are kept for releases"),
            job("j8","waits for build deploy 579862d9 (task auditors-app-side, session Build auditors, running since 07:04), which holds the Rust build slot"),
            job("j9","waits behind build deploy 81cf9dc1 (task skill-front-matter), first in line for the Rust build slot"),
            job("j10","is being prepared to start")])
        self.assertEqual(sorted(found),["wait_other:install:fix-a","wait_other:install:fix-b"])
        one=found["wait_other:install:fix-a"]
        self.assertTrue(one["summary"].startswith("3 jobs wait. "))
        self.assertEqual((one["detail"]["blocker_task"],one["detail"]["count"]),("fix-a",3))
    def test_a_wait_that_ends_by_itself_is_a_problem_only_after_half_an_hour(self):
        # 12-24 to 12-27: nearly every card was a check set aside for a release, or a job behind an install about to commit.
        n=self.N;job=lambda k,ago,reason:{"job_id":k,"task":k,"status":"queued","waiting_reason":reason,"queued_since":n-ago}
        memory="stopped for release 1a2b3c4d (task None) to free memory; starts by itself once that release switches or has ended"
        install="waits for the release of task fix-b, whose broker install is live and uncommitted (its bytes are untested until it commits)"
        undo="held by the broker install of task broker-auto-revert: starts by itself once the install ends"
        self.assertEqual(self.detect([job("j1",1799,memory),job("j2",1799,install)]),{})
        self.assertEqual(sorted(self.detect([job("j1",1801,memory),job("j2",1801,install)])),["wait_other:install:fix-b","wait_other:j1"])
        self.assertEqual(sorted(self.detect([job("j1",301,undo)])),["wait_other:install:broker-auto-revert"])
        # A pause the user asked for ends at its own time.
        self.assertEqual(self.detect([job("j1",9000,"the queue is paused until 18:00 (by session Speed): starts by itself then")]),{})
    def test_a_release_held_for_the_users_answer_to_its_audit_waits_for_the_user(self):
        # 12-26 (#786): shared-people-r2 waited 2 3/4 hours for an answer and looked like a wait on another task.
        n=self.N;job=lambda reason:{"job_id":"j1","task":"t1","status":"queued","waiting_reason":"waits for the build audit: "+reason,"queued_since":n-400}
        source=(Path(ownership.__file__).parent/"audit.py").read_text();held="build audit is waiting for the user's answer on an audit card; deployment held"
        self.assertIn(held,source)
        found=self.detect([job(held)])
        self.assertEqual((sorted(found),found["audit_question:t1"]["waiting_on_user"]),(["audit_question:t1"],True))
        self.assertNotIn("audit_question",ownership.STEWARD_RUN_AFTER)
        self.assertEqual(sorted(self.detect([job("the auditor has not decided yet")])),["wait_other:t1"])
    def test_every_rule_that_starts_a_run_has_a_title_and_the_run_is_told_not_to_ask(self):
        self.assertLessEqual(set(ownership.STEWARD_RUN_AFTER),set(ownership.RULE_TITLES))
        text=ownership.run_message({"id":1,"rule":"test_by_chance","task":None,"repeats":0,"summary":"x"})
        self.assertIn("in one of its tests",text);self.assertIn("never end with a question",text)
    def test_only_the_rust_build_slot_counts_as_a_slot_wait(self):
        # A wait on another task's module claim alone is a blocker at 300 s, never a hidden slot wait.
        n=self.N;job=lambda k,reason:{"job_id":k,"task":k,"status":"queued","waiting_reason":reason,"queued_since":n-400}
        found=self.detect([job("j1","waits for build deploy x (task a), which holds module:broker"),
            job("j2","waits for build deploy y (task b), which holds the Rust build slot, module:general"),
            job("j3","waits for build deploy z (task c), which holds the Rust build slot, module:ability:Core/issue_reporting, module:backend:chat"),
            job("j4","waits behind build deploy v (task e), first in line for the Rust build slot, module:general"),
            job("j5","waits for build deploy u (task f, session x, which holds the Rust build slot, y), which holds module:broker")])
        self.assertEqual(sorted(found),["wait_other:j1","wait_other:j5"])
    def test_a_place_that_never_comes_free_is_one_finding_after_three_hours(self):
        # 12-23 (#446): stopped checks kept their places, so others waited for a slot that could not come free.
        n=self.N;held="waits for build deploy 579862d9 (task x), which holds the Rust build slot"
        job=lambda k,ago,reason:{"job_id":k,"task":k,"status":"queued","waiting_reason":reason,"queued_since":n-ago}
        self.assertEqual(self.detect([job("j1",10799,held)]),{})
        found=self.detect([job("j1",10801,held),job("j2",12000,"waits for a free build execution slot: all 8 are in use"),job("j3",600,held)])
        self.assertEqual(sorted(found),["wait_other:build-slot"])
        self.assertEqual((found["wait_other:build-slot"]["detail"]["count"],found["wait_other:build-slot"]["since"]),(2,n-12000))
    def test_a_paused_broker_is_no_idle_queue_but_one_left_paused_is_reported(self):
        n=self.N;queued=[{"job_id":"j2","task":"t2","status":"queued","queued_since":n-900}]
        drained=lambda ago:[ev(n-9000,"maintenance_drain",detail={"task_id":"old"}),ev(n-8000,"maintenance_resume"),
                            ev(n-ago,"maintenance_drain",detail={"task_id":"fix-a"})]
        self.assertEqual(self.detect(queued,drained(600),paused=True),{})
        self.assertEqual(sorted(self.detect(queued,drained(2701),paused=True)),["drain_left:fix-a"])
        self.assertEqual(sorted(self.detect(queued,drained(2701))),["queued_idle:t2"])
    def test_a_card_of_a_finished_task_no_longer_waits(self):
        n=self.N;opened=[ev(n-700,"approval_opened","t9",detail={"approval_id":"a1"})]
        self.assertEqual(self.detect(events=opened),{})
        self.assertEqual(sorted(self.detect(events=opened,live=("t9",))),["approval_waiting:t9"])
    def test_claim_waits_clear_on_grant_and_skip_closed_tasks(self):
        n=self.N
        events=[ev(n-400,"claim_waited","t1",detail={"holders":[{"task_id":"t9","session":"Other"}]}),
                ev(n-400,"claim_waited","t2"),ev(n-10,"claim_granted","t2"),ev(n-400,"claim_waited","t3")]
        found=self.detect(events=events,live=("t1","t2"))
        self.assertEqual(sorted(found),["wait_other:t1"])
        self.assertIn("t9 (session Other)",found["wait_other:t1"]["summary"])
    def test_session_rules_need_an_open_task_and_clear_on_later_activity(self):
        n=self.N
        events=[ev(n-400,"turn_needs_input","t2",session="s2"),ev(n-400,"turn_needs_input","t3",session="s4"),
                ev(n-301,"turn_needs_input","t1",session="s1"),ev(n-100,"job_created","t2",session="s2"),
                ev(n-5,"provider_error_stop","t1",session="s3")]
        found=self.detect(events=events,live=("t1","t2"))
        self.assertEqual(sorted(found),["needs_input:t1","provider_error:t1"])
        self.assertTrue(all(f["waiting_on_user"]for f in found.values()))
        self.assertEqual(found["provider_error:t1"]["session_id"],"s3")
    def test_approvals_clear_by_card_id_and_installs_by_a_later_success(self):
        n=self.N
        events=[ev(n-700,"approval_opened","t1",detail={"approval_id":"a2"}),ev(n-650,"approval_decided","t1",detail={"approval_id":"a2"}),
                ev(n-601,"approval_opened","t1",detail={"approval_id":"a1"}),
                ev(n-50,"install_refused","t1",detail={"tree":"a"*64,"reason":"merge conflict"}),
                ev(n-40,"install_refused","t2",detail={"tree":"b"*64,"reason":"queue busy"}),
                ev(n-30,"install_done","t2",detail={"tree":"b"*64})]
        found=self.detect(events=events,live=("t1","t2"))
        self.assertEqual(sorted(found),["approval_waiting:t1","install_refused:t1"])
        self.assertEqual((found["approval_waiting:t1"]["detail"]["approval_id"],found["approval_waiting:t1"]["since"]),("a1",n-601))
        self.assertIn("merge conflict",found["install_refused:t1"]["summary"])
    def test_a_timer_is_missed_after_two_periods_and_cleared_by_a_newer_beat(self):
        n=self.N
        beats=[ev(n-1801,"timer_heartbeat",detail={"timer":"docker-disk-guard","period_seconds":900}),
               ev(n-1000,"timer_heartbeat",detail={"timer":"v3-artifact-prune"})]
        found=self.detect(beats=beats)
        self.assertEqual(sorted(found),["timer_missed:docker-disk-guard"])
        self.assertEqual(found["timer_missed:docker-disk-guard"]["timer"],"docker-disk-guard")
        beats.append(ev(n-100,"timer_heartbeat",detail={"timer":"docker-disk-guard","period_seconds":900}))
        self.assertEqual(self.detect(beats=beats),{})
    def test_a_check_cut_off_by_a_restart_is_reported_at_once(self):
        n=self.N
        found=self.detect([{"job_id":"j1","task":"t1","status":"interrupted","operation":"check","finished_at":n-1,"inputs_sha256":"a"*64},
                           {"job_id":"j2","task":"t2","status":"interrupted","operation":"deploy","finished_at":n-1}])
        self.assertEqual(sorted(found),["check_dropped:t1"])
        self.assertEqual((found["check_dropped:t1"]["detail"]["job"],found["check_dropped:t1"]["detail"]["inputs_sha256"]),("j1","a"*64))

class IncidentTests(unittest.TestCase):
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup)
        self.now=[1000.0]
        self.log=ownership.EventLog(Path(self.dir.name)/"events.sqlite",clock=lambda:self.now[0])
    def test_incidents_open_update_close_and_reopen_with_a_repeat(self):
        f={"rule":"wait_other","key":"wait_other:t1","since":900.0,"summary":"waits","task":"t1","session_name":"Chat","session_id":"s1","detail":{}}
        opened=self.log.sync_incidents([f]);self.assertEqual(len(opened),1)
        self.now[0]=1060;self.assertEqual(self.log.sync_incidents([{**f,"summary":"still"}]),[])
        page=self.log.incidents()
        self.assertEqual((len(page["incidents"]),page["incidents"][0]["summary"],page["incidents"][0]["waited_seconds"]),(1,"still",160))
        self.now[0]=1100;self.log.sync_incidents([])
        closed=self.log.incidents("closed")["incidents"][0]
        self.assertEqual((closed["state"],closed["waited_seconds"]),("closed",200))
        self.now[0]=2000;self.assertEqual(self.log.sync_incidents([f]),opened)
        again=self.log.incident(opened[0]);self.assertEqual((again["state"],again["repeats"]),("open",1))
        self.now[0]=2000+2*86400;self.log.sync_incidents([])
        self.now[0]+=86401;fresh=self.log.sync_incidents([f])
        self.assertNotEqual(fresh,opened)
        self.assertEqual(self.log.incidents()["summary"]["repeats_by_rule"],{"wait_other":1})
    def test_a_dismissed_incident_leaves_the_open_list_until_it_ends_or_happens_again(self):
        f={"rule":"wait_other","key":"wait_other:t1","since":900.0,"summary":"waits","task":"t1","detail":{}}
        [one]=self.log.sync_incidents([f])
        self.assertEqual((self.log.dismiss([one,99]),self.log.dismiss([one])),([one],[]))
        self.now[0]=1060;self.log.sync_incidents([f])
        card=self.log.steward_card();self.assertEqual((card["open"],card["summary"]["open"]),([],0))
        self.log.sync_incidents([{**f,"since":1050.0}])
        self.assertEqual([i["id"]for i in self.log.steward_card()["open"]],[one])
        self.log.dismiss([one]);self.log.sync_incidents([])
        self.assertEqual(self.log.incident(one)["state"],"closed")
        self.now[0]=1200;self.log.sync_incidents([f])
        self.assertEqual([i["id"]for i in self.log.steward_card()["open"]],[one])
    def test_the_card_counts_waits_and_user_items_and_keeps_the_stewards_action(self):
        self.log.sync_incidents([{"rule":"needs_input","key":"needs_input:t1","since":400.0,"summary":"asks","task":"t1","waiting_on_user":True,"detail":{}},
                                 {"rule":"timer_missed","key":"timer_missed:x","since":900.0,"summary":"late","timer":"x","detail":{}}])
        card=self.log.steward_card()
        self.assertEqual(card["summary"],{"open":2,"longest_wait_seconds":600,"runs_active":0,"waiting_on_user":1})
        self.assertEqual(([i["rule"]for i in card["open"]],card["recent_closed"],card["repeats"]),(["needs_input","timer_missed"],[],{}))
        first=card["open"][0]["id"]
        self.log.note_action(first,"note_owner: asked","steward-session",7)
        self.assertEqual(self.log.incident(first)["steward_session_id"],"steward-session")
        for bad in ({"state":"x"},{"limit":0},{"limit":101},{"offset":-1},{"since":"x"}):
            with self.subTest(bad),self.assertRaises(ValueError):self.log.incidents(**bad)
    def test_prune_drops_closed_incidents_past_retention(self):
        self.log.sync_incidents([{"rule":"timer_missed","key":"timer_missed:x","since":900.0,"summary":"late","timer":"x","detail":{}}])
        self.log.sync_incidents([])
        self.now[0]=1000+31*86400;self.log.prune()
        self.assertEqual(self.log.incidents("all")["incidents"],[])
    def test_history_sums_time_lost_over_repeats_per_rule_and_counts_fix_tasks(self):
        f={"rule":"wait_other","key":"wait_other:t1","since":900.0,"summary":"waits","task":"t1","detail":{}}
        first=self.log.sync_incidents([f])[0]
        self.assertEqual(self.log.incident(first)["time_lost_seconds"],100)
        self.now[0]=1100;self.log.sync_incidents([])
        self.now[0]=2000
        self.log.sync_incidents([{**f,"since":1950.0},{"rule":"timer_missed","key":"timer_missed:x","since":1990.0,"summary":"late","timer":"x","detail":{}}])
        self.now[0]=2050
        view=self.log.incident(first)
        self.assertEqual((view["waited_seconds"],view["time_lost_seconds"],view["repeats"],view["fix_task"]),(100,300,1,None))
        self.log.link_fix(first,"fix-wait")
        page=self.log.incidents("all")
        self.assertEqual(page["history"],[
            {"rule":"wait_other","title":ownership.RULE_TITLES["wait_other"],"incidents":1,"repeats":1,"time_lost_seconds":300,"with_fix_task":1},
            {"rule":"timer_missed","title":ownership.RULE_TITLES["timer_missed"],"incidents":1,"repeats":0,"time_lost_seconds":60,"with_fix_task":0}])
        self.assertNotIn("history",self.log.incidents())
        only=self.log.incidents("all",rule="wait_other",task="t1")
        self.assertEqual(([i["fix_task"]for i in only["incidents"]],len(only["history"])),(["fix-wait"],1))
        self.assertEqual(self.log.incidents("all",task="other")["incidents"],[])
        for bad in ({"rule":""},{"task":5}):
            with self.subTest(bad),self.assertRaises(ValueError):self.log.incidents("all",**bad)
    def test_a_log_made_before_fix_tracking_gains_its_columns_and_keeps_its_incidents(self):
        path=Path(self.dir.name)/"old.sqlite"
        with sqlite3.connect(path)as db:
            db.execute("CREATE TABLE incidents(id INTEGER PRIMARY KEY AUTOINCREMENT,key TEXT NOT NULL,rule TEXT NOT NULL,task TEXT,"
                       "session_name TEXT,session_id TEXT,timer TEXT,state TEXT NOT NULL,since REAL NOT NULL,opened_at REAL NOT NULL,"
                       "updated_at REAL NOT NULL,closed_at REAL,repeats INTEGER NOT NULL DEFAULT 0,summary TEXT NOT NULL,"
                       "waiting_on_user INTEGER NOT NULL DEFAULT 0,detail TEXT NOT NULL,action TEXT,action_at REAL,"
                       "action_session_id TEXT,action_event INTEGER)")
            db.execute("INSERT INTO incidents(key,rule,task,state,since,opened_at,updated_at,summary,detail)"
                       "VALUES('wait_other:t1','wait_other','t1','open',900,900,900,'waits','{}')")
        # The broker opens only a private event log file.
        os.chmod(path,0o600)
        log=ownership.EventLog(path,clock=lambda:self.now[0])
        view=log.incident(1)
        self.assertEqual((view["task"],view["time_lost_seconds"],view["fix_task"]),("t1",100,None))

config=load("config")
class StewardConfigTests(unittest.TestCase):
    def setUp(self):
        # The service accounts do not exist on a test runner; give each name its own stand-in account.
        uids={}
        def account(name):return types.SimpleNamespace(pw_name=name,pw_uid=uids.setdefault(name,2300+len(uids)),pw_gid=2300,pw_dir="/srv/build-home")
        patcher=unittest.mock.patch.object(config.pwd,"getpwnam",side_effect=account);patcher.start();self.addCleanup(patcher.stop)
    def test_steward_thresholds_default_merge_per_key_and_are_bounded(self):
        self.assertEqual(config.validate(config.defaults())["scheduler"]["steward"],ownership.STEWARD_DEFAULTS)
        tuned=config.validate({**config.defaults(),"scheduler":{"steward":{"wait_other_seconds":600}}})["scheduler"]["steward"]
        self.assertEqual(tuned,{**ownership.STEWARD_DEFAULTS,"wait_other_seconds":600})
        for bad in ({"wait_other_seconds":5},{"max_runs":True},{"made_up":1},[]):
            with self.subTest(bad),self.assertRaises(ValueError):config.validate({**config.defaults(),"scheduler":{"steward":bad}})

host=load("host")
class AuditLockAndNotInstalledTests(unittest.TestCase):
    def test_audit_store_calls_never_overlap_between_threads(self):
        state={"inside":0,"overlap":False,"calls":0}
        class Store:
            path="audit.sqlite"
            def snapshot(self,audit_id):
                state["inside"]+=1
                if state["inside"]>1:state["overlap"]=True
                for _ in range(2000):pass
                state["inside"]-=1;state["calls"]+=1
                return {"id":audit_id}
        audit=host.LockedAudit(Store(),threading.RLock())
        threads=[threading.Thread(target=lambda:[audit.snapshot("a")for _ in range(50)])for _ in range(4)]
        for thread in threads:thread.start()
        for thread in threads:thread.join()
        self.assertEqual((state["overlap"],state["calls"],audit.path),(False,200,"audit.sqlite"))
    def test_the_broker_opens_its_audit_store_once_behind_the_lock(self):
        b=host.Broker.__new__(host.Broker)
        b._audit=None;b._audit_lock=threading.RLock();b.work_dir=Path("/state")
        opened=[]
        store=types.SimpleNamespace(AuditStore=lambda path:opened.append(path)or types.SimpleNamespace(snapshot=lambda a:{"id":a}))
        with unittest.mock.patch.object(host,"audit_sibling",lambda:store):
            self.assertIsInstance(b.audit,host.LockedAudit)
            self.assertIs(b.audit,b.audit)
            self.assertEqual(b.audit.snapshot("a"),{"id":"a"})
        self.assertEqual(opened,[Path("/state")/"audit.sqlite"])
    def not_installed_broker(self,started):
        saved,kicks=[],[]
        b=types.SimpleNamespace(active=None,active_ui=None,broker_started_at=started,
            jobs={"j1":{"job_id":"j1","isolated":True,"status":"uncertain","operation":"host_service_deploy","created_at":1000.0,
                        "phase":"installing_prepared_assets","effects_started":True}},
            runner=types.SimpleNamespace(current_asset_id=lambda:"older",verify_ui=lambda paths:None),
            _save=saved.append,_start_next=lambda:kicks.append(1),_queue_busy_error=lambda:ValueError("busy"))
        return b,saved,kicks
    def test_not_installed_closes_a_host_only_release_the_running_broker_predates(self):
        b,saved,kicks=self.not_installed_broker(900.0)
        result=host.Broker._mark_not_installed(b,"j1")
        self.assertEqual((result,b.jobs["j1"]["status"],len(saved),kicks),
                         ({"job_id":"j1","status":"failed","not_installed":True},"failed",1,[1]))
        self.assertIn("running broker started before this host-only release",b.jobs["j1"]["reason"])
    def test_not_installed_refuses_a_host_only_release_the_running_broker_may_run(self):
        b,saved,kicks=self.not_installed_broker(1100.0)
        with self.assertRaises(ValueError):host.Broker._mark_not_installed(b,"j1")
        b.broker_started_at=900.0;b.runner.current_asset_id=lambda:"j1"
        with self.assertRaises(ValueError):host.Broker._mark_not_installed(b,"j1")
        b.runner.current_asset_id=lambda:"older";b.jobs["j1"]["operation"]="build_deploy"
        with self.assertRaises(ValueError):host.Broker._mark_not_installed(b,"j1")
        self.assertEqual((b.jobs["j1"]["status"],saved,kicks),("uncertain",[],[]))
class StewardBrokerTests(unittest.TestCase):
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup)
        self.now=[1000.0];self.board=[];self.kicks=[];self.inputs=["i"*64];self.agent=[None]
        b=types.SimpleNamespace(events=ownership.EventLog(Path(self.dir.name)/"events.sqlite",clock=lambda:self.now[0]),
            lock=threading.Lock(),_detect_lock=threading.Lock(),jobs={},active=None,active_ui=None,
            work={"k"*64:{"task_id":"t1","key":"k"*64,"status":"open","mode":"isolated","provenance":{"session_name":"Chat","session_id":"s1"}}},
            administrator=host.Broker.administrator,event_owner=host.Broker.event_owner,STEWARD_ACTIONS=host.Broker.STEWARD_ACTIONS,
            STEWARD_ACTION_RULES=host.Broker.STEWARD_ACTION_RULES,RESUBMIT_FIELDS=host.Broker.RESUBMIT_FIELDS,
            work_dir=Path(self.dir.name),STEWARD_AUTO={},steward_agent=lambda:self.agent[0],_maintenance=lambda:{"drained":False},_install_hold=lambda:None,
            _save=lambda job:None,_save_work=lambda:None,_start_next=lambda:self.kicks.append(1),steward_inputs=lambda key:self.inputs[0],
            scheduler=types.SimpleNamespace(live=lambda key:True,store=types.SimpleNamespace(get=lambda key:{"epoch":3,"generation":5}),
                                            board=types.SimpleNamespace(call=lambda r:self.board.append(r)or{"id":"n1"})))
        for name in ("steward_auto","log_event","steward_job","steward_policy","steward_detect","steward_action","steward_dismiss","check_key","steward_dropped",
                     "steward_resubmit_check","steward_kick_queue","steward_fixes","steward_request","_steward_run_chats","_steward_run_chat_add","_task_lookup",
                     "_report_request","_apply_build_settings"):
            setattr(b,name,getattr(host.Broker,name).__get__(b))
        b.BUILD_SETTINGS=host.Broker.BUILD_SETTINGS
        self.b=b
    def test_detection_opens_an_incident_for_a_job_queued_while_idle_and_closes_it_when_it_ends(self):
        self.b.jobs["j1"]={"job_id":"j1","ownership_id":"k"*64,"status":"queued","phase":"queued","created_at":700.0}
        opened=self.b.steward_detect(now=1000.0)
        incident=self.b.events.incident(opened[0])
        self.assertEqual((incident["rule"],incident["task"],incident["task_session"],incident["task_session_id"],incident["waited_seconds"]),
                         ("queued_idle","t1","Chat","s1",300))
        self.b.jobs["j1"]["status"]="completed";self.b.steward_detect(now=1060.0)
        self.assertEqual(self.b.events.incident(opened[0])["state"],"closed")
    def test_a_revoked_job_that_ended_stale_is_finished(self):
        self.b.jobs["j1"]={"job_id":"j1","ownership_id":"k"*64,"status":"running","revoked":True,"operation":"check","created_at":700.0}
        [one]=self.b.steward_detect(now=1000.0)
        self.b.jobs["j1"]["status"]="stale";self.b.steward_detect(now=1060.0)
        self.assertEqual(self.b.events.incident(one)["state"],"closed")
    def test_a_refused_install_asked_for_again_is_over_until_that_try_ends(self):
        # 12-30 (incident 442): audit-timing asked again 4 min after its refusal, then waited 29 min for its audit and a gap; the
        # incident stayed open and started a Steward run although nothing was wrong.
        b,item=self.b,self.b.work["k"*64]
        b._install_under_way=host.Broker._install_under_way.__get__(b)
        b.state=Path(self.dir.name);b._lifecycle=lambda:types.SimpleNamespace(INSTALL_QUEUE="queue.json");b._install_owner_times=lambda:[]
        item["install_asked_at"]=890.0;self.now[0]=900.0
        b.events.record("install_refused",task="t1",detail={"tree":"k"*64,"reason":"front check failed"})
        b._install_hold=lambda:"t1"  # the ask before the refusal is the one that was refused
        [one]=b.steward_detect(now=1000.0)
        self.assertEqual(b.events.incident(one)["rule"],"install_refused")
        item["install_asked_at"]=950.0;b.steward_detect(now=1060.0)
        self.assertEqual(b.events.incident(one)["state"],"closed")
        b._install_hold=lambda:None  # the new try stopped without going live: the refusal counts again
        self.assertEqual(b.steward_detect(now=1120.0),[one])
        self.assertEqual(b.events.incident(one)["state"],"open")
    def test_dismiss_needs_an_administrator_is_bounded_and_refreshes_the_page(self):
        self.b.events.sync_incidents([{"rule":"wait_other","key":"wait_other:t%d"%n,"since":900.0,"summary":"waits","task":"t1","detail":{}}for n in(1,2)])
        send=lambda trusted,args:self.b.steward_request("steward_dismiss",trusted,"page-ws",args)
        with self.assertRaises(PermissionError):send({},{"incident_ids":[1]})
        for bad in ({},{"incident_ids":[]},{"incident_ids":["1"]},{"incident_ids":[True]},{"incident_ids":[0]},
                    {"incident_ids":[1]*101},{"incident_ids":[1],"all":True}):
            with self.subTest(bad),self.assertRaises(ValueError):send({"administrator":True},bad)
        self.assertEqual(send({"administrator":True},{"incident_ids":[1,2]}),{"cleared":[1,2]})
        self.assertEqual((self.b.events.incidents()["incidents"],self.b._dashboard_changes),([],1))
        self.assertEqual(self.b.events.read(kind="steward_action")["events"][0]["detail"],{"action":"dismiss","incident_ids":[1,2]})
        self.assertEqual((send({"administrator":True},{"incident_ids":[1]}),self.b._dashboard_changes),({"cleared":[]},1))
    def test_a_steward_action_needs_an_administrator_notes_the_owner_and_is_logged(self):
        self.b.events.sync_incidents([{"rule":"wait_other","key":"wait_other:t1","since":900.0,"summary":"waits","task":"t1","detail":{}}])
        admin={"administrator":True,"session_name":"Steward"}
        with self.assertRaises(PermissionError):self.b.steward_action({},"w",{"incident_id":1,"action":"record","reason":"x"})
        for bad in ({"incident_id":1,"action":"cancel","reason":"x"},{"incident_id":1,"action":"record","reason":" "},
                    {"incident_id":"1","action":"record","reason":"x"},{"incident_id":9,"action":"record","reason":"x"},
                    {"incident_id":1,"action":"record","reason":"x","extra":1},
                    {"incident_id":1,"action":"note_owner","reason":"x","target_task_id":"nobody"}):
            with self.subTest(bad),self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",bad)
        self.assertEqual(self.board,[])
        result=self.b.steward_action(admin,"steward-ws",{"incident_id":1,"action":"note_owner","reason":"Release the claim"})
        self.assertEqual((result["recorded"],result["note_id"]),(True,"n1"))
        self.assertEqual((self.board[0]["to_task"],self.board[0]["author"]),("t1","broker"))
        self.assertIn("incident 1 (wait_other): Release the claim",self.board[0]["text"])
        event=self.b.events.read(kind="steward_action")["events"][0]
        self.assertEqual((event["id"],event["task"],event["session_id"],event["session_name"],event["detail"]["incident_id"]),
                         (result["event_id"],"t1","steward-ws","Steward",1))
        self.assertEqual(self.b.events.incident(1)["steward_action"],"note_owner: Release the claim")
    def test_resubmit_check_queues_a_restart_dropped_check_again_on_unchanged_inputs_and_notes_its_owner(self):
        self.b.jobs["j0"]={"job_id":"j0","ownership_id":"k"*64,"task_id":"t1","user_id":"u","workspace":"w","operation":"check","check_task":"test",
            "check_timeout":600,"inputs_sha256":"i"*64,"status":"interrupted","phase":"running_check","created_at":700.0,"finished_at":800.0,"log":"old"}
        self.b.work["k"*64]["last_check_job_id"]="j0"
        opened=self.b.steward_detect(now=1000.0)
        incident=self.b.events.incident(opened[0])
        self.assertEqual((incident["rule"],incident["task"],incident["detail"]["job"]),("check_dropped","t1","j0"))
        admin={"administrator":True,"session_name":"Steward"}
        with self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"kick_queue","reason":"x"})
        self.inputs[0]="c"*64
        with self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"resubmit_check","reason":"x"})
        self.assertEqual((len(self.b.jobs),self.board,self.kicks),(1,[],[]))
        self.inputs[0]="i"*64
        result=self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"resubmit_check","reason":"Restart cut it off"})
        new=self.b.jobs[result["job"]["job_id"]]
        self.assertEqual((new["status"],new["resubmitted_from"],new["check_task"],new["inputs_sha256"],new["ownership_epoch"],new["log"]),
                         ("queued","j0","test","i"*64,3,""))
        self.assertEqual((self.b.work["k"*64]["last_check_job_id"],self.kicks),(new["job_id"],[1]))
        self.assertEqual(self.board[0]["to_task"],"t1")
        self.assertIn("Restart cut it off (job %s, now queued)"%new["job_id"],self.board[0]["text"])
        self.assertEqual(self.b.events.read(kind="steward_action")["events"][0]["detail"]["job"]["resubmitted_from"],"j0")
        with self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"resubmit_check","reason":"again"})
    def test_a_resubmitted_check_keeps_its_tasks_own_times(self):
        item=self.b.work["k"*64];item["build_settings"]={"check_minutes":40,"reason":"slow tests","at":1.0}
        old={"job_id":"j0","ownership_id":"k"*64,"task_id":"t1","operation":"check","check_task":"test","check_timeout":600,"default_limit":True,
             "inputs_sha256":"i"*64,"status":"interrupted","phase":"running_check","created_at":700.0,"finished_at":800.0}
        self.b._apply_build_settings(item,old);self.b.jobs["j0"]=old;item["last_check_job_id"]="j0"
        self.b.steward_detect(now=1000.0)
        new=self.b.jobs[self.b.steward_resubmit_check("j0")["job_id"]]
        self.assertEqual((host.Broker._check_seconds(old),host.Broker._check_seconds(new)),(2400,2400))
    def test_the_broker_clears_a_dropped_check_and_an_idle_queue_by_itself_once(self):
        self.b.STEWARD_AUTO=host.Broker.STEWARD_AUTO
        dropped=lambda k:{"job_id":k,"ownership_id":"k"*64,"task_id":"t1","operation":"check","check_task":"combined","check_parts":["test:x"],"inputs_sha256":"i"*64,
                          "status":"interrupted","phase":"running_check","created_at":700.0,"finished_at":800.0}
        self.b.jobs["j0"]=dropped("j0");self.b.work["k"*64]["last_check_job_id"]="j0"
        [one]=self.b.steward_detect(now=1000.0)
        new=self.b.work["k"*64]["last_check_job_id"]
        self.assertEqual((self.b.jobs[new]["resubmitted_from"],self.kicks,len(self.board)),("j0",[1],1))
        self.assertTrue(self.b.events.incident(one)["steward_action"].startswith("resubmit_check: "))
        self.assertIsNone(self.b.events.incident(one)["steward_session_id"])
        self.assertEqual(self.b.jobs[new]["check_parts"],["test:x"])  # a combined check without its parts can only fail
        self.b.jobs[new]["created_at"]=700.0
        [idle]=self.b.steward_detect(now=1060.0);self.b.steward_detect(now=1120.0)
        self.assertEqual((self.b.events.incident(one)["state"],self.kicks,len(self.b.jobs)),("closed",[1,1],2))
        self.assertTrue(self.b.events.incident(idle)["steward_action"].startswith("kick_queue: "))
    def stuck(self,n,rule="stage_stalled"):
        return {"rule":rule,"key":"%s:t%d"%(rule,n),"since":100.0+n,"summary":"stuck","task":"t%d"%n,"detail":{}}
    def test_one_run_starts_per_problem_the_broker_could_not_clear_and_ends_when_the_agent_acts(self):
        log=self.b.events;self.now[0]=950.0;log.sync_incidents([self.stuck(1),self.stuck(2),self.stuck(3,"needs_input")])
        self.assertIsNone(log.queue_run("agent-s",1))
        self.now[0]=1851.0;run=log.queue_run("agent-s",1)
        [pending]=log.pending_runs()
        self.assertEqual((pending["id"],pending["incident_id"],pending["agent_id"]),(run,1,"agent-s"))
        self.assertEqual((log.queue_run("agent-s",1),log.incidents()["summary"]["runs_active"]),(None,1))
        # The chat is known before its first message; the run stays pending until that message is in.
        log.launched_run(run,"chat-1");log.launched_run(run,"chat-1")
        self.assertEqual([r["id"]for r in log.pending_runs()],[run])
        log.launched_run(run,"chat-1",sent=True)
        with self.assertRaises(ValueError):log.launched_run(run,"chat-2")
        self.assertEqual((log.pending_runs(),log.incident(1)["steward_session_id"]),([],"chat-1"))
        self.now[0]=1900.0;log.note_action(1,"record: done","chat-1",None)
        second=log.queue_run("agent-s",1);self.assertEqual(log.pending_runs()[0]["incident_id"],2)
        self.now[0]+=ownership.STEWARD_RUN_SECONDS+1
        self.assertEqual((log.pending_runs(),log.queue_run("agent-s",1)),([],None))
        self.assertNotEqual(run,second)
    def test_an_old_job_behind_a_new_install_starts_no_run_until_that_wait_itself_is_long(self):
        # 12-23: a check queued 94 minutes ago, behind one install after another, is not a 94-minute-old problem.
        log=self.b.events;self.now[0]=100000.0
        wait={"rule":"wait_other","key":"wait_other:install:fix-a","since":100000.0-5640,"summary":"9 jobs wait","detail":{}}
        log.sync_incidents([wait]);self.assertIsNone(log.queue_run("a",1))
        self.now[0]+=600;log.sync_incidents([]);self.now[0]+=3600;log.sync_incidents([wait])
        self.assertIsNone(log.queue_run("a",1))  # the reopened one counts afresh too
        self.now[0]+=3601;self.assertIsNotNone(log.queue_run("a",1))
    def test_runs_are_capped_per_day_and_need_an_assigned_agent(self):
        self.b.events.sync_incidents([self.stuck(1)]);self.now[0]=2000.0
        self.b.jobs["j1"]={"job_id":"j1","ownership_id":"k"*64,"status":"running","phase":"x","started_at":10.0}
        log=self.b.events
        with unittest.mock.patch.object(ownership,"STEWARD_RUNS_PER_DAY",0):self.assertIsNone(log.queue_run("a",1))
        self.assertIsNotNone(log.queue_run("a",1))
    def test_a_run_may_check_its_fix_but_never_release_install_or_take_over(self):
        self.b._steward_run_chat_add("chat-1")
        for name in ("STEWARD_RUN_NAMES","STEWARD_RUN_WORK","STEWARD_RUN_WRITES"):setattr(self.b,name,getattr(host.Broker,name))
        ask=lambda name,args,chat="chat-1",who={"user_id":"u"}:host.Broker.steward_run_refusal(self.b,name,who,chat,args)
        for name,args in (("build_work",{"action":"begin"}),("build_work",{"action":"check"}),("file_edit",{}),("steward_action",{})):
            self.assertIsNone(ask(name,args),(name,args))
        for name,args in (("build_work",{"action":"finish"}),("build_work",{"action":"check","then_release":True}),("build_work",{"action":"takeover"}),
                          ("build_work",{"action":"suspend","task_id":"other-task","reason":"x"}),("v3_build_work",{"action":"suspend","task_id":"a"*64}),
                          ("build_work",{"action":"maintenance"}),("build_work",{}),("v3_build_cancel",{}),("live_file_write",{}),("checkout_write",{}),
                          ("v3_production",{}),("build_service_maintenance",{"action":"drain"})):
            self.assertIn("reviewer",ask(name,args)or"",(name,args))
        # Every build_work action that stops, takes, reorders or decides other work, under both names the app and buildctl use.
        for action in ("abandon","suspend","cancel","take_over","recover","handoff","reopen","pause","resume","priority","queue_move","queue_bump",
                       "decide","reconcile","retry_verified_failed_release","retry_packaging_release","check_release_cancel","accept_ui_failure",
                       "ui_waivers","evidence","note_remove","rebuild_checkout","release_claims","acceptance","complete","production_request"):
            for name in ("build_work","v3_build_work"):
                self.assertIn("reviewer",ask(name,{"action":action,"task_id":"other-task"})or"",(name,action))
        self.assertIsNone(ask("build_work",{"action":"finish"},chat="chat-9"))
        self.assertIsNone(ask("build_work",{"action":"finish"},who={"local_caller":True}))
        # Another chat's task by its internal id, which an administrator's request may otherwise name: read, but never changed.
        other,mine="b"*64,"c"*64
        self.b.work.update({other:{"task_id":"other-task","workspace":"chat-9"},mine:{"task_id":"my-fix","workspace":"chat-1"}})
        # Real records are keyed by a hash of user, chat and label; one taken over stays findable by its first chat's label.
        named=lambda chat,label:host.hashlib.sha256(host.canonical(["u",chat,label])).hexdigest()
        self.b.work.update({named("chat-1","my-fix-label"):{"task_id":"my-fix-label","workspace":"chat-1"},
                            named("chat-1","taken-over-task"):{"task_id":"taken-over-task","workspace":"chat-9"},
                            named("chat-9","their-own-task"):{"task_id":"their-own-task","workspace":"chat-9"}})
        for name,args in [(name,{"action":action})for name in("build_work","v3_build_work")for action in("check","rebase","reserve","continue")]+[("v3_source_apply",{})]:
            for label in ("taken-over-task","their-own-task","no-such-task","bad label"):
                self.assertIn("only its own task",ask(name,{**args,"task_id":label})or"",(name,args,label))
            self.assertIsNone(ask(name,{**args,"task_id":"my-fix-label"}),(name,args))
        self.assertIn("only its own task",ask("file_edit",{"broker_id":"taken-over-task"}))
        for args in ({"broker_id":"my-fix-label"},{"broker_id":"new"},{}):self.assertIsNone(ask("file_edit",args))
        for action in ("begin","create"):
            self.assertIsNone(ask("build_work",{"action":action,"task_id":"a-new-task"}))
            for taken in (other,"taken-over-task"):self.assertIn("only its own task",ask("build_work",{"action":action,"task_id":taken})or"",(action,taken))
            for status in ("open","closed"):  # closed as soon as its release is queued
                self.b.work["d"*64]={"task_id":"their-used-name","workspace":"chat-9","status":status}
                self.assertIn("only its own task",ask("build_work",{"action":action,"task_id":"their-used-name"})or"",(action,status))
        for action in ("check","reserve","heartbeat","continue","rebase"):
            for name in ("build_work","v3_build_work"):
                self.assertIn("only its own task",ask(name,{"action":action,"task_id":other})or"",(name,action))
                self.assertIsNone(ask(name,{"action":action,"task_id":mine}),(name,action))
        for name,field in (("v3_source_apply","task_id"),("v3_cargo_task","task_id"),("file_edit","broker_id"),("file_write","broker_id")):
            self.assertIn("only its own task",ask(name,{field:other})or"",name);self.assertIsNone(ask(name,{field:mine}),name)
        for args in ({"action":"status","task_id":other},{"action":"note","task_id":mine,"to":"other-task"}):self.assertIsNone(ask("build_work",args))
        # A restarted broker, without its event log, still knows the chat.
        self.b.__dict__.pop("_run_chats");self.b.events=None
        self.assertIn("reviewer",ask("build_work",{"action":"finish"}))
        self.assertIsNone(ask("build_work",{"action":"finish"},chat="chat-9"))
    def test_a_run_chat_is_kept_whole_after_a_write_that_broke_off(self):
        (Path(self.dir.name)/"steward-run-chats.txt").write_text("chat-0\nchat-half")
        self.b._steward_run_chat_add("chat-1");self.b.__dict__.pop("_run_chats")
        self.assertEqual(self.b._steward_run_chats(),{"chat-0","chat-half","chat-1"})
    def test_a_request_that_read_the_list_earlier_does_not_undo_a_new_run(self):
        # Right after a restart: a chat request has read the file, and the run is added before it stores what it read.
        path=Path(self.dir.name)/"steward-run-chats.txt";path.write_text("chat-0\n")
        def read_text():
            text=path.read_text();self.b.work_dir=Path(self.dir.name);self.b._steward_run_chat_add("chat-1");return text
        self.b.work_dir=type("Slow",(),{"__truediv__":lambda _,name:types.SimpleNamespace(read_text=read_text)})()
        self.assertIn("chat-1",self.b._steward_run_chats());self.assertIn("chat-1",self.b._steward_run_chats())
    def test_an_unreadable_list_of_run_chats_stops_releases_from_chats_and_new_runs_only(self):
        for name in ("STEWARD_RUN_NAMES","STEWARD_RUN_WORK","STEWARD_RUN_WRITES"):setattr(self.b,name,getattr(host.Broker,name))
        (Path(self.dir.name)/"steward-run-chats.txt").mkdir()
        ask=lambda args,chat="chat-9",who={"user_id":"u"}:host.Broker.steward_run_refusal(self.b,"build_work",who,chat,args)
        self.assertIn("cannot be read",ask({"action":"finish"}))
        self.assertIsNone(ask({"action":"check"}))
        # Any chat may be a run now, so none changes another chat's task either.
        self.b.work["b"*64]={"task_id":"other-task","workspace":"chat-7"}
        self.assertIn("only its own task",ask({"action":"rebase","task_id":"b"*64})or"")
        self.assertIsNone(ask({"action":"rebase","task_id":"b"*64},chat="chat-7"))
        self.assertIsNone(ask({"action":"finish"},who={"local_caller":True}))
        for app in host.APP_WORKSPACES:self.assertIsNone(ask({"action":"finish"},chat=app))
        # The app's own callers keep these ids; one that changes there must change here.
        root=Path(host.__file__).resolve().parent.parent
        for file in ("src/live_files.rs","crates/modules/administration/src/app_defaults.rs"):
            self.assertTrue(any(app in(root/file).read_text()for app in host.APP_WORKSPACES),file)
        with self.assertRaises(ValueError):self.b._steward_run_chat_add("chat-1")
        log=self.b.events;log.sync_incidents([self.stuck(1)]);self.now[0]=2000.0;run=log.queue_run("a",1)
        self.b.administrator=lambda trusted:True
        with self.assertRaises(ValueError):
            host.Broker.audit_request(self.b,{},{"action":"steward_ack","launch_id":run,"session_id":"chat-1"},{"user_id":"u"},"w")
        self.assertEqual(([r["id"]for r in log.pending_runs()],log.incident(1)["steward_session_id"]),([run],None))
    def test_a_note_from_the_app_ends_the_run_and_links_no_chat(self):
        log=self.b.events;log.sync_incidents([self.stuck(1)]);self.now[0]=2000.0;self.assertIsNotNone(log.queue_run("a",1));self.now[0]=2001.0
        self.b.steward_action({"administrator":True},host.ADMIN_WORKSPACE,{"incident_id":1,"action":"record","reason":"No run started: turn shell off"})
        self.assertEqual((log.pending_runs(),log.incident(1)["steward_session_id"],log.incident(1)["steward_action"]),
                         ([],None,"record: No run started: turn shell off"))
    def test_no_run_starts_for_a_problem_its_owner_was_told_to_solve(self):
        log=self.b.events;log.sync_incidents([self.stuck(1,"check_dropped")])
        log.note_action(1,"note_owner: run the check again",None,None);self.now[0]=9000.0
        self.assertIsNone(log.queue_run("a",1))
        log.note_action(1,"resubmit_check: runs again",None,None);self.now[0]=18000.0
        self.assertIsNotNone(log.queue_run("a",1))
    def test_a_dropped_check_of_a_changed_draft_is_not_run_again_and_its_owner_is_told(self):
        self.b.STEWARD_AUTO=host.Broker.STEWARD_AUTO;self.inputs[0]="c"*64
        self.b.jobs["j0"]={"job_id":"j0","ownership_id":"k"*64,"task_id":"t1","operation":"check","inputs_sha256":"i"*64,"status":"interrupted",
                           "created_at":700.0,"finished_at":800.0}
        self.b.work["k"*64]["last_check_job_id"]="j0"
        [one]=self.b.steward_detect(now=1000.0);self.b.steward_detect(now=1060.0)
        self.assertEqual((len(self.b.jobs),len(self.board),self.kicks),(1,1,[]))
        self.assertIn("Run the check again",self.board[0]["text"])
        self.assertTrue(self.b.events.incident(one)["steward_action"].startswith("note_owner: "))
    def test_kick_queue_runs_the_scheduler_for_a_job_queued_while_idle(self):
        self.b.jobs["j1"]={"job_id":"j1","ownership_id":"k"*64,"status":"queued","phase":"queued","created_at":700.0}
        opened=self.b.steward_detect(now=1000.0)
        admin={"administrator":True,"session_name":"Steward"}
        def start():self.b.jobs["j1"]["status"]="running"
        self.b._start_next=start
        result=self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"kick_queue","reason":"Idle broker"})
        self.assertEqual((result["job"],self.board),({"job_id":"j1","status":"running"},[]))
        self.assertEqual(self.b.events.incident(opened[0])["steward_action"],"kick_queue: Idle broker (job j1, now running)")
        with self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",{"incident_id":opened[0],"action":"kick_queue","reason":"again"})
    def test_link_fix_ties_an_incident_to_its_fix_task_and_shows_that_tasks_release_commit(self):
        self.b.events.sync_incidents([{"rule":"wait_other","key":"wait_other:t1","since":900.0,"summary":"waits","task":"t1","detail":{}}])
        admin={"administrator":True,"session_name":"Steward"}
        for bad in ({"incident_id":1,"action":"link_fix","reason":"x"},{"incident_id":1,"action":"link_fix","reason":"x","target_task_id":"nobody"}):
            with self.subTest(bad),self.assertRaises(ValueError):self.b.steward_action(admin,"steward-ws",bad)
        self.b.work["f"*64]={"task_id":"fix-wait","key":"f"*64,"status":"open","mode":"isolated"}
        result=self.b.steward_action(admin,"steward-ws",{"incident_id":1,"action":"link_fix","reason":"Claim waits keep recurring","target_task_id":"fix-wait"})
        self.assertEqual((result["recorded"],self.board),(True,[]))
        page=self.b.steward_request("broker_incidents",admin,"steward-ws",{"state":"all","rule":"wait_other","task_id":"t1"})
        self.assertEqual({k:page["incidents"][0][k]for k in ("fix_task","fix_task_state","fix_commit")},
                         {"fix_task":"fix-wait","fix_task_state":"open","fix_commit":None})
        self.b.jobs["r0"]={"job_id":"r0","task_id":"fix-wait","operation":"check","status":"completed","commit":"no"}
        self.b.jobs["r1"]={"job_id":"r1","task_id":"fix-wait","operation":"release","status":"completed","finished_at":1200.0,
                           "rebuild_closeout":{"commit":"c"*40}}
        self.b.work["f"*64]["status"]="closed"
        page=self.b.steward_request("broker_incidents",admin,"steward-ws",{"state":"all"})
        self.assertEqual((page["incidents"][0]["fix_task_state"],page["incidents"][0]["fix_commit"],page["history"][0]["with_fix_task"]),
                         ("closed","c"*40,1))
        with self.assertRaises(ValueError):self.b.steward_request("broker_incidents",admin,"steward-ws",{"fix":1})

class TakeOverRebindTests(unittest.TestCase):
    """take_over records the taking chat on the task: that chat finds it by label, the creating chat is refused."""
    def key(self,user,workspace,label):return host.hashlib.sha256(host.canonical([user,workspace,label])).hexdigest()
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup)
        real=self.key("u1","old-chat","rebind-task")
        self.item={"task_id":"rebind-task","user_id":"u1","workspace":"old-chat","key":real,"status":"open","mode":"isolated","summary":"s"}
        self.b=types.SimpleNamespace(work=host.WorkTable({real:self.item}),work_dir=Path(self.dir.name),_incoming_lease=lambda trusted:None,
            scheduler=types.SimpleNamespace(write_record=lambda path,state:Path(path).write_text(json.dumps(state)),failed_release=lambda item:False))
        self.b.broker_arguments=types.MethodType(host.Broker.broker_arguments,self.b)
    def review(self,workspace):
        return self.b.broker_arguments({"name":"build_work","trusted":{"user_id":"u1"},"workspace":workspace},{"action":"review","broker_id":"rebind-task"})
    def test_the_taking_chat_finds_the_task_by_label_and_the_creating_chat_is_refused(self):
        with self.assertRaises(ValueError)as unknown:self.review("new-chat")
        self.assertIn("Unknown Broker ID",str(unknown.exception))
        self.item["workspace"]="new-chat";self.b.work.alias(self.item)
        args,context=self.review("new-chat")
        self.assertEqual((args["task_id"],context["broker_id"],context["state"]),("rebind-task","rebind-task","open"))
        new=self.key("u1","new-chat","rebind-task")
        self.assertIs(self.b.work.get(new),self.item);self.assertIs(self.b.work[new],self.item);self.assertIn(new,self.b.work)
        self.assertIs(self.b.work[self.item["key"]],self.item)
        with self.assertRaises(ValueError)as refused:self.review("old-chat")
        self.assertIn("was taken over by another chat",str(refused.exception))
    def test_reopen_without_broker_id_continues_the_current_task(self):
        self.review("old-chat");self.item["status"]="closed"
        args,context=self.b.broker_arguments({"name":"build_work","trusted":{"user_id":"u1"},"workspace":"old-chat"},
                                             {"action":"reopen","expected_revision":3,"expected_epoch":1})
        self.assertEqual((args["task_id"],context["broker_id"]),("rebind-task","rebind-task"))
    def test_lookups_after_take_over_return_the_task_own_key_for_its_draft_folder(self):
        self.item["workspace"]="new-chat";self.b.work.alias(self.item)
        lookup=types.MethodType(host.Broker._task_lookup,self.b);trusted={"user_id":"u1"}
        self.assertEqual(lookup("rebind-task",trusted,"new-chat"),(self.item["key"],self.item))
        self.assertEqual(lookup(self.key("u1","new-chat","rebind-task"),trusted,"new-chat"),(self.item["key"],self.item))
        self.assertEqual(lookup("rebind-task",trusted,"other-chat")[1],None)
    def test_aliases_rebuild_from_the_saved_table_which_saves_as_plain_json(self):
        moved=dict(self.item,workspace="new-chat")
        saved=json.loads(host.canonical(host.WorkTable({moved["key"]:moved})))
        self.assertEqual(list(saved),[moved["key"]])
        table=host.WorkTable(saved)
        self.assertEqual(table.get(self.key("u1","new-chat","rebind-task"))["workspace"],"new-chat")
        self.assertIsNone(table.get(self.key("u1","other-chat","rebind-task")))
        self.assertEqual(host.WorkTable({self.item["key"]:self.item}).aliases,{})

if __name__=="__main__":unittest.main()
