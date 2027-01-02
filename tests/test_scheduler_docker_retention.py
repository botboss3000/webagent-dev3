"""Safety contracts for the prepared V3 retention implementation."""
import concurrent.futures,contextlib,re,importlib.util,json,os,sqlite3,tempfile,threading,time,unittest,unittest.mock,uuid
from pathlib import Path
from collections import namedtuple
spec=importlib.util.spec_from_file_location("retention",os.environ.get("WEBAGENT_RETENTION_TEST_MODULE",str(Path(__file__).resolve().parents[1]/"build-service/docker_retention.py")))
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
Usage=namedtuple("Usage","total used free")
G=1024**3
class CleanupTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.root=Path(self.tmp.name);(self.root/"jobs").mkdir();self.now=100000.;self.free=15*G
        self.config={"instance":"development","install_root":str(self.root/"broker"),"state_root":str(self.root/"jobs"),"scheduler":{"disk_min_free_bytes":8*G,"disk_grace_seconds":7200,"disk_cleanup_batch":4}}
        (self.root/"jobs/coordination").mkdir()
        with contextlib.closing(sqlite3.connect(self.root/"jobs/coordination/ownership.sqlite"))as db,db:
            db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY,state TEXT)")
            db.execute("INSERT INTO tasks VALUES(?,?)",("f"*64,"complete"))
        self.job=str(uuid.uuid4());self.image="sha256:"+"a"*64;self.images={};self.containers={};self.refs=set();self.calls=[]
        self.receipt(self.job);self.add_image(self.image);self.guard=m.Retention(self.config,lambda:self.now,self.docker,lambda:Usage(100*G,100*G-self.free,self.free))
    def tearDown(self):self.tmp.cleanup()
    def receipt(self,key,status="completed",**kw):
        value={"job_id":key,"status":status,"ownership_id":"f"*64,"finished_at":1000,**kw};(self.root/"jobs"/(key+".json")).write_text(json.dumps(value))
    def add_image(self,key,tags=None):
        self.images[key]={"Id":key,"RepoTags":tags or["webagent-v3-api-"+self.job+":latest"]}
    def docker(self,*args):
        self.calls.append(args)
        if args[:2]==("image","inspect"):
            if args[2]not in self.images:raise FileNotFoundError()
            return json.dumps([self.images[args[2]]])
        if args[0]=="inspect":
            value=self.containers.get(args[1])or next((v for v in self.containers.values()if v["Name"].lstrip("/")==args[1]),None)
            if value is None:raise FileNotFoundError()
            return json.dumps([value])
        if args==("ps","-aq","--no-trunc"):return "\n".join(self.containers)
        if args[0]=="ps":return "reference"if args[-1].split("=",1)[-1]in self.refs else""
        if args[:2]==("image","rm"):
            # Like Docker: by ID only with a single tag; each tag removed, the image with its last.
            if args[2]in self.images:
                if len(self.images[args[2]]["RepoTags"])>1:raise RuntimeError("Docker retention operation failed")
                self.images.pop(args[2]);return""
            for tag in args[2:]:
                key=next(k for k,v in self.images.items()if tag in v["RepoTags"]);self.images[key]["RepoTags"].remove(tag)
                if not self.images[key]["RepoTags"]:self.images.pop(key)
            return""
        if args[0]=="rm":self.containers.pop(args[1]);return""
        raise AssertionError(args)
    def pin_old(self):
        self.guard.pin(self.image,self.job);self.now+=7201
    def test_unknown_image_is_never_adopted_or_deleted(self):
        self.assertEqual(self.guard.cleanup(True)["removed"],[]);self.assertIn(self.image,self.images)
    def test_expired_registered_output_deleted_exactly_without_force(self):
        self.pin_old();r=self.guard.cleanup(True);self.assertEqual(r["removed"],[{"kind":"image","id":self.image}]);self.assertIn(("image","rm","webagent-v3-api-"+self.job+":latest"),self.calls)
        self.assertFalse(any("prune"in c for c in self.calls))
    def test_dry_run_has_candidates_but_no_docker_deletion(self):
        self.pin_old();r=self.guard.cleanup();self.assertEqual(len(r["eligible"]),1);self.assertIn(self.image,self.images)
    def test_queued_running_waiting_and_unresolved_jobs_remain(self):
        self.pin_old()
        for state in ["queued","running","needs_decision","failed","uncertain","interrupted","unknown"]:
            self.receipt(self.job,state);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_unfinished_logical_task_preserves_completed_build(self):
        self.pin_old()
        with contextlib.closing(sqlite3.connect(self.root/"jobs/coordination/ownership.sqlite"))as db,db:db.execute("UPDATE tasks SET state='owned'")
        self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_missing_ownership_metadata_preserves_completed_build(self):
        self.pin_old();(self.root/"jobs/coordination/ownership.sqlite").unlink()
        self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def tasks(self,sql,*args):
        with contextlib.closing(sqlite3.connect(self.root/"jobs/coordination/ownership.sqlite"))as db,db:db.execute(sql,args)
    def test_forgotten_task_counts_as_complete(self):
        self.pin_old();self.receipt(self.job,ownership_id="e"*64)
        self.assertEqual(self.guard.cleanup(True)["removed"],[{"kind":"image","id":self.image}])
    def test_missing_task_is_kept_without_trusted_registry_or_owner(self):
        self.pin_old();self.receipt(self.job,ownership_id=None);self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.receipt(self.job,ownership_id="e"*64);self.tasks("DELETE FROM tasks");self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.tasks("INSERT INTO tasks VALUES(?,?)","d"*64,"owned");self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_forgotten_task_with_unresolved_job_is_kept(self):
        self.pin_old()
        for state in ["queued","running","needs_decision","failed","uncertain","interrupted"]:
            self.receipt(self.job,state,ownership_id="e"*64);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_age_cleanup_below_disk_trigger(self):
        self.pin_old();self.free=50*G;self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.config["scheduler"]["disk_image_max_age_seconds"]=86400
        self.assertEqual(self.guard.cleanup(True)["removed"],[]);self.now+=86400
        self.assertEqual(len(self.guard.cleanup()["eligible"]),1);self.assertIn(self.image,self.images)
        self.assertEqual(self.guard.cleanup(True)["removed"],[{"kind":"image","id":self.image}])
        self.assertEqual(len(self.guard.load()["cleanup_history"]),1)
    def test_age_cleanup_runs_during_builds_and_keeps_their_images(self):
        used="sha256:"+"b"*64;self.add_image(used,["webagent-v3-api-"+str(uuid.uuid4())+":latest"]);self.guard.pin(used,self.job)
        self.pin_old();self.free=50*G;self.now+=86400;self.config["scheduler"]["disk_image_max_age_seconds"]=86400
        self.receipt(str(uuid.uuid4()),"running",images={"api":used})
        self.assertEqual(self.guard.cleanup(True)["removed"],[{"kind":"image","id":self.image}]);self.assertIn(used,self.images)
    def test_a_waiting_build_gets_the_lock_between_removals(self):
        for n in range(3):
            image="sha256:"+("%064x"%(n+1));self.add_image(image,["webagent-v3-api-"+str(uuid.uuid4())+":latest"]);self.guard.pin(image,self.job)
        self.now+=90000;old=self.guard.docker;started=threading.Event();order=[]
        def slow(*args):
            if args[:2]==("image","rm"):started.set();time.sleep(.1);order.append("rm")
            return old(*args)
        self.guard.docker=slow
        with concurrent.futures.ThreadPoolExecutor()as pool:
            cleaning=pool.submit(self.guard.cleanup,True);started.wait(2)
            with self.guard.locked():order.append("build")
            self.assertEqual(len(cleaning.result(5)["removed"]),3)
        self.assertLess(order.index("build"),3)
    def test_recent_completed_job_retains_old_image(self):
        self.pin_old();self.receipt(self.job,finished_at=self.now);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_a_failed_release_keeps_its_images_until_the_keep_time_ends(self):
        self.pin_old();self.receipt(self.job,"failed",images={"api":self.image});self.now=1000+691199
        self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.now+=1
        for state in ("uncertain","interrupted"):
            self.receipt(self.job,state,images={"api":self.image});self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.receipt(self.job,"failed",images={"api":self.image})
        with contextlib.closing(sqlite3.connect(self.root/"jobs/coordination/ownership.sqlite"))as db,db:db.execute("INSERT INTO tasks VALUES(?,?)",("e"*64,"owned"))
        self.receipt(self.job,"failed",images={"api":self.image},ownership_id="e"*64)
        self.assertEqual(self.guard.cleanup(True)["removed"],[])  # its task is still being worked on
        with contextlib.closing(sqlite3.connect(self.root/"jobs/coordination/ownership.sqlite"))as db,db:db.execute("UPDATE tasks SET state='abandoned' WHERE id=?",("e"*64,))
        with unittest.mock.patch.object(m,"PINNED_JOB",self.job):self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.assertEqual(self.guard.cleanup(True)["removed"],[{"kind":"image","id":self.image}])
    def test_new_registration_has_grace(self):
        self.guard.pin(self.image,self.job);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def next_run(self):
        """A new guard process: nothing remembered but the files; returns it and the job records it parses."""
        guard=m.Retention(self.config,lambda:self.now,self.docker,lambda:Usage(100*G,100*G-self.free,self.free));parsed=[];read=guard.read
        def counted(path,limit):
            if Path(path).parent.name=="jobs":parsed.append(Path(path).stem)
            return read(path,limit)
        guard.read=counted
        return guard,parsed
    def test_finished_job_records_are_not_read_again_by_the_next_run(self):
        running,failed=str(uuid.uuid4()),str(uuid.uuid4());self.receipt(running,"running");self.receipt(failed,"failed",images={"api":self.image})
        guard,parsed=self.next_run();first=guard.jobs();self.assertEqual(sorted(parsed),sorted([self.job,running,failed]))
        self.assertEqual((guard.folder/"receipts.json").stat().st_mode&0o777,0o600)
        guard,parsed=self.next_run();self.assertEqual(guard.jobs(),first);self.assertEqual(parsed,[running])
        self.assertEqual(guard.jobs()[failed]["_hashes"],{self.image})
    def test_a_remembered_record_that_changes_is_read_again(self):
        self.next_run()[0].jobs();path=self.root/"jobs"/(self.job+".json");before=path.stat()
        # Same size, inode and modification time: only the change time differs.
        path.write_text(path.read_text().replace('"finished_at": 1000','"finished_at": 2000'));os.utime(path,ns=(before.st_atime_ns,before.st_mtime_ns))
        guard,parsed=self.next_run();self.assertEqual(guard.jobs()[self.job]["finished_at"],2000);self.assertEqual(parsed,[self.job])
        path.unlink();guard,_=self.next_run();self.assertEqual(guard.jobs(),{});self.assertNotIn(self.job,(guard.folder/"receipts.json").read_text())
    def test_a_missing_damaged_or_other_versions_memory_reads_every_record(self):
        self.next_run()[0].jobs();memory=self.guard.folder/"receipts.json";good=json.loads(memory.read_text())
        for body in ["{","[]",json.dumps({**good,"code":"0"*64}),json.dumps({**good,"jobs":{self.job:1}}),None]:
            with self.subTest(str(body)[:30]):
                if body is None:memory.unlink()
                else:memory.write_text(body)
                guard,parsed=self.next_run();self.assertEqual(guard.jobs()[self.job]["status"],"completed");self.assertEqual(parsed,[self.job])
    def test_a_memory_that_cannot_be_written_does_not_stop_the_guard(self):
        self.pin_old()
        with unittest.mock.patch.object(m.tempfile,"mkstemp",side_effect=OSError("no space")):
            self.assertEqual(self.next_run()[0].cleanup(True)["removed"],[{"kind":"image","id":self.image}])
    def test_missing_job_metadata_preserves_image(self):
        self.pin_old();(self.root/"jobs"/(self.job+".json")).unlink();self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_corrupt_receipt_stops_deletion(self):
        self.pin_old();(self.root/"jobs"/(self.job+".json")).write_text("{")
        with self.assertRaises(ValueError):self.guard.cleanup(True)
        self.assertIn(self.image,self.images)
    def test_symlinked_receipt_stops_deletion(self):
        self.pin_old();p=self.root/"jobs"/(self.job+".json");p.rename(self.root/"saved");p.symlink_to(self.root/"saved")
        with self.assertRaises(OSError):self.guard.cleanup(True)
    def test_active_receipt_reference_protects_completed_output(self):
        self.pin_old();self.receipt(str(uuid.uuid4()),"queued",images={"api":self.image});self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_foreign_or_mixed_tags_preserved(self):
        self.pin_old()
        for tags in [["production:latest"],["webagent-v3-api-"+self.job+":latest","foreign:latest"],[]]:
            self.images[self.image]["RepoTags"]=tags;self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_any_container_reference_preserves_rollback_image(self):
        self.pin_old();self.refs.add(self.image);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_recipe_pin_is_permanent(self):
        self.guard.pin(self.image);self.now+=999999;self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_registry_restart_preserves_dependency(self):
        self.pin_old();self.receipt(self.job,"running");g=m.Retention(self.config,lambda:self.now,self.docker,lambda:Usage(100*G,85*G,15*G));self.assertEqual(g.cleanup(True)["removed"],[])
    def test_missing_deleted_image_reconciles_metadata(self):
        self.pin_old();self.images.pop(self.image);self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.assertNotIn(self.image,self.guard.load()["images"])
    def test_batch_limit(self):
        for n in range(6):
            image="sha256:"+("%064x"%(n+1));self.add_image(image);self.guard.pin(image,self.job)
        self.now+=7201;self.assertEqual(len(self.guard.cleanup(True)["removed"]),4)
    def test_trigger_and_best_effort_target(self):
        self.pin_old();self.free=30*G;self.assertEqual(self.guard.cleanup(True)["removed"],[])
        self.free=15*G;r=self.guard.cleanup(True);self.assertFalse(r["target_reached"])
    def test_missing_registry_cannot_delete(self):
        self.guard.path.unlink(missing_ok=True);self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_production_instance_rejected(self):
        with self.assertRaises(PermissionError):m.Retention({**self.config,"instance":"production"})
    def test_registration_waits_for_deletion_lock(self):
        pool=concurrent.futures.ThreadPoolExecutor()
        try:
            with self.guard.locked():
                future=pool.submit(self.guard.pin,self.image,self.job);time.sleep(.03);self.assertFalse(future.done())
            self.assertTrue(future.result(timeout=2)["retained"])
        finally:pool.shutdown()
    def container(self,status="exited",identity="b"*64):
        name="webagent-build-development-"+uuid.UUID(self.job).hex+"-compile_test-12345678"
        value={"Id":identity,"Name":"/"+name,"Image":self.image,"Config":{"Labels":{"webagent.scheduler.instance":"development","webagent.scheduler.job":uuid.UUID(self.job).hex,"webagent.scheduler.phase":"compile_test"}},"State":{"Status":status}}
        self.containers[identity]=value;self.guard.pin(self.image,self.job,value);return identity
    def test_protected_candidates_read_job_history_once(self):
        identity=self.container();self.now+=7201;self.receipt(self.job,"running")
        from unittest.mock import patch
        with patch.object(self.guard,"jobs",wraps=self.guard.jobs)as jobs:
            self.assertEqual(self.guard.cleanup(True)["removed"],[])
            # Rollback retention reads once more; unchanged receipts come from the cache.
            self.assertEqual(jobs.call_count,2)
        self.assertIn(identity,self.containers);self.assertIn(self.image,self.images)
    def test_expired_phase_container_removed_then_image(self):
        identity=self.container();self.now+=7201;r=self.guard.cleanup(True)
        self.assertEqual(r["removed"][0],{"kind":"container","id":identity})
    def test_running_phase_container_survives(self):
        identity=self.container("running");self.now+=7201;self.refs.add(self.image)
        self.assertEqual(self.guard.cleanup(True)["removed"],[]);self.assertIn(identity,self.containers)
    def test_absent_container_rows_dropped_on_next_registration(self):
        gone=self.container(identity="c"*64);self.containers.pop(gone);kept=self.container()
        rows=self.guard.load()["containers"];self.assertNotIn(gone,rows);self.assertIn(kept,rows)
    def test_changed_container_labels_survive(self):
        identity=self.container();self.now+=7201;self.containers[identity]["Config"]["Labels"]["webagent.scheduler.instance"]="production";self.refs.add(self.image)
        self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_bad_container_registration_rejected(self):
        identity="c"*64
        with self.assertRaises(PermissionError):self.guard.pin(self.image,self.job,{"Id":identity,"Name":"/webagent","Config":{"Labels":{}}})
        self.assertFalse(self.guard.path.exists())
    def test_engine_error_preserves_candidate(self):
        self.pin_old();old=self.guard.docker
        def fail(*args):
            if args[:2]==("image","inspect"):raise RuntimeError("Engine unavailable")
            return old(*args)
        self.guard.docker=fail
        with self.assertRaises(RuntimeError):self.guard.cleanup(True)
        self.assertIn(self.image,self.images)
    def test_delete_intent_survives_uncertain_engine_response(self):
        self.pin_old();old=self.guard.docker
        def fail(*args):
            if args[:2]==("image","rm"):self.images.pop(self.image);raise TimeoutError("Response lost")
            return old(*args)
        self.guard.docker=fail
        with self.assertRaises(TimeoutError):self.guard.cleanup(True)
        self.assertEqual(self.guard.load()["intent"]["id"],self.image)
        self.guard.docker=old;self.guard.cleanup(True);self.assertNotIn("intent",self.guard.load())
    def test_invalid_registry_stops_deletion(self):
        self.guard.path.write_text('{"version":2}')
        with self.assertRaises(ValueError):self.guard.cleanup(True)
    def test_terminal_reference_does_not_override_another_jobs_pin(self):
        self.pin_old();other=str(uuid.uuid4());self.receipt(other,"running");self.guard.pin(self.image,other)
        self.assertEqual(self.guard.cleanup(True)["removed"],[])
    def test_disk_reservation_shared_and_cancelled_without_oversubscription(self):
        name="webagent-build-development-"+uuid.uuid4().hex+"-compile_test-12345678"
        r=self.guard.disk(name,"compile_test","recipe");self.assertTrue(r["admitted"])
        other="webagent-build-development-"+uuid.uuid4().hex+"-package-12345678"
        self.assertFalse(self.guard.disk(other,"package","package")["admitted"])
        self.guard.disk(name,None,finish=True)
        self.free=30*G;self.assertTrue(self.guard.disk(other,"package","package")["admitted"])
    def test_runtime_base_disk_profiles_keep_global_free_floor(self):
        name="webagent-build-development-"+uuid.uuid4().hex+"-package-12345678"
        self.free=11*G
        api=self.guard.disk(name,"package","buildkit:v0.25.1:runtime-base-v1:api")
        self.assertTrue(api["admitted"])
        self.assertEqual(3*G,api["estimate_bytes"])
        self.guard.disk(name,None,finish=True)
        self.free=9*G
        loop=self.guard.disk(name,"package","buildkit:v0.25.1:runtime-base-v1:loop")
        self.assertTrue(loop["admitted"])
        self.assertEqual(512*1024**2,loop["estimate_bytes"])
        self.guard.disk(name,None,finish=True)
        self.free=8*G
        self.assertFalse(self.guard.disk(name,"package","buildkit:v0.25.1:role-context-v2:loop:disk-cache-v1")["admitted"])

    def test_restart_reconciles_only_terminal_absent_disk_phase(self):
        name="webagent-build-development-"+uuid.UUID(self.job).hex+"-compile_test-12345678"
        self.guard.disk(name,"compile_test","recipe")
        self.receipt(self.job,"running");self.assertEqual(self.guard.reconcile_phases(True),[])
        self.receipt(self.job,"interrupted");self.assertEqual(self.guard.reconcile_phases(True),[name])
        self.assertEqual(self.guard.load()["phases"],{})
    def test_missing_job_does_not_release_disk_reservation(self):
        name="webagent-build-development-"+uuid.uuid4().hex+"-compile_test-12345678"
        self.guard.disk(name,"compile_test","recipe");self.assertEqual(self.guard.reconcile_phases(True),[])
        self.assertIn(name,self.guard.load()["phases"])
    def test_measured_output_footprint_raises_recipe_floor(self):
        self.free=80*G;name="webagent-build-development-"+uuid.uuid4().hex+"-compile_test-12345678"
        self.guard.disk(name,"compile_test","recipe");self.guard.disk(name,None,finish=True,measured_bytes=9*G)
        self.assertEqual(self.guard.disk(name,"compile_test","recipe")["estimate_bytes"],9*G)
    def test_cleanup_observes_registration_completed_before_deletion_lock(self):
        self.pin_old();other=str(uuid.uuid4());self.receipt(other,"queued")
        with concurrent.futures.ThreadPoolExecutor()as pool:
            with self.guard.locked():
                future=pool.submit(self.guard.cleanup,True)
                time.sleep(.03);self.assertFalse(future.done())
                state=self.guard.load();state["images"][self.image]["jobs"].append(other);self.guard.save(state)
            self.assertEqual(future.result(timeout=3)["removed"],[])
        self.assertIn(self.image,self.images)
    def test_existing_disk_reservation_rejects_changed_recipe(self):
        name="webagent-build-development-"+uuid.uuid4().hex+"-compile_test-12345678"
        self.guard.disk(name,"compile_test","original")
        with self.assertRaises(ValueError):self.guard.disk(name,"compile_test","changed")
        self.assertEqual(self.guard.load()["phases"][name]["profile"],"original")
    def test_preserved_container_reference_has_diagnostic_reason(self):
        self.pin_old();self.refs.add(self.image);report=self.guard.cleanup(True)
        self.assertEqual(report["preserved"][0]["reason"],"running or stopped container reference")

    def test_fixed_source_free_probe_does_not_reserve_compiler_outputs(self):
        self.free=10*G
        name="webagent-build-development-"+uuid.uuid4().hex+"-compile_test-12345678"
        probe=self.guard.disk(name,"compile_test","resource:memory-probe-v1")
        self.assertTrue(probe["admitted"]);self.assertEqual(probe["estimate_bytes"],G)
        self.guard.disk(name,None,finish=True)
        real=self.guard.disk(name,"compile_test","engine:rust1.90:compile_test")
        self.assertFalse(real["admitted"]);self.assertEqual(real["estimate_bytes"],6*G)

