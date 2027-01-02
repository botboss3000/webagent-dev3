"""Broker boundary regressions for ownership, retries, publication and corrections."""
import hashlib,importlib.util,json,os,subprocess,tempfile,threading,time,unittest,uuid
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures

class SchedulerBrokerTests(unittest.TestCase):
    """Exercise the actual broker handlers with durable SQLite and real checked source patches."""
    def setUp(self):
        self.temporary=tempfile.TemporaryDirectory();self.root=Path(self.temporary.name)
        self.runner=fixtures.FakeRunner();self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n"})
        self.broker=fixtures.host.Broker(self.root/"jobs",self.runner);self.broker.scheduler.mode="enforce"
        self.workspace=str(uuid.uuid4())
        self.trusted={"user_id":"codex-local","session_id":self.workspace,"local_caller":True,
            "lease_until":time.time()+120,"access_fingerprint":"f"*64}
        self.counter=0
    def tearDown(self):
        """Stop fixture threads and remove only fixture state."""
        self.broker.shutdown();self.temporary.cleanup()
    def call(self,name,args):
        """Enter the normal authenticated broker transport boundary."""
        return self.broker.handle({"name":name,"arguments":args,"trusted":self.trusted,"workspace":self.workspace})
    def begin(self,label):
        """Create an isolated source task through the existing broker API."""
        result=self.call("build_work",{"action":"begin","task_id":label,"summary":"Scheduler fixture"})
        key=hashlib.sha256(fixtures.host.canonical(["codex-local",self.workspace,label])).hexdigest()
        return self.broker.work[key]
    def action(self,label,action,**args):
        """Capture the current CAS revision, preserving the original request for retry tests."""
        item=next(i for i in self.broker.work.values()if i["task_id"]==label)
        value=self.broker.scheduler.store.get(item["key"]);self.counter+=1
        request={"task_id":label,"action":action,"request_id":"broker-fixture-"+str(self.counter),
            "expected_revision":value["revision"],"expected_epoch":value["epoch"],**args}
        return self.call("build_work",request),request
    def finished(self,label,state="complete"):
        """Close a fixture task as if released and pruned: no claims, settled, source tree removed."""
        import shutil
        item=self.begin(label);item["status"]="closed"if state=="complete"else"abandoned"
        shutil.rmtree(Path(item["workspace_path"]).parent,ignore_errors=True)
        with self.broker.scheduler.store.transaction()as db:db.execute("UPDATE tasks SET state=? WHERE id=?",(state,item["key"]))
        return item["key"]
    def test_refused_ownership_fence_names_the_values_one_retry_needs(self):
        item=self.begin("fence-values-task");value=self.broker.scheduler.store.get(item["key"])
        current="expected_revision=%d expected_epoch=%d"%(value["revision"],value["epoch"])
        reserve={"action":"reserve","task_id":item["task_id"],"paths":["README.md"]}
        with self.assertRaisesRegex(ValueError,"revision and epoch required: also send "+current):
            self.call("build_work",{**reserve,"request_id":"fence-missing"})
        with self.assertRaisesRegex(ValueError,"Stale ownership revision or epoch: this task is now at "+current):
            self.call("build_work",{**reserve,"request_id":"fence-stale","expected_revision":value["revision"]+7,"expected_epoch":value["epoch"]})
        result=self.call("build_work",{**reserve,"request_id":"fence-retry","expected_revision":value["revision"],"expected_epoch":value["epoch"]})
        self.assertTrue(result["acquired"])
    def test_heartbeat_without_fence_uses_current_values(self):
        """Any call renews liveness, so a heartbeat needs no revision/epoch; a stale pair is still refused."""
        item=self.begin("heartbeat-unfenced");before=self.broker.scheduler.store.get(item["key"])
        result=self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-unfenced-1"})
        self.assertGreaterEqual(result["revision"],before["revision"])
        with self.assertRaisesRegex(ValueError,"Stale ownership revision or epoch"):
            self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-stale-1",
                "expected_revision":before["revision"]+7,"expected_epoch":before["epoch"]})
    def test_a_heartbeat_cannot_keep_an_idle_task_alive(self):
        """12-24: detached heartbeat loops kept eight abandoned tasks looking busy, so stale-task pruning skipped them."""
        scheduler=self.broker.scheduler;item=self.begin("idle-heartbeat");day=86400
        beat=lambda n:self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"idle-heartbeat-%d"%n})
        beat(1)
        item["created_at"]=item["last_activity_at"]=time.time()-day-60
        with scheduler.store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=? WHERE id=?",(time.time()-500,item["key"]))
        before=scheduler.store.get(item["key"])["heartbeat"]
        with self.assertRaisesRegex(ValueError,"^"+fixtures.host.scheduler_module.HEARTBEAT_ENDED):beat(2)
        self.assertEqual(scheduler.store.get(item["key"])["heartbeat"],before)  # the refused call renews nothing either
        # A job that still runs is work, whoever sent the heartbeat.
        with patch.object(scheduler,"unsettled",return_value=[{"job_id":"running"}]):beat(3)
        # So is a place in the queue for claims.
        value=scheduler.store.get(item["key"])
        with patch.object(scheduler.store,"get",return_value={**value,"requested":["path:README.md"]}):self.assertIsNone(scheduler.idle_refusal(item))
        # recover takes the task up again: heartbeats count from then.
        self.action("idle-heartbeat","recover");beat(4)
        self.assertLess(time.time()-item["last_activity_at"],60)
    def test_a_release_moving_a_draft_is_not_work_on_it(self):
        item=self.begin("moved-draft");self.broker._save_work()
        item["last_activity_at"]=worked=time.time()-5000
        item.update(base_inputs_sha256="b"*64,broker_moves=[{"from":"a","to":"b"}],checks_carried={"inputs_sha256":"b"},
            conflicts_told={"v3/README.md":{}})
        self.broker._save_work();self.assertEqual(item["last_activity_at"],worked)
        item["queued_patch"]={"patch":"p"};self.broker._save_work();self.assertGreater(item["last_activity_at"],worked)
        item["last_activity_at"]=worked;item["queued_patch"]["fit"]={"fits":True};item["orphan_notice"]={"at":1}
        self.broker._save_work();self.assertEqual(item["last_activity_at"],worked)
        item["summary"]="edited";self.broker._save_work();self.assertGreater(item["last_activity_at"],worked)
    def test_a_suspended_task_stays_on_the_builds_page_as_suspended(self):
        item=self.begin("set-aside");self.begin("claimless-only");self.broker._save_work()
        item["last_activity_at"]=worked=time.time()-3*86400
        self.call("build_work",{"action":"suspend","task_id":"set-aside"})
        listing=self.broker._describe_task_rows(self.broker.scheduler.list(self.trusted,self.workspace,True))
        self.assertEqual([(r["label"],r["suspended"],r["last_activity_at"])for r in listing["tasks"]],[("set-aside",True,worked)])
        self.assertEqual(self.broker.scheduler.list(self.trusted,self.workspace)["tasks"],[])
    def journal_files(self):
        folder=self.broker.work_dir/"scheduler-requests"
        return sorted(folder.glob("*.json"))if folder.exists()else[]
    def test_heartbeat_writes_no_request_journal_and_a_replay_is_harmless(self):
        """HEARTBEAT LOCK 12-21: a heartbeat renews liveness through the store alone; other actions still journal."""
        item=self.begin("heartbeat-fast");before=set(self.journal_files())
        value=self.broker.scheduler.store.get(item["key"])
        fenced={"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-fast-1",
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        first=self.call("build_work",fenced)
        self.assertEqual(set(self.journal_files()),before)
        # The same request again (a client retry) returns the first result from the store's receipt.
        self.assertEqual(self.call("build_work",fenced),first)
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["revision"],first["revision"])
        # An unfenced heartbeat is filled from the current values; its resend with the same request ID differs
        # only there and gets its first result back (12-21: such resends were "Request ID reused", 30 beats lost).
        unfenced={"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-fast-u"}
        first_unfenced=self.call("build_work",unfenced)
        self.assertEqual(self.call("build_work",unfenced),first_unfenced)
        self.assertEqual(set(self.journal_files()),before)
        # A new heartbeat renews the time only (#404: it keeps the revision, so it never makes a take-over stale).
        later=self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-fast-2"})
        self.assertEqual(later["revision"],first_unfenced["revision"])
        self.assertGreaterEqual(self.broker.scheduler.store.get(item["key"])["heartbeat"],value["heartbeat"])
        # A claim change in the same handler still writes its intent/completion record, and moves the revision.
        self.action("heartbeat-fast","reserve",paths=["README.md"])
        self.assertEqual(len(set(self.journal_files())-before),1)
        # Now the old pair is stale and refused.
        with self.assertRaisesRegex(ValueError,"Stale ownership revision or epoch"):
            self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-fast-3",
                "expected_revision":first["revision"],"expected_epoch":first["epoch"]})
    def test_startup_closes_a_heartbeat_left_pending_by_a_restart_but_keeps_other_pending_records(self):
        """12-21: a beat interrupted by the 04:43 restart stayed pending and fenced its task until recovery."""
        scheduler=self.broker.scheduler;item=self.begin("heartbeat-interrupted");other=self.begin("claim-interrupted")
        owner=scheduler.owner(self.trusted,self.workspace)
        def pending_record(task,args,action=None):
            value=scheduler.store.get(task["key"])
            args={**args,"expected_revision":value["revision"],"expected_epoch":value["epoch"]}
            digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,args]).encode()).hexdigest()
            path=scheduler.journal_path(owner,args["request_id"],task["key"])
            record={"digest":digest,"state":"pending","request_id":args["request_id"],"task_key":task["key"],"value":value,"previous_job":None}
            if action:record["action"]=action
            scheduler.write_record(path,record);return path
        # A record written before 12-21 (no action field), recognised by its recomputed digest.
        beat=pending_record(item,{"action":"heartbeat","task_id":item["task_id"],"request_id":"beat-before-restart"})
        claim=pending_record(other,{"action":"reserve","task_id":other["task_id"],"request_id":"claim-before-restart","paths":["README.md"]},"reserve")
        self.assertTrue(scheduler.pending(item["key"]));self.assertTrue(scheduler.pending(other["key"]))
        self.assertEqual(scheduler.close_interrupted_heartbeats(),["beat-before-restart"])
        self.assertEqual(json.loads(beat.read_text())["state"],"abandoned")
        self.assertIsNone(scheduler.pending(item["key"]))
        self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"beat-after-restart"})
        # The claim's record still needs its recovery.
        self.assertEqual(json.loads(claim.read_text())["state"],"pending");self.assertTrue(scheduler.pending(other["key"]))
    def test_startup_reads_only_recent_journal_records(self):
        """12-21: parsing all ~207,000 records at startup took 47 s and failed an install's health test (dc5ec0ff)."""
        import os
        from unittest.mock import patch
        scheduler=self.broker.scheduler;item=self.begin("heartbeat-old-record")
        owner=scheduler.owner(self.trusted,self.workspace)
        value=scheduler.store.get(item["key"])
        path=scheduler.journal_path(owner,"beat-long-ago",item["key"])
        scheduler.write_record(path,{"digest":"x","state":"pending","request_id":"beat-long-ago","task_key":item["key"],"value":value,"action":"heartbeat"})
        old=time.time()-scheduler.INTERRUPTED_BEAT_SECONDS-60;os.utime(path,(old,old))
        reads=[]
        real=Path.read_text
        def counted(self,*args,**kwargs):
            reads.append(self.name);return real(self,*args,**kwargs)
        with patch.object(Path,"read_text",counted):
            self.assertEqual(scheduler.close_interrupted_heartbeats(),[])
        self.assertNotIn(path.name,reads)  # an old record is not even read at startup
    def test_ownership_uses_wal_and_a_heartbeat_never_leaves_normal_sync_for_a_claim_write(self):
        store=self.broker.scheduler.store
        with store.connect()as db:self.assertEqual(db.execute("PRAGMA journal_mode").fetchone()[0],"wal")
        item=self.begin("heartbeat-sync");used=[]
        original=store.connect
        def connect(sync="FULL"):
            used.append(sync);db=original(sync)
            used.append(db.execute("PRAGMA synchronous").fetchone()[0]);return db
        with patch.object(store,"connect",side_effect=connect):
            self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-sync-1"})
            self.assertIn("NORMAL",used)
            used.clear();self.action("heartbeat-sync","reserve",paths=["README.md"])
        # Every claim write opened its own connection at FULL (2); none reused the heartbeat's NORMAL (1).
        self.assertNotIn("NORMAL",used);self.assertIn(2,used);self.assertNotIn(1,used)
    def test_a_heartbeat_that_revives_an_orphaned_task_commits_at_full_sync(self):
        store=self.broker.scheduler.store;item=self.begin("heartbeat-orphan")
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(item["key"],))
        used=[];original=store.transaction
        def transaction(sync="FULL"):
            used.append(sync);return original(sync)
        with patch.object(store,"transaction",side_effect=transaction):
            self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-orphan-1"})
        self.assertEqual(used,["FULL"]);self.assertEqual(store.get(item["key"])["state"],"waiting")
    def test_a_rollback_journal_database_converts_to_wal_on_open(self):
        import sqlite3
        path=self.root/"legacy.sqlite"
        with sqlite3.connect(path)as db:db.execute("PRAGMA journal_mode=DELETE");db.execute("CREATE TABLE t(x)")
        os.chmod(path,0o600)
        fixtures.host.scheduler_module.ownership.Ownership(path)
        with sqlite3.connect(path)as db:self.assertEqual(db.execute("PRAGMA journal_mode").fetchone()[0],"wal")
    def test_heartbeat_hold_measurement(self):
        """Longest of 100 heartbeats through the broker transport (lock included), next to what the journal
        records it no longer writes would have added (two write_record calls per heartbeat on the same disk)."""
        item=self.begin("heartbeat-measure");times=[]
        for n in range(100):
            started=time.perf_counter()
            self.call("build_work",{"action":"heartbeat","task_id":item["task_id"],"request_id":"heartbeat-measure-%d"%n})
            times.append(time.perf_counter()-started)
        folder=self.broker.work_dir/"scheduler-requests";folder.mkdir(mode=0o700,exist_ok=True);removed=[]
        for n in range(100):
            started=time.perf_counter();path=folder/("measure-%d.json"%n)
            self.broker.scheduler.write_record(path,{"state":"pending"});self.broker.scheduler.write_record(path,{"state":"done"})
            removed.append(time.perf_counter()-started)
        print("\nheartbeat x100: longest %.1f ms, median %.1f ms; removed journal writes per heartbeat: longest %.1f ms, median %.1f ms"
              %(max(times)*1000,sorted(times)[50]*1000,max(removed)*1000,sorted(removed)[50]*1000))
        self.assertEqual(len(times),100)
    def test_housekeeping_reads_the_tasks_table_once_per_pass_not_once_per_task(self):
        """12-21: three loops over ~750 tasks opened ~2,200 SQLite connections per tick under the broker lock."""
        scheduler=self.broker.scheduler;store=scheduler.store
        for n in range(40):self.begin("housekeeping-task-%02d"%n)
        expected=sorted(i["task_id"]for i in self.broker.work.values()if scheduler.live(i.get("key"))or scheduler.holds_queue(i))
        pushed=[];opened=[];original=store.connect
        def connect(*a,**k):
            opened.append(1);return original(*a,**k)
        with patch.object(store,"connect",side_effect=connect),patch.object(scheduler.board,"push",side_effect=pushed.append):
            started=time.perf_counter();scheduler.housekeeping();took=time.perf_counter()-started
        self.assertEqual(sorted(e["label"]for e in pushed[0]),expected)
        print("\nhousekeeping with %d tasks: %d connections, %.1f ms"%(len(self.broker.work),len(opened),took*1000))
        self.assertLess(len(opened),len(self.broker.work))
    def test_housekeeping_opens_no_connection_per_closed_task_and_picks_up_a_reopened_one(self):
        """Closed tasks cost nothing per pass; an open task is still on the board; a reopened one comes back."""
        scheduler=self.broker.scheduler;store=scheduler.store
        closed=[self.finished("housekeeping-closed-%02d"%n)for n in range(30)]
        open_item=self.begin("housekeeping-open");again=self.begin("housekeeping-reopened")
        with store.transaction()as db:db.execute("UPDATE tasks SET state='complete' WHERE id=?",(again["key"],))
        again["status"]="closed"
        def one_pass():
            pushed=[];opened=[];original=store.connect
            def connect(*a,**k):
                opened.append(1);return original(*a,**k)
            with patch.object(store,"connect",side_effect=connect),patch.object(scheduler.board,"push",side_effect=pushed.append):
                scheduler.housekeeping()
            return {e["label"]for e in pushed[0]},len(opened)
        board,opened=one_pass()
        self.assertIn("housekeeping-open",board);self.assertNotIn("housekeeping-reopened",board)
        self.assertFalse(board&{"housekeeping-closed-%02d"%n for n in range(30)})
        self.assertLess(opened,10)  # constant, not one per closed task (32 tasks here)
        # Reopened: the next pass reads the table again and puts it back on the board.
        with store.transaction()as db:db.execute("UPDATE tasks SET state='owned' WHERE id=?",(again["key"],))
        again["status"]="open"
        self.assertIn("housekeeping-reopened",one_pass()[0])
    def test_a_request_right_after_a_lease_expiry_still_sees_it_expired(self):
        """12-21 group F: requests no longer run the whole housekeeping, but the lapse check runs every time."""
        scheduler=self.broker.scheduler;store=scheduler.store
        lapsed=self.begin("housekeeping-lapsed");self.action("housekeeping-lapsed","reserve",paths=["README.md"])
        with store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=? WHERE id=?",(time.time()-7200,lapsed["key"]))
        scheduler.full_pass_at=time.monotonic()  # a full pass just ran: this request gets the light one
        with patch.object(scheduler,"trim_registry",side_effect=AssertionError("full pass on a request")):
            scheduler.housekeeping(full=False)
        self.assertEqual(store.get(lapsed["key"])["state"],"orphaned")
    def test_a_start_pass_inside_the_light_window_frees_a_clock_expired_blocker_and_starts_the_release(self):
        """12-21 group F: _start_next takes the light pass, which still settles claims whose grace ran out by the
        clock, so the queued release starts at that pass without waiting for a full pass."""
        self.assertIn("differs",self.closeout("light-start-blocker",promoted="edited after release\n"))
        blocker=next(i for i in self.broker.work.values() if i["task_id"]=="light-start-blocker")
        scheduler=self.broker.scheduler;store=scheduler.store
        self.broker.jobs[blocker["job_id"]]["finished_at"]=store.clock()
        item=self.begin("light-start-release");self.write(item,"ui/main-panel/light-start.md","fixture\n")
        folder=self.broker.state/str(uuid.uuid4());folder.mkdir()
        (folder/"base.tar").write_bytes(self.runner.blob)
        (folder/"task.tar").write_bytes(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))
        current=store.get(item["key"])
        job={"job_id":folder.name,"task_id":item["task_id"],"user_id":item["user_id"],"workspace":item["workspace"],
             "isolated":True,"status":"queued","operation":"plugin_deploy","created_at":1,"lease_until":time.time()+120,
             "ownership_id":item["key"],"ownership_epoch":current["epoch"]}
        self.broker.jobs[job["job_id"]]=job
        for other in self.broker.jobs.values():other.setdefault("created_at",0)  # the closeout fixture's job has none
        scheduler.full_pass_at=time.monotonic()  # a full pass just ran: the start pass gets the light one
        with patch.object(scheduler,"trim_registry",side_effect=AssertionError("full pass on a start pass")), \
             patch.object(store,"clock",return_value=store.clock()+scheduler.closeout_grace+1), \
             patch.object(self.broker.pool,"submit")as submitted, patch.object(self.broker,"_sync_job",return_value=True):
            with self.broker.lock:self.broker._start_next()
            self.assertEqual(store.get(blocker["key"])["scopes"],[])
            self.assertEqual({c.args[1]["job_id"]for c in submitted.call_args_list},{job["job_id"]})
        self.broker.active_jobs.clear();self.broker.active=None
    def test_two_requests_inside_the_window_run_one_full_pass_and_the_tick_always_runs_it(self):
        scheduler=self.broker.scheduler;scheduler.full_pass_at=0.;full=[]
        with patch.object(scheduler,"trim_registry",side_effect=lambda:full.append(1)):
            scheduler.housekeeping(full=False);scheduler.housekeeping(full=False)
            self.assertEqual(len(full),1)
            with patch.object(fixtures.host.scheduler_module.time,"monotonic",return_value=time.monotonic()+scheduler.housekeeping_full_seconds+1):
                scheduler.housekeeping(full=False)
            self.assertEqual(len(full),2)
            scheduler.housekeeping();self.assertEqual(len(full),3)  # the tick
        # The guard of an edit and the reservations listing take the light pass.
        calls=[]
        with patch.object(scheduler,"housekeeping",side_effect=lambda full=True:calls.append(full)):
            self.call("build_work",{"action":"reservations","task_id":self.begin("housekeeping-listing")["task_id"]})
        self.assertTrue(calls and not any(calls))
    def test_a_pass_touches_every_running_job_in_one_normal_sync_transaction(self):
        """12-21 group J: one FULL-sync transaction per running job held the broker lock 2-3.5 s in start passes."""
        scheduler=self.broker.scheduler;store=scheduler.store
        items=[self.begin("touch-batch-%d"%n)for n in range(3)]
        for item in items:self.action(item["task_id"],"reserve",paths=["README.md"])
        old=time.time()-600
        with store.transaction()as db:db.executemany("UPDATE tasks SET heartbeat=? WHERE id=?",[(old,i["key"])for i in items])
        for n,item in enumerate(items):
            value=store.get(item["key"])
            self.broker.jobs["touch-job-%d"%n]={"job_id":"touch-job-%d"%n,"status":"running","ownership_id":item["key"],"user_id":item["user_id"],
                                               "workspace":item["workspace"],"ownership_epoch":value["epoch"],"lease_until":time.time()+120}
        levels=[];real=store.transaction
        def transaction(sync="FULL"):
            levels.append(sync);return real(sync)
        with patch.object(store,"transaction",side_effect=transaction):
            store.touch_many([(self.broker.jobs["touch-job-%d"%n]["ownership_id"],scheduler.owner({"user_id":i["user_id"]},i["workspace"]),
                               self.broker.jobs["touch-job-%d"%n]["ownership_epoch"])for n,i in enumerate(items)])
        self.assertEqual(levels,["NORMAL"])
        self.assertTrue(all(store.get(i["key"])["heartbeat"]>old+300 for i in items))
        with patch.object(store,"touch_many",wraps=store.touch_many)as touched:
            scheduler.housekeeping(full=False)
        self.assertEqual(touched.call_count,1);self.assertEqual(len(touched.call_args.args[0]),3)
        for n in range(3):self.broker.jobs.pop("touch-job-%d"%n)

    def test_audit_events_are_indexed_and_keep_alive_reads_before_its_write_transaction(self):
        import sqlite3
        store=self.broker.scheduler.store
        with sqlite3.connect(store.path)as db:
            self.assertIn("events_task_at",{r[0]for r in db.execute("SELECT name FROM sqlite_master WHERE type='index'")})
        item=self.begin("housekeeping-keepalive");self.action("housekeeping-keepalive","reserve",paths=["README.md"])
        owner=store.get(item["key"])["owner"];seen=[];original=store.idle
        def idle(db=None):
            seen.append(db);return original(db)
        with patch.object(store,"idle",side_effect=idle):
            store.keep_alive(owner,3600)
        # Called without the write transaction's connection (idle then opens its own read connection).
        self.assertIsNone(seen[0])
    def test_registry_trim_forgets_only_finished_pruned_tasks(self):
        """Old finished tasks leave both registries; open, tree-holding and newest-kept tasks stay."""
        scheduler=self.broker.scheduler;scheduler.registry_keep=1
        old=[self.finished("trim-old-"+str(n),"complete"if n else"abandoned")for n in range(3)]
        open_task=self.begin("trim-open")["key"]
        kept_tree=self.begin("trim-tree");kept_tree["status"]="closed"
        with scheduler.store.transaction()as db:db.execute("UPDATE tasks SET state='complete' WHERE id=?",(kept_tree["key"],))
        with patch.object(scheduler.store,"clock",return_value=time.time()+scheduler.registry_retention+60):
            removed=scheduler.trim_registry()
        self.assertEqual(len(removed),2);self.assertTrue(set(removed)<=set(old))
        for key in removed:
            self.assertNotIn(key,self.broker.work)
            with self.assertRaises(ValueError):scheduler.store.get(key)
            with scheduler.store.connect()as db:
                self.assertEqual(db.execute("SELECT count(*) FROM events WHERE task=?",(key,)).fetchone()[0],0)
        for key in (open_task,kept_tree["key"],*(set(old)-set(removed))):
            self.assertIn(key,self.broker.work);scheduler.store.get(key)
        # A later begin succeeds and nothing further is eligible.
        self.begin("trim-after")
        with patch.object(scheduler.store,"clock",return_value=time.time()+scheduler.registry_retention+7200):
            self.assertEqual(scheduler.trim_registry(),[])
    def test_registry_trim_reads_the_jobs_once_and_finds_each_tasks_own(self):
        """#563 (12-24): every finished task scanned all 7,800 jobs twice, and the hourly pass held the broker lock 20.5 s."""
        scheduler=self.broker.scheduler;scheduler.registry_keep=0
        keys=[self.finished("trim-jobs-"+str(n))for n in range(4)]
        items=[self.broker.work[key]for key in keys]
        base={"user_id":items[0]["user_id"],"workspace":items[0]["workspace"],"status":"completed"}
        jobs={"by-owner":{**base,"ownership_id":keys[0],"task_id":"renamed"},"by-name":{**base,"task_id":items[1]["task_id"]},
              "both":{**base,"ownership_id":keys[1],"task_id":items[1]["task_id"]},"running":{**base,"task_id":items[2]["task_id"],"status":"running"},
              "other-user":{**base,"user_id":"someone","task_id":items[3]["task_id"],"status":"running"}}
        passes=[]
        class Jobs(dict):
            def values(self):passes.append(1);return super().values()
        with patch.object(self.broker,"jobs",Jobs({k:{"job_id":k,**v}for k,v in jobs.items()})):
            of=scheduler.jobs_by_task()
            for item in items:self.assertEqual(of(item),scheduler.task_jobs(item))
            (self.broker.state/"by-owner").mkdir()  # artifacts left: that task stays
            passes.clear()
            with patch.object(scheduler.store,"clock",return_value=time.time()+scheduler.registry_retention+60):
                removed=scheduler.trim_registry()
        self.assertEqual((set(removed),len(passes)),({keys[1],keys[3]},1))
    def test_registry_trim_closes_an_open_audit_question_before_it_forgets_the_task(self):
        """#760: the question stayed open without a task, so nobody could answer it and the app retried it for ever."""
        scheduler=self.broker.scheduler;scheduler.registry_keep=0;store=self.broker.audit
        asking,plain=self.finished("trim-asking"),self.finished("trim-plain")
        audit_id=self.broker.work[asking]["audit_id"]=store.create_audit("trim-asking","chat")["id"]
        self.broker.work[plain]["audit_id"]=store.create_audit("trim-plain","chat")["id"]
        store.snapshot_intent(audit_id,[{"role":"user","text":"x"}],{})
        store.freeze_intent(audit_id,[{"id":"guide","text":"x"}],"broker","frozen")
        card=store.open_card(audit_id,"guide","pre","Which way?",["A","B"])["id"]
        later=time.time()+scheduler.registry_retention+60
        with patch.object(scheduler.store,"clock",return_value=later):
            self.assertEqual(scheduler.trim_registry(),[plain])
        # Closed while its task, and so its chat, is still known; the next trim forgets the task.
        self.assertEqual(store.card(card)["status"],"answered");self.assertIn(asking,self.broker.work)
        with patch.object(scheduler.store,"clock",return_value=later+3601):
            self.assertEqual(scheduler.trim_registry(),[asking])
    def test_registry_trim_waits_for_age_until_high_water(self):
        """Recent finished tasks stay below the high-water mark and go once the registry fills."""
        scheduler=self.broker.scheduler;scheduler.registry_keep=0
        key=self.finished("trim-recent")
        self.assertEqual(scheduler.trim_registry(),[]);self.assertIn(key,self.broker.work)
        scheduler.registry_high_water=1
        self.assertEqual(scheduler.trim_registry(),[key]);self.assertNotIn(key,self.broker.work)
    def write(self,item,path,text):
        """Apply a checked patch with the exact current task digest."""
        tree=Path(item["workspace_path"]).parent
        digest=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree));self.counter+=1
        return self.call("file_write",{"task_id":item["task_id"],"path":path,"content":text,
            "expected_inputs_sha256":digest,"request_id":"source-fixture-"+str(self.counter)})
    def publish(self,item):
        """Construct a synchronized terminal fixture receipt and commit its actual promoted bytes."""
        tree=Path(item["workspace_path"]).parent;blob=self.broker.scheduler_task_snapshot(tree)
        files=self.broker.scheduler_entries(blob);job_id=str(uuid.uuid4());folder=self.broker.state/job_id;folder.mkdir()
        (folder/"candidate.tar").write_bytes(blob);(folder/"task.tar").write_bytes(blob)
        live=self.root/"live";live.mkdir(exist_ok=True)
        for name,(_,body)in files.items():
            if name.startswith("v3/"):
                target=live/name[3:];target.parent.mkdir(parents=True,exist_ok=True);target.write_bytes(body)
        self.runner.source=live;self.runner.blob=blob
        def git(*args):
            return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Scheduler fixture")
        git("add","README.md");git("commit","-qm","fixture publication");commit=git("rev-parse","HEAD")
        job={"job_id":job_id,"task_id":item["task_id"],"user_id":item["user_id"],"workspace":item["workspace"],
            "status":"completed","synchronization":{"status":"synchronized"},"changed_paths":["v3/README.md"],
            "inputs_sha256":self.broker.scheduler_digest(blob),"operation":"plugin_deploy","rust_tests":{"status":"not_required"}}
        self.broker.jobs[job_id]=job;item.update(status="closed",job_id=job_id);self.broker._save_work()
        return job,commit
    def closeout(self,label,healthy=True,promoted="rebuilt\n",closer="_rebuild_closeout",fails=False,**extra):
        """Close a completed fixture release through the broker's own commit-and-release path."""
        item=self.begin(label);self.write(item,"README.md","rebuilt\n")
        tree=Path(item["workspace_path"]).parent;blob=self.broker.scheduler_task_snapshot(tree)
        live=self.root/"live";live.mkdir();(live/"README.md").write_text("original\n")
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        git("add","README.md");git("commit","-qm","before rebuild")
        (live/"README.md").write_text(promoted)  # promoted checkout bytes, not yet committed
        self.runner.release_healthy=lambda:healthy
        self.runner.source=live;self.runner.blob=blob
        job_id=str(uuid.uuid4());folder=self.broker.state/job_id;folder.mkdir()
        (folder/"candidate.tar").write_bytes(blob);(folder/"task.tar").write_bytes(blob)
        job={"job_id":job_id,"task_id":item["task_id"],"user_id":item["user_id"],"workspace":item["workspace"],"status":"completed",
             "synchronization":{"status":"synchronized"},"changed_paths":["v3/README.md"],"inputs_sha256":self.broker.scheduler_digest(blob),
             "operation":"plugin_deploy","rust_tests":{"status":"not_required"},"release_mode":"dev","access_fingerprint":"f"*64,**extra}
        self.broker.jobs[job_id]=job;item.update(status="closed",job_id=job_id);self.broker._save_work()
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        def commit(paths,message):
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live)}):return fixtures.host.Runner.commit_release(runner,paths,message)
        self.runner.commit_release=commit
        with patch.object(self.broker,"_start_next"):getattr(self.broker,closer)(job)
        if fails or not healthy or promoted!="rebuilt\n":
            self.assertEqual(job["rebuild_closeout"]["status"],"failed",job["rebuild_closeout"])
            if not fails:self.assertEqual(git("log","-1","--format=%s"),"before rebuild")  # fails: refused after its commit
            return job["rebuild_closeout"]["reason"]
        self.assertEqual(job["rebuild_closeout"]["status"],"complete",job["rebuild_closeout"])
        self.assertEqual(git("show","HEAD:README.md"),"rebuilt");self.assertIn(job_id,git("log","-1","--format=%s"))
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
        self.assertEqual(self.broker._view(job)["rebuild_closeout"]["status"],"complete")
        return git("log","-1","--format=%B")
    def test_a_shared_file_another_commit_changed_closes_and_frees_the_claims(self):
        """12-22 memory-wipe-on: its doc row was committed by the live committer and a later release added a row to the
        same doc. The close-out accepted it, committed, then the claim release refused "Promoted source changed after
        release" and stranded the claims. Both steps now use one rule; the whole close (commit and claims) runs here."""
        import io,tarfile
        original="top\nrow A old\nmiddle\nbottom\n";mine="top\nrow A new\nmiddle\nbottom\n"
        later="top\nrow A new\nmiddle\nrow B from a later release\nbottom\n"
        item=self.begin("shared-closeout-task");self.write(item,"README.md",mine)
        tree=Path(item["workspace_path"]).parent;blob=self.broker.scheduler_task_snapshot(tree)
        def with_readme(body):
            out=io.BytesIO()
            with tarfile.open(fileobj=io.BytesIO(blob))as source,tarfile.open(fileobj=out,mode="w")as target:
                for member in source.getmembers():
                    data=body.encode()if member.name=="v3/README.md"else source.extractfile(member).read()
                    member.size=len(data);target.addfile(member,io.BytesIO(data))
            return out.getvalue()
        live=self.root/"live";live.mkdir()
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        (live/"README.md").write_text(original);(live/"other.txt").write_text("x\n");git("add","-A");git("commit","-qm","base")
        # The release's own change, committed by the live committer, then a later release's row on top.
        (live/"README.md").write_text(later);git("add","README.md");git("commit","-qm","Live config edit and later release")
        self.runner.release_healthy=lambda:True;self.runner.source=live;self.runner.blob=blob
        job_id=str(uuid.uuid4());folder=self.broker.state/job_id;folder.mkdir()
        (folder/"candidate.tar").write_bytes(blob);(folder/"task.tar").write_bytes(blob)
        (folder/"publication-base.tar").write_bytes(with_readme(original))
        job={"job_id":job_id,"task_id":item["task_id"],"user_id":item["user_id"],"workspace":item["workspace"],"status":"completed",
             "synchronization":{"status":"synchronized"},"changed_paths":["v3/README.md"],"inputs_sha256":self.broker.scheduler_digest(blob),
             "operation":"plugin_deploy","rust_tests":{"status":"not_required"},"release_mode":"dev","access_fingerprint":"f"*64}
        self.broker.jobs[job_id]=job;item.update(status="closed",job_id=job_id);self.broker._save_work()
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        def commit(paths,message):
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live)}):return fixtures.host.Runner.commit_release(runner,paths,message)
        self.runner.commit_release=commit
        with patch.dict(fixtures.host.CONFIG,{"service_home":str(self.root)}),patch.object(self.broker,"_start_next"):
            self.broker._rebuild_closeout(job)
        self.assertEqual(job["rebuild_closeout"]["status"],"complete",job["rebuild_closeout"])
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
        self.assertEqual(git("show","HEAD:README.md")+"\n",later)
    def test_owner_abandon_retries_a_committed_release_with_orphaned_claims(self):
        """12-22 memory-wipe-on: the close-out committed the files, then claim release refused and the claims were
        left orphaned. The owner's abandon (no reason) retries: no new or empty commit, claims released, task complete."""
        live=self.root/"live"
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,check=True).stdout.decode().strip()
        with patch.object(self.broker.scheduler,"verified",side_effect=ValueError("Promoted source changed after release")):
            self.assertIn("Promoted source changed",self.closeout("committed-orphan-task",fails=True))
        item=next(i for i in self.broker.work.values() if i["task_id"]=="committed-orphan-task")
        store=self.broker.scheduler.store
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(item["key"],))
        self.assertTrue(store.get(item["key"])["scopes"])
        head,count=git("rev-parse","HEAD"),git("rev-list","--count","HEAD")
        self.assertEqual(git("show","HEAD:README.md"),"rebuilt")  # the first attempt already committed the files
        # The owner first recovers the orphaned task (abandon alone answers "Task is orphaned, not owned"), then abandons.
        value=store.get(item["key"])
        recovered=self.call("build_work",{"action":"recover","task_id":"committed-orphan-task","request_id":"recover-committed-orphan",
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]})
        self.assertIn("revived",recovered["effect"])
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{"action":"abandon","task_id":"committed-orphan-task"})
        self.assertEqual(result["closeout"]["status"],"complete",result)
        self.assertEqual((git("rev-parse","HEAD"),git("rev-list","--count","HEAD")),(head,count))  # no new or empty commit
        self.assertEqual(result["closeout"]["commit"],head)
        self.assertEqual(store.get(item["key"])["scopes"],[])
        self.assertEqual(item["status"],"closed")
    def test_owner_abandon_keeps_orphaned_claims_on_an_unexplained_difference(self):
        with patch.object(self.broker.scheduler,"verified",side_effect=ValueError("Promoted source changed after release")):
            self.closeout("stray-orphan-task",fails=True)
        item=next(i for i in self.broker.work.values() if i["task_id"]=="stray-orphan-task")
        store=self.broker.scheduler.store
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(item["key"],))
        (self.root/"live"/"README.md").write_text("edited by hand after the commit\n")
        value=store.get(item["key"])
        self.call("build_work",{"action":"recover","task_id":"stray-orphan-task","request_id":"recover-stray-orphan",
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]})
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{"action":"abandon","task_id":"stray-orphan-task"})
        self.assertEqual(result["closeout"]["status"],"failed",result)
        self.assertIn("differs",result["closeout"]["reason"])
        self.assertTrue(store.get(item["key"])["scopes"])
    def test_an_unexplained_shared_file_edit_still_keeps_the_claims(self):
        self.assertIn("differs",self.closeout("stray-closeout-task",promoted="edited by hand after release\n"))
    def test_rebuild_closeout_commits_released_paths_and_releases_claims(self):
        """A completed rebuild commits exactly its released bytes; the broker's verification then frees the task."""
        subject=self.closeout("rebuild-closeout-task",rebuild={"request_id":"rebuild-closeout","mode":"dev","requested_by":"local-operator"})
        self.assertTrue(subject.startswith("Rebuild current checkout (dev)"),subject)
    def test_a_task_closed_by_hand_first_records_the_commit_it_has(self):
        """#559: a merged build closes its members one after another; a session that committed and closed its own task
        first left "Explicit held scopes required" on the release, so its card never learned the commit."""
        self.closeout("hand-closed-task");store=self.broker.scheduler.store
        item=next(i for i in self.broker.work.values()if i["task_id"]=="hand-closed-task");job=self.broker.jobs[item["job_id"]]
        commit=job["rebuild_closeout"]["commit"];closed=store.get(item["key"])
        def again(**patches):
            job.pop("rebuild_closeout",None);item.pop("release_commit",None)
            with patch.object(self.broker,"_start_next"),patch.object(self.broker,"_remerge_open_drafts")as merged:
                self.broker._rebuild_closeout(job)
            return job["rebuild_closeout"],merged.call_count
        self.runner.commit_release=lambda paths,message:self.fail("closed by hand: nothing to commit")
        # Even after a later release changed the same file.
        (self.root/"live/README.md").write_text("a later release\n")
        self.assertEqual(again(),({"status":"complete","commit":commit,"claims":"complete"},1))
        self.assertEqual(item["release_commit"],commit);self.assertEqual(store.get(item["key"]),closed)
        # Closed for another release, or never closed for a deployment: not this release's commit.
        for evidence in ({**closed["evidence"],"post_deployment_release":"another"},{}):
            with patch.object(store,"get",return_value={**closed,"evidence":evidence}):
                self.assertEqual(again()[0]["status"],"failed")
    def cut_off(self,label,**patches):
        """A release whose closeout the broker's stop cut off, as the next broker finds it: its job, item and git."""
        def git(*args):return subprocess.run(["git","-C",str(self.root/"live"),*args],stdout=subprocess.PIPE,check=True).stdout.decode().strip()
        with patch.object(self.broker,"_rebuild_closeout_cut",create=True,side_effect=lambda job:job.update(rebuild_closeout={"status":"failed","reason":"cut"})):
            self.closeout(label,closer="_rebuild_closeout_cut",fails=True,finished_at=time.time())
        item=next(i for i in self.broker.work.values()if i["task_id"]==label);job=self.broker.jobs[item["job_id"]];del job["rebuild_closeout"]
        return job,item,git
    def resume(self):
        def unstage(released):
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(self.root/"live"),"service_home":str(self.root)}):
                return fixtures.host.Runner.unstage_cut_commit(object(),released)
        with patch.object(self.broker,"_start_next"):
            found=self.broker._closeouts_cut_off=self.broker.unfinished_closeouts();found=list(found)
            self.runner.unstage_cut_commit=unstage;self.broker.resume_closeouts();self.assertEqual([],self.broker._closeouts_cut_off)
        return [job["job_id"]for job in found]
    def test_a_closeout_cut_off_before_it_began_finishes_once_after_the_restart(self):
        """12-24, merged build 6ee34cbc: the install's restart came before its third member was closed."""
        job,item,git=self.cut_off("cut-before-task");before=int(git("rev-list","--count","HEAD"))
        self.assertEqual([job["job_id"]],self.resume());self.assertEqual("complete",job["rebuild_closeout"]["status"])
        self.assertEqual((before+1,"rebuilt"),(int(git("rev-list","--count","HEAD")),git("show","HEAD:README.md")))
        self.assertEqual([],self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual([],self.resume());self.assertEqual(before+1,int(git("rev-list","--count","HEAD")))
    def test_a_closeout_cut_off_after_its_claims_were_freed_records_the_commit(self):
        """Its second member: committed and freed, no result on the receipt."""
        job,item,git=self.cut_off("cut-freed-task")
        with patch.object(self.broker,"_start_next"):self.broker._rebuild_closeout(job)
        del job["rebuild_closeout"];self.commits_nothing_again(job,git)
    def test_a_closeout_cut_off_after_its_commit_frees_the_claims_only(self):
        job,item,git=self.cut_off("cut-committed-task");git("commit","-qam","its commit")
        self.commits_nothing_again(job,git);self.assertEqual([],self.broker.scheduler.store.get(item["key"])["scopes"])
    def commits_nothing_again(self,job,git):
        head=git("rev-parse","HEAD");self.assertEqual([job["job_id"]],self.resume())
        self.assertEqual({"status":"complete","commit":head,"claims":"complete"},job["rebuild_closeout"]);self.assertEqual(head,git("rev-parse","HEAD"))
    def test_open_files_counts_the_fullest_process_of_a_build_container(self):
        import os
        container="a"*64;scope=self.root/"cg/webagent.slice/webagent-build.slice/webagent-build-development.slice"/("docker-"+container+".scope")
        scope.mkdir(parents=True);(scope/"cgroup.procs").write_text("11\n12\n13\n");read=lambda ident=container:fixtures.host.open_files(ident,"development",self.root/"cg",self.root/"proc")
        for process,count in((11,3),(12,7)):
            folder=self.root/"proc"/str(process)/"fd";folder.mkdir(parents=True)
            for n in range(count):os.symlink("/dev/null",folder/str(n))
        self.assertEqual(7,read());self.assertIsNone(read("b"*64));self.assertIsNone(read("../x"));self.assertIsNone(read(None))
    def test_a_broker_stop_during_a_closeout_records_no_failure(self):
        """The stop ends the closeout's own commands; saved as failed, nothing ever took it up again."""
        job,item,git=self.cut_off("cut-stop-task");commit=self.runner.commit_release;second={**job,"job_id":str(uuid.uuid4())}
        runner=fixtures.host.Runner();runner.secrets=[]
        def stopped(paths,message):
            self.broker.stopping=True;runner.cancel.set();return runner.command(["git","--version"],timeout=5)
        self.runner.commit_release=stopped;done=[];real=self.broker._rebuild_closeout
        with patch.object(self.broker,"_start_next"),patch.object(self.broker,"_rebuild_closeout",lambda member:done.append(member["job_id"])or real(member)):
            self.broker._merge_close([job,second])
        self.assertNotIn("rebuild_closeout",job);self.assertEqual([job["job_id"]],done)  # the second member is left for the start
        self.broker.stopping=False;self.runner.commit_release=commit
        self.assertEqual([job["job_id"]],self.resume());self.assertEqual("complete",job["rebuild_closeout"]["status"])
    def test_a_second_stop_keeps_the_resumed_closeout_and_its_claims(self):
        job,item,git=self.cut_off("cut-twice-task");job["finished_at"]=time.time()-1000
        self.broker._closeouts_cut_off=[job]
        def stop(member):self.broker.stopping=True
        with patch.object(self.broker,"_start_next"),patch.object(self.broker,"_finish_cut_closeout",stop):self.broker.resume_closeouts()
        self.assertEqual([job],self.broker._closeouts_cut_off)
        self.broker.stopping=False;self.broker.scheduler.settle();self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual([job["job_id"]],self.resume());self.assertEqual("complete",job["rebuild_closeout"]["status"])
    def test_an_error_in_one_resumed_closeout_does_not_stop_the_others(self):
        seen=[];self.broker._closeouts_cut_off=[{"job_id":"first-job"},{"job_id":"second-job"}]
        def finish(member):
            seen.append(member["job_id"])
            if member["job_id"]=="first-job":raise OSError("disk full")
        with patch.object(self.broker,"_finish_cut_closeout",finish):self.broker.resume_closeouts()
        self.assertEqual((["first-job","second-job"],[]),(seen,self.broker._closeouts_cut_off))
    def test_a_closeout_cut_off_with_its_files_staged_finishes(self):
        job,item,git=self.cut_off("cut-staged-task");git("add","README.md");self.resume()
        self.assertEqual("complete",job["rebuild_closeout"]["status"],job["rebuild_closeout"]);self.assertEqual("",git("diff","--cached","--name-only"))
    def test_another_writers_staged_file_is_left_alone(self):
        for label,path,body in(("cut-foreign-task","other.txt","theirs"),("cut-differs-task","README.md","staged otherwise")):
            with self.subTest(path):
                live=self.root/"live"
                if live.exists():__import__("shutil").rmtree(live)
                job,item,git=self.cut_off(label);(live/path).write_text(body);git("add",path)
                if path=="README.md":(live/path).write_text("rebuilt\n")
                self.broker._closeouts_cut_off=[job]
                with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live),"service_home":str(self.root)}):
                    self.assertFalse(fixtures.host.Runner.unstage_cut_commit(object(),{"README.md":b"rebuilt\n"}))
                self.assertEqual(path,git("diff","--cached","--name-only"))
    def test_a_new_broker_lists_members_in_order_before_their_claims_are_settled(self):
        """Its start runs housekeeping: past the 15 minutes that freed the claims first, and nothing was committed."""
        job,item,git=self.cut_off("cut-listed-task");job.update(finished_at=time.time()-1000,request_key="cut-listed",created_at=time.time()-2000);self.broker._save(job);self.broker._save_work()
        import fcntl;fcntl.flock(self.broker.lease,fcntl.LOCK_UN)
        fresh=fixtures.host.Broker(self.root/"jobs",self.runner);fresh.scheduler.mode="enforce"
        self.assertEqual([job["job_id"]],[j["job_id"]for j in fresh._closeouts_cut_off])
        fresh.scheduler.settle();self.assertTrue(fresh.scheduler.store.get(item["key"])["scopes"])
        with patch.object(fresh,"_start_next"):fresh.resume_closeouts()
        self.assertEqual("complete",fresh.jobs[job["job_id"]]["rebuild_closeout"]["status"])
        # Two members with the same finish time close in the merged build's own order.
        a,b=({"job_id":n,"status":"completed","operation":"build_deploy","finished_at":job["finished_at"]}for n in("a","b"))
        with patch.object(fresh,"jobs",{"a":a,"b":b,"g":{"job_id":"g","merge_members":["b","a"]}}),patch.object(fresh,"work",{n:{"job_id":n,"key":n}for n in"ab"}),\
                patch.object(fresh,"_closed_by_hand",lambda job,item:"commit"):
            self.assertEqual(["b","a"],[j["job_id"]for j in fresh.unfinished_closeouts()])
    def test_a_cut_off_closeout_never_commits_changed_files_or_takes_claims_back(self):
        job,item,git=self.cut_off("cut-changed-task");head=git("rev-parse","HEAD")
        (self.root/"live/README.md").write_text("edited since\n");self.resume()
        self.assertEqual("failed",job["rebuild_closeout"]["status"]);self.assertIn("differs",job["rebuild_closeout"]["reason"])
        self.assertEqual(head,git("rev-parse","HEAD"));self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        del job["rebuild_closeout"]
        for change in({"finished_at":time.time()-90000},{"status":"uncertain"}):
            with patch.dict(job,change):self.assertEqual([],self.broker.unfinished_closeouts())
        self.broker.scheduler.store.retire(item["key"],"freed another way");self.assertEqual([],self.broker.unfinished_closeouts())
    def test_a_task_closed_by_hand_while_the_broker_commits_records_that_commit(self):
        self.closeout("hand-race-task")
        item=next(i for i in self.broker.work.values()if i["task_id"]=="hand-race-task");job=self.broker.jobs[item["job_id"]]
        commit=job["rebuild_closeout"]["commit"]
        with patch.object(self.broker,"_closed_by_hand",side_effect=[None,commit]),patch.object(self.broker,"_start_next"):
            self.broker._rebuild_closeout(job)
        self.assertEqual(job["rebuild_closeout"],{"status":"complete","commit":commit,"claims":"complete"})
    def failed(self,label,commits=True):
        """A release whose closeout failed at its last step (#684): its files are committed, or not, and its claims are held."""
        job,item,git=self.cut_off(label);real=self.runner.commit_release;handle=self.broker.handle
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        def lookup(job_id,files,made=None):
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(self.root/"live")}):return fixtures.host.Runner.released_commit(runner,job_id,files,made)
        self.runner.released_commit=lookup
        def refuse(request):raise ValueError("Current synchronized completed release required")
        blocked=patch.object(self.broker,"handle",refuse)if commits else patch.object(self.runner,"commit_release",side_effect=ValueError("staged by another writer"))
        with blocked,patch.object(self.broker,"_start_next"):self.broker._rebuild_closeout(job)
        self.assertEqual(self.runner.commit_release,real);return job,item,git
    def test_a_failed_closeout_says_whether_the_files_are_committed(self):
        job,item,git=self.failed("held-task");closeout=job["rebuild_closeout"]
        self.assertEqual(("failed","held","automatic",1,git("rev-parse","HEAD")),tuple(closeout[k]for k in("status","claims","retry","tries","commit")))
        self.assertIn("synchronized",closeout["reason"]);self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual((closeout["commit"],"failed","held"),tuple(self.broker._view(job)["summary"][k]for k in("commit","closeout","claims")))
        # The commit made for this job is found, only with exactly its bytes.
        self.assertIsNone(self.runner.released_commit(job["job_id"],{"README.md":(0o644,b"other bytes")}));self.assertIsNone(self.runner.released_commit(job["job_id"],{"README.md":None}))
        self.assertIsNone(self.runner.released_commit(job["job_id"],{"README.md":(0o755,b"rebuilt\n")}));self.assertIsNone(self.runner.released_commit("another-job",{"README.md":(0o644,b"rebuilt\n")}))
        self.assertIsNone(self.runner.released_commit(job["job_id"],{}))
    def test_a_committed_release_closes_whatever_later_releases_changed(self):
        """12-24 to 12-27 (#698): release 4929c322 was committed, then refused 223 times because other releases moved on."""
        job,item,git=self.failed("moved-on-task");commit=job["rebuild_closeout"]["commit"]
        (self.root/"live/README.md").write_text("a later release\n");git("commit","-qam","another release (broker job other)");head=git("rev-parse","HEAD")
        moved=patch.object(fixtures.host.scheduler_module,"dependency_moves",return_value=["v3/Cargo.lock"]);merged=[];looked=[];find=self.runner.released_commit
        def look(*args):looked.append(args[0]);return find(*args)
        class Live(bytes):pass
        self.runner.released_commit=look;now=Live(self.broker._current_release_blob())
        # abandon runs the step directly: open drafts go onto what is live now, not back onto this older release.
        with moved,patch.object(self.broker,"_start_next"),patch.object(self.broker,"_current_release_blob",lambda:now),\
                patch.object(self.broker,"_remerge_open_drafts",lambda job,item,live:merged.append(live)):
            self.call("build_work",{"action":"abandon","task_id":"moved-on-task"})
        self.assertEqual(([Live],[job["job_id"]]),([type(live)for live in merged],looked))  # Git is asked once, not again to verify
        self.assertEqual({"status":"complete","commit":commit,"claims":"complete"},job["rebuild_closeout"])
        self.assertEqual([],self.broker.scheduler.store.get(item["key"])["scopes"]);self.assertEqual(head,git("rev-parse","HEAD"))
    def test_a_closeout_cut_off_after_its_commit_closes_too(self):
        """#697: only a closeout marked failed asked Git for its commit; one the broker's restart cut off did not."""
        job,item,git=self.failed("cut-after-commit-task");commit=job["rebuild_closeout"]["commit"]
        job["rebuild_closeout"]={"status":"partial"}
        (self.root/"live/README.md").write_text("a later release\n");git("commit","-qam","another release (broker job other)")
        with patch.object(fixtures.host.scheduler_module,"dependency_moves",return_value=["v3/Cargo.lock"]),patch.object(self.broker,"_start_next"):
            self.broker._rebuild_closeout(job)
        self.assertEqual({"status":"complete","commit":commit,"claims":"complete"},job["rebuild_closeout"])
    def test_a_release_that_was_never_committed_is_still_judged_by_the_checkout_and_its_dependencies(self):
        job,item,git=self.failed("not-made-task",commits=False)
        with patch.object(fixtures.host.scheduler_module,"dependency_moves",return_value=["v3/Cargo.lock"]),patch.object(self.broker,"_start_next"):
            job["rebuild_closeout"]["status"]="partial"  # a first try: nothing failed before it
            self.broker._rebuild_closeout(job)
        self.assertIn("Release dependency changed",job["rebuild_closeout"]["reason"]);self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
    def test_a_later_commit_of_a_shared_file_is_not_named_as_the_releases(self):
        """commit_release names the newest commit on the paths when nothing is left to commit."""
        job,item,git=self.failed("shared-later-task");own=job["rebuild_closeout"]["commit"]
        (self.root/"live/README.md").write_text("rebuilt\nand more\n");git("commit","-qam","another release (broker job other)")
        def refuse(request):raise ValueError("still refused")
        for known in(True,False):
            if not known:job["rebuild_closeout"]={"status":"failed","reason":"old"}
            with patch.object(self.broker,"_shared_change_explained",lambda *a:True),patch.object(self.broker,"handle",refuse):self.broker._rebuild_closeout(job)
            self.assertEqual(("still refused",own),(job["rebuild_closeout"]["reason"],job["rebuild_closeout"]["commit"]))
        # Its own commit of a merged file counts although the bytes are not only its own; without either there is none.
        self.assertEqual(own,self.runner.released_commit(job["job_id"],{"README.md":(0o644,b"merged")},own))
        self.assertIsNone(self.runner.released_commit(job["job_id"],{"README.md":(0o644,b"merged")},git("rev-parse","HEAD")))
    def test_files_a_stopped_retry_left_staged_do_not_block_the_next(self):
        job,item,git=self.failed("stopped-retry-task",commits=False);git("add","README.md")
        def unstage(released):
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(self.root/"live"),"service_home":str(self.root)}):return fixtures.host.Runner.unstage_cut_commit(object(),released)
        self.runner.unstage_cut_commit=unstage
        with patch.object(self.broker,"_start_next"):self.broker.retry_closeouts()
        self.assertEqual("complete",job["rebuild_closeout"]["status"],job["rebuild_closeout"]);self.assertEqual("",git("diff","--cached","--name-only"))
    def test_an_expired_failed_closeout_no_longer_says_its_claims_are_held(self):
        job,item,git=self.failed("expired-hold-task");job["finished_at"]=time.time()-8*86400;self.broker.scheduler.settle()
        self.assertEqual([],self.broker.scheduler.store.get(item["key"])["scopes"]);self.assertEqual("held",item["closeout_waived"]["closeout"]["claims"])
        self.assertEqual(("failed",True,False,False),(job["rebuild_closeout"]["status"],*(k in job["rebuild_closeout"]for k in("commit","claims","retry"))))
    def test_an_uncommitted_release_is_not_called_committed(self):
        job,item,git=self.failed("loose-task",commits=False)
        self.assertNotIn("commit",job["rebuild_closeout"]);self.assertEqual("held",job["rebuild_closeout"]["claims"]);self.assertEqual("before rebuild",git("log","-1","--format=%s"))
    def test_a_failed_closeout_of_a_committed_release_is_tried_again_by_itself(self):self.tried_again(True)
    def test_a_failed_closeout_of_an_uncommitted_release_is_tried_again_by_itself(self):self.tried_again(False)
    def tried_again(self,commits):
        job,item,git=self.failed("again-task-%d"%commits,commits);made=int(git("rev-list","--count","HEAD"));merged=[];now=self.broker._current_release_blob()
        with patch.object(self.broker,"_start_next"),\
                patch.object(self.broker,"_remerge_open_drafts",lambda job,item,live:merged.append(live is now or live==now)):
            self.broker.retry_closeouts({job["job_id"]});self.assertEqual("failed",job["rebuild_closeout"]["status"])  # it was just tried
            self.broker.closeouts_after_start();self.broker.retry_closeouts()
        self.assertEqual("complete",job["rebuild_closeout"]["status"],job["rebuild_closeout"]);self.assertEqual([],self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual((made+(not commits),[True]),(int(git("rev-list","--count","HEAD")),merged))  # drafts go onto what is live now, once
    def test_a_release_whose_own_file_differs_keeps_its_claims_however_often_it_is_tried(self):
        job,item,git=self.failed("differs-task",commits=False);(self.root/"live/README.md").write_text("edited since\n")
        for _ in range(3):self.broker.retry_closeouts()
        self.assertEqual(("failed",4),(job["rebuild_closeout"]["status"],job["rebuild_closeout"]["tries"]));self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual("before rebuild",git("log","-1","--format=%s"))
    def test_a_retry_round_is_short_fair_and_never_beside_a_publication(self):
        now=time.time();broker=self.broker
        rows={str(n):{"job_id":str(n),"status":"completed","operation":"plugin_deploy","finished_at":now-n,"rebuild_closeout":{"status":"failed","tried_at":now-n}}for n in range(8)}
        rows["old"]={**rows["7"],"job_id":"old","finished_at":now-8*86400};rows["waived"]={**rows["7"],"job_id":"waived"}
        work={n:{"job_id":n,"key":n,**({"closeout_waived":{"by":"broker"}}if n=="waived"else{})}for n in rows};tried=[]
        def close(job):tried.append(job["job_id"]);job["rebuild_closeout"]={"status":"failed","tried_at":time.time()}
        with patch.object(broker,"jobs",rows),patch.object(broker,"work",work),patch.object(broker.scheduler,"closeout_failed",lambda item:True),patch.object(broker,"_closeout_claims_held",lambda job:job["job_id"]!="0"),patch.object(broker,"_rebuild_closeout",close):
            broker.retry_closeouts();self.assertEqual(["7","6","5","4","3"],tried)
            broker.retry_closeouts();self.assertEqual(["2","1","7","6","5"],tried[5:]);del tried[:]
            holder=threading.Event();done=threading.Event()
            def publish():
                with broker.deploy_lock:holder.set();done.wait(20)
            thread=threading.Thread(target=publish);thread.start();holder.wait(5)
            try:broker.retry_closeouts();self.assertEqual([],tried)
            finally:done.set();thread.join(5)
            broker.stopping=True;broker.retry_closeouts();self.assertEqual([],tried);broker.stopping=False
            with patch.object(broker,"retry_closeouts")as again:
                for status in("failed","completed"):broker._after_publication_work({"job_id":"g","status":status,"operation":"build_deploy","merge_members":["a"]})
                broker._after_publication_work({"job_id":"c","status":"completed","operation":"check"})
                limit=time.monotonic()+5
                while not again.called and time.monotonic()<limit:time.sleep(.01)
                time.sleep(.05);again.assert_called_once_with({"g","a"})
    def test_the_brokers_stop_waits_for_a_running_retry_round(self):
        began=threading.Event();ended=[]
        def round_(after):began.set();time.sleep(.3);ended.append(after)
        with patch.object(self.broker,"retry_closeouts",round_):
            self.broker._after_publication_work({"job_id":"last","status":"completed","operation":"plugin_deploy"});self.assertTrue(began.wait(5));self.broker.shutdown()
        self.assertEqual([{"last"}],ended)
    def test_a_closeout_inside_the_publication_lock_re_merges_drafts_after_it(self):
        """12-20: the draft re-merge (a snapshot of every open task tree) held the publication slot ~129 s."""
        merged=[]
        with patch.object(self.broker,"_remerge_open_drafts",lambda job,item,live:merged.append(job["job_id"])):
            self.closeout("publication-closeout-task",closer="_closeout_in_publication")
            (job_id,)=[j for j,job in self.broker.jobs.items()if job.get("task_id")=="publication-closeout-task"]
            # Committed and freed inside the lock; the re-merge waits for the lock's release.
            self.assertEqual(merged,[]);self.assertEqual(self.broker.jobs[job_id]["rebuild_closeout"]["status"],"complete")
            self.broker._after_publication_work(self.broker.jobs[job_id]);self.assertEqual(merged,[job_id])
            self.broker._after_publication_work(self.broker.jobs[job_id]);self.assertEqual(merged,[job_id])  # once
    def test_a_merged_builds_closeouts_re_merge_drafts_after_the_publication_lock(self):
        """#1059: each member's re-merge ran inside the lock (80 to 96 s each), so three members held the next release 288 s."""
        merged=[];group={"job_id":"group","status":"completed","operation":"build_deploy"}
        self.broker._close_group=lambda job:(group.update(merge_members=[job["job_id"]]),self.broker._merge_close([job],publishing=True))
        with patch.object(self.broker,"_remerge_open_drafts",lambda job,item,live:merged.append((job["job_id"],live))), \
                patch.object(self.broker,"retry_closeouts"):
            self.closeout("merged-closeout-task",closer="_close_group")
            (member,)=group["merge_members"]
            self.assertEqual(merged,[]);self.assertEqual(self.broker.jobs[member]["rebuild_closeout"]["status"],"complete")
            with patch.object(self.broker,"_current_release_blob",lambda:b"live now"):
                self.broker._after_publication_work(group);self.assertEqual(merged,[(member,b"live now")])
                self.broker._after_publication_work(group);self.assertEqual(len(merged),1)  # once
        self.assertIn("after_publication_seconds",self.broker.jobs[member])
    def test_a_closeout_outside_the_publication_lock_re_merges_at_once(self):
        merged=[]
        with patch.object(self.broker,"_remerge_open_drafts",lambda job,item,live:merged.append(job["job_id"])):
            self.closeout("direct-closeout-task")
        self.assertEqual(len(merged),1);self.assertEqual(self.broker.__dict__.get("_after_publication",{}),{})
    def test_deferred_draft_re_merge_failure_never_raises(self):
        job={"job_id":"j"};self.broker.__dict__.setdefault("_after_publication",{})["j"]=(job,{},b"")
        with patch.object(self.broker,"_remerge_open_drafts",side_effect=RuntimeError("tree gone")):
            self.broker._after_publication_work(job)
        self.assertNotIn("j",self.broker.__dict__["_after_publication"])
    def test_finished_release_closeout_commits_with_the_task_summary(self):
        """A non-rebuild release is committed under its task summary and freed the same way."""
        message=self.closeout("release-closeout-task")
        self.assertTrue(message.startswith("Scheduler fixture (broker job "),message)
        self.assertIn("\n\nReleased files (1):\n- README.md",message)
    def admin(self):
        """An in-app administrator in its own session."""
        session=str(uuid.uuid4())
        return {"user_id":"admin","session_id":session,"administrator":True,"lease_until":time.time()+30,"access_fingerprint":"e"*64},session
    def test_suspend_frees_claims_keeps_the_task_and_the_next_edit_reacquires(self):
        item=self.begin("suspend-own-task");self.write(item,"README.md","edited\n")
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        result=self.call("build_work",{"action":"suspend","task_id":"suspend-own-task"})
        self.assertTrue(result["suspended"]);self.assertGreater(result["released_scopes"],0)
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
        self.assertEqual(item["status"],"open");self.assertEqual((Path(item["workspace_path"])/"README.md").read_text(),"edited\n")
        self.write(item,"README.md","edited again\n")
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
    def test_administrator_suspends_or_abandons_another_callers_task_by_key(self):
        item=self.begin("admin-target-task");self.write(item,"README.md","edited\n")
        trusted,session=self.admin()
        def admin(action,**more):
            return self.broker.handle({"name":"build_work","workspace":session,"trusted":trusted,
                                       "arguments":{"action":action,"task_id":"admin-target-task",**more}})
        with self.assertRaises(ValueError):admin("suspend")  # not its own task without the key
        self.assertTrue(admin("suspend",task_key=item["key"],reason="clearing for broker work")["suspended"])
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
        self.assertEqual(admin("abandon",task_key=item["key"],reason="dropped")["status"],"abandoned")
        with self.assertRaises(PermissionError):
            self.broker.handle({"name":"build_work","workspace":session,"trusted":{**trusted,"administrator":False},
                                "arguments":{"action":"suspend","task_id":"admin-target-task","task_key":item["key"],"reason":"x"}})
    def test_administrator_drains_and_resumes_through_build_work(self):
        trusted,session=self.admin()
        def maintenance(mode):
            return self.broker.handle({"name":"build_work","workspace":session,"trusted":trusted,"arguments":{"action":"maintenance","mode":mode,"request_id":"tool-added-"+mode}})
        maintenance("drain");self.assertTrue(self.broker._maintenance()["drained"])
        maintenance("resume");self.assertFalse(self.broker._maintenance()["drained"])
    def test_lease_is_judged_when_the_request_arrived(self):
        host=fixtures.host;trusted={"lease_until":time.time()-5,"access_fingerprint":"f"*64}
        with self.assertRaisesRegex(ValueError,"lease"):self.broker._incoming_lease(trusted)
        host._ARRIVAL.at=time.time()-20
        try:self.broker._incoming_lease(trusted)
        finally:host._ARRIVAL.at=None
    def test_an_app_lease_may_outlive_a_short_restart_but_stays_bounded(self):
        self.broker._incoming_lease({"lease_until":time.time()+180,"access_fingerprint":"f"*64})
        with self.assertRaisesRegex(ValueError,"lease"):
            self.broker._incoming_lease({"lease_until":time.time()+300,"access_fingerprint":"f"*64})
    def test_following_job_progress_keeps_its_task_alive(self):
        item=self.begin("progress-liveness-task");self.write(item,"README.md","followed\n")
        store=self.broker.scheduler.store
        self.broker.jobs["progress-job"]={"job_id":"progress-job","task_id":item["task_id"],"status":"running","operation":"build_deploy",
            "user_id":"codex-local","workspace":self.workspace,"created_at":time.time()}
        for name in ("v3_build_progress","v3_worker_job"):
            with store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=? WHERE id=?",(store.clock()-600,item["key"]))
            self.call(name,{"job_id":"progress-job"})
            self.assertGreater(store.get(item["key"])["heartbeat"],store.clock()-60,name)
    def test_an_orphan_release_moves_the_cached_epoch_for_the_same_owner(self):
        item=self.begin("orphan-epoch-task");self.write(item,"README.md","before\n")
        store=self.broker.scheduler.store;before=item["ownership_epoch"]
        store.retire(item["key"],"Fixture orphan release")
        self.assertGreater(store.get(item["key"])["epoch"],before)
        self.broker.scheduler.ensure(item,{"user_id":"codex-local"},self.workspace)
        self.assertEqual(item["ownership_epoch"],store.get(item["key"])["epoch"])
    def test_unhealthy_release_is_not_committed(self):
        self.assertIn("not healthy",self.closeout("unhealthy-closeout-task",healthy=False))
    def test_changed_checkout_is_not_committed(self):
        self.assertIn("differs",self.closeout("drifted-closeout-task",promoted="edited after release\n"))
    def test_abandon_retries_a_failed_closeout_and_frees_the_claims(self):
        """A completed release whose closeout failed keeps its claims until abandon retries the commit and release."""
        self.assertIn("differs",self.closeout("retry-closeout-task",promoted="edited after release\n"))
        item=next(i for i in self.broker.work.values() if i["task_id"]=="retry-closeout-task")
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        (self.root/"live"/"README.md").write_text("rebuilt\n")
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{"action":"abandon","task_id":"retry-closeout-task"})
        self.assertEqual(result["closeout"]["status"],"complete",result)
        self.assertEqual(item["status"],"closed")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
    def test_abandon_reruns_a_closeout_the_scheduler_refused_instead_of_replaying_it(self):
        """Each closeout retry sends a new request id, so abandon checks again rather than replaying the first refusal."""
        self.assertIn("differs",self.closeout("replay-closeout-task",promoted="edited after release\n"))
        (self.root/"live"/"README.md").write_text("rebuilt\n")
        def abandon():
            with patch.object(self.broker,"_start_next"):
                return self.call("build_work",{"action":"abandon","task_id":"replay-closeout-task"})["closeout"]
        with patch.object(self.broker.scheduler,"verified",side_effect=[ValueError("first refusal"),ValueError("second refusal")]):
            self.assertEqual(abandon()["reason"],"first refusal")
            self.assertEqual(abandon()["reason"],"second refusal")
        self.assertEqual(abandon()["status"],"complete")
    def test_administrator_abandon_with_reason_frees_a_closeout_that_cannot_succeed(self):
        """Owner abandon only retries a failing closeout; an administrator's recorded reason drops its claims."""
        self.assertIn("differs",self.closeout("waive-closeout-task",promoted="edited after release\n"))
        item=next(i for i in self.broker.work.values() if i["task_id"]=="waive-closeout-task")
        with patch.object(self.broker,"_start_next"):
            self.assertEqual(self.call("build_work",{"action":"abandon","task_id":"waive-closeout-task"})["closeout"]["status"],"failed")
            self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
            trusted,session=self.admin()
            result=self.broker.handle({"name":"build_work","workspace":session,"trusted":trusted,"arguments":{
                "action":"abandon","task_id":"waive-closeout-task","task_key":item["key"],"reason":"release files pruned"}})
        self.assertEqual(result["status"],"abandoned",result)
        self.assertEqual(item["closeout_waived"]["reason"],"release files pruned");self.assertNotIn("claims",self.broker.jobs[item["job_id"]]["rebuild_closeout"])
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
    def test_failed_closeout_claims_expire_after_the_closeout_grace(self):
        """A failed closeout keeps its claims for retries, then the clean-up pass frees them with the reason recorded."""
        self.assertIn("differs",self.closeout("expire-closeout-task",promoted="edited after release\n"))
        item=next(i for i in self.broker.work.values() if i["task_id"]=="expire-closeout-task")
        scheduler=self.broker.scheduler;store=scheduler.store
        self.broker.jobs[item["job_id"]]["finished_at"]=store.clock()
        scheduler.settle();self.assertTrue(store.get(item["key"])["scopes"])
        with patch.object(store,"clock",return_value=store.clock()+scheduler.closeout_grace+1):scheduler.settle()
        self.assertEqual(store.get(item["key"])["scopes"],[])
        self.assertEqual(item["closeout_waived"]["by"],"broker");self.assertIn("freed automatically",item["closeout_waived"]["reason"])
    def promoted_without_closeout(self,label):
        """A closed task whose release completed and promoted, but whose closeout never ran."""
        item=self.begin(label);self.write(item,"README.md","edited\n");self.publish(item)
        self.broker.jobs[item["job_id"]]["finished_at"]=self.broker.scheduler.store.clock()
        return item
    def test_a_promoted_release_with_a_complete_closeout_frees_its_claims_at_once(self):
        """No action could free a completed promoted task's claims, so settle releases them and records why."""
        item=self.begin("promoted-complete-closeout-task");self.write(item,"README.md","edited\n");self.publish(item)
        self.broker.jobs[item["job_id"]]["rebuild_closeout"]={"status":"complete"}
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.broker.scheduler.settle()
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],[])
        self.assertEqual(item["claims_freed"]["by"],"broker")
        self.assertIn("closeout is complete",item["claims_freed"]["reason"])
    def test_a_promoted_release_with_no_closeout_frees_its_claims_once_orphaned(self):
        """Nothing can retry a closeout that never ran, so an orphaned promoted task's claims are freed by the broker."""
        item=self.promoted_without_closeout("promoted-no-closeout-task");scheduler=self.broker.scheduler;store=scheduler.store
        self.assertTrue(store.get(item["key"])["scopes"])
        scheduler.settle();self.assertTrue(store.get(item["key"])["scopes"])  # Not orphaned yet: nothing is freed.
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(item["key"],))
        scheduler.settle()
        self.assertEqual(store.get(item["key"])["scopes"],[])
        self.assertEqual(item["closeout_waived"]["by"],"broker")
        self.assertIn("never finished its closeout",item["closeout_waived"]["reason"])
    def test_a_promoted_release_with_no_closeout_keeps_its_claims_for_the_failure_grace(self):
        """A live promoted task keeps its claims for the grace window, then they are freed with the reason recorded."""
        item=self.promoted_without_closeout("promoted-closeout-grace-task");scheduler=self.broker.scheduler;store=scheduler.store
        scheduler.settle();self.assertTrue(store.get(item["key"])["scopes"])
        with patch.object(store,"clock",return_value=store.clock()+scheduler.failure_grace+1):scheduler.settle()
        self.assertEqual(store.get(item["key"])["scopes"],[])
        self.assertIn("never finished its closeout",item["closeout_waived"]["reason"])
    def test_closeout_of_pruned_release_files_names_the_way_out(self):
        self.assertIn("differs",self.closeout("pruned-closeout-task",promoted="edited after release\n"))
        item=next(i for i in self.broker.work.values() if i["task_id"]=="pruned-closeout-task")
        (Path(self.broker.state)/item["job_id"]/"candidate.tar").unlink()
        with patch.object(self.broker,"_start_next"):
            reason=self.call("build_work",{"action":"abandon","task_id":"pruned-closeout-task"})["closeout"]["reason"]
        self.assertIn("pruned",reason);self.assertIn("administrator abandon",reason)
    def test_closeout_commits_and_frees_a_release_that_deleted_an_untracked_file(self):
        """A released deletion git never tracked neither breaks the commit nor its verification, so the claims are freed."""
        self.closeout("deleted-closeout-task",changed_paths=["v3/README.md","v3/docs/never-tracked.md"])
    def test_commit_release_retry_names_the_commit_that_holds_the_released_paths(self):
        """With nothing new to commit, a retried closeout names the commit that committed its paths, not a later HEAD."""
        live=self.root/"repo-retry";live.mkdir()
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        for name in ("a.txt","b.txt"):(live/name).write_text("one\n")
        git("add","a.txt","b.txt");git("commit","-qm","base")
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        (live/"a.txt").write_text("released\n")
        with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live)}):
            first=fixtures.host.Runner.commit_release(runner,["a.txt"],"Release fixture")
            (live/"b.txt").write_text("other writer\n");git("commit","-qam","other writer")
            self.assertNotEqual(first,git("rev-parse","HEAD"))
            self.assertEqual(fixtures.host.Runner.commit_release(runner,["a.txt"],"Release fixture"),first)
    def test_commit_release_skips_a_released_deletion_git_never_tracked(self):
        live=self.root/"repo-deleted";live.mkdir()
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        for name in ("a.txt","gone.txt"):(live/name).write_text("one\n")
        git("add","a.txt","gone.txt");git("commit","-qm","base")
        (live/"a.txt").write_text("released\n");(live/"gone.txt").unlink()
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live)}):
            head=fixtures.host.Runner.commit_release(runner,["a.txt","gone.txt","never-tracked.md"],"Rebuild fixture")
        self.assertEqual(head,git("rev-parse","HEAD"));self.assertEqual(git("show","HEAD:a.txt"),"released")
        self.assertEqual(git("ls-files","gone.txt"),"");self.assertEqual(git("status","--short"),"")
    def test_every_callers_release_closes_itself(self):
        job={"status":"completed","operation":"build_deploy","user_id":"admin"}
        self.assertTrue(self.broker._closes_itself(job))
        self.assertTrue(self.broker._closes_itself(dict(job,user_id="t480")))
        self.assertTrue(self.broker._closes_itself(dict(job,user_id="codex-local",rebuild={"mode":"dev"})))
        self.assertFalse(self.broker._closes_itself(dict(job,operation="check")))
        self.assertFalse(self.broker._closes_itself(dict(job,status="failed")))
    def test_commit_release_commits_only_released_paths_and_refuses_staged_work(self):
        live=self.root/"repo";live.mkdir()
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout.decode().strip()
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        for name in ("a.txt","b.txt"):(live/name).write_text("one\n")
        git("add","a.txt","b.txt");git("commit","-qm","base")
        (live/"a.txt").write_text("released\n");(live/"b.txt").write_text("someone else\n")
        runner=type("R",(),{"command":lambda self,argv,timeout=0,**k:subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.decode()})()
        with patch.dict(fixtures.host.CONFIG,{"checkout_root":str(live)}):
            head=fixtures.host.Runner.commit_release(runner,["a.txt"],"Rebuild fixture")
            self.assertEqual(head,git("rev-parse","HEAD"));self.assertEqual(git("show","HEAD:a.txt"),"released")
            self.assertEqual(git("show","HEAD:b.txt"),"one");self.assertEqual(git("status","--short","b.txt"),"M b.txt")
            git("add","b.txt")
            with self.assertRaisesRegex(ValueError,"staged changes"):fixtures.host.Runner.commit_release(runner,["a.txt"],"Rebuild fixture")
    def test_reservations_task_filter_is_complete_and_listing_flags_truncation(self):
        item=self.begin("reservation-list-fixture");self.write(item,"README.md","claimed\n")
        store=self.broker.scheduler.store;value=store.get(item["key"])
        scopes=sorted(set(value["scopes"])|{f"path:docs/fixture-{n:02}.md"for n in range(40)})
        self.assertTrue(store.acquire(value["id"],value["owner"],value["revision"],value["epoch"],scopes,"fixture-many-scopes")["acquired"])
        listed=next(t for t in self.call("build_work",{"action":"reservations"})["tasks"]if t["label"]=="reservation-list-fixture")
        self.assertTrue(listed["scopes_truncated"]);self.assertEqual(listed["scopes_count"],len(scopes))
        self.assertEqual(len(listed["scopes"]),32);self.assertIn("takeover_preview",listed["scopes_notice"])
        selected=self.call("build_work",{"action":"reservations","task_id":"reservation-list-fixture"})["tasks"]
        self.assertEqual([t["scopes"]for t in selected],[scopes]);self.assertNotIn("scopes_truncated",selected[0])
        self.assertEqual(self.call("build_work",{"action":"reservations","task_id":"missing-fixture-task"})["tasks"],[])
    def test_begin_persists_baseline_before_registering_task(self):
        """An acknowledged task must retain its baseline across a host restart."""
        import os
        events=[];real_sync=os.fsync;real_save=self.broker._save_work
        def sync(fd):
            events.append(os.readlink("/proc/self/fd/"+str(fd)))
            return real_sync(fd)
        def save():
            baseline=next(self.root.rglob("baseline.tar"))
            self.assertIn(str(baseline),events)
            self.assertIn(str(baseline.parent),events[events.index(str(baseline))+1:])
            self.assertEqual(fixtures.host.context_digest(baseline.read_bytes())[0],
                fixtures.host.context_digest(self.runner.blob)[0])
            return real_save()
        with patch.object(fixtures.host.os,"fsync",side_effect=sync), patch.object(self.broker,"_save_work",side_effect=save):
            self.begin("durable-baseline")

    def test_task_key_is_accepted_by_status_recover_takeover_preview_and_abandon(self):
        """The 64-hex id status and takeover_preview show selects the same task everywhere."""
        item=self.begin("key-identity-fixture");self.write(item,"README.md","key identity\n")
        key=item["key"]
        job_id=str(uuid.uuid4())
        # The durable shape a conflict admission leaves: closed task, failed job, no effects.
        self.broker.jobs[job_id]={"job_id":job_id,"status":"failed","phase":"admission_failed","operation":"build_deploy",
            "isolated":True,"created_at":time.time(),"task_id":item["task_id"],"user_id":"codex-local",
            "workspace":self.workspace,"effects_started":None,"ownership_id":key,"reason":"source conflict: README.md"}
        item.update(status="closed",job_id=job_id,synchronization={"status":"synchronized","digest":"d"*64})
        self.broker._save_work()
        row=self.call("build_work",{"action":"status","task_id":key})["own"][0]
        self.assertEqual(key,row["id"])
        self.assertFalse(row["promoted"])
        # A failed release that promoted nothing is never reported as synchronized.
        self.assertEqual("unpromoted",row["synchronization"]["status"])
        self.assertTrue(row["claims"])
        self.assertTrue(all(claim["releasable"] for claim in row["claims"]))
        self.assertEqual(row["revision"],self.broker.scheduler.store.get(key)["revision"])
        # recover accepts the key and renews this task only.
        value=self.broker.scheduler.store.get(key)
        recovered=self.call("build_work",{"action":"recover","task_id":key,"request_id":"recover-key-fixture",
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]})
        self.assertEqual(key,recovered["id"])
        self.assertIn("nothing else changed",recovered["effect"])
        # takeover_preview accepts the key for an administrator and shows what takeover consumes.
        preview=self.call("build_work",{"action":"takeover_preview","task_id":key})
        self.assertEqual(key,preview["task"]["id"])
        self.assertIsInstance(preview["task"]["epoch"],int)
        self.assertIsInstance(preview["task"]["revision"],int)
        # The same key is still refused outside its caller/workspace namespace.
        other=str(uuid.uuid4())
        with self.assertRaises(PermissionError):
            self.broker.handle({"name":"build_work","arguments":{"action":"recover","task_id":key,
                "request_id":"recover-other-fixture","expected_revision":value["revision"],
                "expected_epoch":value["epoch"]},"trusted":{**self.trusted,"user_id":"somebody-else","session_id":other},
                "workspace":other})
        # One call frees every claim the failed task still holds.
        held=len(self.broker.scheduler.store.get(key)["scopes"])
        abandoned=self.call("build_work",{"action":"abandon","task_id":key})
        self.assertEqual("abandoned",abandoned["status"])
        self.assertEqual(held,abandoned["released_scopes"])
        self.assertEqual([],self.broker.scheduler.store.get(key)["scopes"])
        after=self.call("build_work",{"action":"status","task_id":key})["own"][0]
        self.assertFalse(after["promoted"]);self.assertEqual([],after["claims"])

    def test_old_retention_clearance_cannot_release_source_ownership(self):
        """A finished image and legacy cleanup receipt cannot delete an agent's retained correction source."""
        item=self.begin("retention-owner");self.write(item,"README.md","retained correction\n")
        self.publish(item)
        self.assertFalse(self.broker.scheduler.retention_allowed(item["key"]))
        self.assertFalse(self.broker.scheduler.retention_allowed("f"*64))
        current=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(current["state"],"owned")

    def test_dispatch_starts_unrelated_jobs_and_holds_same_module(self):
        """The real admission loop bypasses a held engine job to dispatch independent source work."""
        engine=self.begin("dispatch-engine");other=self.begin("dispatch-ui")
        self.write(engine,"src/dispatch_fixture.rs","// engine fixture\n")
        self.write(other,"ui/main-panel/dispatch-fixture.md","UI fixture\n")
        def enqueue(item,operation,order):
            folder=self.broker.state/str(uuid.uuid4());folder.mkdir()
            blob=self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent)
            (folder/"base.tar").write_bytes(self.runner.blob);(folder/"task.tar").write_bytes(blob)
            current=self.broker.scheduler.store.get(item["key"])
            job={"job_id":folder.name,"task_id":item["task_id"],"user_id":item["user_id"],
                "workspace":item["workspace"],"isolated":True,"status":"queued","operation":operation,
                "created_at":order,"lease_until":time.time()+120,"ownership_id":item["key"],
                "ownership_epoch":current["epoch"]}
            self.broker.jobs[job["job_id"]]=job
            return job
        first=enqueue(engine,"build_deploy",1)
        blocked=enqueue(engine,"build_deploy",2)
        independent=enqueue(other,"plugin_deploy",3)
        with patch.object(self.broker.pool,"submit")as submitted, patch.object(self.broker,"_sync_job",return_value=True):
            with self.broker.lock:self.broker._start_next()
            self.assertEqual(submitted.call_count,2)
            admitted={call.args[1]["job_id"]for call in submitted.call_args_list}
            self.assertEqual(admitted,{first["job_id"],independent["job_id"]})
            self.assertEqual(self.broker.active_jobs,admitted)
            self.assertNotIn(blocked["job_id"],self.broker.active_jobs)
            self.assertEqual(blocked["status"],"queued")
        self.broker.active_jobs.clear();self.broker.active=None

    def test_cargo_check_retains_its_claims_after_execution(self):
        """A durable check returns promptly, replays one job, and retains its owner claims after execution."""
        import threading
        item=self.begin("engine-check-owner")
        tree=Path(item["workspace_path"]).parent
        before=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        entered=threading.Event();release=threading.Event();futures=[]
        original_submit=self.broker.pool.submit
        def submit(*args):
            future=original_submit(*args);futures.append(future);return future
        def compile(*args):
            entered.set()
            if not release.wait(5):raise TimeoutError("fixture compiler barrier")
            return "check passed"
        with patch.object(self.runner,"cargo_task",create=True,side_effect=compile)as compiler, patch.object(self.broker.pool,"submit",side_effect=submit):
            args={"task_id":item["task_id"],"task":"check","expected_inputs_sha256":before,"request_id":"retained-check-request"}
            try:
                result=self.call("v3_cargo_task",args)
                self.assertEqual(result["status"],"queued")
                self.assertTrue(entered.wait(2))
                self.assertEqual(self.call("v3_cargo_task",args)["job_id"],result["job_id"])
                with self.assertRaisesRegex(ValueError,"reused"):
                    self.call("v3_cargo_task",{**args,"task":"test"})
                job=self.broker.jobs[result["job_id"]]
                self.assertEqual(job["ownership_id"],item["key"])
                self.assertEqual(item["last_check_job_id"],job["job_id"])
                held=self.broker.scheduler.store.get(item["key"])["scopes"]
                # The check holds the task's own claims while it runs and after it (12-20: Cargo.toml and Cargo.lock
                # are advisory, so another task's check no longer waits on them).
                self.assertIn("path:Cargo.lock",held);self.assertNotIn("module:engine",held)
                self.assertTrue(all(fixtures.host.scheduler_module.ownership.advisory(s)for s in held),held)
            finally:release.set()
            futures[0].result(timeout=5)
            completed=self.call("v3_cargo_task",args)
            self.assertEqual(completed["status"],"completed")
            self.assertEqual(completed,self.call("v3_cargo_task",args))
            self.assertEqual(job["rust_tests"]["status"],"not_run")
            self.assertEqual(compiler.call_count,1)

    def test_check_claims_only_the_task_own_files(self):
        """A check is not blocked by another task's shared build claims it never edits."""
        holder=self.begin("workspace-holder");self.write(holder,"Cargo.toml","[workspace]\n")
        item=self.begin("docs-check");self.write(item,"docs/check.md","text\n")
        tree=Path(item["workspace_path"]).parent
        before=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        with patch.object(self.runner,"cargo_task",create=True,return_value="check passed"):
            result=self.call("v3_cargo_task",{"task_id":item["task_id"],"task":"check","expected_inputs_sha256":before,"request_id":"own-files-check"})
        self.assertIn(result["status"],{"queued","running","completed"})
        held=self.broker.scheduler.store.get(item["key"])
        self.assertNotIn("module:workspace",held["scopes"]);self.assertEqual(held["requested"],[])

    def test_checks_on_same_engine_are_queued_without_occupying_workers(self):
        """Checks share build dispatch reservations and retain responsive queue receipts."""
        import threading
        item=self.begin("sequenced-engine-check");entered=threading.Event();release=threading.Event()
        tree=Path(item["workspace_path"]).parent
        before=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        def compile(*args):
            entered.set()
            if not release.wait(5):raise TimeoutError("fixture compiler barrier")
            return "passed"
        # Rust checks may run side by side up to scheduler.max_rust_checks; at the limit (one here)
        # the next check must wait queued instead of taking an execution slot.
        limits={**self.broker.scheduler.config.get("scheduler",{}),"max_rust_checks":1}
        with patch.dict(self.broker.scheduler.config,{"scheduler":limits}),\
             patch.object(self.runner,"cargo_task",create=True,side_effect=compile)as compiler:
            first=self.call("v3_cargo_task",{"task_id":item["task_id"],"task":"check",
                "expected_inputs_sha256":before,"request_id":"sequenced-check-first"})
            try:
                self.assertTrue(entered.wait(2))
                second=self.call("v3_cargo_task",{"task_id":item["task_id"],"task":"check",
                    "expected_inputs_sha256":before,"request_id":"sequenced-check-second"})
                self.assertEqual(self.broker.jobs[second["job_id"]]["status"],"queued")
                self.assertNotIn(second["job_id"],self.broker.active_jobs)
                self.assertEqual(compiler.call_count,1)
                status=self.call("build_work",{"action":"status","task_id":item["task_id"]})
                self.assertEqual(status["own"][0]["last_check_job_id"],second["job_id"])
            finally:release.set()
            deadline=time.monotonic()+3
            while time.monotonic()<deadline and self.broker.jobs[second["job_id"]]["status"]in {"queued","running"}:time.sleep(.01)
            self.assertEqual(self.broker.jobs[second["job_id"]]["status"],"completed")
            self.assertEqual(compiler.call_count,2)
    def test_file_request_ids_are_scoped_to_each_task(self):
        """Different tasks may use the same stable edit ID without failing after source effects."""
        for label,path in [("request-scope-first","docs/first.md"),("request-scope-second","ui/second/file.md")]:
            item=self.begin(label);tree=Path(item["workspace_path"]).parent
            digest=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
            result=self.call("file_write",{"task_id":label,"path":path,"content":"independent\n",
                "expected_inputs_sha256":digest,"request_id":"same-edit-request"})
            self.assertEqual(result["status"],"success")

    def test_implicit_source_write_needs_labelled_work_first(self):
        """A source write with no current task is refused: new work starts with a labelled begin."""
        args={"path":"README.md","content":"implicit draft\n","request_id":"implicit-fixture-write"}
        with self.assertRaisesRegex(ValueError,"start with action=begin"):self.call("file_write",args)
        self.assertEqual(self.runner.blob,fixtures.context(extra={"v3/README.md":"original\n"}))
        self.assertEqual(len(self.broker.work),0)

    def test_implicit_write_after_failed_release_names_the_reopen(self):
        """A source write right after the current task's failed release names that task's reopen, not begin."""
        # Begin as a session does (broker_id=new and a label), so the task becomes current work.
        self.call("build_work",{"action":"begin","broker_id":"new","label":"failed-current-task","summary":"Failed release fixture","request_id":"failed-current-begin"})
        item=next(work for work in self.broker.work.values() if work["task_id"]=="failed-current-task");item["status"]="closed"
        self.broker.scheduler.failed_release=lambda work:work["task_id"]=="failed-current-task"
        args={"path":"README.md","content":"after failure\n","request_id":"after-failed-write"}
        with self.assertRaisesRegex(ValueError,"Current broker work failed-current-task: .*Reopen it with build_work action=reopen"):self.call("file_write",args)
        self.broker.scheduler.failed_release=lambda work:False
        with self.assertRaisesRegex(ValueError,"start with action=begin"):self.call("file_write",dict(args,request_id="after-closed-write"))

    def test_a_write_with_no_current_binding_names_a_failed_release_and_its_reopen(self):
        """The no-current-work refusal points at the caller's latest failed release instead of begin/sandbox."""
        item=self.begin("failed-unbound-task");item["status"]="closed"
        self.broker.scheduler.failed_release=lambda work:work["task_id"]=="failed-unbound-task"
        try:
            with self.assertRaisesRegex(ValueError,"No current broker work, but task failed-unbound-task's last release failed: .*action=reopen.*broker_id=failed-unbound-task"):
                self.call("file_write",{"path":"README.md","content":"after\n","request_id":"unbound-failed-write"})
        finally:
            self.broker.scheduler.failed_release=lambda work:False
    def test_current_state_allows_owned_scope_expansion(self):
        """Creation receipts must not reset ownership to revision zero."""
        item=self.begin("current-state-task");self.write(item,"README.md","first\n")
        self.write(item,"tools/scheduler.txt","second\n")
        current=self.broker.scheduler.ensure(item,self.trusted,self.workspace)
        self.assertEqual(current["generation"],2);self.assertIn("path:tools/scheduler.txt",current["scopes"])
    def test_conflicting_write_has_no_source_effect(self):
        """An unrelated task cannot edit a held module before explicit completion."""
        first=self.begin("owner-first-task");second=self.begin("owner-second-task")
        self.write(first,"build.rs","first\n")
        with self.assertRaises(fixtures.host.scheduler_module.Conflict)as rejected:self.write(second,"build.rs","second\n")
        self.assertEqual(rejected.exception.details["kind"],"ownership_conflict")
        drafted=Path(second["workspace_path"],"build.rs");self.assertFalse(drafted.exists()and drafted.read_text()=="second\n")
    def test_completed_build_retains_claims_until_verified_completion(self):
        """Terminal jobs do not free code; exact release acceptance and explicit completion do."""
        item=self.begin("completion-task");other=self.begin("waiting-task")
        self.write(item,"build.rs","held\n");self.write(item,"README.md","published\n");job,commit=self.publish(item)
        blocked,_=self.action(other["task_id"],"reserve",paths=["build.rs"]);self.assertFalse(blocked["acquired"])
        result,accept=self.action(item["task_id"],"acceptance",job_id=job["job_id"],commit=commit,acceptance=[{"check":"fixture acceptance","passed":True}])
        self.assertEqual(result["state"],"validating");self.assertEqual(self.call("build_work",accept),result)
        self.action(item["task_id"],"heartbeat")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["state"],"validating")
        with patch.object(self.broker,"_start_next"):
            done,request=self.action(item["task_id"],"complete")
            self.assertEqual(self.call("build_work",request),done)
        self.assertTrue(self.broker.scheduler.retention_allowed(item["key"]))
        available,_=self.action(other["task_id"],"reserve",paths=["README.md"]);self.assertTrue(available["acquired"])
        self.assertEqual(Path(other["workspace_path"],"README.md").read_text(),"published\n")
    def test_release_claims_with_commit_completes_deployed_task(self):
        """One verified release of every claim frees the code and closes the task."""
        item=self.begin("release-close-task");other=self.begin("release-waiting-task")
        self.write(item,"README.md","published\n");job,commit=self.publish(item)
        value=self.broker.scheduler.store.get(item["key"])
        request={"action":"release_claims","task_id":item["task_id"],"scopes":value["scopes"],"reason":"Deployed and committed",
            "commit":commit,"request_id":"release-close","expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        with patch.object(self.broker,"_start_next"):
            done=self.call("build_work",request)
            self.assertEqual(self.call("build_work",request),done)
        self.assertEqual((done["state"],done["scopes"]),("complete",[]))
        self.assertEqual(done["evidence"]["deployment"]["commit"],commit)
        self.assertTrue(self.broker.scheduler.retention_allowed(item["key"]))
        available,_=self.action(other["task_id"],"reserve",paths=["README.md"]);self.assertTrue(available["acquired"])
    def test_release_claims_accepts_drift_the_build_did_not_touch(self):
        """Unrelated checkout drift still frees the task, asked about or not; drift in its own files does not."""
        item=self.begin("proceed-release-task")
        self.write(item,"README.md","published\n");job,commit=self.publish(item)
        def release(n):
            value=self.broker.scheduler.store.get(item["key"])
            request={"action":"release_claims","task_id":item["task_id"],"scopes":value["scopes"],"reason":"Deployed and committed",
                "commit":commit,"request_id":f"proceed-release-{n}","expected_revision":value["revision"],"expected_epoch":value["epoch"]}
            with patch.object(self.broker,"_start_next"):return self.call("build_work",request)
        own=lambda *paths:{"status":"drift","digest":"e"*64,"affected":0,"promotion_conflicts":0,"total":len(paths),"files":[{"path":p}for p in paths]}
        drift=own("config/other.json")
        for n,(sync,ack) in enumerate([(drift|{"affected":1},"d"*64),(drift|{"promotion_conflicts":1},"d"*64),({"status":"unavailable"},None),
                                      (own("config/other.json","README.md"),None),(drift|{"total":41},None),(drift|{"files":None},None)]):
            job.update(synchronization=sync,sync_ack_digest=ack)
            with self.assertRaisesRegex(ValueError,"Current synchronized completed release required"):release(n)
        job.update(synchronization=drift,sync_ack_digest=None)
        done=release(9)
        self.assertEqual((done["state"],done["scopes"]),("complete",[]))
    def test_a_real_drift_report_tells_the_releases_own_files_from_others(self):
        """Its own file edited, made executable or deleted after promotion keeps the claims, also in settle's gate."""
        released=fixtures.context(extra={"v3/README.md":"published\n","v3/config/other.json":"{}\n"})
        entries=self.broker.scheduler_entries(released)
        def report(name,value):
            files=dict(entries);files.pop(name)
            if value:files[name]=value
            # As after a deployment: against the release itself, without the job's paths.
            return fixtures.host.release.checkout_drift(released,fixtures.host.release.archive(files,fixtures.host.context_digest),released,(),fixtures.host.context_digest)
        mode,body=entries["v3/README.md"]
        gate=lambda sync:self.broker.scheduler.release_synchronized({"synchronization":sync,"changed_paths":["v3/README.md"]})
        for value in((mode,b"edited\n"),(mode|0o100,body),None):
            sync=report("v3/README.md",value);self.assertEqual(("drift",0),(sync["status"],sync["affected"]));self.assertFalse(gate(sync))
        self.assertTrue(gate(report("v3/config/other.json",(mode,b"[]\n"))))
    def test_acceptance_allows_content_identical_path_absent_from_commit(self):
        """A mode-only released path has nothing to commit; a real change still must be committed."""
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/keep.md":"same\n"})
        item=self.begin("identical-path-task");self.write(item,"README.md","published\n")
        tree=Path(item["workspace_path"]).parent;base=(tree/"baseline.tar").read_bytes()
        job,_=self.publish(item);(self.broker.state/job["job_id"]/"base.tar").write_bytes(base)
        live=self.runner.source
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,check=True).stdout.decode().strip()
        git("add","docs/keep.md");git("commit","-qm","seed unchanged file")
        # A later commit that commits no released path is not this release's commit.
        git("commit","--allow-empty","-qm","unrelated later commit");commit=git("rev-parse","HEAD")
        job["changed_paths"]=["v3/README.md","v3/docs/keep.md"]
        with self.assertRaisesRegex(ValueError,r"Release path absent from selected commit: [0-9a-f]{12} commits none of the released paths"):
            self.action(item["task_id"],"acceptance",job_id=job["job_id"],commit=commit,acceptance=[{"check":"fixture","passed":True}])
        (live/"README.md").write_text("other\n");git("commit","-qam","unrelated");(live/"README.md").write_text("published\n");git("commit","-qam","release")
        result,_=self.action(item["task_id"],"acceptance",job_id=job["job_id"],commit=git("rev-parse","HEAD"),acceptance=[{"check":"fixture","passed":True}])
        self.assertEqual(result["state"],"validating")
    def test_acceptance_allows_released_path_another_writer_committed_first(self):
        """A live save the live committer committed earlier passes only when parent, commit and release bytes agree."""
        item=self.begin("inherited-path-task");self.write(item,"README.md","published\n");self.write(item,"docs/live.json","76\n")
        tree=Path(item["workspace_path"]).parent;base=(tree/"baseline.tar").read_bytes()
        job,_=self.publish(item);(self.broker.state/job["job_id"]/"base.tar").write_bytes(base)
        live=self.runner.source
        def git(*args):return subprocess.run(["git","-C",str(live),*args],stdout=subprocess.PIPE,check=True).stdout.decode().strip()
        def accept(commit):
            return self.action(item["task_id"],"acceptance",job_id=job["job_id"],commit=commit,acceptance=[{"check":"fixture","passed":True}])[0]
        job["changed_paths"]=["v3/README.md","v3/docs/live.json"]
        (live/"README.md").write_text("original\n");git("commit","-qam","base")
        # Refused: the live committer committed other bytes than the release deployed.
        (live/"docs/live.json").write_text("77\n");git("add","docs/live.json");git("commit","-qm","live save 77")
        (live/"docs/live.json").write_text("76\n");(live/"README.md").write_text("published\n")
        git("commit","-qm","release","--","README.md");stale=git("rev-parse","HEAD")
        with self.assertRaisesRegex(ValueError,"Commit bytes differ from release"):accept(stale)
        # Refused: a merge lists no paths, and its first parent held other bytes for the live file.
        git("commit","-qam","live save 76");other=git("rev-parse","HEAD")
        merge=git("commit-tree","HEAD^{tree}","-p",stale,"-p",other,"-m","merge");git("reset","-q","--soft",merge)
        with self.assertRaisesRegex(ValueError,r"Release path absent from selected commit: docs/live\.json \(not in "):accept(merge)
        (live/"docs/gone.md").write_text("gone\n");git("add","docs/gone.md");git("commit","-qm","add gone")
        git("rm","-q","docs/gone.md");git("commit","-qm","another writer removes gone")
        (live/"README.md").write_text("other\n");git("commit","-qam","unrelated")
        (live/"README.md").write_text("published\n");git("commit","-qam","release");commit=git("rev-parse","HEAD")
        # Refused: a released deletion of a path git tracked must be committed by this release.
        job["changed_paths"]=["v3/README.md","v3/docs/live.json","v3/docs/gone.md"]
        with self.assertRaisesRegex(ValueError,r"Release path absent from selected commit: docs/gone\.md \(released deletion of a path git tracked"):accept(commit)
        # Allowed: parent == commit == release for the live file; the commit commits the rest.
        job["changed_paths"]=["v3/README.md","v3/docs/live.json"]
        self.assertEqual(accept(commit)["state"],"validating")
    def test_changed_promoted_source_rejects_completion(self):
        """Fresh completion validation catches an edit made after acceptance."""
        item=self.begin("changed-promoted-task");self.write(item,"README.md","published\n");job,commit=self.publish(item)
        self.action(item["task_id"],"acceptance",job_id=job["job_id"],commit=commit,acceptance=[{"check":"fixture","passed":True}])
        (self.runner.source/"README.md").write_text("later change\n")
        with self.assertRaisesRegex(ValueError,"Promoted source changed"):self.action(item["task_id"],"complete")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["state"],"validating")
    def failed_generation(self,label):
        """Freeze an unpublished draft without changing the published fixture."""
        item=self.begin(label);self.write(item,"README.md","unpublished correction\n")
        tree=Path(item["workspace_path"]).parent;blob=self.broker.scheduler_task_snapshot(tree)
        folder=self.broker.state/str(uuid.uuid4());folder.mkdir();(folder/"task.tar").write_bytes(blob)
        current=self.broker.scheduler.store.get(item["key"])
        job={"job_id":folder.name,"task_id":label,"user_id":item["user_id"],"workspace":item["workspace"],
            "status":"failed","effects_started":False,"ownership_id":item["key"],"source_generation":current["generation"]}
        self.broker.jobs[job["job_id"]]=job;item.update(status="closed",job_id=job["job_id"]);self.broker._save_work()
        return item,job,blob,(tree/"baseline.tar").read_bytes()

    def test_failed_continuation_preserves_draft_baseline_and_receipt(self):
        """Correction retains unpublished bytes and claims while fencing the failed generation."""
        item,job,blob,baseline=self.failed_generation("failed-correction")
        before=self.broker.scheduler.store.get(item["key"]);receipt=dict(job)
        result,request=self.action(item["task_id"],"continue")
        tree=Path(item["workspace_path"]).parent;archive=self.broker.work_dir/"generations"/item["key"]/job["job_id"]
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),blob)
        self.assertEqual((tree/"baseline.tar").read_bytes(),baseline)
        self.assertEqual(self.broker.scheduler_task_snapshot(archive),blob)
        self.assertEqual((archive/"baseline.tar").read_bytes(),baseline)
        self.assertEqual(self.broker.jobs[job["job_id"]],receipt)
        self.assertEqual(self.runner.blob,fixtures.context(extra={"v3/README.md":"original\n"}))
        self.assertEqual(result,self.call("build_work",request))
        self.assertEqual(result["ownership"]["scopes"],before["scopes"])
        self.assertGreater(result["ownership"]["generation"],before["generation"])
        self.write(item,"README.md","fixed unpublished correction\n")

    def test_a_refused_reopen_names_the_jobs_that_still_run(self):
        """#762: the refusal said the failed release was no failed release, when a check of the task was still queued."""
        item,job,_,_=self.failed_generation("busy-reopen")
        self.broker.jobs["c"*36]={**job,"job_id":"c"*36,"operation":"check","status":"queued"}
        with self.assertRaisesRegex(ValueError,r"Cannot reopen: these jobs .*cccccccc \(check, queued\).*buildctl cancel"):self.action(item["task_id"],"reopen")

    def test_continuing_a_failed_release_claims_its_issues_again_and_a_finished_one_does_not(self):
        """The `begin` issue event goes out once more only when the attempts may have lapsed unreleased."""
        item,_,_,_=self.failed_generation("failed-issues");item["issue_events"]=["begin"]
        self.action(item["task_id"],"continue")
        self.assertEqual(item["issue_events"],["begun"])
        item=self.begin("finished-issues");self.write(item,"README.md","published\n");self.publish(item)
        item["issue_events"]=["begin"]
        self.action(item["task_id"],"continue")
        self.assertEqual(item["status"],"open");self.assertEqual(item["issue_events"],["begin"])

    def test_failed_continuation_recovers_after_filesystem_switch(self):
        """An interrupted failed-draft correction reuses the original generation switch."""
        item,job,blob,baseline=self.failed_generation("failed-switch")
        original=self.broker.scheduler.store.edited;once=[True]
        def after_commit(*args):
            result=original(*args)
            if once[0]:once[0]=False;raise OSError("fixture failed switch")
            return result
        current=self.broker.scheduler.store.get(item["key"])
        request={"action":"continue","task_id":item["task_id"],"request_id":"failed-switch-fixture",
            "expected_revision":current["revision"],"expected_epoch":current["epoch"]}
        with patch.object(self.broker.scheduler.store,"edited",side_effect=after_commit):
            with self.assertRaisesRegex(OSError,"failed switch"):self.call("build_work",request)
        result=self.call("build_work",request)
        self.assertEqual(result,self.call("build_work",request))
        tree=Path(item["workspace_path"]).parent
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),blob)
        self.assertEqual((tree/"baseline.tar").read_bytes(),baseline)
        self.assertEqual(item["previous_jobs"],[job["job_id"]])

    def test_failed_orphan_continuation_reconciliation_preserves_unpublished_source(self):
        """Legacy post-switch recovery binds the failed draft separately from its merge baseline."""
        item,job,blob,baseline=self.failed_generation("failed-orphan-correction")
        scheduler=self.broker.scheduler;store=scheduler.store
        with store.transaction()as db:store.update(db,store.get(item["key"],db),state="orphaned")
        value=store.get(item["key"]);owner=scheduler.owner(self.trusted,self.workspace)
        item["base_inputs_sha256"]=self.broker.scheduler_digest(baseline)
        original={"action":"continue","task_id":item["task_id"],"request_id":"failed-orphan-switch",
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        path=scheduler.journal_path(owner,original["request_id"],item["key"])
        digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,original]).encode()).hexdigest()
        record={"digest":digest,"state":"pending","request_id":original["request_id"],"task_key":item["key"],"value":value,"previous_job":job["job_id"]}
        scheduler.write_record(path,record)
        with self.assertRaisesRegex(ValueError,"Editing ownership"):
            scheduler.continuation(item,original,value,record,path,owner,value["revision"],value["epoch"],"failed-orphan-fixture")
        request={"action":"reconcile_continuation","task_id":item["task_id"],"original_request_id":original["request_id"],
            "expected_transition_sha256":digest,"expected_revision":value["revision"],"expected_epoch":value["epoch"],"request_id":"failed-orphan-recovery"}
        result=self.call("build_work",request)
        self.assertEqual(result,self.call("build_work",request))
        tree=Path(item["workspace_path"]).parent
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),blob)
        self.assertEqual((tree/"baseline.tar").read_bytes(),baseline)
        self.assertTrue(result["source_preserved"]);self.assertFalse(result["deployment_replayed"])
        self.assertEqual(job["status"],"failed");self.assertEqual(result["ownership"]["scopes"],value["scopes"])

    def test_failed_continuation_rejects_effects_unsettled_or_changed_draft(self):
        """No uncertain publication or changed frozen draft can become editable through recovery."""
        item,job,blob,baseline=self.failed_generation("failed-reject")
        for status,effects in (("failed",True),("running",False),("uncertain",False),("interrupted",False)):
            job.update(status=status,effects_started=effects)
            with self.assertRaisesRegex(ValueError,"pre-effect failed"):self.action(item["task_id"],"continue")
        job.update(status="failed",effects_started=False)
        Path(item["workspace_path"],"README.md").write_text("unexpected draft mutation\n")
        with self.assertRaisesRegex(ValueError,"Retained source generation changed"):self.action(item["task_id"],"continue")
        self.assertEqual(item["status"],"closed")

    def test_continue_retry_recovers_after_filesystem_switch(self):
        """A crash between ownership mutation and task persistence preserves one generation switch."""
        item=self.begin("continue-task");self.write(item,"README.md","published\n");self.publish(item)
        original=self.broker.scheduler.store.edited
        once=[True]
        def after_commit(*args):
            result=original(*args)
            if once[0]:once[0]=False;raise OSError("fixture crash after store commit")
            return result
        current=self.broker.scheduler.store.get(item["key"])
        request={"action":"continue","task_id":item["task_id"],"request_id":"recover-generation-fixture",
            "expected_revision":current["revision"],"expected_epoch":current["epoch"]}
        with patch.object(self.broker.scheduler.store,"edited",side_effect=after_commit):
            with self.assertRaisesRegex(OSError,"fixture crash"):self.call("build_work",request)
        result=self.call("build_work",request);self.assertEqual(result["status"],"open")
        self.assertEqual(len(item["previous_jobs"]),1)
        self.assertEqual(result,self.call("build_work",request))
        self.write(item,"README.md","correction\n")
        self.assertGreater(self.broker.scheduler.store.get(item["key"])["generation"],current["generation"])
    def test_reserve_retry_recovers_after_committed_refresh_failure(self):
        """A post-commit filesystem error retains the original CAS intent for recovery."""
        item=self.begin("reserve-refresh-task")
        current=self.broker.scheduler.store.get(item["key"])
        request={"action":"reserve","task_id":item["task_id"],"paths":["README.md"],
            "request_id":"reserve-refresh-recovery","expected_revision":current["revision"],
            "expected_epoch":current["epoch"]}
        with patch.object(self.broker.scheduler,"mark_waiter_refresh",side_effect=ValueError("fixture refresh failure")):
            with self.assertRaisesRegex(ValueError,"refresh failure"):self.call("build_work",request)
        self.assertIsNotNone(self.broker.scheduler.pending(item["key"]))
        result=self.call("build_work",request)
        self.assertTrue(result["acquired"])
        self.assertIsNone(self.broker.scheduler.pending(item["key"]))
        self.assertEqual(result,self.call("build_work",request))
    def test_restart_migration_preserves_tracked_orphan_without_expanding(self):
        """A dormant active task cannot crash startup or lose its existing reservations."""
        item=self.begin("restart-orphan-migration");self.write(item,"README.md","held draft\n")
        before=self.broker.scheduler.store.get(item["key"])
        self.broker.scheduler.store.clock=lambda:time.time()+301
        self.broker.scheduler.store.orphan()
        orphan=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(orphan["state"],"orphaned")
        self.broker.scheduler.migrate_legacy()
        after=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(after,orphan)
        self.assertEqual(after["scopes"],before["scopes"])
        self.assertTrue(item["scheduler_classified"])
    def test_exact_request_reuse_rejects_changed_arguments(self):
        """An old receipt cannot authorize a different reservation body."""
        item=self.begin("request-reuse-task");_,request=self.action(item["task_id"],"reserve",paths=["README.md"])
        with self.assertRaisesRegex(ValueError,"Request ID reused"):self.call("build_work",{**request,"paths":["src/app.rs"]})
    def test_old_epoch_is_fenced_after_handoff(self):
        """An atomic followup transfer rejects writes from the old logical task."""
        item=self.begin("handoff-old-task");target=self.begin("handoff-new-task");self.write(item,"README.md","first\n")
        result,_=self.action(item["task_id"],"handoff",target_task_id=target["task_id"])
        self.assertEqual(result["previous"]["state"],"abandoned")
        with self.assertRaisesRegex(ValueError,"no longer open"):self.write(item,"README.md","stale\n")
        with self.assertRaises(PermissionError):
            self.broker.scheduler.store.assert_owned(item["key"],self.broker.scheduler.owner(self.trusted,self.workspace),1,[])
        self.write(target,"README.md","followup\n")
    def test_task_calls_renew_owned_heartbeat_without_reviving_orphan(self):
        """P10: any authenticated call naming an owned task is liveness; orphaned ownership still needs recovery."""
        item=self.begin("liveness-owner");self.write(item,"README.md","held\n")
        store=self.broker.scheduler.store;stale=time.time()-400
        with store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=? WHERE id=?",(stale,item["key"]))
        revision=store.get(item["key"])["revision"]
        self.call("build_work",{"action":"status","task_id":item["task_id"]})
        value=store.get(item["key"]);self.assertGreater(value["heartbeat"],stale+300);self.assertEqual(value["revision"],revision)
        with store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=?,state='orphaned' WHERE id=?",(stale,item["key"]))
        self.call("build_work",{"action":"status","task_id":item["task_id"]})
        value=store.get(item["key"]);self.assertEqual(value["state"],"orphaned");self.assertEqual(value["heartbeat"],stale)

    def board(self,clock=None):
        """An in-memory board service, wired into the broker as its client would be."""
        import importlib.util
        spec=importlib.util.spec_from_file_location("board_host_fixture",Path(fixtures.host.__file__).with_name("board_host.py"))
        module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
        board=module.Board(self.root/"board.sqlite",**({"clock":clock}if clock else{}))
        self.broker.scheduler.board=fixtures.host.scheduler_module.BoardClient(self.root/"board.sock",call=lambda request:module.handle(board,"broker",request))
        return module,board

    def test_queued_task_tells_its_blocker_once_and_counts_as_waiting(self):
        """A refused edit posts one automatic note on the holder's board and shows in its waiting count."""
        _,board=self.board()
        holder=self.begin("wait-holder");self.write(holder,"build.rs","held\n")
        waiter=self.begin("wait-waiter")
        for _ in range(2):
            with self.assertRaises(fixtures.host.scheduler_module.Conflict)as refused:self.write(waiter,"build.rs","mine\n")
        blocker=refused.exception.details["blockers"][0]
        self.assertEqual(blocker["note_with"]["target_task_id"],holder["task_id"])
        notes=board.list({"task":holder["task_id"]})["notes"]
        self.assertEqual(len(notes),1);self.assertEqual(notes[0]["from_task"],waiter["task_id"])
        # Only the blocking claim is named; the advisory path claim is not shown as blocking.
        self.assertIn("for module:workspace.",notes[0]["text"]);self.assertNotIn("path:build.rs",notes[0]["text"])
        rows=self.call("build_work",{"action":"reservations","task_id":holder["task_id"]})["tasks"]
        self.assertEqual(rows[0]["waiting_behind"],1)

    def test_resolved_automatic_wait_note_is_not_reposted_for_the_same_claim_set(self):
        """Resolving the automatic queued note suppresses it until the blocker or claim set changes."""
        _,board=self.board()
        holder=self.begin("note-holder");self.write(holder,"build.rs","held\n")
        waiter=self.begin("note-waiter")
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.write(waiter,"build.rs","mine\n")
        notes=board.list({"task":holder["task_id"]})["notes"]
        self.assertEqual(len(notes),1)
        self.call("build_work",{"action":"note_remove","task_id":waiter["task_id"],"note_id":notes[0]["id"],
                                "kind":"resolve","reason":"will wait"})
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.write(waiter,"build.rs","mine\n")
        self.assertEqual(board.list({"task":holder["task_id"]})["notes"],[])
        archived=board.list({"task":holder["task_id"],"archived":True})["notes"]
        self.assertEqual(len([n for n in archived if n.get("from_task")==waiter["task_id"]]),1)
        # Removing it again changes nothing and is not an error.
        again=self.call("build_work",{"action":"note_remove","task_id":waiter["task_id"],"note_id":notes[0]["id"],
                                      "kind":"resolve","reason":"will wait"})
        self.assertTrue(again["already_closed"])

    def test_releasing_claims_notifies_a_task_queued_on_them(self):
        _,board=self.board()
        holder=self.begin("release-holder");self.write(holder,"build.rs","held\n")
        waiter=self.begin("release-waiter")
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.write(waiter,"build.rs","mine\n")
        self.call("build_work",{"action":"suspend","task_id":holder["task_id"]})
        notes=board.list({"task":waiter["task_id"]})["notes"]
        self.assertTrue(any("released claims" in n["text"] for n in notes),notes)

    def test_path_awareness_and_reservations_show_holders_and_hide_claimless_rows(self):
        """Reads and begin paths name holders; reservations filter by path and hide claimless waiters."""
        holder=self.begin("aware-holder");self.write(holder,"README.md","held\n")
        reader=self.begin("aware-reader");self.write(reader,"docs/own.md","mine\n")
        read=self.call("file_read",{"task_id":reader["task_id"],"path":"README.md"})
        self.assertTrue(any(row["task"]==holder["task_id"] for row in read.get("held_by",[])),read)
        begun=self.call("build_work",{"action":"begin","task_id":"intent-task","summary":"Intended paths",
            "paths":["README.md"]})
        self.assertTrue(any(row["task"]==holder["task_id"] for row in begun["holders"]["held_by"]))
        rows=self.call("build_work",{"action":"reservations","paths":["README.md"]})["tasks"]
        self.assertEqual([row["label"]for row in rows],["aware-holder"])
        self.assertIn("idle_seconds",rows[0])
        claimless=self.begin("claimless-waiting")
        labels=[row["label"]for row in self.call("build_work",{"action":"reservations"})["tasks"]]
        self.assertNotIn(claimless["task_id"],labels)
    def test_unreachable_orphan_owner_releases_contested_claims(self):
        """A delivered orphan notice with a gone chat releases contested claims and notifies the waiter."""
        module,board=self.board()
        holder=self.begin("orphan-holder");self.write(holder,"build.rs","held\n")
        holder["user_id"]="app-user"
        waiter=self.begin("orphan-waiter")
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.write(waiter,"build.rs","mine\n")
        store=self.broker.scheduler.store
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(holder["key"],))
        self.broker.scheduler.housekeeping()
        post=next(n for n in board.list({"task":holder["task_id"]})["notes"] if "lost its heartbeat" in n["text"])
        module.handle(board,"app",{"action":"delivered","user":"admin","notes":[{"id":post["id"],"outcome":"gone"}]})
        self.broker.scheduler.housekeeping()
        self.assertNotIn("path:build.rs",store.get(holder["key"])["scopes"])
        self.assertEqual(holder["orphan_release"]["delivery"],"gone")
        self.assertTrue(any("released claims" in n["text"]for n in board.list({"task":waiter["task_id"]})["notes"]))
    def test_blocker_board_notes_cross_tasks_and_archive_when_the_task_ends(self):
        """Any operator posts on any open task from their own task; the broker vouches for it, and the
        note is archived when that task ends."""
        self.board();self.begin("board-author");target=self.begin("board-target")
        posted=self.call("build_work",{"action":"note","task_id":"board-author","target_task_id":"board-target","reason":"I need module:broker"})
        self.assertEqual((posted["note"]["from_task"],posted["note"]["to_task"],posted["note"]["verified"]),("board-author","board-target",True))
        read=self.call("build_work",{"action":"notes","task_id":"board-target"})
        self.assertEqual([n["text"]for n in read["notes"]],["I need module:broker"]);self.assertEqual(read["cycles"],[])
        with self.assertRaises(ValueError):self.call("build_work",{"action":"note","task_id":"board-author","target_task_id":"no-such-task","reason":"x"})
        with self.assertRaises(ValueError):self.call("build_work",{"action":"note","task_id":"board-author","reason":"x","job_id":"j"})
        # The in-app build_work tool adds a request_id to every call; the board accepts and ignores it.
        self.call("build_work",{"action":"note","task_id":"board-author","target_task_id":"board-target","reason":"again","request_id":"inapp-request-1"})
        aliased=self.call("build_work",{"action":"note","task_id":"board-author","target_task_id":"board-target","notes":"named notes"})
        self.assertEqual(aliased["status"],"posted")
        self.assertEqual(len(self.call("build_work",{"action":"notes","task_id":"board-target","request_id":"inapp-request-2"})["notes"]),3)
        # Another task's board is read on purpose with target_task_id (the in-app tool names its own task).
        other=self.call("build_work",{"action":"notes","task_id":"board-author","target_task_id":"board-target"})
        self.assertEqual((other["task_id"],len(other["notes"])),("board-target",3))
        target["provenance"]={"origin":"operator","session_name":"Finished chat"}
        target["status"]="abandoned";self.broker.scheduler.housekeeping()
        with self.assertRaisesRegex(ValueError,"has finished.*Finished chat"):
            self.call("build_work",{"action":"note","task_id":"board-author","target_task_id":"board-target","reason":"late"})
        self.assertEqual(self.broker.scheduler.board.notes("board-target")["notes"],[])
        archived=self.call("build_work",{"action":"notes","task_id":"board-target","archived":True})["notes"]
        self.assertEqual({n["removal"]for n in archived},{"task-ended"})

    def test_a_finished_task_whose_uncertain_release_holds_the_queue_still_takes_notes(self):
        """12-20 release 6dd9d958: its task was closed, so no note reached the session that had to reconcile it."""
        import time,uuid
        self.board()
        self.begin("hold-author");target=self.begin("hold-target")
        target["status"]="abandoned";self.broker.scheduler.housekeeping()
        job={"job_id":str(uuid.uuid4()),"task_id":"hold-target","operation":"plugin_deploy","status":"uncertain","effects_started":True,
             "isolated":True,"created_at":time.time(),"finished_at":time.time()}
        self.broker.jobs[job["job_id"]]=job
        self.assertTrue(self.broker.scheduler.holds_queue(target))
        posted=self.call("build_work",{"action":"note","task_id":"hold-author","target_task_id":"hold-target","reason":"please reconcile"})
        self.assertEqual(posted["status"],"posted")
        self.broker.scheduler.board.last_push=0;self.broker.scheduler.housekeeping()
        self.assertEqual([n["text"]for n in self.broker.scheduler.board.notes("hold-target")["notes"]],["please reconcile"])
        # Reconciled: the task is plainly finished again and refuses notes.
        job["status"]="completed"
        with self.assertRaisesRegex(ValueError,"has finished"):
            self.call("build_work",{"action":"note","task_id":"hold-author","target_task_id":"hold-target","reason":"late"})

    def test_board_service_rules(self):
        """Callers by kind, retract and clear rules, one-time notices, backstop, archive deletion and import."""
        now=[1000.0];module,board=self.board(clock=lambda:now[0])
        with self.assertRaises(PermissionError):module.handle(board,"operator",{"action":"tasks","live":[]})
        with self.assertRaises(PermissionError):module.handle(board,"app",{"action":"post","to_task":"target-task","text":"x"})
        note=module.handle(board,"app",{"action":"post","user":"admin","to_task":"target-task","from_task":"author-task","text":"ping"})
        self.assertEqual((note["author"],note["verified"]),("app/admin",False))
        for bad in ("","   ","x"*(module.MAX_TEXT+1),None):
            with self.assertRaises(ValueError):module.handle(board,"operator",{"action":"post","to_task":"target-task","text":bad})
        with self.assertRaises(PermissionError):module.handle(board,"operator",{"action":"remove","id":note["id"],"kind":"retract"})
        with self.assertRaises(ValueError):module.handle(board,"operator",{"action":"remove","id":note["id"],"kind":"clear"})
        module.handle(board,"operator",{"action":"remove","id":note["id"],"kind":"clear","reason":"blocker released","origin":"codex"})
        # The author hears once, on an explicit read of its own task; a progress read leaves it.
        self.assertEqual(module.handle(board,"operator",{"action":"list","task":"author-task"})["notices"],[])
        first=module.handle(board,"operator",{"action":"list","task":"author-task","notices":True})["notices"]
        self.assertEqual(first,["Your note to target-task was cleared by t480/codex: blocker released"])
        self.assertEqual(module.handle(board,"operator",{"action":"list","task":"author-task","notices":True})["notices"],[])
        mine=module.handle(board,"operator",{"action":"post","origin":"codex","to_task":"target-task","text":"mine"})
        module.handle(board,"operator",{"action":"remove","id":mine["id"],"kind":"retract","origin":"codex"})
        old=module.handle(board,"operator",{"action":"post","to_task":"target-task","text":"forgotten"})
        # 30 days on, the forgotten note is archived and the two removed a month ago are deleted.
        now[0]+=module.BACKSTOP_SECONDS+1;self.assertEqual(board.prune(),{"expired":1,"deleted":2})
        self.assertEqual(module.handle(board,"operator",{"action":"list","task":"target-task"})["notes"],[])
        self.assertIn(old["id"],[n["id"]for n in module.handle(board,"operator",{"action":"list","task":"target-task","archived":True})["notes"]])
        now[0]+=module.ARCHIVE_SECONDS+1;self.assertEqual(board.prune()["deleted"],1)
        legacy=self.root/"board.json";legacy.write_text(json.dumps({"notes":[{"id":"n1","to_label":"target-task","from_label":"author-task","origin":"t480/claude-code","text":"moved"}]}))
        self.assertEqual(board.import_legacy(legacy),1);self.assertFalse(legacy.exists())
        self.assertEqual([n["text"]for n in module.handle(board,"operator",{"action":"list","task":"target-task"})["notes"]],["moved"])

    def test_board_archives_notes_whose_author_task_ended(self):
        """A note such as "releasing now" is archived once its author's task ends; the author gets no notice."""
        module,board=self.board()
        module.handle(board,"broker",{"action":"tasks","live":[{"label":"author-task"},{"label":"target-task"}]})
        note=module.handle(board,"broker",{"action":"post","author":"t480/claude-code","verified":True,"to_task":"target-task","from_task":"author-task","text":"releasing now"})
        self.assertEqual(module.handle(board,"broker",{"action":"tasks","live":[{"label":"target-task"}]})["archived"],1)
        self.assertEqual(module.handle(board,"operator",{"action":"list","task":"target-task"})["notes"],[])
        archived=module.handle(board,"operator",{"action":"list","task":"target-task","archived":True})["notes"]
        self.assertEqual([(n["id"],n["removal"])for n in archived],[(note["id"],"author-ended")])
        self.assertEqual(module.handle(board,"operator",{"action":"list","task":"author-task","notices":True})["notices"],[])

    def test_board_delivers_notes_into_app_chats_once(self):
        """The broker names each task's owning chat; the app reads undelivered notes on app-owned tasks, marks
        them, and an undeliverable note gets one automatic reply on the sender's task (never a reply to a reply)."""
        module,board=self.board()
        module.handle(board,"broker",{"action":"tasks","live":[{"label":"app-task-1","owner_kind":"app","owner_session":"sess-1"},
                                                              {"label":"local-task","owner_kind":"t480/claude-code"}]})
        to_app=module.handle(board,"broker",{"action":"post","author":"t480/claude-code","verified":True,"to_task":"app-task-1","from_task":"local-task","text":"release chat?"})
        module.handle(board,"broker",{"action":"post","author":"app/admin","verified":True,"to_task":"local-task","from_task":"app-task-1","text":"for local"})
        with self.assertRaises(PermissionError):module.handle(board,"operator",{"action":"undelivered"})
        waiting=module.handle(board,"app",{"action":"undelivered","user":"admin"})["notes"]
        self.assertEqual([(n["id"],n["owner_session"])for n in waiting],[(to_app["id"],"sess-1")])
        with self.assertRaises(ValueError):module.handle(board,"app",{"action":"delivered","user":"admin","notes":[{"id":to_app["id"],"outcome":"maybe"}]})
        self.assertEqual(module.handle(board,"app",{"action":"delivered","user":"admin","notes":[{"id":to_app["id"],"outcome":"stopped"}]}),{"marked":[to_app["id"]],"replies":1})
        self.assertEqual(module.handle(board,"app",{"action":"undelivered","user":"admin"})["notes"],[])
        self.assertEqual(module.handle(board,"app",{"action":"delivered","user":"admin","notes":[{"id":to_app["id"],"outcome":"gone"}]})["marked"],[])
        replies=[n for n in module.handle(board,"operator",{"action":"list","task":"local-task"})["notes"]if n["auto"]]
        self.assertEqual(len(replies),1);self.assertIn("was stopped by its user",replies[0]["text"]);self.assertTrue(replies[0]["verified"])
        # The automatic reply on an app task is delivered but never answered automatically.
        module.handle(board,"broker",{"action":"tasks","live":[{"label":"app-task-1","owner_kind":"app","owner_session":"sess-1"},
                                                              {"label":"local-task","owner_kind":"app","owner_session":"sess-2"}]})
        auto=[n for n in module.handle(board,"app",{"action":"undelivered","user":"admin"})["notes"]if n["auto"]]
        self.assertEqual(module.handle(board,"app",{"action":"delivered","user":"admin","notes":[{"id":auto[0]["id"],"outcome":"gone"}]})["replies"],0)
        # The broker names owners from the task's origin.
        self.begin("owner-task");owner=self.broker.scheduler.board_owner(next(i for i in self.broker.work.values()if i["task_id"]=="owner-task"))
        self.assertNotEqual(owner["owner_kind"],"app")
        self.assertFalse(module.broker_child(os.getpid()))

    def test_a_queued_job_names_why_it_waits_and_never_a_compile_ahead(self):
        """12-23: a held check was shown "queued behind" the sidekick's compile ahead, which never holds a start;
        its real reason (an install hold) is now in its progress."""
        mine=self.begin("ahead-mine");now=time.time()
        self.broker.jobs["ahead-job"]={"job_id":"ahead-job","task_id":None,"status":"running","phase":"compile_ahead","created_at":now-60,
            "operation":"check","check_task":"compile_ahead"}
        self.broker.jobs["mine-job"]={"job_id":"mine-job","task_id":"ahead-mine","status":"queued","created_at":now,"ownership_id":mine["key"],
            "operation":"check","user_id":"codex-local","workspace":self.workspace,"waiting_reason":"held by the broker install of task x "+"y"*400}
        mine["job_id"]="mine-job"
        progress=self.call("v3_build_progress",{"job_id":"mine-job"})
        self.assertNotIn("ahead-job",[row["job_id"]for row in progress["queued_behind"]])
        self.assertTrue(progress["waiting_reason"].startswith("held by the broker install of task x"))
        self.assertEqual(len(progress["waiting_reason"]),300)

    def test_wait_cycle_through_an_uncertain_release_and_its_sessions_fix_task(self):
        """This morning's deadlock: mine is queued behind an uncertain release while the same session's fix
        task waits for a claim mine holds. Progress names the holder and reports the cycle once."""
        mine=self.begin("cycle-mine");holder=self.begin("cycle-holder");fix=self.begin("cycle-fix")
        for item in (holder,fix):item["summary"]="Folder move [origin=claude-code; session=UI shared]"
        store=self.broker.scheduler.store
        with store.transaction()as db:
            db.execute("UPDATE tasks SET state='owned',scopes=? WHERE id=?",(json.dumps(["module:workspace"]),mine["key"]))
            db.execute("UPDATE tasks SET state='waiting',requested=? WHERE id=?",(json.dumps(["module:workspace","path:Cargo.toml"]),fix["key"]))
        now=time.time()
        self.broker.jobs["held-job"]={"job_id":"held-job","task_id":"cycle-holder","status":"uncertain","phase":"checking_ui","effects_started":True,
            "created_at":now-60,"finished_at":now-30,"ownership_id":holder["key"],"operation":"build_deploy","isolated":True}
        self.broker.jobs["mine-job"]={"job_id":"mine-job","task_id":"cycle-mine","status":"queued","created_at":now,"ownership_id":mine["key"],"operation":"build_deploy"}
        mine["job_id"]="mine-job"
        cycles=self.broker.wait_cycles(mine["key"])
        self.assertEqual(len(cycles),1)
        self.assertEqual((cycles[0]["task_id"],cycles[0]["waiting_task_id"],cycles[0]["held"]),("cycle-holder","cycle-fix",["module:workspace"]))
        self.assertIn('queued behind cycle-holder (session "UI shared"), its uncertain release',cycles[0]["text"])
        self.assertEqual(self.broker.wait_cycles(holder["key"]),[])  # only a queued job can be in this cycle
        self.board()
        self.broker.jobs["mine-job"].update(user_id="codex-local",workspace=self.workspace)
        self.call("build_work",{"action":"note","task_id":"cycle-fix","target_task_id":"cycle-mine","reason":"Can you release module:broker?"})
        progress=self.call("v3_build_progress",{"job_id":"mine-job"})
        held=[row for row in progress["queued_behind"]if row["job_id"]=="held-job"]
        self.assertEqual([{k:v for k,v in row.items()if k!="next"}for row in held],
                         [{"job_id":"held-job","task_id":"cycle-holder","session":"UI shared","status":"uncertain","phase":"checking_ui"}])
        # The waiting job also gets the exact reconcile call (12-20).
        self.assertIn("action=reconcile job_id=held-job",held[0]["next"])
        self.assertEqual([n["text"]for n in progress["notes"]],["Can you release module:broker?"])
        self.assertEqual(len(progress["wait_cycles"]),1)
        with store.transaction()as db:db.execute("UPDATE tasks SET state='owned',requested='[]' WHERE id=?",(fix["key"],))
        self.assertEqual(self.broker.wait_cycles(mine["key"]),[])

