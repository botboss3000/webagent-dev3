"""Engine publication regression checks: closure, immutable sealing and live root dependency isolation."""
import shlex
import hashlib,importlib.util,json,tempfile,unittest,types
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("engine_build",ROOT/"build-service/engine_components.py")
engine=importlib.util.module_from_spec(spec);spec.loader.exec_module(engine)
spec=importlib.util.spec_from_file_location("engine_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
class EngineTests(unittest.TestCase):
    # Construct the coordinated context interface-v2 descriptor used by publication fixtures.
    def descriptor(self):
        return {"schema_version":1,"id":"context-assembly","group":"engine-loop","interface_version":2,"implementation_version":"0.2.0","operation":"context.prepare","modes":["live","linked"],"runtime_requirements":[],"build":{"package":engine.BINARY,"source_inputs":engine.SOURCE_INPUTS,"toolchain":"1.99.1","features":[],"runtime_assets":[]},"executable":"artifact/"+engine.BINARY,"limits":{"max_request_bytes":16777216,"max_response_bytes":16777216,"timeout_ms":30000,"max_concurrency":1}}
    # Preserve structured proof identity in artifact files despite diagnostic-log redaction.
    def test_structured_smoke_artifact_survives_true_environment_redaction(self):
        import test_admin_build as fixtures
        proof={"mode":"linked","equivalence":True,"interface_version":2,"prepared":[{},{}],"background_prepared":[{},{}],"boot_prepared":[{},{}],"assets_prepared":[{},{}],"capability_prepared":[{},{}],"provider_prepared":[{},{}],"service_started":False};raw=json.dumps(proof)
        self.assertIn("[redacted]",fixtures.host.scrub(raw,["true"]))
        with tempfile.TemporaryDirectory()as temporary:
            path=Path(temporary)/"linked-smoke-result.json";path.write_text(raw)
            self.assertEqual(executor.Executor.linked_smoke(executor.Executor.smoke_artifact(path)),proof)
            hook=executor.Executor.smoke_recipe("linked","/output/artifacts/tests/webagent_v3-0123456789abcdef")[-1].splitlines()[-1]
            self.assertEqual(hook,"WEBAGENT_CONTEXT_SMOKE_OUT=/output/stable/linked-smoke-result.json /output/artifacts/tests/webagent_v3-0123456789abcdef engine_components::smoke_probe::context_smoke_to_file --exact --ignored --test-threads=1")
            self.assertEqual(executor.Executor.smoke_recipe("linked","/output/target/debug/webagent-v3")[-1].splitlines()[-1],"/output/target/debug/webagent-v3 --context-smoke > /output/stable/linked-smoke-result.json")
            for unsafe in (None,"/output/artifacts/tests/../x","/output/artifacts/tests/webagent_v3-0123456789abcdef;id"):
                with self.assertRaises(ValueError):executor.Executor.smoke_recipe("linked",unsafe)
            self.assertIn("/output/stable/live-smoke-result.json",executor.Executor.smoke_recipe("live")[-1])
    def test_smoke_artifact_rejects_symlink_hardlink_and_oversize(self):
        import os
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);path=root/"proof.json";path.write_text("{}")
            alias=root/"alias";alias.symlink_to(path)
            with self.assertRaises(ValueError):executor.Executor.smoke_artifact(alias)
            alias.unlink();os.link(path,alias)
            with self.assertRaises(ValueError):executor.Executor.smoke_artifact(path)
            alias.unlink();path.unlink();os.mkfifo(path)
            with self.assertRaises(ValueError):executor.Executor.smoke_artifact(path)
            path.unlink();path.write_text("x"*65537)
            with self.assertRaises(ValueError):executor.Executor.smoke_artifact(path)
    def test_successful_phase_logs_survive_later_proof_failure(self):
        from unittest.mock import Mock
        persisted=[];runner=types.SimpleNamespace(resource_progress=lambda job:persisted.append(dict(job)))
        worker=executor.Executor(runner,None,{});job={"job_id":"fixture","log":""}
        worker.persist_phase_log(job,"test result: ok; fixture [redacted]\n")
        with self.assertRaises(ValueError):worker.linked_smoke('{"mode":"linked","equivalence":false}')
        self.assertIn("test result: ok",persisted[-1]["log"]);self.assertIn("[redacted]",persisted[-1]["log"])
        worker.persist_phase_log(job,"x"*(2*1024*1024));self.assertLessEqual(len(job["log"].encode()),1024*1024)
    def test_optimized_modes_share_target_and_live_cleans_only_root_release(self):
        linked=executor.Executor.linked_recipe()
        self.assertNotIn("--target-dir",linked);self.assertNotIn("--no-default-features",linked)
        self.assertIn("--release",linked)
        live=executor.Executor.live_recipe();self.assertEqual(live[:2],["sh","-c"])
        self.assertEqual(live[2].splitlines(),[
            "set -e",
            "cargo clean --release --package webagent-v3 --locked --offline",
            "cargo build --workspace --release --locked --offline --no-default-features --features webagent-v3/live-context"])
        docker=(ROOT/"Dockerfile").read_text()
        self.assertNotIn("/build/linked-target",docker)
        self.assertLess(docker.index("/out/stable/webagent-v3 --context-smoke"),docker.index("cargo clean --release --package webagent-v3"))
        self.assertLess(docker.index("cargo clean --release --package webagent-v3"),docker.index("cargo build --workspace --release"))
    def test_linked_dependency_attestation_excludes_debug_and_unresolved_services(self):
        worker=executor.Executor(None,None,{})
        files={"v3/src/main.rs":(0o644,b"main"),"v3/crates/context-assembly/src/lib.rs":(0o644,b"implementation")}
        def package(identity,name):return {"id":identity,"name":name,"source":None,"targets":[{"name":name,"kind":["bin"]}]}
        metadata={"packages":[package("root","webagent-v3"),package("implementation","context-assembly"),package("service","context-service")],"resolve":{"nodes":[{"id":"root","deps":[{"pkg":"implementation","dep_kinds":[{"kind":None}]}]},{"id":"implementation","deps":[]},{"id":"service","deps":[]}]}}
        with tempfile.TemporaryDirectory()as temporary:
            target=Path(temporary);release=target/"release/deps";release.mkdir(parents=True)
            debug=target/"debug/deps";debug.mkdir(parents=True)
            (release/"webagent_v3-aa.d").write_text("target: src/main.rs\n")
            implementation=release/"context_assembly-aa.d";implementation.write_text("target: crates/context-assembly/src/lib.rs\n")
            (release/"context_service-aa.d").write_text("target: crates/context-service/src/main.rs\n")
            (debug/"fixture-aa.d").write_text("target: src/test_only.rs\n")
            self.assertEqual(set(worker.linked_dependencies(metadata,target,files)),set(files))
            self.assertIn("src/test_only.rs",worker.compiler_dependencies(target))
            self.assertIn("crates/context-service/src/main.rs",worker.compiler_dependencies(target))
            implementation.unlink()
            with self.assertRaisesRegex(ValueError,"attestation"):worker.linked_dependencies(metadata,target,files)
    # Require live-service lifecycle evidence and exact prepared-case equivalence with linked mode.
    def test_live_optimized_smoke_requires_lifecycle_and_equal_prepared_cases(self):
        linked={"mode":"linked","equivalence":True,"interface_version":2,"prepared":[{"envelope":"fixture1"},{"envelope":"fixture2"}],"background_prepared":[{},{}],"boot_prepared":[{},{}],"assets_prepared":[{},{}],"capability_prepared":[{},{}],"provider_prepared":[{},{}],"service_started":False}
        live={**linked,"mode":"live","service_reused":True,"service_drained":True}
        self.assertEqual(executor.Executor.live_smoke(json.dumps(live),linked)["mode"],"live")
        for changed in ({**live,"service_reused":False},{**live,"service_drained":False},{**live,"prepared":[{},{}]}):
            with self.assertRaises(ValueError):executor.Executor.live_smoke(json.dumps(changed),linked)
    # Reject incomplete or wrong-mode proofs before accepting linked equivalence.
    def test_optimized_linked_proof_rejects_live_mode_and_failed_equivalence(self):
        self.assertEqual(executor.Executor.linked_smoke('{"mode":"linked","equivalence":true,"interface_version":2,"prepared":[{},{}],"background_prepared":[{},{}],"boot_prepared":[{},{}],"assets_prepared":[{},{}],"capability_prepared":[{},{}],"provider_prepared":[{},{}],"service_started":false}')["mode"],"linked")
        for value in ({"mode":"live","equivalence":True},{"mode":"linked","equivalence":False},{"mode":"linked"}):
            with self.assertRaisesRegex(ValueError,"smoke"):executor.Executor.linked_smoke(json.dumps(value))
    def test_command_timeout_keeps_scrubbed_output_and_private_inspect_stays_empty(self):
        import test_admin_build as fixtures
        runner=fixtures.host.Runner();runner.secrets=["fixture-sensitive-marker"]
        argv=["python3","-u","-c","print('progress fixture-sensitive-marker',flush=True);print('test runtime::slow ... ok',flush=True);import time;time.sleep(2)"]
        for private in (False,True):
            with self.subTest(private=private),self.assertRaisesRegex(TimeoutError,"fixed build task timeout")as result:
                runner.command(argv,timeout=.05,private_raw=private)
            if private:self.assertEqual(result.exception.log,"")
            else:
                self.assertIn("progress",result.exception.log);self.assertNotIn("fixture-sensitive-marker",result.exception.log)
                self.assertIn("last test reported: runtime::slow",str(result.exception))
    def test_command_timeout_names_the_last_finished_page_test(self):
        # #598: page tests had reported 25 passes and the failure still said "no test reported yet".
        import test_admin_build as fixtures
        runner=fixtures.host.Runner()
        argv=["python3","-u","-c","print('\u2714 the sidebar opens (12.5ms)',flush=True);import time;time.sleep(5)"]
        with self.assertRaisesRegex(TimeoutError,"last test reported: the sidebar opens"):runner.command(argv,timeout=1)
    def test_command_timeout_names_the_last_unittest_test(self):
        import test_admin_build as fixtures
        runner=fixtures.host.Runner();runner.secrets=[]
        for line in ("test_slow (test_x.Case.test_slow) ... ","WATCHDOG-START test_x.Case.test_fast\\nWATCHDOG-START test_x.Case.test_slow\\n"):
            argv=["python3","-u","-c","import sys,time;sys.stderr.write('"+line+"');sys.stderr.flush();time.sleep(2)"]
            with self.subTest(line),self.assertRaisesRegex(TimeoutError,"last test reported: test_x.Case.test_slow"):
                runner.command(argv,timeout=.3)
    def test_command_timeout_says_when_the_compile_used_up_the_time(self):
        import test_admin_build as fixtures
        runner=fixtures.host.Runner();runner.secrets=[]
        for phase,said in (("compile_test","still compiling, no test had started"),("test","no test reported yet")):
            runner.job_context.job={"phase":"checking_source","active_phases":[{"id":"now","phase":phase},{"id":"other","phase":"compile_test"}]}
            runner.job_context.verification_id="now"
            with self.subTest(phase),self.assertRaisesRegex(TimeoutError,said):
                runner.command(["python3","-c","import time;time.sleep(2)"],timeout=.3)
    def test_filtered_diagnosis_passes_only_a_bounded_name_to_runtime(self):
        import uuid
        import test_admin_build as fixtures
        from unittest.mock import Mock
        for invalid in ("--ignored","name;command","name with spaces","name/other","x"*161):
            with self.assertRaises(ValueError):executor.test_filter(invalid)
        with tempfile.TemporaryDirectory()as temporary:
            runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in ("execution_entries","execution_application_blob","execution_source_digest")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
            worker=executor.Executor(runner,None,{"state_root":temporary});worker.phase=Mock(return_value="checked");worker.dependencies=Mock(return_value="offline ready\n")
            job={"job_id":str(uuid.uuid4()),"test_filter":"engine_components::"};blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}"})
            worker.check(job,blob,"test",60,lambda path,data:fixtures.host.release.extract(path,data,fixtures.host.context_digest))
            runtime=worker.phase.call_args_list[-1].args[5]
            self.assertEqual(shlex.split(runtime[2].split("\n")[-1])[1:],["cargo","test","--locked","--offline","--no-fail-fast","engine_components::","--","--test-threads=8","--nocapture"])
            self.assertNotIn("engine_components::",worker.phase.call_args_list[0].args[5])
            certificate=json.loads((Path(temporary)/"verification-certificates"/(job["verification_key"]+".json")).read_text())
            self.assertEqual(certificate["binding"]["source_sha256"],worker.verification_source(blob))
            self.assertEqual(certificate["binding"]["test_filter"],"engine_components::")
            # A check's own resource component lets it admit beside a release's engine phases.
            self.assertEqual(job["artifact_component"],"engine-check")
    def test_a_list_of_failing_tests_compiles_once_runs_side_by_side_and_retries_failures_alone(self):
        import uuid
        import test_admin_build as fixtures
        from unittest.mock import Mock
        names="a::tests::one,b::tests::two,c::tests::three"
        self.assertEqual(executor.test_filter(names),names)
        for invalid in ("a,", ",".join(["x"]*17), "a,--ignored"):
            with self.assertRaises(ValueError):executor.test_filter(invalid)
        failure=RuntimeError("fixed command failed");failure.failed_tests=["b::tests::two"]
        with tempfile.TemporaryDirectory()as temporary:
            runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in ("execution_entries","execution_application_blob","execution_source_digest")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
            worker=executor.Executor(runner,None,{"state_root":temporary});worker.dependencies=Mock(return_value="offline ready\n")
            worker.phase=Mock(side_effect=["compiled",failure,"passed alone"])
            job={"job_id":str(uuid.uuid4()),"test_filter":names};blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}"})
            worker.check(job,blob,"test",60,lambda path,data:fixtures.host.release.extract(path,data,fixtures.host.context_digest))
            runs=[call.args[5]for call in worker.phase.call_args_list[1:]]
            self.assertEqual(shlex.split(runs[0][2].split("\n")[-1])[1:],["cargo","test","--locked","--offline","--no-fail-fast","--","--exact","a::tests::one","b::tests::two","c::tests::three","--test-threads=8","--nocapture"])
            self.assertEqual(runs[1],["cargo","test","--locked","--offline","--","--exact","b::tests::two","--test-threads=1","--nocapture"])
            self.assertEqual(job["rerun_passed_alone"],["b::tests::two"])
            # Issue 326: bare test function names never equal a full path, so a list with one matches by substring.
            failure=RuntimeError("fixed command failed");failure.failed_tests=["tests::resolve_skips"]
            worker.phase=Mock(side_effect=["compiled",failure,"passed alone"])
            job={"job_id":str(uuid.uuid4()),"test_filter":"revise_refiles,resolve_skips"}
            worker.check(job,blob,"test",60,lambda path,data:fixtures.host.release.extract(path,data,fixtures.host.context_digest))
            runs=[call.args[5]for call in worker.phase.call_args_list[1:]]
            self.assertEqual(shlex.split(runs[0][2].split("\n")[-1])[1:],["cargo","test","--locked","--offline","--no-fail-fast","--","revise_refiles","resolve_skips","--test-threads=8","--nocapture"])
            self.assertEqual(runs[1],["cargo","test","--locked","--offline","--","--exact","tests::resolve_skips","--test-threads=1","--nocapture"])
            self.assertEqual(job["rerun_passed_alone"],["tests::resolve_skips"])
    def test_fmt_and_clippy_report_only_the_task_changed_files(self):
        import uuid
        import test_admin_build as fixtures
        from unittest.mock import Mock
        def failure(text):
            error=RuntimeError("fixed command failed: "+text);error.exit_code=1;return error
        with tempfile.TemporaryDirectory()as temporary:
            runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in ("execution_entries","execution_application_blob","execution_source_digest")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
            worker=executor.Executor(runner,None,{"state_root":temporary});worker.dependencies=Mock(return_value="offline ready\n")
            blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}"})
            extract=lambda path,data:fixtures.host.release.extract(path,data,fixtures.host.context_digest)
            def run(task,phase,paths=("src/mine.rs",)):
                worker.phase=phase;job={"job_id":str(uuid.uuid4()),"lint_paths":list(paths)}
                return worker.check(job,blob,task,60,extract)
            unrelated="Diff in /build/src/other.rs:3:\n-a\n+b\n"
            self.assertIn("No fmt findings",run("fmt",Mock(side_effect=failure(unrelated))))
            self.assertEqual(worker.phase.call_args.args[5],["rustfmt","--edition","2021","--check","src/mine.rs"])
            # The protected resource helper refuses phase names outside its fixed list.
            import importlib.util;spec=importlib.util.spec_from_file_location("resource_control_phases",Path(executor.__file__).with_name("resource_control.py"))
            control=importlib.util.module_from_spec(spec);spec.loader.exec_module(control)
            self.assertIn(worker.phase.call_args.args[1],control.PHASES)
            with self.assertRaisesRegex(ValueError,"src/mine.rs:7"):run("fmt",Mock(side_effect=failure(unrelated+"Diff in /build/src/mine.rs:7:\n-x\n+y\n")))
            # The fmt diff ends with the instruction to apply it through file_edit, which survives the broker's tail cut.
            with self.assertRaisesRegex(ValueError,"-x\n\\+y\nApply these exact changes with file_edit, or run check=fmt with fmt_write true to write them into the draft\\.$"):run("fmt",Mock(side_effect=failure(unrelated+"Diff in /build/src/mine.rs:7:\n-x\n+y\n")))
            with self.assertRaises(RuntimeError):run("fmt",Mock(side_effect=failure("error: expected item, found `}`\n")))
            self.assertIn("nothing to fmt",run("fmt",Mock(),paths=()))
            short="src/other.rs:1:1: warning: unused\n"
            self.assertIn("No clippy findings",run("clippy",Mock(return_value=short)))
            self.assertEqual(worker.phase.call_args.args[5],["cargo","clippy","--locked","--offline","--tests","--message-format=short"])
            with self.assertRaisesRegex(ValueError,"src/mine.rs:4:2: warning"):run("clippy",Mock(return_value=short+"src/mine.rs:4:2: warning: unwrap_used\n"))
            with self.assertRaises(RuntimeError):run("clippy",Mock(side_effect=failure("error[E0425]: cannot find value\n")))
            # crate compiles only the packages owning the changed files, and a compile error fails it.
            self.assertEqual(executor.crate_packages(Path(temporary),[]),[])
            module=Path(temporary)/"app";(module/"crates/m/src").mkdir(parents=True);(module/"src").mkdir()
            (module/"Cargo.toml").write_text('[package]\nname = "root"\n[workspace]\n');(module/"crates/m/Cargo.toml").write_text('[package]\nname = "m"\n')
            self.assertEqual(executor.crate_packages(module,["crates/m/src/lib.rs","src/main.rs","crates/m/src/a.rs"]),["m","root"])
            blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}","v3/Cargo.toml":'[package]\nname = "webagent-v3"\n'})
            self.assertIn("no errors",run("crate",Mock(return_value="src/mine.rs:1:1: warning: unused\n")))
            self.assertEqual(worker.phase.call_args.args[5],["cargo","check","--locked","--offline","--tests","--message-format=short","-p","webagent-v3"])
            with self.assertRaises(RuntimeError):run("crate",Mock(side_effect=failure("error[E0599]: no method named x\n")))
            self.assertIn("nothing to crate",run("crate",Mock(),paths=()))
    # Bind compiler memory evidence to its container and reject unenforced limits or OOM outcomes.
    def test_cap_requires_kernel_enforcement_and_oom_cannot_pass(self):
        import threading,uuid
        from unittest.mock import Mock
        from collections import defaultdict
        cap=executor.COMPILER_MEMORY_CAP
        for scenario in ("success","oom","unenforced"):
            with self.subTest(scenario=scenario),tempfile.TemporaryDirectory()as temporary:
                resources=types.SimpleNamespace(enabled=True,enter=Mock(),attached=Mock(),lock=threading.RLock(),rows=defaultdict(dict),diagnostic_check=lambda _:False)
                runner=types.SimpleNamespace(compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},command=Mock(side_effect=["a"*64,"started","compiler succeeded"]),job_context=types.SimpleNamespace(),resource_progress=Mock())
                observed={"container_id":"a"*64,"memory_max":cap if scenario!="unenforced"else None,"swap_max":0,"oom_events":0,"oom_kills":0,"peak_memory":1024}
                runner.resource_request=Mock(side_effect=[{"container_id":"a"*64,"state":"created","phase":"compile_test"},{"sealed":True},observed,{**observed,"oom_events":1 if scenario=="oom"else 0,"oom_kills":1 if scenario=="oom"else 0}])
                worker=executor.Executor(runner,resources,{"instance":"development","service_uid":1000,"service_gid":1000});worker.finish_phase=Mock();job={"job_id":str(uuid.uuid4()),"compiler_memory_cap":cap}
                args=(job,"compile_test","engine",Path(temporary),Path(temporary)/"output",["cargo","check"],"engine:rust1.90:check",10)
                if scenario=="success":self.assertEqual(worker.phase(*args),"compiler succeeded")
                elif scenario=="oom":
                    with self.assertRaisesRegex(RuntimeError,"OOM"):worker.phase(*args)
                    self.assertFalse(worker.finish_phase.call_args.args[2]);self.assertFalse(worker.finish_phase.call_args.args[3]);self.assertEqual(job["compiler_cap_outcomes"][0]["outcome"],"oom")
                else:
                    with self.assertRaisesRegex(ValueError,"kernel"):worker.phase(*args)
                    self.assertEqual(runner.command.call_count,2)
                create=runner.command.call_args_list[0].args[0];self.assertEqual(create[create.index("--memory")+1],str(cap));self.assertEqual(create[create.index("--memory-swap")+1],str(cap));self.assertEqual(resources.enter.call_args.kwargs["hard_cap"],cap)
    def test_typed_cap_rejects_other_values_and_is_compiler_only(self):
        self.assertEqual(executor.compiler_cap(4026531840),4026531840)
        for value in (True,"4026531840",1024,4026531841):
            with self.assertRaises(ValueError):executor.compiler_cap(value)
    def test_check_and_test_compile_recipes_have_separate_runtime_profiles(self):
        import types,uuid
        import test_admin_build as fixtures
        from unittest.mock import Mock
        with tempfile.TemporaryDirectory()as temporary:
            runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in ("execution_entries","execution_application_blob","execution_source_digest")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
            worker=executor.Executor(runner,None,{"state_root":temporary});worker.phase=Mock(return_value="checked");worker.dependencies=Mock(return_value="offline ready\n")
            blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}"})
            extract=lambda path,data:fixtures.host.release.extract(path,data,fixtures.host.context_digest)
            # A filtered test check (an unfiltered one is evidence_test, tests/test_evidence_checks.py).
            job={"job_id":str(uuid.uuid4()),"test_filter":"x"};worker.check(job,blob,"test",60,extract)
            self.assertEqual([(call.args[1],call.args[6])for call in worker.phase.call_args_list],[("compile_test","engine:rust1.90:compile_test"),("test","engine:rust1.90:test")])
            worker.phase.reset_mock();check_job={"job_id":str(uuid.uuid4())};worker.check(check_job,blob,"check",60,extract)
            self.assertEqual(worker.phase.call_args_list[-1].args[6],"engine:rust1.90:check")
            self.assertNotEqual(job["verification_key"],check_job["verification_key"])
    def test_job_view_exposes_bounded_waiting_cause_and_deadline(self):
        import test_admin_build as fixtures
        from unittest.mock import Mock
        broker=object.__new__(fixtures.host.Broker);broker.runner=types.SimpleNamespace(secrets=[]);broker._queue_preflight=Mock(return_value=None);broker.jobs={};broker.active=None;broker.active_ui=None
        job={"job_id":"fixture","status":"running","resource_waiting":{"phase":"test","reason":"headroom","deadline_at":1234,"estimate_bytes":1024}}
        self.assertEqual(broker._view(job)["resource_waiting"],job["resource_waiting"])
    # Permit hot replacement only when both current consumers attest live execution.
    def test_actual_execution_mode_gates_hot_engine_replacement(self):
        import test_admin_build as fixtures
        from unittest.mock import Mock
        runner=fixtures.host.Runner();runner.current_asset_id=Mock(return_value="publication");runner.boot_adoption=Mock(return_value=None)
        for mode in ("live","linked",None,"unknown"):
            receipt={r:{"revision":"publication","mode":mode}for r in ("api","loop")};runner.command=Mock(return_value=json.dumps(receipt))
            self.assertEqual(runner.engine_hot_swappable(),mode=="live")
        runner.command=Mock(return_value=json.dumps({r:{"revision":"stale","mode":"live"}for r in ("api","loop")}));self.assertFalse(runner.engine_hot_swappable())
        runner.command=Mock(return_value=json.dumps({r:{"revision":"publication","mode":"linked"}for r in ("api","loop")}))
        self.assertEqual(runner.engine_execution_modes("publication"),{"api":"linked","loop":"linked"})
    def test_catalog_records_withdrawal_and_reinstall_clears_it(self):
        import uuid
        with tempfile.TemporaryDirectory()as temporary:
            assets=Path(temporary);prior=assets/"releases/prior";folder=prior/engine.ROOT;folder.mkdir(parents=True);(folder/"catalog.json").write_text(json.dumps({"schema_version":1,"revision":str(uuid.uuid4()),"components":[{"id":"context-assembly","descriptor_sha256":"a"*64,"artifact_sha256":"b"*64}],"withdrawn":[]}));(assets/"current").symlink_to(prior)
            removed=assets/"releases/removed";value=engine.seal_catalog(removed,str(uuid.uuid4()),assets)
            self.assertEqual(value["components"],[]);self.assertEqual(value["withdrawn"],["context-assembly"])
            (assets/"current").unlink();(assets/"current").symlink_to(removed)
            installed=assets/"releases/installed";folder=installed/engine.ROOT/engine.ID;folder.mkdir(parents=True);declaration=self.descriptor();binary=folder/"artifact"/engine.BINARY;binary.parent.mkdir();binary.write_bytes(b"fixture");declaration["artifact_sha256"]=hashlib.sha256(binary.read_bytes()).hexdigest();(folder/"component.json").write_text(json.dumps(declaration))
            value=engine.seal_catalog(installed,str(uuid.uuid4()),assets);self.assertEqual(value["withdrawn"],[]);self.assertEqual(value["components"][0]["descriptor_sha256"],hashlib.sha256((folder/"component.json").read_bytes()).hexdigest())
    def test_cargo_cache_reuse_requires_manifests_recipe_and_integrity(self):
        with tempfile.TemporaryDirectory()as temporary:
            assets=Path(temporary)/"assets";state=Path(temporary)/"state";key="a"*64;prior=state/"engine-component-builds"/key;receipt=assets/"artifacts"/key/"engine-receipt.json";receipt.parent.mkdir(parents=True)
            for name in ("cargo","target"):(prior/name).mkdir(parents=True);(prior/name/"fixture").write_bytes(name.encode())
            inputs={"Cargo.toml#component":"b"*64,"Cargo.lock#component":"c"*64,"crates/context-service/Cargo.toml":"9"*64,"crates/context-service/src/main.rs":"d"*64};hashes={name:executor.Executor.artifact_hashes(prior/name)for name in ("cargo","target")};receipt.write_text(json.dumps({"input_key":key,"recipe":"fixture-recipe","reuse_inputs":inputs,"cargo_cache_hashes":hashes}))
            fresh=state/"engine-component-builds/new";fresh.mkdir();changed={**inputs,"crates/context-service/src/main.rs":"e"*64}
            self.assertEqual(engine.seed_cache(fresh,assets,state,changed,"fixture-recipe",executor),key)
            self.assertIsNone(engine.seed_cache(state/"different",assets,state,{**changed,"Cargo.lock#component":"f"*64},"fixture-recipe",executor))
            self.assertIsNone(engine.seed_cache(state/"crate",assets,state,{**changed,"crates/context-service/Cargo.toml":"8"*64},"fixture-recipe",executor))
            (prior/"target/fixture").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError,"changed"):engine.seed_cache(state/"other",assets,state,changed,"fixture-recipe",executor)
    def test_precise_reuse_needs_unchanged_compiled_inputs_and_only_unread_rust_changes(self):
        with tempfile.TemporaryDirectory()as temporary:
            assets=Path(temporary)/"assets";folder=assets/"artifacts"/("a"*64);folder.mkdir(parents=True)
            binary=folder/engine.BINARY;binary.write_bytes(b"service");digest=hashlib.sha256(b"service").hexdigest()
            keyed={"Cargo.toml#component":"b"*64,"Cargo.lock#component":"c"*64,"crates/context-service/Cargo.toml":"9"*64,
                   "crates/context-service/src/main.rs":"d"*64,"crates/context-service/host/api.rs":"e"*64,"crates/context-service/tests/fixture.json":"f"*64}
            inputs={**{k:v for k,v in keyed.items()if "#"not in k},"Cargo.toml":"1"*64,"Cargo.lock":"2"*64}
            compiled={"crates/context-service/src/main.rs":"d"*64,"crates/context-service/Cargo.toml":"9"*64}
            (folder/"engine-receipt.json").write_text(json.dumps({"input_key":"a"*64,"recipe":"fixture-recipe","compiled_inputs":compiled,"inputs":inputs,"reuse_inputs":keyed,"artifact_sha256":digest}))
            def reuse(new_keyed=None,new_inputs=None,recipe="fixture-recipe"):
                return engine.precise_previous(assets,recipe,new_keyed or keyed,new_inputs or inputs)
            # Only a Rust file the compiler never read changed (a root-compiled host/ file), one was added, the raw lock moved.
            found=reuse(new_inputs={**inputs,"crates/context-service/host/api.rs":"7"*64,"crates/context-service/host/new.rs":"6"*64,"Cargo.lock":"3"*64})
            self.assertIsNotNone(found);self.assertEqual(found[0]["input_key"],"a"*64);self.assertEqual(found[1],binary)
            # A file the compiler read changed, or one was removed.
            self.assertIsNone(reuse(new_inputs={**inputs,"crates/context-service/src/main.rs":"0"*64}))
            self.assertIsNone(reuse(new_inputs={k:v for k,v in inputs.items()if k!="crates/context-service/src/main.rs"}))
            # A non-Rust file nobody compiled (a test may read it at run time) changed or was added.
            self.assertIsNone(reuse(new_inputs={**inputs,"crates/context-service/tests/fixture.json":"0"*64}))
            self.assertIsNone(reuse(new_inputs={**inputs,"crates/context-service/tests/other.json":"0"*64}))
            # Component manifests (lock closure, crate manifest) or the recipe differ.
            self.assertIsNone(reuse(new_keyed={**keyed,"Cargo.lock#component":"0"*64}))
            self.assertIsNone(reuse(new_keyed={**keyed,"crates/context-service/Cargo.toml":"0"*64}))
            self.assertIsNone(reuse(recipe="other-recipe"))
            # A tampered earlier executable is never reused.
            binary.write_bytes(b"tampered");self.assertIsNone(reuse())
    def test_a_settings_change_tests_only_the_crate_that_names_it_and_keeps_the_program(self):
        """#735: a one-number settings change ran all crates' tests and a release build, past the 600 s limit."""
        import contextlib
        identity="model-discovery";binary=engine.REGISTRY[identity]["binary"]
        with tempfile.TemporaryDirectory()as temporary:
            top=Path(temporary);app=top/"task/v3";assets=top/"assets";state=top/"state"
            declaration=top/"task"/engine.ROOT/identity/"component.json";declaration.parent.mkdir(parents=True,exist_ok=True)
            declaration.write_text(json.dumps({**self.descriptor(),"id":identity,"group":"module","interface_version":1,"implementation_version":"0.1.0","operation":"models.discovery","build":{**self.descriptor()["build"],"package":binary,"source_inputs":engine.REGISTRY[identity]["inputs"]},"executable":"artifact/"+binary}))
            files={"Cargo.toml":"[workspace]\n","Cargo.lock":"version=4\n",
                "crates/models-service/Cargo.toml":'[package]\nname="%s"\nversion="0.1.0"\n[dependencies]\nstore={path="../store"}\n'%binary,
                "crates/models-service/src/main.rs":'const A: &str = include_str!("../../../config/alerts.json");\nfn main() {}\n',
                "crates/store/Cargo.toml":'[package]\nname="store"\nversion="0.1.0"\n',
                "crates/store/src/lib.rs":'fn a() {}\n#[cfg(test)]\nmod tests {\n  const S: &str = include_str!("../../../config/store.json");\n}\n',
                "config/alerts.json":"1","config/store.json":"1"}
            for name,text in files.items():(app/name).parent.mkdir(parents=True,exist_ok=True);(app/name).write_text(text)
            ran=[];fail=[False]
            def phase(active,name,kind,source,cache,argv,recipe,timeout,network=False):
                if name=="engine_metadata":
                    (cache/"component-metadata.json").write_text(json.dumps({"packages":[{"name":n,"manifest_path":"/build/crates/"+d+"/Cargo.toml"}for n,d in((binary,"models-service"),("store","store"))]}));return""
                ran.append([argv[1],*(argv[n+1]for n,part in enumerate(argv)if part=="-p")])
                if fail[0]:raise RuntimeError("a settings test failed")
                deps=cache/"target"/("release"if argv[1]=="build"else"debug")/"deps";deps.mkdir(parents=True,exist_ok=True)
                read=[n for n in files if n.endswith(".rs")or n=="config/alerts.json"or argv[1]=="test"and n.startswith("config/")]
                (deps/"x.d").write_text("/output/x: "+" ".join("/build/"+n for n in read)+"\n")
                if argv[1]=="build":(cache/"target/release"/binary).write_text("program "+(source/"config/alerts.json").read_text())
                return""
            runner=types.SimpleNamespace(job_context=types.SimpleNamespace(job={"job_id":"j"}),plugin_build_lock=lambda key:contextlib.nullcontext(),
                executor=types.SimpleNamespace(compiler_recipe=lambda:"r",dependencies=lambda *a,**k:None,phase=phase))
            store=types.SimpleNamespace(Scheduler=types.SimpleNamespace(write_record=lambda path,value:path.write_text(json.dumps(value))))
            def build():ran.clear();return engine.build_one(runner,"j",top/"task",state,assets,executor,store,identity)[0]
            full=[["test","store",binary],["build",binary]]
            first=build();self.assertEqual(full,ran)
            (app/"config/store.json").write_text("2");fail[0]=True
            with self.assertRaisesRegex(RuntimeError,"settings test failed"):build()
            fail[0]=False;second=build()
            self.assertEqual([["test","store"]],ran);self.assertEqual(first["artifact_sha256"],second["artifact_sha256"]);self.assertNotEqual(first["build_key"],second["build_key"])
            receipt=json.loads((assets/"artifacts"/second["build_key"]/"engine-receipt.json").read_text())
            self.assertEqual(("settings_only",["store"]),(receipt["reuse_rule"],receipt["tested_packages"]))
            (app/"config/store.json").write_text("3");build();self.assertEqual([["test","store"]],ran)  # from a receipt of that kind too
            (app/"config/alerts.json").write_text("2");self.assertNotEqual(first["artifact_sha256"],build()["artifact_sha256"]);self.assertEqual(full,ran)
            # Beside a Rust change, or named outside a test module: everything.
            (app/"config/store.json").write_text("4");(app/"crates/store/src/lib.rs").write_text(files["crates/store/src/lib.rs"]+"fn b() {}\n");build();self.assertEqual(full,ran)
            self.assertIsNone(engine.settings_crates(app,["crates/models-service/src/main.rs"],{"config/alerts.json"}))
            # Read through a joined path: a test's crate alone, shipped code's crate with every crate that uses it.
            inputs=["crates/models-service/Cargo.toml","crates/models-service/src/main.rs","crates/store/Cargo.toml","crates/store/src/lib.rs"]
            shipped='fn a() { b(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config").join("limits.json")) }\n'
            for text,expected in((shipped,["crates/models-service","crates/store"]),("#[cfg(test)]\nmod tests {\n    "+shipped+"}\n",["crates/store"]),
                    ("#[cfg(test)]\nmod tests {\n}\n"+shipped,["crates/models-service","crates/store"]),("// limits.json\n",None)):
                (app/"crates/store/src/lib.rs").write_text(text);self.assertEqual(expected,engine.settings_crates(app,inputs,{"config/limits.json"}),text)
            (app/"crates/store/src/lib.rs").write_text(files["crates/store/src/lib.rs"]+"fn b() {}\n")
            # A receipt from before the list existed.
            for path in(assets/"artifacts").glob("*/engine-receipt.json"):
                value=json.loads(path.read_text());value.pop("release_inputs",None);path.write_text(json.dumps(value))
            (app/"config/store.json").write_text("5");build();self.assertEqual(full,ran)
    def test_descriptor_rejects_unsupported_operation_and_recipe(self):
        with tempfile.TemporaryDirectory()as temporary:
            path=Path(temporary)/"component.json";value=self.descriptor();path.write_text(json.dumps(value));self.assertEqual(engine.descriptor(path),value)
            value["operation"]="arbitrary.execute";path.write_text(json.dumps(value))
            with self.assertRaisesRegex(ValueError,"contract"):engine.descriptor(path)
    def test_local_dependency_closure_includes_contract_changes(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);(root/"Cargo.toml").write_text('[workspace]\n');(root/"Cargo.lock").write_text('version=4\n')
            for crate,dependency in [("context-service","../context-assembly"),("context-assembly","../context-contracts"),("context-contracts",None)]:
                folder=root/"crates"/crate;folder.mkdir(parents=True);(folder/"src").mkdir();(folder/"src/lib.rs").write_text('pub fn fixture() {}\n')
                (folder/"Cargo.toml").write_text('[package]\nname="'+crate+'"\nversion="0.1.0"\n'+('[dependencies]\nfixture={path="'+dependency+'"}\n'if dependency else''))
            before=engine.closure(root);contract=root/"crates/context-contracts/src/lib.rs";contract.write_text('pub fn changed() {}\n')
            self.assertNotEqual(before,engine.closure(root));self.assertIn('crates/context-contracts/src/lib.rs',before)
            contract.unlink();contract.symlink_to('/etc/passwd')
            with self.assertRaisesRegex(ValueError,"symlink"):engine.closure(root)
    def test_closure_adds_embedded_config_files_only(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);(root/"Cargo.toml").write_text('[workspace]\n');(root/"Cargo.lock").write_text('version=4\n')
            folder=root/"crates/context-service";(folder/"src").mkdir(parents=True)
            (folder/"Cargo.toml").write_text('[package]\nname="context-service"\nversion="0.1.0"\n')
            (root/"config/chat").mkdir(parents=True);(root/"config/chat/texts.json").write_text('{}');(root/"config/chat/live.json").write_text('{}')
            (folder/"src/lib.rs").write_text('const T: &str = include_str!("../../../config/chat/texts.json");\n')
            inputs=engine.closure(root)
            self.assertIn("config/chat/texts.json",inputs);self.assertNotIn("config/chat/live.json",inputs)
            (root/"config/chat/live.json").write_text('{"edited":1}');self.assertEqual(inputs,engine.closure(root))
    def test_sealed_binary_is_generation_local_and_tampering_rejected(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);generation=root/"releases/one";folder=generation/engine.ROOT/engine.ID;folder.mkdir(parents=True);(folder/"component.json").write_text(json.dumps(self.descriptor()))
            artifact=root/"artifacts/key";artifact.mkdir(parents=True);binary=artifact/engine.BINARY;binary.write_bytes(b'fixture artifact');sha=hashlib.sha256(binary.read_bytes()).hexdigest();output={"package":engine.ID,"build_key":"key","artifact_sha256":sha}
            engine.seal(generation,[output],root);engine.seal(generation,[output],root)
            self.assertEqual((folder/'artifact'/engine.BINARY).read_bytes(),b'fixture artifact');self.assertEqual(json.loads((folder/'component.json').read_bytes())["artifact_sha256"],sha)
            binary.write_bytes(b'tampered')
            with self.assertRaisesRegex(ValueError,"changed"):engine.seal(generation,[output],root)
    # Accept identical staging retries and reject a changed source behind the same generation.
    def test_staged_generation_retries_preserve_source_and_sealed_artifact(self):
        import uuid
        spec=importlib.util.spec_from_file_location("engine_release",ROOT/"build-service/release.py")
        release=importlib.util.module_from_spec(spec);spec.loader.exec_module(release)
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);job=str(uuid.uuid4());manifest=engine.ROOT+engine.ID+"/component.json"
            files={"v3/web/index.html":(0o644,b"fixture"),manifest:(0o644,json.dumps(self.descriptor()).encode())};blob=release.archive(files,lambda _:None)
            generation=release.stage_assets(root,job,blob,lambda _:None);artifact=root/"artifacts/key";artifact.mkdir(parents=True);binary=artifact/engine.BINARY;binary.write_bytes(b"fixture")
            output={"package":engine.ID,"build_key":"key","artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest()};engine.seal(generation,[output],root)
            self.assertEqual(release.stage_assets(root,job,blob,lambda _:None),generation)
            changed=dict(files);value=self.descriptor();value["implementation_version"]="0.2.1";changed[manifest]=(0o644,json.dumps(value).encode())
            with self.assertRaisesRegex(ValueError,"changed"):release.stage_assets(root,job,release.archive(changed,lambda _:None),lambda _:None)
    def test_metadata_artifact_preserves_large_json_and_rejects_links(self):
        with tempfile.TemporaryDirectory()as temporary:
            path=Path(temporary)/"metadata.json";value={"fixture":"x"*(1024*1024+1)};path.write_text(json.dumps(value))
            self.assertEqual(executor.Executor.metadata_receipt(path),value)
            path.unlink();path.symlink_to("/etc/passwd")
            with self.assertRaisesRegex(ValueError,"identity"):executor.Executor.metadata_receipt(path)
    def test_core_depinfo_ignores_service_only_implementation(self):
        with tempfile.TemporaryDirectory()as temporary:
            target=Path(temporary);deps=target/"release/deps";deps.mkdir(parents=True)
            (deps/"webagent_v3-aa.d").write_text('target: src/main.rs\n');(deps/"contracts-aa.d").write_text('target: crates/context-contracts/src/lib.rs\n');(deps/"service-aa.d").write_text('target: crates/context-service/src/main.rs\n')
            def package(identity,name):return {"id":identity,"name":name,"source":None,"targets":[{"name":name,"kind":["bin"]}]}
            metadata={"packages":[package('root','webagent-v3'),package('contracts','contracts'),package('service','service')],"resolve":{"nodes":[{"id":"root","deps":[{"pkg":"contracts","dep_kinds":[{"kind":None}]}]},{"id":"contracts","deps":[]},{"id":"service","deps":[]}]}}
            actual=executor.Executor.core_dependencies(metadata,target)
            self.assertEqual(actual,{'src/main.rs','crates/context-contracts/src/lib.rs'})
    def test_only_rust_test_phases_receive_stack_headroom(self):
        self.assertEqual(executor.TEST_STACK_BYTES,32*1024*1024)
        self.assertEqual(executor.Executor.test_stack_env("test"),["-e","RUST_MIN_STACK=33554432"])
        for phase in ("compile_test","compile_linked","compile_release","linked_smoke","live_smoke","dependency","engine_metadata"):
            self.assertEqual(executor.Executor.test_stack_env(phase),[])
    def test_only_the_live_release_compile_yields_cpu_to_the_overlapping_suite(self):
        worker=executor.Executor(None,None,{})
        self.assertEqual(worker.cpu_weight_args("compile_release"),["--cpu-shares","2"])
        for phase in ("test","compile_test","compile_linked","linked_smoke","live_smoke","dependency"):
            self.assertEqual(worker.cpu_weight_args(phase),[])
        # The scheduler config tunes it, like the build jobs and test threads.
        tuned=executor.Executor(None,None,{"scheduler":{"release_cpu_shares":4,"test_threads":6}})
        self.assertEqual(tuned.cpu_weight_args("compile_release"),["--cpu-shares","4"])
        self.assertEqual(tuned.tuning("test_threads",8),6);self.assertEqual(worker.tuning("test_threads",8),8)
        source=(ROOT/"build-service/executor.py").read_text()
        self.assertIn('*self.test_stack_env(phase),*self.test_tmpfs_args(phase),*self.cpu_weight_args(phase,job),*self.oom_args(job),image,"sleep","infinity"]',source)
        # If the build slice reaches its MemoryMax, the kernel kills a check container before a release compile.
        self.assertEqual(["--oom-score-adj","800"],executor.Executor.oom_args({"operation":"check"}))
        self.assertEqual([],executor.Executor.oom_args({"operation":"build_deploy"}))
        self.assertEqual([],executor.Executor.oom_args(None))
    def test_release_priority_shares(self):
        worker=executor.Executor(None,None,{})
        worker.release_priority=lambda:{"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20}
        # The release compile yields to its own suite only while that suite runs on this server.
        self.assertEqual(worker.cpu_weight_args("compile_release",{"sidekick":{"decision":"started"}}),[])
        self.assertEqual(worker.cpu_weight_args("compile_release",{"sidekick":{"decision":"declined"}}),["--cpu-shares","2"])
        self.assertEqual(worker.cpu_weight_args("compile_release",{}),["--cpu-shares","2"])
        self.assertEqual(worker.cpu_weight_args("compile_test",{"operation":"check"}),["--cpu-shares","128"])
        self.assertEqual(worker.cpu_weight_args("test",{"operation":"build_deploy"}),[])
        self.assertEqual(worker.cpu_weight_args("ui_test",{"operation":"ui_deploy"}),[])   # other releases: normal shares
        self.assertEqual(worker.cpu_weight_args("test",{"operation":"check","check_task":"test_group"}),["--cpu-shares","2"])
        worker.release_priority=lambda:{"weight":1,"other_release_weight":1,"check_shares":1024,"check_floor_millis":100,"preempt_checks":False,"compiler_margin_percent":0}
        self.assertEqual(worker.cpu_weight_args("compile_test",{"operation":"check"}),[])
        worker.release_priority=lambda:(_ for _ in ()).throw(ValueError("Configuration raced an edit"))
        self.assertEqual(worker.cpu_weight_args("compile_test",{"operation":"check"}),[])
        self.assertEqual(worker.cpu_weight_args("compile_release",{"sidekick":{"decision":"started"}}),["--cpu-shares","2"])
    def test_phase_containers_get_the_configured_task_cap(self):
        """256 tasks failed the suite with os error 11 (jobs 0845a771, 3c8f129d, 97485a46); the cap is a setting now."""
        self.assertEqual(executor.Executor(None,None,{}).pids_limit_args(),["--pids-limit","1024"])
        self.assertEqual(executor.Executor(None,None,{"scheduler":{"phase_pids_limit":4096}}).pids_limit_args(),["--pids-limit","4096"])
        defaults=json.loads((ROOT/"build-service/scheduler-defaults.json").read_text())
        self.assertEqual(defaults["phase_pids_limit"],1024)
        source=(ROOT/"build-service/executor.py").read_text()
        self.assertIn('"no-new-privileges",*self.pids_limit_args(),"--user"',source)
        self.assertNotIn('"--pids-limit","256","--user",str(self.config',source)
    def test_only_rust_test_phases_may_hold_more_files_open(self):
        self.assertEqual(["--ulimit","nofile=4096:4096"],executor.Executor.open_files_args("test"))
        for phase in ("compile_test","compile_linked","compile_release","linked_smoke","live_smoke","dependency","plugin_test"):
            self.assertEqual([],executor.Executor.open_files_args(phase))
        self.assertIn('*self.open_files_args(phase),"--security-opt"',(ROOT/"build-service/executor.py").read_text())
    def test_only_rust_test_phases_keep_tmp_in_ram_with_exec(self):
        for phase in ("test","plugin_compile"):  # plugin_compile runs an engine component's own tests
            self.assertEqual(executor.Executor.test_tmpfs_args(phase),["--tmpfs","/tmp:rw,exec,nosuid,nodev,size=2g,mode=1777"])
        for phase in ("compile_test","compile_linked","compile_release","linked_smoke","live_smoke","dependency"):
            self.assertEqual(executor.Executor.test_tmpfs_args(phase),[])
    def test_suite_gate_runs_parallel_and_single_tests_stay_serial(self):
        self.assertEqual(executor.TEST_THREADS,8)
        source=(ROOT/"build-service/executor.py").read_text()
        engine=source[source.index("    def engine(self,job,blob,extract,digest,defer_tests=False):"):]
        replay=source[source.index("    def replay_here("):source.index("    def suite_test_failure(")]
        self.assertIn('"--test-threads="+str(self.tuning(\"test_threads\",TEST_THREADS))',replay)
        self.assertIn("self.replay_here(",engine)
        self.assertEqual(engine.count('"--test-threads=1"'),0)
        # focused single-test sites outside engine() keep one thread: a named
        # test cannot use parallelism, and those recipes predate the gate change.
        focused=source[:source.index("    def engine(self,job,blob,extract,digest,defer_tests=False):")]
        self.assertGreaterEqual(focused.count('"--test-threads=1"'),3)
    def test_suite_totals_sums_and_detects_empty_runs(self):
        output="\n".join(["test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured",
                          "test result: FAILED. 2 passed; 3 failed; 1 ignored; 0 measured"])
        self.assertEqual(executor.Executor.suite_totals(output),[7,3,1])
        self.assertEqual(executor.Executor.suite_totals(""),[0,0,0])
        self.assertEqual(executor.Executor.suite_totals("no results here"),[0,0,0])
ROOT_TEST="tests/webagent_v3-0123456789abcdef"
ROOT_MANIFEST={"tests":[{"file":ROOT_TEST,"target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"]}]}
class EngineRebaseAttestationOrderTests(unittest.TestCase):
    """The deferred publication rebase is re-proved before each optimized compile, not after the suite."""
    def test_attestation_precedes_compile_test_and_compile_release(self):
        self.run_engine(hook=True)
    def test_sources_without_smoke_hook_build_the_debug_app_once(self):
        self.run_engine(hook=False)
    def test_a_declared_dev_boundary_feature_joins_the_dev_live_compile(self):
        self.run_engine(hook=True,boundaries=True)
    def run_engine(self,hook,boundaries=False):
        import test_admin_build as fixtures
        import uuid
        from unittest.mock import Mock,patch
        timeline=[];attested=[];calls=[]
        runner=types.SimpleNamespace(execution_application_blob=fixtures.host.Runner.execution_application_blob,execution_entries=fixtures.host.Runner.execution_entries,
            execution_source_digest=lambda root:"source-digest",compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},
            resource_progress=lambda job:None,core_compile_inputs=lambda:{"v3/src/main.rs"},
            attest_release_base=lambda job,blob:attested.append(blob)or timeline.append("attest"))
        with tempfile.TemporaryDirectory()as temporary:
            worker=executor.Executor(runner,None,{"state_root":temporary});job={"job_id":str(uuid.uuid4())}
            created=(Path(temporary)/"execution"/job["job_id"]/"output/cargo/registry");created.mkdir(parents=True)
            def phase(job,name,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None):
                # The dev core-features check is a compile_test phase of its own recipe, beside the suite.
                name="core_check"if profile==executor.CORE_CHECK_RECIPE else name
                timeline.append(name)
                calls.append((name,argv))
                if name=="compile_test":
                    (output/"artifacts/tests").mkdir(parents=True,exist_ok=True);(output/"artifacts"/ROOT_TEST).write_bytes(b"linked test binary")
                if name=="linked_smoke"and argv[0]=="cargo":
                    (output/"target/debug").mkdir(parents=True,exist_ok=True);(output/"target/debug/webagent-v3").write_bytes(b"debug linked binary")
                if name=="linked_smoke"and argv[0]=="sh"and(hook or"--context-smoke"in argv[-1]):(output/"stable/linked-smoke-result.json").write_text("{}")
                if name=="compile_release":
                    (output/"artifacts").mkdir(exist_ok=True);(output/"artifacts/webagent-v3").write_bytes(b"live")
                if name=="engine_metadata":
                    compiler=output/"compiler";compiler.mkdir(exist_ok=True);(compiler/"mold").write_bytes(b"mold")
                    for mode in ("linked","live"):(output/(mode+"-comment.txt")).write_bytes(b"mold 1.10.1")
                # P4's count guard parses the suite phase output like a real run.
                return "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n"
            worker.phase=phase
            worker.validate_compiler_recipe=Mock(return_value=False);worker.cached_engine=Mock(return_value=None)
            worker.seed_cargo_cache=Mock(return_value=False);worker.dependencies=Mock(return_value="offline ready\n")
            worker.retain_test_manifest=Mock(return_value=ROOT_MANIFEST);worker.focused_tests=Mock(return_value="")
            worker.linked_dependencies=Mock(return_value={});worker.linked_smoke=Mock(return_value={"mode":"linked"});worker.live_smoke=Mock(return_value={"mode":"live"})
            worker.smoke_artifact=Mock(return_value={});worker.metadata_receipt=Mock(return_value={"packages":[],"resolve":{"nodes":[]}})
            worker.core_dependencies=Mock(return_value={"src/main.rs"});worker.compiler_dependencies=Mock(return_value={"src/main.rs"})
            worker.collect_runtime_artifacts=Mock();worker.context_component_recipe=Mock(return_value="recipe");worker.artifact_hashes=Mock(return_value={})
            worker.retain_engine=Mock();worker.test_proof=Mock(return_value="proof")
            blob=fixtures.context(extra={"v3/src/main.rs":"fn main(){}",**({"v3/Cargo.toml":'[package]\nname="webagent-v3"\n[features]\ndefault=["dev-boundaries"]\ndev-boundaries=[]\n'}if boundaries else{})})
            with patch.object(executor,"MOLD_SHA256",hashlib.sha256(b"mold").hexdigest()):
                def extract(root,data):
                    root.mkdir(parents=True,exist_ok=True)
                    if boundaries:
                        (root/"v3").mkdir(exist_ok=True)
                        (root/"v3/Cargo.toml").write_text('[package]\nname="webagent-v3"\n[features]\ndefault=["dev-boundaries"]\ndev-boundaries=[]\n')
                worker.engine(job,blob,extract,lambda data:"d"*64)
            self.assertEqual(timeline.count("attest"),3)
            self.assertIs(attested[0],blob)
            # The release base is re-proved before the deployable compile, which runs beside the suite.
            order=[name for name in timeline if name in("attest","compile_test","test","compile_release")]
            self.assertEqual(order[:4],["attest","attest","compile_test","attest"]);self.assertEqual(sorted(order[4:]),["compile_release","test"])
            self.assertNotIn("compile_linked",timeline)
            self.assertEqual(job["linked_stable"]["compiled_inputs"],{"v3/src/main.rs":hashlib.sha256(b"fn main(){}").hexdigest()})
            self.assertEqual((job["optimized_mode_equivalence"]["status"],job["optimized_mode_equivalence"]["linked_profile"]),("passed","debug"))
            # compile_test never builds the root app binary; only hookless sources fall back to it.
            compile_test=[argv for name,argv in calls if name=="compile_test"][0][-1]
            release=[argv for name,argv in calls if name=="compile_release"][0][-1]
            builds=[line for line in compile_test.splitlines()if line.startswith("cargo build")]
            self.assertEqual(len(builds),1);self.assertIn("--exclude webagent-v3",builds[0])
            # The Core tier's features are only type-checked (no binary), in a dev job beside the suite, not in compile_test.
            core=[argv for name,argv in calls if name=="core_check"]
            self.assertEqual(len(core),1);self.assertNotIn("cargo check",compile_test)
            self.assertIn("cargo check --locked --offline -p webagent-v3 --bin webagent-v3 --no-default-features --features linked-context,stable-abilities",core[0][-1].splitlines())
            self.assertLess(timeline.index("compile_test"),timeline.index("core_check"))
            # Both compiles write cargo --timings reports, named in the job; live_recipe() itself is unchanged.
            self.assertIn("cargo test --timings --workspace",compile_test);self.assertIn("cargo build --timings --workspace",release)
            self.assertNotIn("--timings",executor.Executor.live_recipe()[-1])
            self.assertEqual(set(job["cargo_timings"]["reports"]),{"compile_test","compile_release"})
            # A dev job builds the live release without the stable feature (the stable/ folder is not a flag).
            self.assertIn("--features webagent-v3/live-context"+(",webagent-v3/dev-boundaries"if boundaries else"")+"\n",release+"\n");self.assertNotIn("stable-abilities",release)
            # The core-features check never takes the dev boundary feature.
            self.assertNotIn("dev-boundaries",core[0][-1])
            # Dev jobs compile incrementally and keep the root's incremental state (no clean).
            self.assertIs(job["cargo_incremental"],True);self.assertNotIn("cargo clean",release)
            builds=[argv for name,argv in calls if name=="linked_smoke"and argv[0]=="cargo"]
            self.assertEqual(builds,[]if hook else[["cargo","build","--locked","--offline","-p","webagent-v3","--bin","webagent-v3"]])
            linked=b"linked test binary"if hook else b"debug linked binary"
            self.assertEqual(job["linker_proof"]["linked_sha256"],hashlib.sha256(linked).hexdigest())
            self.assertEqual(job["linker_proof"]["linked_binary"],"/output/artifacts/"+ROOT_TEST if hook else"/output/target/debug/webagent-v3")