class DiskAdmissionTests(unittest.TestCase):
    def setUp(self):
        import test_scheduler_resources as fixtures
        self.tmp=tempfile.TemporaryDirectory();self.allowed=False;self.releases=[];self.waits=[]
        outer=self
        class Runner(fixtures.Fake):
            def disk_admission(self,*args):return {"admitted":outer.allowed,"reason":"disk","available_bytes":1,"estimate_bytes":2}
            def disk_finish(self,name):outer.releases.append(name)
            def resource_progress(self,job):outer.waits.append(dict(job))
        self.runner=Runner()
        sample={"available":30*G,"total":32*G,"swap_free":G,"swap_total":G,"pressure":{"cpu":0,"memory":0,"io":0}}
        self.resources=fixtures.m.Resources(self.tmp.name,self.runner,{"mode":"enforce"},sampler=lambda:dict(sample))
    def tearDown(self):self.resources.close();self.tmp.cleanup()
    def test_disk_wait_is_visible_and_deadline_leaves_no_admitted_phase(self):
        with self.assertRaises(TimeoutError):self.resources.enter("phase",{"job_id":"job"},"compile_test","recipe","engine",timeout=.01)
        self.assertEqual(self.resources.rows,{})
        self.assertEqual(self.waits[0]["resource_waiting"]["reason"],"disk")
    def test_disk_wait_resumes_when_capacity_returns(self):
        def release():
            time.sleep(.02)
            with self.resources.condition:self.allowed=True;self.resources.condition.notify_all()
        thread=threading.Thread(target=release);thread.start()
        self.resources.enter("phase",{"job_id":"job"},"compile_test","recipe","engine",timeout=1)
        thread.join();self.assertIn("phase",self.resources.rows)
        self.resources.finish("phase",True);self.assertIn("phase",self.releases)
    def test_initialization_failure_precedes_disk_reservation(self):
        self.allowed=True;attempts=[]
        self.runner.disk_admission=lambda *args:attempts.append(args)or{"admitted":True}
        def fail(*args):raise RuntimeError("pool initialization failed")
        self.runner.resource_request=fail
        with self.assertRaises(RuntimeError):self.resources.enter("phase",{"job_id":"job"},"compile_test","recipe","engine",timeout=.1)
        self.assertEqual(attempts,[])
        self.assertEqual(self.releases,[])
        self.assertEqual(self.resources.rows,{})

    def test_revocation_after_disk_approval_releases_reservation(self):
        job={"job_id":"job"}
        def approve(*args):job["revoked"]=True;return {"admitted":True}
        self.runner.disk_admission=approve
        with self.assertRaises(PermissionError):self.resources.enter("phase",job,"compile_test","recipe","engine",timeout=.1)
        self.assertEqual(self.releases,["phase"])
