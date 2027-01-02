"""Broker speed 2: packaging beside the tests (B4), suite lanes (B2), browser sync beside the health checks (B5)."""
import hashlib,importlib.util,os,re,shlex,subprocess,sys,tempfile,threading,time,types,unittest,uuid
from pathlib import Path
from unittest.mock import Mock,patch
ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"tests"))
spec=importlib.util.spec_from_file_location("speed_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
ROOT_TEST="tests/webagent_v3-0123456789abcdef"
ROOT_MANIFEST={"tests":[{"file":ROOT_TEST,"target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"]}]}
PASSED="test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n"
FAILED="test runtime_tests::b ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored"


class EarlyPackagingTests(unittest.TestCase):
    """B4: a dev compile with deferred tests finishes its artifacts beside the suite; nothing is kept with a
    test proof, and verified.json is not written, until the tests pass."""
    def engine(self,suite_error=None,stable=False,tamper=False,live_error=None,sidekick=False,side_error=None,seed_error=None,extra=None,prepare=None,package=None,mold_body=b"mold"):
        import test_admin_build as fixtures
        seen={"phases":[],"side_started":[]};suite_go=threading.Event();kept=[];side_both=threading.Event()
        runner=types.SimpleNamespace(execution_application_blob=fixtures.host.Runner.execution_application_blob,execution_entries=fixtures.host.Runner.execution_entries,
            execution_source_digest=lambda root:"source-digest",compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},
            resource_progress=lambda job:None,attest_release_base=lambda job,blob:None,job_context=threading.local())
        temporary=tempfile.mkdtemp();self.addCleanup(lambda:subprocess.run(["rm","-rf",temporary]))
        worker=executor.Executor(runner,None,{"state_root":temporary});job={"job_id":str(uuid.uuid4())}
        if stable:job["release_mode"]="stable"
        job.update(extra or {})
        root=Path(temporary)/"execution"/job["job_id"];(root/"output/cargo/registry").mkdir(parents=True)
        def phase(job,name,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None):
            seen["phases"].append((name,source,cargo_home))
            if name=="test":
                seen["suite_started"]=True
                if not suite_go.wait(10):raise RuntimeError("suite never released")
                if tamper:(output/"artifacts/webagent-v3").write_bytes(b"changed")
                if suite_error:raise RuntimeError(suite_error)
            if name=="compile_release":(output/"cargo-release/registry").mkdir(parents=True,exist_ok=True)
            if name=="live_smoke":
                seen["live_smoke_suite_running"]=not suite_go.is_set()
                # Both side containers start while the live smoke still runs (RELEASE CRITICAL PATH item 2).
                seen["side_beside_live_smoke"]=side_both.wait(5)
                if live_error:raise RuntimeError(live_error)
            if name=="engine_metadata":
                seen["side_started"].append(profile)
                if len(seen["side_started"])==2:side_both.set()
                if side_error and profile==side_error[0]:raise side_error[1]
                # Only what the container's own commands write: a missing step must show as a missing file.
                if "linked-comment.txt"in argv[2]:
                    for mode in("linked","live"):(output/(mode+"-comment.txt")).write_text("mold 1.10.1")
                if "/output/compiler/mold"in argv[2]:
                    (output/"compiler").mkdir(exist_ok=True)
                    for file,body in(("mold",mold_body),("copyright",b"c"),("LICENSE.gz",b"l")):(output/"compiler"/file).write_bytes(body)
            return PASSED
        worker.phase=phase
        worker.validate_compiler_recipe=Mock(return_value=False);worker.cached_engine=Mock(return_value=None)
        def seed(job,blob,output):
            seen["seed_started_half"]=seen.get("half_started",False);time.sleep(0.3)
            if seed_error:raise seed_error
            seen["seed_done"]=True;return False
        worker.seed_cargo_cache=seed;worker.dependencies=Mock(return_value="offline ready\n");worker.dependency_snapshot=Mock(return_value="")
        worker.workspace_snapshot=Mock(return_value="");worker.sidekick=Mock(return_value=None);worker.record_test_passes=Mock()
        worker.retain_test_manifest=Mock(return_value=ROOT_MANIFEST);worker.focused_tests=Mock(return_value="")
        worker.linked_smoke=Mock(return_value={"mode":"linked"});worker.smoke_artifact=Mock(return_value={})
        worker.metadata_receipt=Mock(return_value={"packages":[],"resolve":{"nodes":[]}})
        worker.test_selection=Mock(return_value={"argv":["sh","-c","set -e"],"skipped":[],"run":[]})
        worker.compare_failed_tests_to_base=Mock(return_value={"status":"unavailable"});worker.rerun_failed_tests_alone=Mock(return_value={})
        worker.prune_execution_targets=Mock()
        if sidekick:
            # The test half on the sidekick: manifest and linked proof part-way, then the suite.
            worker.sidekick=Mock(return_value={"host":"h"})
            def claim(job,settings,state):
                # The real claim pre-empts a check holding the sidekick (cancel within 60 s), then holds it.
                seen["preempted_check_while_seeding"]=not seen.get("seed_done",False);time.sleep(0.1);state.update(held=True)
            worker.sidekick_claim=claim
            worker.sidekick_outcome=Mock();worker.sidekick_release=Mock()
            def half(job,blob,application,output,settings,state):
                seen["half_started"]=True;seen["half_before_seed_done"]=not seen.get("seed_done",False)
                # As the real half does before its first fetch into this output folder.
                worker.wait_target(job,state);seen["first_write_after_seed"]=seen.get("seed_done",False)
                time.sleep(0.3);(output/"stable").mkdir(exist_ok=True)
                state.update(manifest=ROOT_MANIFEST,linked=worker.linked_test_binary(ROOT_MANIFEST),proof={"mode":"linked"},selection={"argv":["sh","-c","set -e"],"skipped":[],"run":[]},logs="half\n")
                try:return phase(job,"test","test",application,output,["sh"],"engine:rust1.90:test")
                finally:state["core"]=("",None)
            worker.sidekick_test_half=half
        def collect(application,output,artifacts,*args,**kwargs):
            seen["collected_from"]=application;(artifacts/"webagent-v3").write_bytes(b"live")
        worker.collect_runtime_artifacts=collect;worker.live_smoke=Mock(return_value={"mode":"live"});worker.context_component_recipe=Mock(return_value=False)
        worker.compiler_dependencies=Mock(return_value=["/build/src/main.rs"]);worker.core_dependencies=Mock(return_value=["/build/src/main.rs"])
        linked=root/"output"/worker.linked_test_binary(ROOT_MANIFEST).removeprefix("/output/");linked.parent.mkdir(parents=True,exist_ok=True);linked.write_bytes(b"linked")
        (root/"output/target/debug").mkdir(parents=True,exist_ok=True);(root/"output/target/debug/webagent-v3").write_bytes(b"linked")
        worker.retain_engine=lambda job,blob,dependencies,hashes,log:kept.append(log)
        mold=patch.object(executor,"MOLD_SHA256",hashlib.sha256(b"mold").hexdigest());mold.start();self.addCleanup(mold.stop)
        blob=fixtures.context(extra={"v3/src/main.rs":"fn main(){}"})
        returned=threading.Event();result={}
        def run():
            try:result["value"]=worker.engine(job,blob,lambda root,data:(root/"v3").mkdir(parents=True,exist_ok=True),lambda data:"d"*64,defer_tests=True)
            except BaseException as error:result["error"]=error
            returned.set()
        if prepare is not None:prepare(worker,job,seen)
        threading.Thread(target=run,daemon=True).start()
        seen["returned_before_tests"]=returned.wait(3)
        if package is not None:
            try:package(worker,result["value"][0])  # the images, while the suite still runs
            except BaseException as error:seen["package_error"]=repr(error)
        seen["verified_before_tests"]=(root/"verified.json").exists();seen["kept_before_tests"]=list(kept)
        suite_go.set();returned.wait(10)
        if "error"in result:seen["error"]=str(result["error"])
        else:
            seen["artifacts"]=result["value"][0]
            try:seen["log"]=result["value"][1].result()
            except BaseException as error:seen["error"]=str(error)
        seen.update(job=job,root=root,kept=kept,verified=(root/"verified.json").exists(),copies_removed=not(root/"linked-source").exists()and not(root/"output/cargo-release").exists())
        return seen
    def test_a_rebuild_that_compiles_forgets_an_earlier_reused_compile(self):
        self.assertNotIn("compile_reused",self.engine(extra={"compile_reused":"older-job"})["job"])
    def test_artifacts_finish_beside_the_suite_and_are_recorded_only_after_it(self):
        seen=self.engine()
        # engine() returned (so packaging can start) while the suite still ran, with nothing recorded yet.
        self.assertTrue(seen["returned_before_tests"]);self.assertTrue(seen["live_smoke_suite_running"])
        self.assertFalse(seen["verified_before_tests"]);self.assertEqual(seen["kept_before_tests"],[])
        self.assertEqual(seen["job"]["early_packaging"]["decision"],"beside_tests")
        # The finishing steps read the compile's private copies, which are removed afterwards.
        root=seen["root"]
        self.assertEqual(seen["collected_from"],root/"linked-source/v3")
        for name,source,cargo_home in seen["phases"]:
            if name in("live_smoke","engine_metadata"):self.assertEqual(source,root/"linked-source/v3")
            if name=="engine_metadata":self.assertEqual(cargo_home,root/"output/cargo-release")
        self.assertTrue(seen["copies_removed"])
        # Once the tests pass: the compile is kept with its test log and verified.json is written.
        self.assertNotIn("error",seen);self.assertTrue(seen["verified"]);self.assertEqual(len(seen["kept"]),1);self.assertIsNotNone(seen["kept"][0])
        self.assertIn("1 passed",seen["log"])
    def test_deleting_old_targets_does_not_hold_the_release(self):
        pruned,go,ended=threading.Event(),threading.Event(),[]
        def prepare(worker,job,seen):
            def prune(job):pruned.set();ended.append(go.wait(10))
            worker.prune_execution_targets=prune
        try:
            seen=self.engine(prepare=prepare)
            self.assertEqual([],ended)  # the release is done while the deletion still runs
            self.assertNotIn("error",seen);self.assertTrue(seen["verified"]);self.assertTrue(pruned.wait(5))
            self.assertIn("engine_seconds",seen["job"]["after_tests"])
        finally:go.set()
    def test_old_targets_are_kept_when_the_tests_fail(self):
        calls=[]
        seen=self.engine(suite_error=FAILED,prepare=lambda worker,job,seen:setattr(worker,"prune_execution_targets",calls.append))
        self.assertEqual(seen["error"],FAILED);self.assertEqual(calls,[])
    def test_on_the_sidekick_path_packaging_waits_only_for_the_linked_proof(self):
        seen=self.engine(sidekick=True)
        self.assertTrue(seen["returned_before_tests"]);self.assertTrue(seen["live_smoke_suite_running"])
        self.assertFalse(seen["verified_before_tests"]);self.assertEqual(seen["job"]["early_packaging"]["decision"],"beside_tests")
        self.assertNotIn("error",seen);self.assertTrue(seen["verified"]);self.assertIn("half",seen["log"])
        seen=self.engine(sidekick=True,suite_error=FAILED)
        self.assertEqual(seen["error"],FAILED);self.assertFalse(seen["verified"]);self.assertEqual(seen["kept"],[None])
    def test_the_sidekick_half_starts_before_the_seed_copy_and_writes_only_after_it(self):
        # RELEASE CRITICAL PATH item 3 (12-20): 340 s passed before the sidekick test build started in 7d7b1e05.
        seen=self.engine(sidekick=True)
        self.assertTrue(seen["half_started"]);self.assertTrue(seen["half_before_seed_done"])
        self.assertTrue(seen["first_write_after_seed"]);self.assertNotIn("error",seen);self.assertTrue(seen["verified"])
    def test_a_release_pre_empts_a_sidekick_check_while_its_seed_copy_runs(self):
        # Item 3 moves the release's claim (and so its pre-emption of a check) before the seed copy; the release's
        # own first write into its output still waits for the seed, and the release completes.
        seen=self.engine(sidekick=True)
        self.assertTrue(seen["preempted_check_while_seeding"]);self.assertTrue(seen["first_write_after_seed"])
        self.assertNotIn("error",seen);self.assertTrue(seen["verified"])
    def test_a_failed_seed_ends_the_sidekick_half_and_the_release(self):
        seen=self.engine(sidekick=True,seed_error=RuntimeError("seed copy failed"))
        self.assertEqual(seen["error"],"seed copy failed");self.assertFalse(seen.get("first_write_after_seed",False))
        self.assertFalse(seen["verified"])
    def test_wait_target_rules(self):
        worker=executor.Executor(types.SimpleNamespace(),None,{"state_root":"/nonexistent"})
        worker.wait_target({},{})  # a check's half has no target to wait for
        ready=threading.Event();ready.set()
        worker.wait_target({},{"target_ready":ready})
        with self.assertRaisesRegex(RuntimeError,"preparation failed"):worker.wait_target({},{"target_ready":ready,"target_failed":True})
    def test_the_real_half_waits_before_its_first_fetch(self):
        import ast,inspect,textwrap
        tree=ast.parse(textwrap.dedent(inspect.getsource(executor.Executor.sidekick_test_half)))
        calls=[n.func.attr for n in ast.walk(tree)if isinstance(n,ast.Call)and isinstance(n.func,ast.Attribute)and n.func.attr in("wait_target","sidekick_fetch")]
        lines={name:min((n.lineno,n.col_offset)for n in ast.walk(tree)if isinstance(n,ast.Call)and isinstance(n.func,ast.Attribute)and n.func.attr==name)for name in set(calls)}
        self.assertLess(lines["wait_target"],lines["sidekick_fetch"])
    def test_a_test_failure_after_packaging_keeps_nothing_deployable(self):
        seen=self.engine(suite_error=FAILED)
        self.assertTrue(seen["returned_before_tests"])
        self.assertEqual(seen["error"],FAILED);self.assertFalse(seen["verified"])
        # As before: the compile is kept only without a test proof (a later job still runs every test).
        self.assertEqual(seen["kept"],[None]);self.assertEqual(seen["job"]["compile_kept"],{"decision":"kept_without_test_proof"})
    def test_artifacts_changed_while_the_tests_ran_are_refused(self):
        seen=self.engine(tamper=True)
        self.assertEqual(seen["error"],"Compiled artifacts changed while the tests ran");self.assertFalse(seen["verified"]);self.assertEqual(seen["kept"],[])
    def test_an_early_finish_failure_is_reported_after_the_tests(self):
        seen=self.engine(live_error="live smoke failed")
        self.assertEqual(seen["job"]["early_packaging"]["decision"],"failed")
        self.assertEqual(seen["error"],"live smoke failed");self.assertFalse(seen["verified"]);self.assertTrue(seen["copies_removed"])
        # A suite failure still wins.
        seen=self.engine(suite_error=FAILED,live_error="live smoke failed")
        self.assertEqual(seen["error"],FAILED);self.assertEqual(seen["kept"],[])
    def test_metadata_and_the_linker_proof_run_beside_the_live_smoke(self):
        # RELEASE CRITICAL PATH item 2 (12-20): 317 s of serial post-compile steps for 60 s of container work.
        for stable in (False,True):
            seen=self.engine(stable=stable)
            self.assertTrue(seen["side_beside_live_smoke"]);self.assertNotIn("error",seen)
            self.assertEqual(sorted(seen["side_started"]),["engine:rust1.90:metadata","engine:rust1.90:mold-proof"])
            self.assertEqual(sorted(seen["job"]["linker_proof"]["comments"]),["linked","live"])
    def test_a_failed_side_container_fails_the_release_after_both_ended(self):
        for profile in ("engine:rust1.90:metadata","engine:rust1.90:mold-proof"):
            seen=self.engine(stable=True,side_error=(profile,RuntimeError("side failed")))
            self.assertEqual(seen["error"],"side failed");self.assertFalse(seen["verified"])
        # A cancel or lease error from a side container is never masked by another failure.
        seen=self.engine(stable=True,side_error=("engine:rust1.90:mold-proof",PermissionError("Build authority expired")),live_error="live smoke failed")
        self.assertEqual(seen["error"],"Build authority expired")
    def test_a_stable_release_keeps_the_old_order(self):
        seen=self.engine(stable=True)
        self.assertFalse(seen["returned_before_tests"]);self.assertNotIn("early_packaging",seen["job"])
        self.assertEqual(seen["collected_from"],seen["root"]/"source/v3");self.assertTrue(seen["verified"])