class ComponentReuseKeyTests(unittest.TestCase):
    """Root manifest/lock edits outside a component's reach keep its key; reachable ones change it."""
    MANIFEST="""[package]
name = "webagent-v3"
[dependencies]
serde = "1"
[[bin]]
name = "webagent-v3"
path = "src/main.rs"
[workspace]
members = ["crates/svc", "crates/lib"]
[workspace.dependencies]
serde = "1"
[profile.release]
opt-level = 3
"""
    LOCK="""version = 4
[[package]]
name = "svc"
version = "0.1.0"
dependencies = ["lib", "serde"]
[[package]]
name = "lib"
version = "0.1.0"
[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aa"
[[package]]
name = "unrelated"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bb"
"""
    def keyed(self,manifest=MANIFEST,lock=LOCK):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary)
            (root/"Cargo.toml").write_text(manifest);(root/"Cargo.lock").write_text(lock)
            for name in ("svc","lib"):
                (root/"crates"/name).mkdir(parents=True);(root/"crates"/name/"Cargo.toml").write_text('[package]\nname = "%s"\n'%name)
            inputs={n:hashlib.sha256((root/n).read_bytes()).hexdigest()for n in ("Cargo.toml","Cargo.lock","crates/svc/Cargo.toml","crates/lib/Cargo.toml")}
            return engine.reuse_inputs(root,inputs)
    def test_unreachable_edits_keep_the_key(self):
        base=self.keyed()
        self.assertNotIn("Cargo.toml",base);self.assertNotIn("Cargo.lock",base)
        for manifest in (self.MANIFEST+"\n[profile.release.package.webagent-v3]\nopt-level = 2\n",
                         self.MANIFEST+'\n[profile.stable]\ninherits = "release"\nlto = "thin"\n[profile.stable.package.svc]\nopt-level = 1\n',
                         self.MANIFEST.replace('serde = "1"\n[[bin]]','serde = "1"\ntokio = "1"\n[[bin]]'),
                         self.MANIFEST.replace('members = ["crates/svc", "crates/lib"]','members = ["crates/svc", "crates/lib", "crates/new"]')):
            self.assertEqual(self.keyed(manifest),base)
        self.assertEqual(self.keyed(lock=self.LOCK.replace('checksum = "bb"','checksum = "cc"')),base)
        # The 2026-10-26 case: a root-only override where no [profile.release] table existed.
        bare=self.MANIFEST.replace("[profile.release]\nopt-level = 3\n","")
        self.assertEqual(self.keyed(bare+"\n[profile.release.package.webagent-v3]\nopt-level = 2\n"),self.keyed(bare))
    def test_reachable_edits_change_the_key(self):
        base=self.keyed()
        for manifest in (self.MANIFEST.replace("opt-level = 3","opt-level = 2"),
                         self.MANIFEST.replace('[workspace.dependencies]\nserde = "1"','[workspace.dependencies]\nserde = "1.0.1"'),
                         self.MANIFEST+"\n[profile.release.package.svc]\nopt-level = 1\n",
                         self.MANIFEST+"\n[patch.crates-io]\nserde = { path = \"vendor/serde\" }\n"):
            self.assertNotEqual(self.keyed(manifest),base)
        self.assertNotEqual(self.keyed(lock=self.LOCK.replace('checksum = "aa"','checksum = "ab"')),base)
    def test_ambiguous_lock_reference_falls_back_to_the_whole_lock(self):
        lock=self.LOCK+'[[package]]\nname = "serde"\nversion = "2.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "dd"\n'
        value=self.keyed(lock=lock)
        self.assertEqual(value["Cargo.lock#component"],hashlib.sha256(lock.encode()).hexdigest())