class CleanupLockAdmissionTests(unittest.TestCase):
    """Contention waits; corruption and release failures remain visible."""
    def control(self,error):
        from types import SimpleNamespace
        spec=importlib.util.spec_from_file_location("retention_resource_control",Path(__file__).resolve().parents[1]/"build-service/resource_control.py")
        module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
        control=module.Control.__new__(module.Control)
        control.config={"scheduler":{"task_aware_cleanup":True}}
        def disk(*args,**kw):raise error
        control.retention=lambda:SimpleNamespace(disk=disk)
        return module,control
    def test_disk_admit_lock_contention_becomes_wait(self):
        from unittest.mock import patch
        module,control=self.control(TimeoutError("Retention lock busy"))
        with patch.object(module.os,"geteuid",return_value=0):
            self.assertEqual(control.handle({"operation":"disk_admit"}),{"admitted":False,"reason":"cleanup_busy"})
    def test_disk_admit_corruption_still_fails_closed(self):
        from unittest.mock import patch
        module,control=self.control(ValueError("Invalid retention registry"))
        with patch.object(module.os,"geteuid",return_value=0),self.assertRaises(ValueError):
            control.handle({"operation":"disk_admit"})
    def test_disk_finish_lock_failure_remains_visible(self):
        from unittest.mock import patch
        module,control=self.control(TimeoutError("Retention lock busy"))
        with patch.object(module.os,"geteuid",return_value=0),self.assertRaises(TimeoutError):
            control.handle({"operation":"disk_finish"})