SPEC=importlib.util.spec_from_file_location("artifact_prune",Path(__file__).parents[1]/"build-service/artifact_prune.py")
prune=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(prune)
class CloseoutHoldTests(unittest.TestCase):
    """The artifact pruner keeps a release's files while its failed closeout can still be retried."""
    def plan(self,now,task=None,job=None):
        """A completed isolated release finished at t=0 whose files are older than the age grace."""
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);jid="0845a771-30b4-4e94-9149-ec723040144f";key="a"*64
            for path in (root/jid,root/"coordination/trees"/key):path.mkdir(parents=True)
            jobs={jid:{"job_id":jid,"status":"completed","isolated":True,"finished_at":0,**(job or {})},
                  "b"*8:{"job_id":"b"*8,"status":"completed","isolated":True,"finished_at":now},"c"*8:{"job_id":"c"*8,"status":"completed","isolated":True,"finished_at":now}}
            items={key:{"task_id":"docs","status":"closed","job_id":jid,"finished_at":0,**(task or {})}}
            real_stat=prune.pathlib.Path.stat
            class Aged:
                """The real stat result with st_mtime 0, so every file is past the age grace."""
                st_mtime=0
                def __init__(self,result):self.result=result
                def __getattr__(self,name):return getattr(self.result,name)
            def aged(path,*args,**kwargs):
                # Real stat underneath: missing paths still raise and st_mode stays real, which
                # Path.exists/is_dir/is_symlink read through Path.stat on Python 3.12.
                return Aged(real_stat(path,*args,**kwargs))
            with patch.object(prune.pathlib.Path,"stat",aged):
                return {p.name for p in prune.plan(root,items,jobs,[],now,grace=86400)},prune.closeout_holds(items,jobs,now,86400)
    def test_a_pending_closeout_keeps_its_release_files_until_the_grace_ends(self):
        kept,held=self.plan(7300)
        self.assertEqual(kept,set());self.assertEqual(list(held.values()),["docs"])
        removed,held=self.plan(86401)
        self.assertEqual(removed,{"0845a771-30b4-4e94-9149-ec723040144f","a"*64});self.assertEqual(held,{})
    def test_released_waived_or_abandoned_closeouts_are_not_held(self):
        for task,job in [({}, {"write_claim_release":{"commit":"d"*40}}),({"closeout_waived":{"by":"broker"}},{}),({"status":"abandoned"},{})]:
            self.assertEqual(self.plan(7300,task,job)[1],{},(task,job))
