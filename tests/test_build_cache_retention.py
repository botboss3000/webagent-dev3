import json, os, time, unittest, unittest.mock, shutil
import test_admin_build as fixtures
class CacheRetentionTests(unittest.TestCase):
    tearDown = fixtures.BuildTests.tearDown
    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.broker.jobs.clear()
        self.broker.active = self.broker.active_ui = None
        self.mounts=[]; self.processes="python3"
        def command(argv, **kwargs):
            if argv[0]=="ps": return self.processes
            if argv[:2]==["docker","ps"]: return "fixture"
            # container_mounts asks for --format '{{json .Mounts}}': one JSON list of mounts per container. The fake
            # returned a whole inspect body, which that reader ignores, so the mount-pin assertion failed (12-21).
            if argv[:2]==["docker","inspect"]:
                assert "{{json .Mounts}}" in argv, argv
                return json.dumps(self.mounts)
            if argv[0]=="du": return "1024 " + argv[-1]
            raise AssertionError(argv)
        self.runner.command=command
    def cache(self,owner="a"*64,legacy=False):
        root=(self.broker.work_dir if legacy else self.state)/"checks"/owner
        for name in ("target","cargo","actual-scratch"):
            p=root/name; p.mkdir(parents=True); (p/"keep").write_text("fixture")
            for e in (p/"keep",p): os.utime(e,(time.time()-8000,)*2)
        (root/"evidence.log").write_text("retained")
        return root
    def test_expiry_preserves_source_scratch_and_receipts(self):
        roots=[self.cache(),self.cache("legacy-task",True)]
        self.mounts=[{"Source":str(self.state.parent)}]
        self.broker.work["a"*64]={"status":"open"}
        self.assertEqual(len(self.broker.prune_check_caches()["removed"]),4)
        for root in roots:
            self.assertFalse((root/"target").exists()); self.assertFalse((root/"cargo").exists())
            self.assertTrue((root/"actual-scratch/keep").exists()); self.assertTrue((root/"evidence.log").exists())
        receipts=list((self.state/"cache-pruning").glob("*.json"))
        self.assertEqual(len(receipts),4)
        self.assertTrue(all(json.loads(p.read_text())["status"]=="removed" for p in receipts))
    def test_a_folder_taken_into_use_between_listing_and_deleting_is_kept_and_the_walk_runs_without_the_lock(self):
        """12-21 group L: pruning lists, walks and sizes without the broker lock; at deletion it rechecks under the lock."""
        root=self.cache();self.mounts=[{"Source":str(self.state.parent)}];self.broker.work["a"*64]={"status":"open"}
        held=[];sized=[]
        base=self.runner.command
        def command(argv,**kwargs):
            if argv[0]=="du":
                held.append(self.broker.lock.holder_ident);sized.append(argv[-1])
                if len(sized)==1:  # a check of this task starts after the listing, before the first deletion
                    self.broker.jobs["started"]={"job_id":"started","status":"queued"}
            return base(argv,**kwargs)
        self.runner.command=command
        result=self.broker.prune_check_caches()
        self.assertEqual((result["status"],result["removed"]),("deferred",[]))
        self.assertTrue((root/"target/keep").exists() and (root/"cargo/keep").exists())
        self.assertEqual(held,[None])  # sizing ran with the broker lock free
        self.assertEqual(list((self.state/"cache-pruning").glob("*.json")),[])  # no intent recorded for a kept folder
        # Idle again: the next tick removes what stayed idle, through a rename, leaving no trash folder.
        self.broker.jobs.pop("started")
        removed=[r["path"] for r in self.broker.prune_check_caches()["removed"]]
        self.assertTrue(any(p.endswith("/target") for p in removed) and any(p.endswith("/cargo") for p in removed))
        self.assertFalse((root/"target").exists() or (root/"cargo").exists())
        self.assertEqual([p.name for p in (root).iterdir() if p.name.startswith(".")],[])  # no trash left behind

    def test_a_folder_whose_files_vanish_meanwhile_is_in_use_and_kept(self):
        """#614: a compiler that starts during the walk or under du deletes its temporary files."""
        root=self.cache();self.mounts=[{"Source":str(self.state.parent)}];self.broker.work["a"*64]={"status":"open"}
        walk=os.walk
        def listed(top,**options):
            for parent,dirs,files in walk(top,**options):
                if str(parent)==str(root/"target"):(root/"target/keep").unlink()
                yield parent,dirs,files
        base=self.runner.command
        def command(argv,**kwargs):
            if argv[0]=="du" and argv[-1].endswith("/cargo"):raise RuntimeError("fixed command failed: du: cannot access 'x.rcgu.o': No such file or directory")
            return base(argv,**kwargs)
        self.runner.command=command
        with unittest.mock.patch.object(fixtures.host.os,"walk",listed):result=self.broker.prune_check_caches()
        self.assertEqual((result["status"],result["removed"]),("completed",[]))
        self.assertTrue((root/"target").is_dir() and (root/"cargo/keep").exists())
        def refused(argv,**kwargs):
            if argv[0]=="du":raise RuntimeError("fixed command failed: du: Permission denied")
            return base(argv,**kwargs)
        self.runner.command=refused;os.utime(root/"target",(time.time()-8000,)*2)
        with self.assertRaisesRegex(RuntimeError,"Permission denied"):self.broker.prune_check_caches()
    def test_a_task_reopened_between_listing_and_rename_keeps_its_folders(self):
        """Group L review: eligibility came from copies; the rename rechecks the live task and job records."""
        root=self.cache();self.mounts=[{"Source":str(self.state.parent)}]
        item=self.broker.work["a"*64]={"status":"closed","job_id":"done-job","last_activity_at":time.time()-9000}
        self.broker.jobs["done-job"]={"job_id":"done-job","status":"failed","finished_at":time.time()-9000}
        base=self.runner.command;sized=[]
        def command(argv,**kwargs):
            if argv[0]=="du" and not sized:
                sized.append(argv[-1])
                item.update(status="open",last_activity_at=time.time()-8000)  # reopened after the listing
            return base(argv,**kwargs)
        self.runner.command=command
        self.assertEqual(self.broker.prune_check_caches()["removed"],[])
        self.assertTrue((root/"target/keep").exists() and (root/"cargo/keep").exists())
    def test_a_folder_left_renamed_by_an_interrupted_prune_is_removed_by_the_next_run(self):
        """Group L review: a broker stop between the rename and the rmtree leaves .NAME.pruning-ID; the next run sweeps it."""
        owner=self.state/"checks"/("b"*64);owner.mkdir(parents=True)
        left=owner/(".target.pruning-"+"c"*32);(left/"deep").mkdir(parents=True);(left/"deep/file").write_text("x")
        other=owner/".target.pruning-notours";other.mkdir()  # not our name pattern: kept
        self.broker.prune_check_caches()
        self.assertFalse(left.exists());self.assertTrue(other.exists())

    def test_prune_records_content_free_step_timings(self):
        host = fixtures.host
        self.cache()
        host._PERF["steps"].clear(); host._PERF["requests"].clear()
        self.broker.prune_check_caches()
        host.record_request("v3_build_status", 0.25, 10, 2)
        host.record_request("not a name!", 0.1, 1, 1)
        path = self.broker.work_dir / "performance.json"
        host.write_performance(path)
        value = json.loads(path.read_text())
        steps = {s["step"] for s in value["steps"]}
        self.assertTrue({"prune", "prune.inventory", "prune.candidates"} <= steps)
        self.assertTrue(all(s["seconds"] >= 0 and set(s) == {"step", "at", "seconds", "read", "written"} for s in value["steps"]))
        self.assertEqual(set(value["requests"]), {"v3_build_status", "other"})
        self.assertEqual(value["requests"]["v3_build_status"]["count"], 1)

    def test_active_work_keeps_shared_caches(self):
        root=self.cache(); self.processes="rustc"
        self.assertEqual(self.broker.prune_check_caches()["removed"],[])
        self.processes="python3"; self.broker.jobs["fixture"]={"status":"needs_decision"}
        self.assertEqual(self.broker.prune_check_caches()["removed"],[])
        self.assertTrue((root/"target").exists())
        self.broker.stopping=True
        self.assertEqual(self.broker.prune_check_caches()["status"],"deferred")
    def test_ended_jobs_scratch_goes_while_builds_run_except_reusable_output(self):
        """12-25: a queue that was never empty stopped every cleanup for 22 hours while the disk filled."""
        now=time.time();ids={}
        def job(name,status,area,age,*files):
            jid=ids[name]="%08d-0000-0000-0000-000000000000"%len(ids);folder=self.state/area/jid
            for file in ("source/file",*files):
                (folder/file).parent.mkdir(parents=True,exist_ok=True);(folder/file).write_text("fixture")
            self.old(folder);self.broker.jobs[jid]={"job_id":jid,"status":status,"created_at":now-age,"finished_at":now-age}
            return folder
        gone=[job("completed","completed","checks",9000),job("stale","stale","checks",90000),
              job("failed","failed","execution",90000),job("cancelled","cancelled","execution",9000)]
        kept=[job("fresh stale","stale","checks",9000),job("just ended","cancelled","checks",60),
              job("uncertain","uncertain","execution",90000),job("newest","completed","checks",8000),job("second","completed","checks",8001),
              job("seed","completed","execution",9000,"output/target/lib"),job("output","failed","execution",90000,"output/artifacts/app"),
              job("proof","cancelled","execution",9000,"verified.json")]
        active=job("active","running","checks",0);self.processes="rustc"
        for _ in range(3):
            result=self.broker.prune_check_caches()
            self.assertEqual(result["status"],"completed");self.assertLessEqual(len(result["removed"]),2)
        self.assertEqual([p.exists() for p in gone],[False]*4)
        self.assertEqual([p.exists() for p in (*kept,active)],[True]*9)
    def test_a_folder_too_slow_to_size_does_not_stop_the_others_during_builds(self):
        now=time.time();folders=[]
        for n in range(5):
            jid="%08d-0000-0000-0000-000000000000"%n;folder=self.state/"checks"/jid;folder.mkdir(parents=True);self.old(folder);folders.append(folder)
            self.broker.jobs[jid]={"job_id":jid,"status":"cancelled","created_at":now-9000,"finished_at":now-9000}
        self.broker.jobs["active"]={"job_id":"active","status":"running"};base=self.runner.command
        def command(argv,**kwargs):
            if argv[0]=="du" and argv[-1]in map(str,folders[:2]):raise TimeoutError("fixed command timed out")
            return base(argv,**kwargs)
        self.runner.command=command
        first=self.broker.prune_check_caches()  # two timeouts end the pass; the next one tries those folders last
        self.assertEqual((first["reason"],first["removed"]),("disk busy",[]))
        self.broker.prune_check_caches();self.broker.prune_check_caches()
        self.assertEqual([f.exists() for f in folders],[True,True,False,False,False])
    def test_an_ended_execution_stays_while_a_release_reads_executions(self):
        import contextlib
        now=time.time();jid="00000000-0000-0000-0000-000000000000";folder=self.state/"execution"/jid
        left=self.state/"execution"/("."+jid+".pruning-"+"c"*32);held=[True];asked=[]
        for path in (folder,left):path.mkdir(parents=True);self.old(path)
        self.broker.jobs[jid]={"job_id":jid,"status":"cancelled","created_at":now-9000,"finished_at":now-9000}
        self.broker.jobs["active"]={"job_id":"active","status":"running"}
        @contextlib.contextmanager
        def lock(key,seconds=3600):
            asked.append((key,seconds))
            if held[0]:raise TimeoutError("Artifact lock timeout")
            yield
            self.assertFalse(left.exists() and folder.exists())  # still held while the folder is deleted
        with unittest.mock.patch.object(self.runner,"plugin_build_lock",lock,create=True):
            self.assertEqual(self.broker.prune_check_caches()["removed"],[])
            self.assertTrue(folder.exists() and left.exists())
            held[0]=False
            self.assertEqual(len(self.broker.prune_check_caches()["removed"]),1)
        self.assertFalse(folder.exists() or left.exists());self.assertEqual(set(asked),{("execution-targets",0)})
    def test_recent_activity_and_mounts_pin(self):
        root=self.cache(); self.broker.work["a"*64]={"last_activity_at":time.time()}
        self.assertEqual(self.broker.prune_check_caches()["removed"],[])
        self.broker.work.clear(); os.utime(root/"target/keep",None)
        self.mounts=[{"Source":str(root/"cargo")}]
        self.assertEqual(self.broker.prune_check_caches()["removed"],[])
    def test_symlink_is_preserved(self):
        root=self.cache(); shutil.rmtree(root/"target")
        (root/"target").symlink_to(root/"actual-scratch",target_is_directory=True)
        self.broker.prune_check_caches()
        self.assertTrue((root/"target").is_symlink()); self.assertTrue((root/"actual-scratch/keep").exists())

    def test_checkout_outputs_expire_and_evidence_remains(self):
        root=self.state.parent/"target"
        for name in ("debug","release","cargo-home","session-naming-check/debug"):
            p=root/name; p.mkdir(parents=True,exist_ok=True); (p/"cache").write_text("compiled")
            for e in (p/"cache",p): os.utime(e,(time.time()-8000,)*2)
        (root/"build-evidence.json").write_text("receipt")
        self.assertEqual(len(self.broker.prune_check_caches()["removed"]),4)
        self.assertTrue((root/"build-evidence.json").exists())
    def test_uncleared_terminal_source_is_preserved(self):
        root=self.broker.work_dir/"trees"/("b"*64)
        root.mkdir(parents=True); (root/"unique.rs").write_text("unique edits")
        self.broker.work["b"*64]={"status":"closed","job_id":"fixture"}
        self.broker.jobs["fixture"]={"status":"uncertain"}
        self.broker.prune_check_caches()
        self.assertTrue((root/"unique.rs").exists())
    def test_clearance_is_operator_only_and_requires_both_assertions(self):
        import copy
        request={"id":"retention-test","name":"v3_build_retention_clearance",
                 "arguments":{"notice_id":"a"*64,"unique_work_preserved":True,"effects_reconciled":True}}
        with self.assertRaises(PermissionError): self.broker.handle(dict(request,trusted=self.trusted,workspace=self.workspace))

    def test_clearance_fences_source_and_job_then_prunes_after_grace(self):
        from unittest.mock import patch
        host=fixtures.host
        key="b"*64; job_id="12345678-1234-1234-1234-123456789abc"
        root=self.broker.work_dir/"trees"/key; root.mkdir(parents=True)
        (root/"unique.rs").write_text("fixture source")
        artifact=self.state/job_id; artifact.mkdir(); (artifact/"log").write_text("fixture artifact")
        job={"job_id":job_id,"status":"uncertain","created_at":time.time()-9000,"finished_at":time.time()-9000}
        self.broker.jobs[job_id]=job
        self.broker.work[key]={"key":key,"task_id":"retention-fixture","status":"closed","job_id":job_id,
            "user_id":"admin","workspace":self.workspace,"created_at":time.time()-9000,"finished_at":time.time()-9000}
        self.broker._save_work()
        self.broker._reconcile_leftover_state()
        notice=self.broker.work[key]["leftover_notice"]["id"]
        trusted={"user_id":"codex-local","session_id":host.LOCAL_WORKSPACE,"local_caller":True}
        request={"id":"clear","name":"v3_build_retention_clearance","trusted":trusted,
            "workspace":host.LOCAL_WORKSPACE,"arguments":{"notice_id":notice,"unique_work_preserved":True,"effects_reconciled":True}}
        with patch.object(host.release,"snapshot",return_value=fixtures.context()):
            self.broker.handle(request)
            self.assertEqual(self.broker.prune_check_caches()["removed"],[])
            job["reason"]="changed"
            self.assertEqual(self.broker.prune_check_caches(now=time.time()+8000)["removed"],[])
            job.pop("reason")
        with patch.object(host.release,"snapshot",return_value=fixtures.context("changed")):
            self.assertEqual(self.broker.prune_check_caches(now=time.time()+8000)["removed"],[])
        with patch.object(host.release,"snapshot",return_value=fixtures.context()):
            removed=self.broker.prune_check_caches(now=time.time()+8000)["removed"]
        self.assertEqual(len(removed),2)
        self.assertFalse(root.exists()); self.assertFalse(artifact.exists())
        self.assertEqual(job["status"],"uncertain")
        self.assertIn(key,self.broker.work)
    def old(self,path):
        for entry in (*path.rglob("*"),path):os.utime(entry,(time.time()-8000,)*2)
    def test_unselectable_engine_builds_removed(self):
        from unittest.mock import patch
        assets=self.state/"assets";builds=self.state/"engine-component-builds";keys=[c*64 for c in "abcde"]
        for index,key in enumerate(keys):
            (builds/key/"target").mkdir(parents=True);(builds/key/"target/lib").write_text("compiled");self.old(builds/key)
            if index:
                receipt=assets/"artifacts"/key/"engine-receipt.json";receipt.parent.mkdir(parents=True)
                receipt.write_text(json.dumps({"input_key":key}));os.utime(receipt,(1000+index,)*2)
        selectable=fixtures.host.engine_components.selectable_receipts
        with patch.object(fixtures.host,"ASSET_ROOT",assets),patch.object(fixtures.host.engine_components,"selectable_receipts",lambda a:selectable(a)[:2]):
            removed=self.broker.prune_check_caches()["removed"]
        self.assertEqual({r["kind"]for r in removed},{"unselectable_engine_build"})
        self.assertEqual(sorted(p.name for p in builds.iterdir()),sorted(keys[3:]))
    def test_unused_cargo_downloads_removed_newest_kept(self):
        root=self.state/"cargo-dependencies";now=time.time()
        for index,age in enumerate((0,20,30,40)):
            folder=root/(str(index)*64);(folder/"cargo").mkdir(parents=True);(folder/"receipt.json").write_text("{}")
            self.old(folder);os.utime(folder/"receipt.json",(now-age*86400,)*2)
        removed=self.broker.prune_check_caches()["removed"]
        self.assertEqual([r["kind"]for r in removed],["unused_cargo_downloads"]*2)
        self.assertEqual(sorted(p.name[0]for p in root.iterdir()),["0","1"])
    def test_superseded_ui_releases_removed_despite_asset_root_mount(self):
        from unittest.mock import patch
        assets=self.state/"ui-assets";names=["%08d-0000-0000-0000-000000000000"%n for n in range(1,7)]
        for index,name in enumerate(names):
            folder=assets/"releases"/name/"v3/config";folder.mkdir(parents=True);(folder/"app.json").write_text("{}")
            self.old(assets/"releases"/name);os.utime(assets/"releases"/name,(1000+index,)*2)
            self.broker.jobs[name]={"job_id":name,"status":"completed"}
        self.broker.jobs[names[2]]["asset_previous"]=names[1]
        self.mounts=[{"Source":str(assets)},{"Source":str(assets/"releases"/names[2]/"v3/config")}]
        self.runner.current_asset_id=lambda:names[2]
        with patch.object(fixtures.host,"ASSET_ROOT",assets):
            removed=self.broker.prune_check_caches()["removed"]
        self.assertEqual({r["kind"]for r in removed},{"superseded_ui_release"})
        self.assertEqual(sorted(p.name for p in (assets/"releases").iterdir()),[names[1],names[2],names[4],names[5]])
    def test_page_release_stays_a_day_from_its_replacement(self):
        from unittest.mock import patch
        assets=self.state/"ui-assets";names=["%08d-0000-0000-0000-000000000000"%n for n in range(1,7)];now=time.time()
        for index,name in enumerate(names):
            (assets/"releases"/name/"v3").mkdir(parents=True);os.utime(assets/"releases"/name,(1000+index,)*2)
            self.broker.jobs[name]={"job_id":name,"status":"completed","finished_at":1000+index}
        # Both were published long ago; the first was replaced 23 hours ago, the second 25 hours ago.
        self.broker.jobs[names[2]].update(asset_previous=names[0],finished_at=now-23*3600)
        self.broker.jobs[names[3]].update(asset_previous=names[1],finished_at=now-25*3600)
        self.runner.current_asset_id=lambda:names[5]
        def left():
            with patch.object(fixtures.host,"ASSET_ROOT",assets):self.broker.prune_check_caches()
            return {p.name for p in (assets/"releases").iterdir()}
        self.assertEqual(left(),{names[0],names[2],names[4],names[5]})  # names[3] itself finished 25 hours ago
        self.broker.jobs[names[2]]["finished_at"]=now-25*3600
        self.assertEqual(left(),{names[4],names[5]})