class ActivePhaseTests(unittest.TestCase):
    def test_every_running_phase_is_listed_until_it_ends(self):
        runner=types.SimpleNamespace(job_context=types.SimpleNamespace(),resource_progress=lambda job:None)
        worker=executor.Executor(runner,None,{"state_root":"/nonexistent"});job={"job_id":"j","active_phases":[{"id":"other","phase":"test"}]}
        seen=[]
        def workload(job,phase,*args):
            seen.append([a["phase"]for a in job["active_phases"]])
            if phase=="compile_linked":raise RuntimeError("compile failed")
            return "ok"
        worker._phase_workload=workload
        worker.phase(job,"test","test",None,None,["cargo","test"],"engine:rust1.90:test")
        with self.assertRaises(RuntimeError):worker.phase(job,"compile_linked","engine",None,None,["cargo"],"engine:rust1.90:linked-release")
        self.assertEqual(seen,[["test","test"],["test","compile_linked"]])
        self.assertEqual(job["active_phases"],[{"id":"other","phase":"test"}])

class EngineSuiteOverlapTests(unittest.TestCase):
    """The full suite runs beside the linked compile, which reads a private verified source copy."""
    def run_engine(self,suite_error=None,linked_error=None,finish=False,core_error=None):
        import test_admin_build as fixtures
        import threading,uuid
        from unittest.mock import Mock,patch
        seen={};linked_started=threading.Event()
        runner=types.SimpleNamespace(execution_application_blob=fixtures.host.Runner.execution_application_blob,execution_entries=fixtures.host.Runner.execution_entries,
            execution_source_digest=lambda root:"source-digest",compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},
            resource_progress=lambda job:None,core_compile_inputs=lambda:{"v3/src/main.rs"},attest_release_base=lambda job,blob:None,
            job_context=types.SimpleNamespace(job=None,event=None))
        with tempfile.TemporaryDirectory()as temporary:
            worker=executor.Executor(runner,None,{"state_root":temporary});job={"job_id":str(uuid.uuid4())}
            root=Path(temporary)/"execution"/job["job_id"];(root/"output/cargo/registry").mkdir(parents=True)
            def phase(job,name,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None):
                if profile==executor.CORE_CHECK_RECIPE:
                    seen["core_thread"]=threading.current_thread().name;seen["core_overlapped"]=linked_started.wait(5)
                    if core_error:raise RuntimeError(core_error)
                if name=="test":
                    seen["suite_thread"]=threading.current_thread().name
                    seen["overlapped"]=linked_started.wait(5)
                    if suite_error:raise RuntimeError(suite_error)
                if name=="compile_release":
                    seen["linked_source"]=source;seen["copy_present"]=source.parent.is_dir();linked_started.set()
                    if linked_error:raise RuntimeError(linked_error)
                if name=="live_smoke"and not finish:raise RuntimeError("stop after overlap")
                if name=="engine_metadata"and finish:
                    (output/"linked-comment.txt").write_text("mold 1.10.1");(output/"live-comment.txt").write_text("mold 1.10.1")
                    (output/"compiler").mkdir(exist_ok=True);(output/"compiler/mold").write_bytes(b"mold")
                return "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n"
            worker.phase=phase
            worker.validate_compiler_recipe=Mock(return_value=False);worker.cached_engine=Mock(return_value=None)
            worker.seed_cargo_cache=Mock(return_value=False);worker.dependencies=Mock(return_value="offline ready\n");worker.dependency_snapshot=Mock(return_value="")
            worker.retain_test_manifest=Mock(return_value=ROOT_MANIFEST);worker.focused_tests=Mock(return_value="")
            worker.linked_dependencies=Mock(return_value={});worker.linked_smoke=Mock(return_value={"mode":"linked"})
            worker.smoke_artifact=Mock(return_value={});worker.metadata_receipt=Mock(return_value={"packages":[],"resolve":{"nodes":[]}})
            blob=fixtures.context(extra={"v3/src/main.rs":"fn main(){}"})
            seen["phases"]=[];kept=[]
            if finish:
                import hashlib
                def collect(application,output,artifacts,*args,**kwargs):(artifacts/"webagent-v3").write_bytes(b"live")
                worker.collect_runtime_artifacts=collect;worker.live_smoke=Mock(return_value={"mode":"live"});worker.context_component_recipe=Mock(return_value=False)
                worker.compiler_dependencies=Mock(return_value=["/build/src/main.rs"]);worker.core_dependencies=Mock(return_value=["/build/src/main.rs"])
                linked=root/"output"/worker.linked_test_binary(ROOT_MANIFEST).removeprefix("/output/");linked.parent.mkdir(parents=True,exist_ok=True);linked.write_bytes(b"linked")
                (root/"output/target/debug").mkdir(parents=True,exist_ok=True);(root/"output/target/debug/webagent-v3").write_bytes(b"linked")
                worker.retain_engine=lambda job,blob,dependencies,hashes,log:kept.append(log)
                finish_patch=patch.object(executor,"MOLD_SHA256",hashlib.sha256(b"mold").hexdigest());finish_patch.start();self.addCleanup(finish_patch.stop)
            with self.assertRaises(RuntimeError)as raised:
                worker.engine(job,blob,lambda root,data:(root/"v3").mkdir(parents=True,exist_ok=True),lambda data:"d"*64)
            seen["error"]=str(raised.exception);seen["copy_removed"]=not (root/"linked-source").exists();seen["root"]=root
            seen["kept"]=kept;seen["compile_kept"]=job.get("compile_kept");seen["verified"]=(root/"verified.json").exists()
        return seen
    def test_suite_overlaps_live_compile_from_private_copy(self):
        seen=self.run_engine()
        self.assertEqual(seen["error"],"stop after overlap")
        self.assertTrue(seen["overlapped"]);self.assertEqual(seen["suite_thread"],"phase-test")
        self.assertEqual(seen["linked_source"],seen["root"]/"linked-source/v3");self.assertTrue(seen["copy_present"]);self.assertTrue(seen["copy_removed"])
    def test_core_check_runs_beside_the_suite_and_its_failure_fails_the_release(self):
        seen=self.run_engine()
        self.assertEqual(seen["core_thread"],"core-check");self.assertTrue(seen["core_overlapped"])
        # Alone it fails the release before the finishing steps (and so before any deployment).
        seen=self.run_engine(core_error="core features failed",finish=True)
        self.assertEqual(seen["error"],"core features failed");self.assertEqual(seen["kept"],[]);self.assertFalse(seen["verified"])
        # A suite test failure is still what the job reports, and the compile is not kept for reuse.
        failed="test runtime_tests::b ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored"
        seen=self.run_engine(suite_error=failed,core_error="core features failed",finish=True)
        self.assertEqual(seen["error"],failed);self.assertEqual(seen["kept"],[])
        self.assertEqual(seen["compile_kept"],{"decision":"not_kept","reason":"Core features check did not pass"})
    def test_suite_failure_wins_and_linked_failure_still_fails(self):
        self.assertEqual(self.run_engine(suite_error="suite failed",linked_error="link failed")["error"],"suite failed")
        seen=self.run_engine(linked_error="link failed")
        self.assertEqual(seen["error"],"link failed");self.assertTrue(seen["copy_removed"])
    def test_a_compile_whose_tests_failed_is_kept_without_a_test_proof(self):
        failed="test runtime_tests::b ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored"
        # The finishing steps fail: the test failure is still what the job reports, and nothing is kept.
        seen=self.run_engine(suite_error=failed)
        self.assertEqual(seen["error"],failed);self.assertEqual(seen["kept"],[])
        self.assertEqual(seen["compile_kept"],{"decision":"not_kept","reason":"stop after overlap"})
        # They succeed: the compile is retained with no test log or proof (a later job replays every test), no
        # verified.json is written, and the job still fails with the test failure.
        seen=self.run_engine(suite_error=failed,finish=True)
        self.assertEqual(seen["error"],failed);self.assertEqual(seen["kept"],[None]);self.assertFalse(seen["verified"])
        self.assertEqual(seen["compile_kept"],{"decision":"kept_without_test_proof"})
        # Not a test result (setup error, timeout, disconnect): fails as before, nothing kept.
        seen=self.run_engine(suite_error="fixed command failed: no space left on device",finish=True)
        self.assertEqual(seen["kept"],[]);self.assertIsNone(seen["compile_kept"])
if __name__=='__main__':unittest.main()