class SuiteLaneTests(unittest.TestCase):
    """B2: the top-level package's executable runs in its own lane beside the rest of the suite."""
    RUN=[{"file":"tests/a-fedcba9876543210","directory":"/build/crates/a"},{"file":ROOT_TEST,"directory":"/build"},{"file":"tests/b-1111111111111111","directory":"/build/crates/b"}]
    def selection(self):
        return {"argv":executor.Executor.suite_script(self.RUN,[],"--test-threads=8")}
    def test_lane_step_is_last_and_starts_first(self):
        script=self.selection()["argv"][2].split("\n")
        self.assertEqual([executor.Executor.suite_step(l)for l in script if executor.Executor.suite_step(l)],["doctests","tests/a-fedcba9876543210","tests/b-1111111111111111",ROOT_TEST])
        argv,steps=executor.Executor.sidekick_suite_argv(self.selection(),3);lines=argv[2].split("\n")
        self.assertEqual(steps,["doctests","tests/a-fedcba9876543210","tests/b-1111111111111111",ROOT_TEST])
        self.assertEqual(lines[0],"set -e");self.assertIn("exec /output/artifacts/"+ROOT_TEST+" --test-threads=8)",lines[1])
        self.assertTrue(lines[1].endswith("&"))
        # The rest run with the side lane's threads; the lane keeps test_threads.
        self.assertIn("cargo test --workspace --locked --offline --doc -- --test-threads=3",lines)
        self.assertIn("cd /build/crates/a && /output/artifacts/tests/a-fedcba9876543210 --test-threads=3",lines)
        self.assertEqual(lines[-1],"echo "+shlex.quote(executor.SUITE_MARK+ROOT_TEST))
        # Off (0) or no lane step: one lane, exactly as before.
        plain=executor.Executor.sidekick_suite_argv(self.selection())
        self.assertEqual(plain,executor.Executor.sidekick_suite_argv(self.selection(),0))
        self.assertFalse(any(line.endswith("&")for line in plain[0][2].split("\n")));self.assertIn("--test-threads=8",plain[0][2].split("\n")[1])
        # A hand-written script with the lane step before another step keeps one lane (markers stay in order).
        early={"argv":["sh","-c","set -e\nexport LD_LIBRARY_PATH=x\ncd /build && /output/artifacts/"+ROOT_TEST+" --test-threads=8\ncd /build/crates/a && /output/artifacts/tests/a-fedcba9876543210 --test-threads=8"]}
        self.assertFalse(any(line.endswith("&")for line in executor.Executor.sidekick_suite_argv(early,3)[0][2].split("\n")))
    def test_rerun_names_the_failing_step_in_script_order(self):
        script=self.selection()["argv"][2].split("\n")
        # A side step fails: the lane is not done, but the failing step comes first in script order.
        self.assertEqual(executor.Executor.failed_step_command(script,["doctests","tests/a-fedcba9876543210"]),"cd /build/crates/b && /output/artifacts/tests/b-1111111111111111")
        # The lane fails after every other step passed.
        self.assertEqual(executor.Executor.failed_step_command(script,["doctests","tests/a-fedcba9876543210","tests/b-1111111111111111"]),"cd /build && /output/artifacts/"+ROOT_TEST)
    def run_script(self,side_fail=None,root_rc=0):
        """The generated script under sh, with stand-in executables, folders and toolchain path."""
        argv,steps=executor.Executor.sidekick_suite_argv(self.selection(),3)
        with tempfile.TemporaryDirectory()as folder:
            bin_=Path(folder)
            for name in ("a-fedcba9876543210","b-1111111111111111"):
                fail=name.startswith(side_fail or "-")
                (bin_/name).write_text("#!/bin/sh\necho \"side %s $1\"\n%s\n"%(name,'echo "test result: FAILED. 0 passed; 1 failed; 0 ignored"; exit 101'if fail else'echo "test result: ok. 1 passed; 0 failed; 0 ignored"'))
            (bin_/"webagent_v3-0123456789abcdef").write_text("#!/bin/sh\nsleep 1\necho \"lane $1\"\necho \"test result: ok. 9 passed; 0 failed; 0 ignored\"\nexit %d\n"%root_rc)
            # Started through sh: a test sandbox may mount its temporary folder noexec.
            text=argv[2].replace("/output/artifacts/tests/","sh "+folder+"/").replace("cd /build/crates/a","cd "+folder).replace("cd /build/crates/b","cd "+folder).replace("cd /build ","cd "+folder+" ")
            text=text.replace("cargo test --workspace --locked --offline --doc -- --test-threads=3","echo doctests ran")
            text=re.sub(r'export LD_LIBRARY_PATH="[^"]*"',"export LD_LIBRARY_PATH=x",text).replace("/tmp/suite-lane-0.log",folder+"/lane.log")
            done=subprocess.run(["sh","-c",text],capture_output=True,text=True,timeout=30)
            return done,executor.Executor.sidekick_partial(done.stdout,steps)
    def test_script_markers_and_exit_status(self):
        done,(partial,passed)=self.run_script()
        self.assertEqual(done.returncode,0);self.assertEqual(passed,["doctests","tests/a-fedcba9876543210","tests/b-1111111111111111",ROOT_TEST])
        self.assertEqual(executor.Executor.suite_totals(done.stdout),[11,0,0])
        # The lane's output prints whole, after the side lane's.
        self.assertLess(done.stdout.index("side b-1111111111111111"),done.stdout.index("lane --test-threads=8"))
        done,(partial,passed)=self.run_script(side_fail="b-")
        self.assertEqual(done.returncode,101);self.assertEqual(passed,["doctests","tests/a-fedcba9876543210"]);self.assertNotIn("lane ",done.stdout)
        done,(partial,passed)=self.run_script(root_rc=101)
        self.assertEqual(done.returncode,101);self.assertEqual(passed,["doctests","tests/a-fedcba9876543210","tests/b-1111111111111111"]);self.assertIn("lane --test-threads=8",done.stdout)
    def test_side_threads_are_part_of_the_test_proof(self):
        worker=executor.Executor(types.SimpleNamespace(),None,{"scheduler":{"suite_side_threads":2}})
        worker.verification_source=lambda blob:"s";worker.compiler_recipe=lambda:"r"
        self.assertEqual(worker.test_proof(b"")["suite_side_threads"],2)