if __name__=="__main__":unittest.main()

class DependencyPreparationAccessTests(unittest.TestCase):
    """Administrator agents may prepare runtime bases; members may not (BUILD-6, TOOL-3)."""
    def setUp(self):SchedulerBrokerTests.setUp(self)
    def tearDown(self):SchedulerBrokerTests.tearDown(self)
    def call(self,*args):return SchedulerBrokerTests.call(self,*args)
    def as_app(self,administrator):
        self.trusted={"user_id":"admin-user"if administrator else"member-user","session_id":self.workspace,
            "administrator":administrator,"lease_until":time.time()+120,"access_fingerprint":"f"*64}
    def test_cache_status_reads_for_administrators_only(self):
        from types import SimpleNamespace
        self.broker.package_cache=SimpleNamespace(enabled=True,status=lambda:{"generation":3})
        self.as_app(True)
        self.assertEqual(self.call("build_work",{"action":"dependency_cache_status"})["generation"],3)
        self.assertEqual(self.call("build_work",{"action":"dependency_cache_status","request_id":"app-read"})["generation"],3)
        self.as_app(False)
        with self.assertRaisesRegex(PermissionError,"Administrator dependency cache read"):
            self.call("build_work",{"action":"dependency_cache_status"})
    def test_members_cannot_prepare_and_administrators_refresh_once_a_day(self):
        self.as_app(False)
        with self.assertRaisesRegex(PermissionError,"administrator cache preparation"):
            self.call("build_work",{"action":"prepare_dependency_cache","task_id":"any","request_id":"member-prepare","refresh":True})
        self.as_app(True)
        self.call("build_work",{"action":"begin","task_id":"admin-prepare","summary":"Prepare fixture"})
        self.broker.resources.enabled=True
        self.broker.package_cache.fresh=lambda blob,seconds:True
        with patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob):
            with self.assertRaisesRegex(ValueError,"limited to one a day"):
                self.call("build_work",{"action":"prepare_dependency_cache","task_id":"admin-prepare","request_id":"admin-refresh","refresh":True})
            self.broker.package_cache.fresh=lambda blob,seconds:False
            with patch.object(self.broker.pool,"submit")as submit:
                job=self.call("build_work",{"action":"prepare_dependency_cache","task_id":"admin-prepare","request_id":"admin-refresh-2","refresh":True})
            self.assertEqual(job["phase"],"preparing_dependency_cache");submit.assert_called_once()
            # The running job keeps passing its ownership check on the claim-free task.
            running=self.broker.jobs[job["job_id"]];self.broker._lease(running)
            running["phase"]="verifying_dependency_cache";self.broker._lease(running)
            with self.assertRaisesRegex(ValueError,"already running"):
                self.call("build_work",{"action":"prepare_dependency_cache","task_id":"admin-prepare","request_id":"admin-refresh-3"})

