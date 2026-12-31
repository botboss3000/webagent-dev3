"""A full check=test is release-grade evidence: it tests the way a release does (test compile, lane suite at the release's
thread counts, the one re-run) and compiles the live and Core builds beside the suite (items B and F, 12-20)."""
import importlib.util,tempfile,threading,types,unittest,uuid
from pathlib import Path
from unittest.mock import Mock
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("evidence_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
PASSED="test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s\n"
SCRIPT={"argv":executor.Executor.suite_script([{"file":"tests/a-fedcba9876543210","directory":"/build/crates/a"},
        {"file":"tests/webagent_v3-0123456789abcdef","directory":"/build"}],[],"--test-threads=8"),"skipped":[],"run":[]}


class EvidenceTestTests(unittest.TestCase):
    def worker(self,fail=(),sidekick=False):
        runner=types.SimpleNamespace(execution_source_digest=lambda root:"d",job_context=threading.local(),resource_progress=lambda job:None)
        folder=tempfile.mkdtemp()
        worker=executor.Executor(runner,None,{"state_root":folder,"scheduler":{}})
        calls=[];pending=list(fail)
        def phase(job,name,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None,sidekick=None):
            calls.append((name,profile,argv))
            for item in list(pending):
                marker,error=item
                if marker==profile or(marker in("test","recheck")and name=="test"and(marker=="recheck")==("--exact"in" ".join(argv))):
                    if marker=="test":pending.remove(item)  # the full suite fails once; its remainder runs clean
                    raise error
            if name=="test"and"--exact"in" ".join(argv):return "test policy::tests::a ... ok\n"+PASSED
            return PASSED if name=="test"else"ok\n"
        worker.phase=phase;worker.retain_test_manifest=Mock(return_value={"tests":[]});worker.test_selection=Mock(return_value=SCRIPT)
        worker.sidekick=Mock(return_value={"host":"h"}if sidekick else None)
        return worker,calls
    def run_test(self,worker):
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        return worker.evidence_test(job,b"",Path("/app"),Path(tempfile.mkdtemp()),Path("/src"),"d"),job
    def test_here_it_tests_as_a_release_and_compiles_live_and_core_beside(self):
        worker,calls=self.worker()
        log,job=self.run_test(worker)
        profiles=[c[1]for c in calls]
        self.assertEqual(calls[0][2],executor.DEV_COMPILE_TEST_ARGV)
        self.assertIn(executor.CORE_CHECK_RECIPE,profiles);self.assertIn(executor.LIVE_CHECK_RECIPE,profiles)
        suite=[c for c in calls if c[0]=="test"][0][2][2]
        # The release's suite script: lanes and the release's thread counts, not one thread.
        self.assertIn("--test-threads=8)",suite);self.assertIn("--test-threads=3",suite);self.assertNotIn("--test-threads=1",suite)
        self.assertEqual(job["suite_counts"]["passed"],3)
    def test_the_local_path_creates_the_check_artifacts_folder(self):
        """12-20 checks 29620903 and 6f44038e: with the sidekick declined, retain_test_manifest wrote into
        output/artifacts/tests of a check whose output folder had no artifacts/ yet (ENOENT). The real
        retain_test_manifest runs here on an empty check output folder."""
        import json
        worker,calls=self.worker()
        del worker.retain_test_manifest  # the real one
        output=Path(tempfile.mkdtemp())
        (output/"test-artifacts.json").write_text("")  # a test compile that listed no executables
        # Past the folder it refuses the empty metadata on purpose ("provenance missing"): no ENOENT any more.
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        with self.assertRaisesRegex(ValueError,"provenance missing"):worker.evidence_test(job,b"",Path("/app"),output,Path("/src"),"d")
        self.assertTrue((output/"artifacts/tests").is_dir())
        # The sidekick fallback finishing here does the same.
        output=Path(tempfile.mkdtemp());(output/"test-artifacts.json").write_text("")
        with self.assertRaisesRegex(ValueError,"provenance missing"):worker.check_rest_here({"job_id":"j"},b"",Path("/app"),output,{})
        self.assertTrue((output/"artifacts/tests").is_dir())
    def test_a_broken_live_or_core_build_fails_the_check(self):
        for recipe in (executor.LIVE_CHECK_RECIPE,executor.CORE_CHECK_RECIPE):
            worker,_=self.worker(fail=[(recipe,RuntimeError("compile failed: "+recipe))])
            with self.assertRaisesRegex(RuntimeError,recipe):self.run_test(worker)
    def test_a_step_without_a_turn_never_hides_a_real_failure(self):
        class NoRoom(TimeoutError):pass
        no_room=NoRoom("Resource admission timed out: headroom")
        def run(fail):
            worker,_=self.worker(fail=fail);worker.resources=types.SimpleNamespace(AdmissionTimeout=NoRoom)
            with self.assertRaises(Exception)as raised:self.run_test(worker)
            return raised.exception
        live=RuntimeError("live does not compile")
        for blocked in ("test",executor.CORE_CHECK_RECIPE):
            self.assertIs(run([(blocked,no_room),(executor.LIVE_CHECK_RECIPE,live)]),live)
            self.assertIs(run([(blocked,no_room)]),no_room)
        failed=RuntimeError("x")
        failed.log=("@@sidekick-step-passed doctests\n@@sidekick-step-passed tests/a-fedcba9876543210\n"
                    "test policy::tests::a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n")
        self.assertIs(run([("test",failed),("recheck",no_room)]),failed)
        # The failing test passed alone and only the steps after it got no turn: no failure.
        worker,_=self.worker(fail=[("test",failed)]);worker.resources=types.SimpleNamespace(AdmissionTimeout=NoRoom)
        plain,suites=worker.phase,[]
        def phase(job,name,kind,source,output,argv,*args,**kwargs):
            if name=="test"and"--exact"not in" ".join(argv):
                suites.append(argv)
                if len(suites)==2:raise no_room
            return plain(job,name,kind,source,output,argv,*args,**kwargs)
        worker.phase=phase
        with self.assertRaises(NoRoom):self.run_test(worker)
        self.assertEqual(len(suites),2)
        # The sidekick's core compile failed on the code, then its suite was lost and got no turn here.
        code=RuntimeError("error[E0308]: mismatched types")
        for core,expected in ((code,code),(None,no_room)):
            worker,_=self.worker(sidekick=True);worker.resources=types.SimpleNamespace(AdmissionTimeout=NoRoom)
            worker.sidekick_for_check=lambda job:({"host":"h"},{"held":True})
            worker.sidekick_note=Mock(return_value=False);worker.sidekick_release=Mock();worker.check_rest_here=Mock(side_effect=no_room)
            def lost(job,blob,application,output,settings,state):
                state.update(core=("",core));raise ConnectionError("sidekick lost")
            worker.sidekick_test_half=lost
            with self.assertRaises(Exception)as raised:self.run_test(worker)
            self.assertIs(raised.exception,expected)
    def test_a_suite_failure_is_reported_first_and_a_flake_gets_its_one_rerun(self):
        failed=RuntimeError("x")
        failed.log=("@@sidekick-step-passed doctests\n@@sidekick-step-passed tests/a-fedcba9876543210\n"
                    "test policy::tests::a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n")
        # Fails again alone: the suite failure stands, ahead of a live compile failure.
        worker,_=self.worker(fail=[("test",failed),("recheck",RuntimeError("test result: FAILED")),(executor.LIVE_CHECK_RECIPE,RuntimeError("live"))])
        with self.assertRaises(RuntimeError)as raised:self.run_test(worker)
        self.assertIs(raised.exception,failed)
        # Passes alone: a flake, recorded, and the check goes on.
        worker,calls=self.worker(fail=[("test",failed)])
        log,job=self.run_test(worker)
        self.assertEqual(job["test_rerun"]["recheck"],"passed")
    def test_on_the_sidekick_it_runs_the_release_test_half_there(self):
        worker,calls=self.worker(sidekick=True)
        # Claimed (the checks switch is on and the sidekick free): sidekick_for_check, tests/test_sidekick_checks.py.
        worker.sidekick_for_check=lambda job:({"host":"h"},{"held":True});worker.sidekick_outcome=Mock();worker.sidekick_release=Mock()
        def half(job,blob,application,output,settings,state):
            state.update(core=("core ok\n",None),live=("live ok\n",None),logs="compiled there\n");return PASSED
        worker.sidekick_test_half=half
        log,job=self.run_test(worker)
        self.assertEqual(calls,[]);self.assertIn("live ok",log);worker.sidekick_release.assert_called_with({"host":"h"},job,"passed")
        # A live compile that failed there runs again here (a pre-emption or disconnect may have cut it off):
        # passing here, the check passes; failing here too, it fails.
        def broken(job,blob,application,output,settings,state):
            state.update(core=("core ok\n",None),live=("",RuntimeError("live build broken")));return PASSED
        worker.sidekick_test_half=broken
        self.run_test(worker);self.assertIn(executor.LIVE_CHECK_RECIPE,[c[1]for c in calls])
        worker,calls=self.worker(fail=[(executor.LIVE_CHECK_RECIPE,RuntimeError("live build broken"))])
        worker.sidekick_for_check=lambda job:({"host":"h"},{"held":True});worker.sidekick_outcome=Mock();worker.sidekick_release=Mock()
        worker.sidekick_test_half=broken
        with self.assertRaisesRegex(RuntimeError,"live build broken"):self.run_test(worker)
    def test_a_compile_error_on_the_sidekick_ends_the_check_and_a_killed_compile_does_not(self):
        """12-30: 826ffd7e and 15aa50c2 compiled the same error a second time on the server."""
        for text,ends in (("error[E0308]: mismatched types\nerror: could not compile `webagent-v3`",True),
                          ("error: could not compile `webagent-v3` (signal: 9, SIGKILL: kill)",False)):
            worker,_=self.worker(sidekick=True);error=RuntimeError(text)
            worker.sidekick_for_check=lambda job:({"host":"h"},{});worker.sidekick_release=Mock();worker.sidekick_outcome=Mock()
            worker.sidekick_test_half=Mock(side_effect=error);worker.check_rest_here=Mock(return_value=PASSED)
            if ends:
                with self.assertRaises(RuntimeError)as raised:self.run_test(worker)
                self.assertIs(raised.exception,error);worker.check_rest_here.assert_not_called()
            else:self.run_test(worker);worker.check_rest_here.assert_called_once()
    def test_only_a_full_test_check_takes_the_evidence_path(self):
        worker,calls=self.worker()
        worker.dependencies=Mock(return_value="deps\n");worker.cached_check_result=Mock(return_value=("k",None))
        worker.verification_binding=Mock(return_value={});worker.record_check_result=Mock()
        worker.evidence_test=Mock(return_value="evidence\n")
        extract=lambda root,blob:(root/"v3").mkdir(parents=True,exist_ok=True)
        worker.runner.execution_application_blob=lambda blob:blob
        job={"job_id":str(uuid.uuid4()),"operation":"check","lease_until":0}
        self.assertIn("evidence",worker.check(job,b"",'test',3600,extract));self.assertEqual(job["evidence_check"]["tests"],"release_suite")
        job={"job_id":str(uuid.uuid4()),"operation":"check","test_filter":"store::","lease_until":0}
        worker.check(job,b"",'test',600,extract)
        self.assertEqual(worker.evidence_test.call_count,1);self.assertNotIn("evidence_check",job)
    def test_a_check_headed_for_the_sidekick_fetches_beside_the_server_check_slot(self):
        # K5 (12-20): the offline dependency step does not wait for or hold engine-check when the compiles go there.
        for to_sidekick in (True,False):
            worker,_=self.worker(sidekick=to_sidekick)
            seen=[]
            def dependencies(job,*args,**kwargs):seen.append(job["artifact_component"]);return "deps\n"
            worker.dependencies=dependencies;worker.sidekick_checks_on=lambda job=None:True
            worker.cached_check_result=Mock(return_value=("k",None));worker.verification_binding=Mock(return_value={})
            worker.record_check_result=Mock();worker.evidence_test=Mock(return_value="evidence\n")
            worker.runner.execution_application_blob=lambda blob:blob
            extract=lambda root,blob:(root/"v3").mkdir(parents=True,exist_ok=True)
            job={"job_id":str(uuid.uuid4()),"operation":"check","lease_until":0}
            worker.check(job,b"",'test',3600,extract)
            self.assertEqual(seen,["check-dependencies:"+job["job_id"]]if to_sidekick else["engine-check"])
            # Its compiles, here or on a fallback, take the server check slot again.
            self.assertEqual(job["artifact_component"],"engine-check")


if __name__=="__main__":unittest.main()