class RollbackTests(unittest.TestCase):
    """Rollback containers, their images and archives beyond the newest releases."""
    setUp=CleanupTests.setUp;tearDown=CleanupTests.tearDown;receipt=CleanupTests.receipt;add_image=CleanupTests.add_image
    def docker(self,*args):
        if args[:2]==("ps","-a")and"--format"in args:return "\n".join(i+" "+v["Name"].lstrip("/")for i,v in self.containers.items())
        if args[:2]==("ps","-aq")and"--filter"in args:
            image=args[-1].split("=",1)[1];return "\n".join(i for i,v in self.containers.items()if v["Image"]==image)
        return CleanupTests.docker(self,*args)
    def exported(self,key,at):
        """The archive's manifest says its image export was made at `at` seconds."""
        (self.root/"rollback/administrator"/key/"manifest.json").write_text(json.dumps({"rollback-images.tar":{"signature":[1,2,3,at*10**9,4]}}))
    def release(self,n,status="completed",archive=True):
        key=str(uuid.UUID(int=n));image="sha256:"+format(n,"064x");self.receipt(key,status,finished_at=1000+n)
        self.images[image]={"Id":image,"RepoTags":["webagent-v3-api-"+key+":latest"]}
        for role in ("","-loop","-browser","-worker"):
            identity=format(n,"x")+role.strip("-")+"c"*(63-len(format(n,"x"))-len(role.strip("-")))+"0"
            identity=(identity*2)[:64];identity=re.sub("[^a-f0-9]","0",identity)
            self.containers[identity]={"Id":identity,"Name":"/webagent-dev-v3"+role+"-pre-build-"+key,"Image":image,"State":{"Status":"exited"}}
        if archive:
            folder=self.root/"rollback/administrator"/key;folder.mkdir(parents=True)
            for name in ("container-config.json","manifest.json","rollback-images.tar"):(folder/name).write_text("x")
            self.exported(key,900+n)
        return key,image
    def names(self):return {v["Name"]for v in self.containers.values()}
    def test_keeps_newest_releases_and_removes_older(self):
        made=[self.release(n)for n in range(1,8)];self.now+=7201
        r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual((r["removed_containers"],r["removed_images"],r["removed_archives"]),(8,2,5))
        for key,image in made[:2]:
            self.assertFalse(any(key in n for n in self.names()));self.assertNotIn(image,self.images)
        for key,image in made[2:]:
            self.assertTrue(any(key in n for n in self.names()));self.assertIn(image,self.images)
        archives=self.root/"rollback/administrator"
        self.assertEqual(sorted(p.name for p in archives.iterdir()),sorted(k for k,_ in made[5:]))
    def test_archives_are_kept_by_export_time_the_rule_they_are_copied_by(self):
        """#652: ordered by finish time here and by export time in install.archive_rollbacks, the same archive was
        deleted and copied again on every run."""
        made=[self.release(n)[0]for n in range(1,5)];self.now+=7201
        self.exported(made[0],5000)  # finished first, exported last
        self.assertEqual(self.guard.cleanup(True)["rollbacks"]["removed_archives"],2)
        archives=self.root/"rollback/administrator"
        self.assertEqual({p.name for p in archives.iterdir()},{made[0],made[3]})
        self.assertEqual(self.guard.cleanup(True)["rollbacks"]["removed_archives"],0)
        # The job's own export decides while it exists; an unreadable manifest falls back to the folder's time.
        folder=archives/made[3];source=Path(self.guard.config["state_root"])/made[3];source.mkdir(parents=True)
        for name in ("container-config.json","rollback-images.tar"):(source/name).write_text("x")
        os.utime(source/"rollback-images.tar",ns=(7,7));self.assertEqual(self.guard.archive_time(folder),7)
        (source/"container-config.json").unlink();self.assertEqual(self.guard.archive_time(folder),904*10**9)
        (folder/"manifest.json").write_text("x");os.utime(folder,ns=(8,8));self.assertEqual(self.guard.archive_time(folder),8)
    def test_unfinished_or_recent_jobs_keep_rollbacks(self):
        old=self.release(1,"uncertain");self.release(2);[self.release(n)for n in range(3,8)];self.now=2000
        r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual(r["removed_containers"],0)
        self.now+=7201;r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual(r["removed_containers"],4);self.assertTrue(any(old[0]in n for n in self.names()))
        self.assertTrue((self.root/"rollback/administrator"/old[0]).exists())
    def test_dry_run_and_building_keep_images(self):
        made=[self.release(n)for n in range(1,7)];self.now+=7201
        r=self.guard.cleanup(False)["rollbacks"]
        self.assertEqual(r["removed_archives"],4);self.assertEqual(len(self.containers),24)
        self.receipt(str(uuid.uuid4()),"running");r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual((r["removed_containers"],r["removed_images"]),(4,0));self.assertIn(made[0][1],self.images)
    def test_shared_image_and_unknown_archive_files_kept(self):
        key,image=self.release(1);[self.release(n)for n in range(2,7)];self.now+=7201
        (self.root/"rollback/administrator"/key/"notes.txt").write_text("x")
        self.containers["e"*64]={"Id":"e"*64,"Name":"/other","Image":image,"State":{"Status":"exited"}}
        r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual((r["removed_containers"],r["removed_images"],r["removed_archives"]),(4,0,3))
        self.assertIn(image,self.images);self.assertTrue((self.root/"rollback/administrator"/key).exists())
    def test_reused_image_removed_by_its_tags(self):
        made=[self.release(n)for n in range(1,7)];key,image=made[0]
        self.images[image]["RepoTags"].append("webagent-v3-loop-"+str(uuid.uuid4())+":latest");self.now+=7201
        r=self.guard.cleanup(True)["rollbacks"]
        self.assertEqual(r["removed_images"],1);self.assertNotIn(image,self.images)
    def test_large_receipts_parse_once(self):
        for n in range(80):self.receipt(str(uuid.uuid4()),log="x"*1024*1024)
        from unittest.mock import patch
        with patch.object(self.guard,"read",wraps=self.guard.read)as read:
            self.guard.jobs();first=read.call_count;self.guard.jobs()
            self.assertEqual(read.call_count,first)

if __name__=="__main__":unittest.main(verbosity=2)
