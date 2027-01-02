"""Warm compile target kept in place (executor.warm_target_*, scheduler.warm_target_in_place): one rule per test."""
import importlib.util,json,os,shutil,tempfile,threading,time,types,unittest,unittest.mock,uuid
from pathlib import Path
import test_admin_build as fixtures
spec=importlib.util.spec_from_file_location("warm_executor",Path(__file__).parents[1]/"build-service/executor.py")
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
config_spec=importlib.util.spec_from_file_location("warm_config",Path(__file__).parents[1]/"build-service/config.py")
config_module=importlib.util.module_from_spec(config_spec);config_spec.loader.exec_module(config_module)
FILES={"v3/src/main.rs":"fn main() {}","v3/src/lib.rs":"pub fn a(){}","v3/config/embedded.json":"{}"}

class WarmTargetTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name)
        self.blob=fixtures.context(extra=FILES)
        # The real runner's lock: without one the background copy swapped folders under a take (#739).
        lock=threading.RLock()
        runner=types.SimpleNamespace(execution_entries=fixtures.host.Runner.execution_entries,compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},
                                     plugin_build_lock=lambda key,seconds=3600:lock)
        self.scheduler={"warm_target_in_place":True}
        self.worker=module.Executor(runner,None,{"state_root":str(self.root),"scheduler":self.scheduler})
    def tearDown(self):
        # A returned slot starts a background backup copy (warm-target-backup) into the slot folder; removing the
        # folder while it still writes failed now and then with "Directory not empty" (12-21). Stop and wait first.
        for handle in list(self.worker.__dict__.get("warm_backups",{}).values()):
            handle["cancel"].set()
        self.join_backup()
        self.temp.cleanup()
    def job(self,mode="dev"):
        """A job folder with its extracted source, as engine() has it before seeding."""
        job={"job_id":str(uuid.uuid4()),"release_mode":mode};root=self.root/"execution"/job["job_id"]
        for name,body in FILES.items():
            path=root/"source"/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text(body)
        (root/"output").mkdir(parents=True)
        return job,root/"source",root/"output"
    def compile(self,output,units=("webagent_v3-aa",),body=b"object"):
        """Stand-in for a compile: objects, dep-info naming /build sources, a fingerprint."""
        deps=output/"target/release/deps";deps.mkdir(parents=True,exist_ok=True)
        for unit in units:
            (deps/(unit+".d")).write_text("/output/target/release/deps/"+unit+": /build/src/main.rs /build/src/lib.rs\n")
            (deps/unit).write_bytes(body)
            fingerprint=output/"target/release/.fingerprint"/unit.replace("_","-");fingerprint.mkdir(parents=True,exist_ok=True)
            (fingerprint/"bin").write_text("f")
    def cycle(self,error=None,mode="dev"):
        """One engine job: take, prepare, compile, return. Returns (job, source, output, taken)."""
        job,source,output=self.job(mode)
        taken=self.worker.warm_target_take(job,output)
        self.worker.warm_target_prepare(job,self.blob,source,output,False)
        self.compile(output)
        self.worker.warm_target_return(job,error)
        self.join_backup()
        return job,source,output,taken
    def join_backup(self):
        """Wait for the background backup copy a return started (tests only)."""
        for thread in threading.enumerate():
            if thread.name=="warm-target-backup":thread.join(60)  # also one that only deletes old copies now
    def slot(self,mode="dev"):return self.worker.warm_slot({"release_mode":mode})

    def test_off_by_default_touches_nothing(self):
        """Setting off (absent or false): no slot, no record, argv and proof readers unchanged."""
        for value in ({},{"warm_target_in_place":False}):
            self.scheduler.clear();self.scheduler.update(value)
            job,source,output=self.job()
            self.assertFalse(self.worker.warm_target_take(job,output))
            self.worker.warm_target_prepare(job,self.blob,source,output,False);self.worker.warm_target_return(job,None)
            argv=["sh","-c","set -e\ncargo build --workspace --release"]
            self.assertIs(self.worker.warm_argv(job,argv,"compile_release"),argv)
            self.assertIsNone(self.worker.warm_units(job,output))
            self.assertNotIn("warm_target",job);self.assertFalse((self.root/"warm-targets").exists())
    def test_first_job_starts_cold_and_its_target_becomes_the_slot(self):
        job,_,output,taken=self.cycle()
        self.assertFalse(taken);self.assertEqual((job["warm_target"]["decision"],job["warm_target"]["reason"]),("cold","no_warm_target"))
        slot=self.slot();self.assertEqual(job["warm_target"]["returned"],"adopted")
        self.assertTrue((slot/"target/release/deps/webagent_v3-aa").is_file());self.assertFalse((output/"target").exists())
        self.assertFalse((slot/"in-use.json").exists())
        state=json.loads((slot/"state.json").read_text());self.assertEqual((state["builds"],state["last_job_id"]),(1,job["job_id"]))
        self.assertIn("v3/src/main.rs",json.loads((slot/"sources.json").read_text()))
    def test_next_job_moves_the_same_folder_in_without_copying(self):
        self.cycle();inode=(self.slot()/"target").stat().st_ino
        job,source,output=self.job()
        self.assertTrue(self.worker.warm_target_take(job,output))
        self.assertEqual((output/"target").stat().st_ino,inode);self.assertFalse((self.slot()/"target").exists())
        self.assertEqual(json.loads((self.slot()/"in-use.json").read_text())["job_id"],job["job_id"])
        self.assertEqual((job["warm_target"]["decision"],job["warm_target"]["builds"]),("used",1))
    def test_mtimes_follow_the_slot_record_so_only_changed_files_rebuild(self):
        _,old_source,_,_=self.cycle()
        recorded=json.loads((self.slot()/"sources.json").read_text())
        job,source,output=self.job();(source/"v3/src/lib.rs").write_text("pub fn changed(){}")
        self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False)
        newest=max(p.stat().st_mtime_ns for p in (output/"target").rglob("*")if p.is_file())
        self.assertEqual((source/"v3/src/main.rs").stat().st_mtime_ns,recorded["v3/src/main.rs"][1])
        self.assertGreater((source/"v3/src/lib.rs").stat().st_mtime_ns,newest)
        self.assertEqual((job["warm_target"]["mtimes_restored"],job["warm_target"]["files_newer"]),(len(recorded)-1,1))
    def test_stale_units_are_dropped_from_the_warm_target(self):
        self.cycle()
        deps=self.slot()/"target/release/deps";(deps/"gone-bb.d").write_text("x: /build/src/removed.rs\n")
        # A unit an earlier build left (part of the target when it was handed back, so in its inventory).
        (self.slot()/"inventory.json").write_text(json.dumps({"files":self.worker.warm_inventory(self.slot()/"target")}))
        job,source,output=self.job()
        self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False)
        self.assertFalse((output/"target/release/deps/gone-bb.d").exists());self.assertEqual(job["warm_target"]["stale_units_removed"],1)
    def test_a_slot_in_use_by_a_running_job_is_left_alone(self):
        self.cycle()
        first,_,first_output=self.job();self.assertTrue(self.worker.warm_target_take(first,first_output))
        second,_,second_output=self.job()
        self.assertFalse(self.worker.warm_target_take(second,second_output))
        self.assertEqual((second["warm_target"]["decision"],second["warm_target"]["reason"],second["warm_target"]["owner"]),("unavailable","in_use_by_other_job",first["job_id"]))
        self.assertEqual(json.loads((self.slot()/"in-use.json").read_text())["job_id"],first["job_id"])
        self.assertTrue((first_output/"target").is_dir())
        # Not the owner: nothing to return, the first job's target stays where it is.
        self.worker.warm_target_return(second,None);self.assertTrue((first_output/"target").is_dir())
    def test_a_leftover_marker_means_an_unfinished_build_and_starts_cold(self):
        """A marker naming a job this broker process does not run (crash, power loss, restart) is never trusted;
        without a backup (the backup tests cover the swap) the job starts cold."""
        self.cycle();slot=self.slot();module.shutil.rmtree(slot/"backup")
        (slot/"in-use.json").write_text(json.dumps({"job_id":str(uuid.uuid4())}))
        job,_,output=self.job()
        self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual((job["warm_target"]["decision"],job["warm_target"]["reason"]),("cold","interrupted_previous_build"))
        self.assertFalse((slot/"target").exists());self.assertFalse((slot/"sources.json").exists())
        self.assertEqual(json.loads((slot/"in-use.json").read_text())["job_id"],job["job_id"])
    def test_a_restarted_broker_does_not_trust_its_own_earlier_marker(self):
        self.cycle();module.shutil.rmtree(self.slot()/"backup");job,_,output=self.job();self.worker.warm_target_take(job,output)
        self.worker.warm_owners.clear()  # what a broker restart loses
        again,_,again_output=self.job()
        self.assertFalse(self.worker.warm_target_take(again,again_output))
        self.assertEqual(again["warm_target"]["reason"],"interrupted_previous_build")
    def test_periodic_cold_rebuild(self):
        self.scheduler["warm_target_cold_rebuild_days"]=2
        self.cycle();state=json.loads((self.slot()/"state.json").read_text())
        state["created_at"]=time.time()-3*86400;(self.slot()/"state.json").write_text(json.dumps(state))
        job,_,_,taken=self.cycle()
        self.assertFalse(taken);self.assertEqual(job["warm_target"]["reason"],"periodic_cold_rebuild")
        fresh=json.loads((self.slot()/"state.json").read_text())
        self.assertEqual(fresh["builds"],1);self.assertGreater(fresh["created_at"],time.time()-60)
    def test_age_and_builds_carry_over_while_warm(self):
        self.cycle();created=json.loads((self.slot()/"state.json").read_text())["created_at"]
        self.cycle();state=json.loads((self.slot()/"state.json").read_text())
        self.assertEqual((state["builds"],state["created_at"]),(2,created))
    def test_untrusted_failures_discard_the_target(self):
        out_of_memory=RuntimeError("Compiler memory cap exceeded (OOM); check failed")
        for error in (PermissionError("cancelled"),out_of_memory,TimeoutError("phase"),ValueError("Compiled input absent from captured source")):
            self.cycle()
            job,_,output,taken=self.cycle(error)
            self.assertTrue(taken);self.assertEqual((job["warm_target"]["returned"],job["warm_target"]["return_reason"]),("discarded","failure_not_trusted"))
            self.assertFalse((output/"target").exists());self.assertFalse((self.slot()/"target").exists())
            self.assertFalse((self.slot()/"in-use.json").exists())
    def test_code_errors_and_test_failures_keep_the_target(self):
        code=RuntimeError("fixed command failed: error: could not compile `webagent-v3` (bin) due to 1 previous error");code.exit_code=101
        tests=ValueError("Focused verification failed");tests.failed_tests=["a::b"]
        suite=RuntimeError("fixed command failed: test result: FAILED. 1 passed; 1 failed")
        for error in (code,tests,suite):
            job,_,_,_=self.cycle(error)
            self.assertEqual(job["warm_target"]["returned"],"adopted");self.assertTrue((self.slot()/"target").is_dir())
        killed=RuntimeError("fixed command failed: could not compile");killed.exit_code=137
        job,_,_,_=self.cycle(killed);self.assertEqual(job["warm_target"]["returned"],"discarded")
    def test_an_audit_stop_keeps_the_target_unless_it_cut_a_compile_off(self):
        for cut,kept in ((None,"adopted"),("engine:rust1.90:release","discarded"),("engine:rust1.90:compile_test:core-v1","discarded")):
            with self.subTest(cut):
                job,source,output=self.job();self.worker.warm_target_take(job,output)
                self.worker.warm_target_prepare(job,self.blob,source,output,False);self.compile(output)
                job["audit_send_back"]={"decision":"revise"}
                job["phase_timings"]=[{"recipe":"engine:rust1.90:compile_test","outcome":"completed"},{"recipe":"engine:rust1.90:test","outcome":"failed"},
                    *([{"recipe":cut,"outcome":"failed"}]if cut else[])]
                self.worker.warm_target_return(job,PermissionError("host job stop requested"))
                self.assertEqual(job["warm_target"]["returned"],kept)
    def test_a_compile_still_running_is_never_handed_on(self):
        job,source,output=self.job();self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False);self.compile(output)
        job["active_phases"]=[{"phase":"compile_test","recipe":"engine:rust1.90:compile_test:core-v1"}]
        self.worker.warm_target_return(job,None)
        self.assertEqual(job["warm_target"]["return_reason"],"compile_still_running");self.assertFalse((self.slot()/"target").exists())
    def test_return_runs_once_and_a_changed_marker_is_kept(self):
        job,source,output=self.job();self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False);self.compile(output)
        other={"job_id":str(uuid.uuid4())};(self.slot()/"in-use.json").write_text(json.dumps(other))
        self.worker.warm_target_return(job,None)
        self.assertEqual(job["warm_target"]["return_reason"],"marker_changed");self.assertEqual(json.loads((self.slot()/"in-use.json").read_text()),other)
        self.worker.warm_target_return(job,None);self.assertNotIn(job["job_id"],self.worker.warm_owners)
    def test_stable_releases_never_use_the_warm_target(self):
        """W2: a stable release is compiled exactly as before; nothing under warm-targets/ is touched."""
        self.cycle(mode="dev");before=sorted(p.as_posix()for p in (self.root/"warm-targets").rglob("*"))
        job,source,output=self.job("stable")
        self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual((job["warm_target"]["decision"],job["warm_target"]["reason"]),("unavailable","stable_mode"))
        self.worker.warm_target_prepare(job,self.blob,source,output,False);self.worker.warm_target_return(job,None)
        self.assertNotIn(job["job_id"],self.worker.warm_owners)
        self.assertEqual(sorted(p.as_posix()for p in (self.root/"warm-targets").rglob("*")),before)
        self.assertIs(self.worker.warm_argv(job,["sh","-c","cargo build --release"],"compile_release")[2],"cargo build --release")
    def test_old_recipes_are_removed(self):
        self.cycle()
        old=self.root/"warm-targets/oldrecipe";(old/"target").mkdir(parents=True);(old/"state.json").write_text(json.dumps({"recipe":"old"}))
        job,_,_,_=self.cycle();self.assertEqual(job["warm_target"]["other_recipe_slots_removed"],["oldrecipe"])
        self.assertFalse(old.exists());self.assertTrue((self.slot()/"target").is_dir())
    def test_each_step_records_its_seconds(self):
        """W4: take, prepare, the disk sync and return are timed in the job record."""
        self.cycle();job,_,_,_=self.cycle()
        for key in ("take_seconds","prepare_seconds","sync_seconds","return_seconds"):
            self.assertIsInstance(job["warm_target"][key],float,key);self.assertGreaterEqual(job["warm_target"][key],0)
    def test_a_killed_or_crashed_compiler_is_not_a_code_error(self):
        """W1: exit 101 with 'could not compile' plus any sign of a killed, crashed or starved rustc or linker."""
        for marker in module.WARM_UNTRUSTED_COMPILE:
            error=RuntimeError("fixed command failed: error: could not compile `webagent-v3` (bin)\n"+marker+" 9 detail");error.exit_code=101
            self.assertFalse(module.Executor.warm_trusted_failure(error),marker)
            job,_,output,_=self.cycle(error)
            self.assertEqual((job["warm_target"]["returned"],job["warm_target"]["return_reason"]),("discarded","failure_not_trusted"),marker)
            self.assertFalse((self.slot()/"target").exists())
        for text in ("process didn't exit successfully: `rustc ...` (signal: 9, SIGKILL: kill)",
                "error: internal compiler error: unexpected panic","error: linking with `cc` failed: exit status: 1"):
            error=RuntimeError("error: could not compile `x`\n"+text);error.exit_code=101
            self.assertFalse(module.Executor.warm_trusted_failure(error),text)
    def test_a_failed_move_leaves_the_slot_and_seeds_as_usual(self):
        self.cycle();job,_,output=self.job()
        with unittest.mock.patch.object(module.os,"rename",side_effect=OSError(18,"cross-device")):
            self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual(job["warm_target"]["reason"],"rename_failed");self.assertTrue((self.slot()/"target").is_dir())
        self.assertFalse((self.slot()/"in-use.json").exists());self.assertNotIn(job["job_id"],self.worker.warm_owners)
    def test_symlinked_slot_is_refused_without_failing_the_release(self):
        (self.root/"elsewhere").mkdir();(self.root/"warm-targets").symlink_to(self.root/"elsewhere")
        job,_,output=self.job()
        self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual("unavailable",job["warm_target"]["decision"]);self.assertIn("symlink",job["warm_target"]["reason"])
        self.assertNotIn(job["job_id"],self.worker.warm_owners)
    # --- backup (user idea 12-21): fallback order warm -> backup -> seed copy; never fails a release ---
    def test_a_backup_is_made_after_each_return_in_the_background(self):
        job,_,_,_=self.cycle()
        slot=self.slot()
        self.assertEqual("made",job["warm_target"]["backup"]);self.assertIn("backup_seconds",job["warm_target"])
        self.assertEqual(self.worker.warm_inventory(slot/"target"),self.worker.warm_inventory(slot/"backup/target"))
        self.assertEqual(json.loads((slot/"inventory.json").read_text()),json.loads((slot/"backup/inventory.json").read_text()))
        self.assertEqual([],[p.name for p in slot.iterdir()if p.name.startswith("backup.")])
    def test_a_copy_a_broker_stop_cut_off_is_made_again_at_the_next_start(self):
        """#685: with a restart every half hour no safety copy was finished for 4 hours, and 5 cut-off ones took 116 GB."""
        self.cycle();slot=self.slot();shutil.rmtree(slot/"backup");(slot/"backup.new-dead/target").mkdir(parents=True)
        self.worker.warm_backups_resume();self.join_backup()
        self.assertEqual(self.worker.warm_inventory(slot/"target"),self.worker.warm_inventory(slot/"backup/target"))
        self.assertFalse((slot/"backup.new-dead").exists())
        with unittest.mock.patch.object(self.worker,"warm_backup_start")as start:
            self.worker.warm_backups_resume();start.assert_not_called()  # complete
            shutil.rmtree(slot/"backup");(slot/"in-use.json").write_text("{}");self.worker.warm_backups_resume();start.assert_not_called()
            (slot/"in-use.json").unlink();self.worker.warm_backups_resume();start.assert_called_once()
    def test_a_damaged_target_is_swapped_for_the_backup(self):
        """Short, empty or missing files (the 11-02 power cut) are found by the inventory before any compile."""
        self.cycle();slot=self.slot()
        (slot/"target/release/deps/webagent_v3-aa").write_bytes(b"")
        job,source,output=self.job()
        self.assertTrue(self.worker.warm_target_take(job,output))
        self.assertEqual(("used_backup","target_damaged"),(job["warm_target"]["decision"],job["warm_target"]["reason"]))
        self.assertEqual(b"object",(output/"target/release/deps/webagent_v3-aa").read_bytes())
        self.assertFalse((slot/"target").exists());self.assertFalse((slot/"backup/target").exists())
        self.assertEqual(self.worker.warm_owners[job["job_id"]]["sources_file"],slot/"backup/sources.json")
        self.worker.warm_target_prepare(job,self.blob,source,output,True);self.compile(output)
        self.worker.warm_target_return(job,None);self.join_backup()
        self.assertEqual("adopted",job["warm_target"]["returned"]);self.assertTrue((slot/"backup/target").is_dir())
    def test_an_interrupted_build_or_a_discarded_target_falls_back_to_the_backup(self):
        self.cycle();slot=self.slot()
        (slot/"in-use.json").write_text(json.dumps({"job_id":str(uuid.uuid4())}))
        job,_,output=self.job()
        self.assertTrue(self.worker.warm_target_take(job,output))
        self.assertEqual(("used_backup","interrupted_previous_build"),(job["warm_target"]["decision"],job["warm_target"]["reason"]))
        self.worker.warm_owners.clear();(slot/"in-use.json").unlink()
        self.cycle()                                                     # a fresh slot and backup
        self.cycle(PermissionError("cancelled"))                         # discarded: no target left in the slot
        job,_,output=self.job()
        self.assertTrue(self.worker.warm_target_take(job,output))
        self.assertEqual(("used_backup","no_warm_target"),(job["warm_target"]["decision"],job["warm_target"]["reason"]))
    def test_no_backup_or_an_incomplete_one_means_a_cold_start(self):
        self.cycle();slot=self.slot()
        (slot/"backup/target/release/deps/webagent_v3-aa").write_bytes(b"")     # the backup itself is short
        (slot/"target/release/deps/webagent_v3-aa").write_bytes(b"")
        job,_,output=self.job()
        self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual(("cold","target_damaged","incomplete_or_too_old"),(job["warm_target"]["decision"],job["warm_target"]["reason"],job["warm_target"]["backup_discarded"]))
        self.assertFalse((slot/"backup").exists())
    def test_the_periodic_cold_rebuild_drops_the_backup_too(self):
        self.scheduler["warm_target_cold_rebuild_days"]=2
        self.cycle();slot=self.slot();state=json.loads((slot/"state.json").read_text())
        state["created_at"]=time.time()-3*86400;(slot/"state.json").write_text(json.dumps(state))
        job,_,output=self.job()
        self.assertFalse(self.worker.warm_target_take(job,output))
        self.assertEqual("periodic_cold_rebuild",job["warm_target"]["reason"]);self.assertFalse((slot/"backup").exists())
    def test_the_next_take_cancels_a_backup_still_running_and_keeps_the_previous_one(self):
        self.cycle();slot=self.slot();previous=self.worker.warm_inventory(slot/"backup/target")
        copying=threading.Event()
        def slow(worker,source,target,cancel):
            target.mkdir();copying.set();return not cancel.wait(30)
        job,source,output=self.job();self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,True)
        self.compile(output,units=("webagent_v3-aa","webagent_engine-bb"))
        with unittest.mock.patch.object(module.Executor,"warm_copy",slow):
            self.worker.warm_target_return(job,None)
            self.assertTrue(copying.wait(10))
        handle=self.worker.warm_backups[slot.name]
        nxt,_,nxt_output=self.job()
        started=time.monotonic();self.assertTrue(self.worker.warm_target_take(nxt,nxt_output))
        self.assertLess(time.monotonic()-started,5)                     # never waits for the copy
        handle["thread"].join(30)
        self.assertEqual("cancelled",job["warm_target"]["backup"])
        self.assertEqual(previous,self.worker.warm_inventory(slot/"backup/target"))
        self.assertEqual([],[p.name for p in slot.iterdir()if p.name.startswith("backup.")])
    def test_a_copy_cut_off_by_a_broker_restart_is_deleted_by_the_next_one(self):
        self.cycle();slot=self.slot()
        for name in ("backup.new-dead","backup.old-dead"):(slot/name/"target").mkdir(parents=True);(slot/name/"target/x").write_text("x")
        self.cycle()
        self.assertEqual([],[p.name for p in slot.iterdir()if p.name.startswith("backup.")]);self.assertTrue((slot/"backup/target").is_dir())
    def test_an_old_copy_is_deleted_slowly_without_holding_a_release_or_the_next_copy(self):
        self.cycle();slot=self.slot();deleting=threading.Event();go=threading.Event();real=module.Executor.warm_delete
        lock=threading.Lock();self.worker.runner.plugin_build_lock=lambda key:lock;free=[]
        def held(worker,folders):free.append(not lock.locked());deleting.set();go.wait(30);real(worker,folders)
        with unittest.mock.patch.multiple(module.Executor,warm_delete=held,warm_space_short=lambda worker,folder:False):
            job,source,output=self.job();self.worker.warm_target_take(job,output)
            self.worker.warm_target_prepare(job,self.blob,source,output,True);self.compile(output);self.worker.warm_target_return(job,None)
            self.assertTrue(deleting.wait(10))
            self.assertEqual("made",job["warm_target"]["backup"]);self.assertEqual(1,len(list(slot.glob("backup.old-*"))))
            self.assertIsNone(self.worker.warm_backups.get(slot.name))   # a new copy may start
            self.assertEqual([True],free)                               # deleted outside the broker's lock
            nxt,_,nxt_output=self.job();self.assertTrue(self.worker.warm_target_take(nxt,nxt_output))
            go.set();self.join_backup()
        self.assertEqual([],list(slot.glob("backup.*")));self.assertTrue((slot/"backup/target").is_dir())
    def test_leftovers_go_before_the_copy_only_when_space_is_short(self):
        self.cycle();slot=self.slot()
        for short in (True,False):
            (slot/"backup.old-dead/target").mkdir(parents=True);seen=[];real=module.Executor.warm_copy
            def copy(worker,source,target,cancel):seen.append((slot/"backup.old-dead").exists());return real(worker,source,target,cancel)
            with unittest.mock.patch.multiple(module.Executor,warm_copy=copy,warm_space_short=lambda worker,folder:short):self.cycle()
            self.assertEqual([not short],seen);self.assertEqual([],list(slot.glob("backup.*")))
    def test_old_copies_are_deleted_at_the_pace_and_at_full_speed_when_space_is_short(self):
        def copy(name):
            folder=self.root/name/"target/deps";folder.mkdir(parents=True)
            for n in range(4):(folder/str(n)).write_bytes(b"x"*10000)
            return self.root/name
        outside=self.root/"outside";outside.mkdir();(outside/"keep").write_text("x");link=self.root/"backup.old-link";link.symlink_to(outside)
        with unittest.mock.patch.multiple(module.Executor,WARM_COPY_CHUNK=10000,WARM_COPY_BYTES_PER_SECOND=100000):
            with unittest.mock.patch.object(module.Executor,"warm_space_short",lambda worker,folder:False):
                slow=copy("backup.old-slow");started=time.monotonic();self.worker.warm_delete([slow,link,self.root/"absent"])
                self.assertGreaterEqual(time.monotonic()-started,0.38);self.assertFalse(slow.exists());self.assertTrue((outside/"keep").exists())
            checks=[]
            with unittest.mock.patch.multiple(module.Executor,WARM_COPY_BYTES_PER_SECOND=100,warm_space_short=lambda worker,folder:checks.append(folder)or len(checks)>1):
                fast=copy("backup.old-fast");started=time.monotonic();self.worker.warm_delete([fast])  # short in mid delete
                self.assertLess(time.monotonic()-started,5);self.assertFalse(fast.exists())
        with unittest.mock.patch.object(module.shutil,"disk_usage",lambda folder:types.SimpleNamespace(free=self.worker.WARM_DELETE_HURRY_BYTES)):
            self.assertTrue(self.worker.warm_space_short(self.root))
    def test_the_backup_copy_keeps_what_cp_a_keeps(self):
        source=self.root/"copy-source";(source/"deps/empty").mkdir(parents=True)
        big=source/"deps/lib.rlib";big.write_bytes(os.urandom(self.worker.WARM_COPY_CHUNK+5));os.link(big,source/"lib.rlib")
        tool=source/"deps/tool";tool.write_text("x");tool.chmod(0o755);(source/"deps/none").touch()
        for path in (big,tool,source/"deps/empty",source/"deps",source):os.utime(path,ns=(10**18,10**18+7))
        copy=self.root/"copy-target"
        self.assertTrue(self.worker.warm_copy(source,copy,threading.Event()))
        self.assertEqual(self.worker.warm_inventory(source),self.worker.warm_inventory(copy))
        self.assertEqual(big.read_bytes(),(copy/"deps/lib.rlib").read_bytes())
        self.assertEqual((copy/"lib.rlib").stat().st_ino,(copy/"deps/lib.rlib").stat().st_ino)
        self.assertNotEqual(big.stat().st_ino,(copy/"lib.rlib").stat().st_ino)
        for name in (".","deps","deps/empty","deps/lib.rlib","deps/tool","deps/none"):
            for field in ("st_mode","st_mtime_ns","st_uid","st_gid"):
                self.assertEqual(getattr((source/name).stat(),field),getattr((copy/name).stat(),field),(name,field))
    def test_the_backup_copy_holds_its_pace_and_stops_on_cancel(self):
        source=self.root/"pace-source";source.mkdir();(source/"a").write_bytes(b"x"*40000)
        with unittest.mock.patch.multiple(module.Executor,WARM_COPY_CHUNK=10000,WARM_COPY_FLUSH_MIN=1,WARM_COPY_BYTES_PER_SECOND=100000):
            started=time.monotonic()
            self.assertTrue(self.worker.warm_copy(source,self.root/"pace-target",threading.Event()))
            self.assertGreaterEqual(time.monotonic()-started,0.38)
            cancel=threading.Event();cancel.set()
            self.assertFalse(self.worker.warm_copy(source,self.root/"pace-stopped",cancel))
            self.assertEqual(10000,(self.root/"pace-stopped/a").stat().st_size)
    def test_a_prepare_error_falls_back_to_the_seed_copy(self):
        self.cycle()
        job,source,output=self.job();self.assertTrue(self.worker.warm_target_take(job,output))
        seeds=[]
        with unittest.mock.patch.object(module.Executor,"warm_sources",staticmethod(lambda *a:(_ for _ in ()).throw(OSError("disk")))), \
             unittest.mock.patch.object(module.Executor,"seed_cargo_cache",lambda self,*a:seeds.append(a) or True):
            self.assertTrue(self.worker.warm_target_prepare(job,self.blob,source,output,True))
        self.assertEqual(1,len(seeds));self.assertFalse((output/"target").exists())
        self.assertIn("prepare error",job["warm_target"]["reason"]);self.assertNotIn(job["job_id"],self.worker.warm_owners)
        self.assertFalse((self.slot()/"in-use.json").exists())
    def test_the_return_drops_incremental_folders_the_compile_replaced(self):
        job,source,output=self.job();self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False)
        self.compile(output)
        inc=output/"target/release/incremental";old=time.time()-86400
        for name,mtime in (("webagent_v3-old",old),("webagent_v3-new",time.time()),("webagent_engine-fresh",old)):
            (inc/name/"s-1").mkdir(parents=True);(inc/name/"s-1/q").write_text("q")
            for path in (inc/name/"s-1/q",inc/name/"s-1",inc/name):os.utime(path,(mtime,mtime))
        (output/"dependency-metadata.json").write_text(json.dumps({"packages":[],"resolve":{"nodes":[]}}))
        self.worker.warm_target_return(job,None);self.join_backup()
        kept=sorted(p.name for p in (self.slot()/"target/release/incremental").iterdir())
        self.assertEqual(["webagent_engine-fresh","webagent_v3-new"],kept);self.assertEqual(1,job["warm_target"]["stale_incremental_removed"])
    def test_engine_failure_before_the_tests_settle_returns_the_target(self):
        """engine() wraps _engine: an error raised before settle still gives the slot back (or discards)."""
        job,source,output=self.job()
        def failing(*args):
            self.worker.warm_target_take(job,output);self.worker.warm_target_prepare(job,self.blob,source,output,False);self.compile(output)
            error=RuntimeError("error: could not compile `x`");error.exit_code=101;raise error
        self.worker._engine=failing
        with self.assertRaises(RuntimeError):self.worker.engine(job,self.blob,None,None)
        self.assertEqual(job["warm_target"]["returned"],"adopted");self.assertFalse((self.slot()/"in-use.json").exists())