class BrowserBesideHealthTests(unittest.TestCase):
    """B5: the browser moves to the new API image while the API and loop health checks run."""
    def broker(self,healthy=True):
        import test_admin_build as fixtures
        events=[];browser_started=threading.Event();browser_done=threading.Event()
        def sync(job):
            events.append(("browser",threading.current_thread().name));browser_started.set();time.sleep(0.2);browser_done.set()
        def check(name,image):
            # The browser sync is already under way while the first check runs.
            events.append(("check",name,browser_started.wait(5)))
            return healthy
        runner=types.SimpleNamespace(healthy=check,job_context=threading.local())
        runner.executor=executor.Executor(runner,None,{})
        broker=types.SimpleNamespace(runner=runner,_phase=lambda job,phase:None,_sync_browser=sync)
        job={"job_id":"j"*36,"images":{"api":"sha256:a","loop":"sha256:l"}}
        return fixtures.host,broker,job,events,browser_done
    def test_browser_sync_runs_beside_the_checks(self):
        host,broker,job,events,done=self.broker()
        host.Broker._check_health_and_browser(broker,job)
        self.assertEqual(events[0][0],"browser");self.assertEqual(events[0][1],"browser-sync")
        self.assertTrue(all(row[2]for row in events if row[0]=="check"));self.assertTrue(done.is_set())
        self.assertEqual([row[1]for row in events if row[0]=="check"],list(host.TARGETS))
    def test_a_failed_check_waits_for_the_browser_before_going_on(self):
        host,broker,job,events,done=self.broker(healthy=False)
        with self.assertRaisesRegex(RuntimeError,"api not healthy"):host.Broker._check_health_and_browser(broker,job)
        self.assertTrue(done.is_set())
    def test_an_unhealthy_app_is_no_broker_fault_and_says_its_state(self):
        # Release 1c6340c0 (12-31, incident 507): the released app never became healthy, and the broker took the blame.
        def failed(inspect):
            host,broker,job,events,done=self.broker(healthy=False)
            broker.runner.inspect=inspect
            # Not assertRaises: it drops the traceback, which failure_fields reads.
            try:host.Broker._check_health_and_browser(broker,job)
            except RuntimeError as error:fields=host.failure_fields(error)
            else:self.fail("an unhealthy app passed")
            self.assertIn("api not healthy",fields["failure_line"])
            job.update(operation="build_deploy",status="failed",phase="publication_reconciled",finished_at=1.0,**fields)
            return job,host.broker_failures([job],"/nonexistent/start-failures.json")["releases"]
        state={"Status":"restarting","ExitCode":1,"OOMKilled":False,"Health":{"Status":"unhealthy","Log":[{"Output":"private"}]}}
        job,faults=failed(lambda name:{"Image":"sha256:a","RestartCount":4,"State":state})
        self.assertEqual(faults,[])
        self.assertEqual(job["failure_kind"],"contract")
        self.assertIn("container restarting, health unhealthy, exit code 1, restarts 4, out of memory no",job["failure_line"])
        self.assertIn("-failed-build-"+job["job_id"],job["failure_line"])
        self.assertNotIn("private",job["failure_line"])
        # What the broker itself got wrong stays its fault: another image under the name, a container it cannot read.
        def gone(name):raise OSError("no docker")
        for inspect in (lambda name:{"Image":"sha256:other","State":state},gone):
            with self.subTest(inspect):
                job,faults=failed(inspect)
                self.assertEqual([row["reason"].split(":")[0]for row in faults],["RuntimeError at host.py"])
    def test_without_an_executor_the_old_order_stays(self):
        host,broker,job,events,done=self.broker()
        broker.runner.executor=None;broker._sync_browser=lambda job:events.append(("browser",))
        broker.runner.healthy=lambda name,image:events.append(("check",name))or True
        host.Broker._check_health_and_browser(broker,job)
        self.assertEqual(events,[("check",host.TARGETS[0]),("check",host.TARGETS[1]),("browser",)])


if __name__=="__main__":unittest.main()