class QueueHoldTests(unittest.TestCase):
    """An uncertain release holding the whole queue is named to every caller, and admins can reconcile it."""
    def setUp(self):SchedulerBrokerTests.setUp(self)
    def tearDown(self):SchedulerBrokerTests.tearDown(self)
    def call(self,*args):return SchedulerBrokerTests.call(self,*args)
    begin=SchedulerBrokerTests.begin
    def hold(self,workspace=None):
        """A build_deploy that went live and ended uncertain, plus a non-isolated queued job behind it."""
        now=time.time();uncertain={"job_id":"held-release","status":"uncertain","isolated":True,"effects_started":True,
            "operation":"build_deploy","created_at":now-60,"finished_at":now,"reason":"host job authorization expired",
            "workspace":workspace or self.workspace,"task_id":"tier-lists","user_id":"admin-user"}
        queued={"job_id":"waiting-docs","status":"queued","operation":"plugin_deploy","created_at":now,"user_id":"admin-user"}
        self.broker.jobs.update({j["job_id"]:j for j in (uncertain,queued)})
        return uncertain,queued
    def as_app(self,administrator,workspace=None,lease=True):
        self.workspace=workspace or self.workspace
        self.trusted={"user_id":"admin-user"if administrator else"member-user","session_id":self.workspace,
            "administrator":administrator,**({"lease_until":time.time()+120,"access_fingerprint":"f"*64}if lease else{})}
    def test_reconcile_busy_refusal_names_the_owning_task_and_session(self):
        item=self.begin("busy-reconcile-task")
        item["provenance"]={"origin":"operator","session_name":"Broker roadmap build"}
        self.broker.jobs["busy-release"]={"job_id":"busy-release","ownership_id":item["key"],
            "task_id":item["task_id"],"status":"running","operation":"build_deploy"}
        self.broker.active="busy-release"
        try:
            text=str(self.broker._queue_busy_error())
            self.assertRegex(text,"busy-reconcile-task.*Broker roadmap build")
            self.assertIn("action=wait with that job_id",text)
        finally:
            self.broker.active=None
            self.broker.jobs.pop("busy-release",None)
    def test_queued_jobs_name_the_holding_release_until_it_is_adopted(self):
        uncertain,queued=self.hold()
        self.broker._start_next()
        self.assertIn("held-release",queued["waiting_reason"]);self.assertIn("reconcile=adopt",queued["waiting_reason"])
        uncertain["operator_adopted_at"]=time.time();self.broker._start_next()
        self.assertNotIn("waiting_reason",queued)
    def test_maintenance_status_reports_the_hold_and_whether_it_serves(self):
        self.hold()
        with patch.object(self.broker,"_runtime_release_matches",return_value=True):
            held=self.call("build_service_maintenance",{"action":"status"})["held_by"]
        self.assertEqual((held["job_id"],held["operation"],held["serving"]),("held-release","build_deploy",True))
    def test_finish_and_check_replies_carry_the_hold(self):
        self.hold()
        with patch.object(self.broker,"_handle",return_value={"status":"queued","job_id":"waiting-docs"}):
            for action in ("finish","check"):
                self.assertEqual(self.call("build_work",{"action":action})["queue_held_by"]["job_id"],"held-release")
            self.assertNotIn("queue_held_by",self.call("build_work",{"action":"status"}))
    def test_another_sessions_release_needs_an_approved_lease_and_tells_its_task(self):
        owner=str(uuid.uuid4());self.hold(workspace=owner);posted=[]
        reconcile={"action":"reconcile","job_id":"held-release","reconcile":"adopt","reason":"release is serving"}
        self.as_app(False,lease=True)
        with self.assertRaises(PermissionError):self.call("build_work",reconcile)
        self.as_app(True,workspace=str(uuid.uuid4()),lease=False)
        with self.assertRaisesRegex(PermissionError,"another session.*tier-lists.*approval of this call"):self.call("build_work",reconcile)
        self.as_app(True,lease=True)
        with patch.object(self.broker,"_adopt_verified_release",return_value={"status":"completed"}),\
             patch.object(self.broker.scheduler.board,"call",side_effect=posted.append):
            self.assertEqual(self.call("build_work",reconcile)["status"],"completed")
        self.assertEqual(posted[0]["to_task"],"tier-lists");self.assertIn("release is serving",posted[0]["text"])

    def test_refusals_name_the_holding_release_and_the_next_step(self):
        uncertain,_=self.hold();self.as_app(True)
        base={"action":"reconcile","reconcile":"adopt","reason":"release is serving"}
        with self.assertRaisesRegex(ValueError,"Unknown broker job; the release holding the queue is job held-release"):
            self.call("build_work",{**base,"job_id":"no-such-job"})
        with self.assertRaisesRegex(ValueError,"can be reconciled; the release holding the queue is job held-release"):
            self.call("build_work",{**base,"job_id":"waiting-docs"})
        newer={**uncertain,"job_id":"newer-release","finished_at":uncertain["finished_at"]+5}
        self.broker.jobs["newer-release"]=newer
        with self.assertRaisesRegex(ValueError,"reconcile job newer-release first"):
            self.call("build_work",{**base,"job_id":"held-release"})
        del self.broker.jobs["newer-release"]
        with patch.object(self.broker,"_runtime_release_matches",return_value=False):
            with self.assertRaisesRegex(ValueError,"backend recovery stays with the local operator"):
                self.call("build_work",{**base,"job_id":"held-release"})
            uncertain["hot_assets"]=True
            with self.assertRaisesRegex(ValueError,"use reconcile=mark_not_installed"):
                self.call("build_work",{**base,"job_id":"held-release"})
        self.as_app(False)
        with self.assertRaisesRegex(PermissionError,"an administrator session or the local operator must"):
            self.call("build_work",{**base,"job_id":"held-release"})
    def test_status_of_a_held_job_says_it_cannot_start_and_phases_show_why(self):
        self.hold();self.as_app(True);self.broker._start_next()
        original=self.broker._handle
        def fake(request):
            if request.get("name")=="v3_worker_job":return {"status":"queued","job_id":"waiting-docs"}
            return original(request)
        with patch.object(self.broker,"_handle",side_effect=fake):
            result=self.call("build_work",{"action":"status","job_id":"waiting-docs"})
        self.assertIn("cannot start",result["next"]);self.assertEqual(result["queue_held_by"]["job_id"],"held-release")
        rows=json.dumps(self.broker.detail_page(self.broker.jobs["waiting-docs"],"phases"))
        self.assertIn("queue held by uncertain release held-release",rows)

    def test_builds_dashboard_carries_the_hold_and_each_queued_jobs_reason(self):
        self.hold();self.as_app(True);self.broker._start_next()
        with patch.object(self.broker,"_runtime_release_matches",return_value=True):
            value=self.call("v3_build_dashboard",{})
        hold=value["queue_hold"]
        self.assertEqual((hold["job_id"],hold["serving"],hold["hot"],hold["waiting"]),("held-release",True,False,1))
        waiting=next(j for j in value["jobs"]if j["job_id"]=="waiting-docs")
        self.assertIn("held-release",waiting["waiting_reason"])
    def test_builds_page_reconcile_uses_the_session_reconcile_bounds(self):
        owner=str(uuid.uuid4());self.hold(workspace=owner);self.as_app(True)
        with self.assertRaisesRegex(ValueError,"unsupported reconcile argument"):
            self.call("v3_build_reconcile",{"job_id":"held-release","task_id":"x"})
        with patch.object(self.broker,"_adopt_verified_release",return_value={"status":"completed"}),\
             patch.object(self.broker.scheduler.board,"call"):
            self.assertEqual(self.call("v3_build_reconcile",{"job_id":"held-release","reconcile":"adopt",
                "reason":"adopted from the Builds page"})["status"],"completed")
    def test_session_adopt_continues_a_build_release_stopped_while_checking_ui(self):
        uncertain,_=self.hold();self.as_app(True)
        uncertain.update(operation="build_deploy",phase="checking_ui",hot_assets=False)
        reconcile={"action":"reconcile","job_id":"held-release","reconcile":"adopt","reason":"images are serving"}
        seen=[]
        def verified(job,trusted,workspace):
            seen.append((job["job_id"],trusted,workspace));return {"job_id":job["job_id"],"status":"completed","effects_replayed":False}
        with patch.object(self.broker,"_reconcile_build_ui_check",side_effect=verified),\
             patch.object(self.broker.scheduler.board,"call"):
            self.assertEqual(self.call("build_work",reconcile)["status"],"completed")
        self.assertEqual(seen,[("held-release",None,None)])
        uncertain.update(phase="packaging")
        with patch.object(self.broker,"_runtime_release_matches",return_value=False):
            with self.assertRaisesRegex(ValueError,"stopped at phase packaging"):
                self.call("build_work",reconcile)
    def test_hot_release_interrupted_while_checking_ui_is_adoptable_when_served(self):
        uncertain,_=self.hold()
        uncertain.update(operation="plugin_deploy",hot_assets=True,phase="checking_ui",inputs_sha256="d"*64,
                         images={"api":"a","loop":"l"},changed_paths=["v3/config/web/chat/chat-header.json"])
        folder=self.broker.state/"held-release";folder.mkdir(parents=True,exist_ok=True)
        (folder/"candidate.tar").write_bytes(b"candidate")
        runner=self.broker.runner
        with patch.object(fixtures.host,"context_digest",return_value=("d"*64,)),\
             patch.object(runner,"current_asset_id",return_value="held-release",create=True),\
             patch.object(runner,"healthy",return_value=True,create=True),\
             patch.object(runner,"verify_ui",return_value=None,create=True):
            self.assertTrue(self.broker._runtime_release_matches(uncertain))
            uncertain["hot_assets"]=False
            self.assertFalse(self.broker._runtime_release_matches(uncertain))