class WarmProofTests(unittest.TestCase):
    """Option 2: the proof reads only units this job's Cargo messages name, plus dep-info this job wrote."""
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name);self.target=self.root/"output/target"
        self.deps=self.target/"release/deps";self.deps.mkdir(parents=True);(self.target/"debug/deps").mkdir(parents=True)
        old=time.time_ns()-3600*10**9
        def unit(name,files,profile="release",when=old,product=None):
            info=self.target/profile/"deps"/(name+".d");info.write_text(info.with_suffix("").as_posix()+": "+" ".join(files)+"\n")
            os.utime(info,ns=(when,when))
            if product:(self.target/profile/"deps"/product).write_bytes(b"o")
        unit("webagent_v3-new",["/build/src/main.rs","/build/src/lib.rs"],product="webagent_v3-new")
        unit("webagent_v3-old",["/build/src/main.rs","/build/src/old_variant.rs"],product="webagent_v3-old")
        unit("engine-new",["/build/crates/engine/src/lib.rs"],product="libengine-new.rlib")
        unit("engine-old",["/build/crates/engine/src/retired.rs"],product="libengine-old.rlib")
        unit("tests_x-1234",["/build/tests/x.rs"],profile="debug",product="tests_x-1234")
        os.link(self.deps/"webagent_v3-new",self.target/"release/webagent-v3")  # Cargo's uplift
        os.link(self.deps/"libengine-new.rlib",self.target/"release/libengine.rlib")
        self.messages=self.root/"output/cargo-messages";self.messages.mkdir()
        lines=[{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"webagent-v3"},"fresh":False,"filenames":["/output/target/release/webagent-v3"]},
            {"reason":"compiler-artifact","target":{"kind":["lib"],"name":"engine"},"fresh":True,"filenames":["/output/target/release/libengine.rlib","/output/target/release/deps/libengine-new.rmeta"]},
            {"reason":"compiler-artifact","target":{"kind":["custom-build"],"name":"build-script-build"},"filenames":["/output/target/release/build/x-1/build-script-build"]},
            {"reason":"build-finished","success":True}]
        (self.messages/"compile_release.json").write_text("\n".join(json.dumps(l)for l in lines)+"\n")
        runner=types.SimpleNamespace(compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        self.worker=module.Executor(runner,None,{"state_root":str(self.root),"scheduler":{"warm_target_in_place":True}})
        self.job={"job_id":"j","warm_target":{}}
        self.worker.warm_owners={"j":{"since_ns":time.time_ns()-10**9}}
    def tearDown(self):self.temp.cleanup()
    def names(self,units):return {Path(p).name for p in units}
    def test_message_units_map_uplifted_files_and_fresh_units(self):
        units=self.worker.warm_units(self.job,self.root/"output")
        self.assertEqual(self.names(units),{"webagent_v3-new.d","engine-new.d"})
        self.assertEqual((self.job["warm_target"]["proof"],self.job["warm_target"]["proof_units"]),("cargo_messages",2))
    def test_proof_readers_skip_units_older_builds_left(self):
        units=self.worker.warm_units(self.job,self.root/"output")
        read=self.worker.compiler_dependencies(self.target,units)
        self.assertIn("/build/src/lib.rs",read);self.assertNotIn("/build/src/old_variant.rs",read);self.assertNotIn("/build/crates/engine/src/retired.rs",read)
        # Unchanged without units: every dep-info, as before.
        self.assertIn("/build/src/old_variant.rs",self.worker.compiler_dependencies(self.target))
        metadata={"packages":[{"id":"root","name":"webagent-v3","source":None,"targets":[{"name":"webagent-v3","kind":["bin"]}]},
            {"id":"engine","name":"engine","source":None,"targets":[{"name":"engine","kind":["lib"]}]}],
            "resolve":{"nodes":[{"id":"root","deps":[{"pkg":"engine","dep_kinds":[{"kind":None}]}]},{"id":"engine","deps":[]}]}}
        core=self.worker.core_dependencies(metadata,self.target,"release",units)
        self.assertEqual(core,{"/build/src/main.rs","/build/src/lib.rs","/build/crates/engine/src/lib.rs"})
        self.assertIn("/build/crates/engine/src/retired.rs",self.worker.core_dependencies(metadata,self.target,"release"))
    def test_dep_info_written_during_the_job_counts_without_messages(self):
        """A unit rebuilt by a command without JSON (core check, focused cargo test) is read too."""
        (self.target/"debug/deps/core_check-9.d").write_text("x: /build/src/core_only.rs\n")
        units=self.worker.warm_units(self.job,self.root/"output")
        self.assertIn("core_check-9.d",self.names(units));self.assertNotIn("tests_x-1234.d",self.names(units))
    def test_registered_local_test_messages_are_read_but_sidekick_ones_are_not(self):
        artifacts=self.root/"output/test-artifacts.json"
        artifacts.write_text(json.dumps({"reason":"compiler-artifact","target":{"kind":["test"],"name":"tests-x"},"filenames":["/output/target/debug/deps/tests_x-1234"],"executable":"/output/target/debug/deps/tests_x-1234"})+"\n")
        self.assertNotIn("tests_x-1234.d",self.names(self.worker.warm_units(self.job,self.root/"output")))
        self.worker.warm_messages(self.job,artifacts)
        self.assertIn("tests_x-1234.d",self.names(self.worker.warm_units(self.job,self.root/"output")))
    def test_an_unmappable_message_falls_back_to_every_dep_info(self):
        with (self.messages/"compile_release.json").open("a")as stream:
            stream.write(json.dumps({"reason":"compiler-artifact","target":{"kind":["bin"],"name":"copied-not-linked"},"filenames":["/output/target/release/copied-not-linked"]})+"\n")
        (self.target/"release/copied-not-linked").write_bytes(b"o")
        self.assertIsNone(self.worker.warm_units(self.job,self.root/"output"))
        self.assertEqual(self.job["warm_target"]["proof"],"fallback_all_dep_info")
        for name in ("/output/elsewhere/x","/output/target/../../etc/x"):
            (self.messages/"compile_release.json").write_text(json.dumps({"reason":"compiler-artifact","target":{"kind":["lib"]},"filenames":[name]})+"\n")
            self.assertIsNone(self.worker.warm_units(self.job,self.root/"output"))
    def test_a_link_another_build_may_have_replaced_reads_every_variant(self):
        """Debug bins (the test compile and its bins build share names) and a name listed twice: all variants, strict."""
        twice=json.dumps({"reason":"compiler-artifact","target":{"kind":["bin"],"name":"webagent-v3"},"filenames":["/output/target/release/webagent-v3"]})
        (self.messages/"compile_release.json").write_text(twice+"\n"+twice+"\n")
        self.assertEqual(self.names(self.worker.warm_units(self.job,self.root/"output")),{"webagent_v3-new.d","webagent_v3-old.d"})
        debug=self.target/"debug";old=time.time_ns()-3600*10**9
        for name,body in (("svc-1.d","a: /build/svc/a.rs\n"),("svc-2.d","b: /build/svc/b.rs\n")):
            (debug/"deps"/name).write_text(body);os.utime(debug/"deps"/name,ns=(old,old))
        (debug/"deps/svc-2").write_bytes(b"o");os.link(debug/"deps/svc-2",debug/"svc")
        (self.messages/"compile_release.json").write_text(json.dumps({"reason":"compiler-artifact","target":{"kind":["bin"],"name":"svc"},"filenames":["/output/target/debug/svc"]})+"\n")
        self.assertEqual(self.names(self.worker.warm_units(self.job,self.root/"output")),{"svc-1.d","svc-2.d"})
    def test_not_owned_reads_everything_as_before(self):
        self.worker.warm_owners={}
        self.assertIsNone(self.worker.warm_units(self.job,self.root/"output"))

class WarmArgvTests(unittest.TestCase):
    """The compile itself never changes: only Cargo's JSON messages are added, and only for a warm job."""
    def setUp(self):
        runner=types.SimpleNamespace(compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        self.worker=module.Executor(runner,None,{"state_root":"/nonexistent","scheduler":{"warm_target_in_place":True}})
        self.worker.warm_owners={"j":{}};self.job={"job_id":"j"}
    def test_release_recipe_keeps_every_compile_argument(self):
        for stable in (False,True):
            argv,_=module.with_timings(module.Executor.live_recipe(stable,not stable,boundaries=not stable),"compile_release")
            warm=self.worker.warm_argv(self.job,argv,"compile_release")
            self.assertEqual(warm[:2],["sh","-c"]);original=argv[2].split("\n");changed=warm[2].split("\n")
            self.assertEqual(changed[:2],["mkdir -p /output/cargo-messages","rm -f /output/cargo-messages/compile_release.json"])
            for before,after in zip(original,changed[2:]):
                if before.startswith("cargo build "):
                    self.assertEqual(after,before+" --message-format=json-render-diagnostics >> /output/cargo-messages/compile_release.json")
                else:self.assertEqual(after,before)
            self.assertEqual(len(changed),len(original)+2)
            # live_recipe itself (snapshot keys bind it) is untouched.
            self.assertNotIn("message-format",module.Executor.live_recipe(stable,not stable)[2])
    def test_lines_with_their_own_output_or_format_stay(self):
        argv=["sh","-c","set -e\ncargo test --no-run --message-format=json-render-diagnostics > /output/test-artifacts.json\ncargo check -p x\ncargo clean -p x"]
        self.assertEqual(self.worker.warm_argv(self.job,argv,"x")[2].split("\n")[2:],argv[2].split("\n"))
    def test_plain_argv_is_quoted_into_one_line(self):
        warm=self.worker.warm_argv(self.job,["cargo","build","--locked","--offline","-p","webagent-v3","--bin","webagent-v3"],"linked_smoke")
        self.assertEqual(warm[2].split("\n")[-1],"cargo build --locked --offline -p webagent-v3 --bin webagent-v3 --message-format=json-render-diagnostics >> /output/cargo-messages/linked_smoke.json")

class WarmConfigTests(unittest.TestCase):
    def test_settings_default_off_and_are_validated(self):
        defaults=config_module.scheduler_defaults()
        self.assertIs(defaults["warm_target_in_place"],False);self.assertEqual(defaults["warm_target_cold_rebuild_days"],7)
        # Valid values pass these rules; later host checks (service accounts) may refuse in a sandbox, never for them.
        for days in (1,90):
            try:config_module.validate({**config_module.defaults(),"scheduler":{**defaults,"warm_target_in_place":True,"warm_target_cold_rebuild_days":days}})
            except Exception as error:(self.assertNotIn("warm_target",str(error)),self.assertNotEqual("Invalid scheduler policy",str(error)),
                                              self.assertNotIn("Invalid scheduler policy: unknown",str(error)))
        for key,value in (("warm_target_in_place","yes"),("warm_target_in_place",1),("warm_target_cold_rebuild_days",0),
            ("warm_target_cold_rebuild_days",91),("warm_target_cold_rebuild_days",7.0),("warm_target_cold_rebuild_days",True)):
            with self.assertRaises(ValueError,msg=key):config_module.validate({**config_module.defaults(),"scheduler":{**defaults,key:value}})
