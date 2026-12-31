"""(12-20 re-install over HEAD) Checks on the sidekick (design-sidekick-checks.md, user approved 12-20): behind a live switch (off by default), a
release's test half always first (a check holding the sidekick is pre-empted), checks wait for a check, never fail
because of the sidekick, and a wait shows who holds it."""
import importlib.util,json,tempfile,threading,types,unittest,uuid
from pathlib import Path
from unittest.mock import Mock,patch
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("skc_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
SETTINGS={"enabled":True,"host":"h","user":"u","key":"/etc/webagent/k","known_hosts":"/etc/webagent/kh"}


class Base(unittest.TestCase):
    def worker(self,checks=True):
        folder=Path(tempfile.mkdtemp())
        runner=types.SimpleNamespace(job_context=threading.local(),resource_progress=lambda job:None,execution_source_digest=lambda root:"d")
        worker=executor.Executor(runner,None,{"state_root":str(folder),"scheduler":{"sidekick":SETTINGS}})
        worker.sidekick_settings=lambda:dict(SETTINGS)
        worker.sidekick_state=lambda:{"checks":checks}
        worker.sidekick_sync=Mock();worker.sidekick_release=Mock();worker.sidekick_update_state=Mock()
        self.calls=[]
        worker.sidekick_call=lambda settings,*words,**kw:self.calls.append(words)
        return worker,folder
    def receipt(self,folder,operation,**extra):
        jid=str(uuid.uuid4());(folder/(jid+".json")).write_text(json.dumps({"job_id":jid,"operation":operation,"status":"running",**extra}));return jid


class ClaimTests(Base):
    def test_off_by_default_and_the_switch_gates_checks_only(self):
        worker,_=self.worker(checks=False)
        self.assertIsNone(worker.sidekick_for_check({"job_id":str(uuid.uuid4()),"operation":"check"}))
        worker.sidekick_state=lambda:{}
        self.assertIsNone(worker.sidekick_for_check({"job_id":str(uuid.uuid4()),"operation":"check"}))
    def test_a_release_pre_empts_a_check_but_never_another_release(self):
        worker,folder=self.worker()
        check=self.receipt(folder,"check");answers=[{"decision":"busy","job_id":check},{"decision":"accepted"}]
        worker.sidekick_json=lambda settings,*words,**kw:answers.pop(0)
        release={"job_id":str(uuid.uuid4()),"operation":"build_deploy"};state={}
        worker.sidekick_claim(release,SETTINGS,state)
        self.assertTrue(state["held"]);self.assertEqual(self.calls,[("cancel",check)])
        self.assertEqual(worker.preempted[check],release["job_id"]);self.assertEqual(release["sidekick"]["preempted"],check)
        other=self.receipt(folder,"build_deploy");worker.sidekick_json=lambda settings,*words,**kw:{"decision":"busy","job_id":other}
        self.calls.clear()
        with self.assertRaises(executor.SidekickDeclined):worker.sidekick_claim({"job_id":str(uuid.uuid4()),"operation":"build_deploy"},SETTINGS,{})
        self.assertEqual(self.calls,[])
    def test_a_cancel_that_does_not_complete_in_time_leaves_the_release_testing_here(self):
        """Condition 1: bounded (SIDEKICK_PREEMPT_SECONDS); then a decline with its reason, no sidekick failure."""
        worker,folder=self.worker();check=self.receipt(folder,"check")
        worker.sidekick_json=lambda settings,*words,**kw:{"decision":"busy","job_id":check}
        def cancel(settings,*words,**kw):
            self.assertEqual(kw["timeout"],executor.SIDEKICK_PREEMPT_SECONDS);raise TimeoutError("no reply")
        worker.sidekick_call=cancel
        with self.assertRaisesRegex(executor.SidekickDeclined,"did not complete within 60 s"):
            worker.sidekick_claim({"job_id":str(uuid.uuid4()),"operation":"build_deploy"},SETTINGS,{})
        self.assertNotIn(check,worker.preempted);self.assertFalse(executor.Executor.sidekick_infrastructure(executor.SidekickDeclined("x")))
    def test_the_check_ending_as_the_cancel_goes_out_is_not_left_marked(self):
        """Condition 1 race: the holder finished on its own at the same moment; the release claims, nothing to finish."""
        worker,folder=self.worker();check=self.receipt(folder,"check")
        answers=[{"decision":"busy","job_id":check},{"decision":"accepted"}]
        def begin(settings,*words,**kw):
            if not answers[1:]:(folder/(check+".json")).write_text(json.dumps({"job_id":check,"operation":"check","status":"completed"}))
            return answers.pop(0)
        worker.sidekick_json=begin;state={}
        worker.sidekick_claim({"job_id":str(uuid.uuid4()),"operation":"build_deploy"},SETTINGS,state)
        self.assertTrue(state["held"]);self.assertNotIn(check,worker.preempted)
    def test_no_wait_before_the_holders_suite_or_while_this_servers_slot_is_free(self):
        """K4: the design's rule. A holder still compiling, or a free check slot here: test here at once."""
        worker,folder=self.worker()
        for active,rows in (([],{"x":{"component":"engine-check","job_id":"o","state":"running"}}),([{"phase":"test"}],{})):
            holder=self.receipt(folder,"check",active_phases=active)
            worker.resources=types.SimpleNamespace(rows=rows)
            worker.sidekick_json=lambda settings,*words,**kw:{"decision":"busy","job_id":holder}
            with patch.object(executor.time,"sleep",lambda _:self.fail("waited")):
                self.assertIsNone(worker.sidekick_for_check({"job_id":str(uuid.uuid4()),"operation":"check"}))
        self.assertEqual(executor.SIDEKICK_CHECK_WAIT_SECONDS,600)
    def test_priority_release_then_check_then_ahead_of_time_check(self):
        """Condition 4: a check pre-empts item A's ahead-of-time check; it never pre-empts another check or a release."""
        worker,folder=self.worker()
        ahead=self.receipt(folder,"check",sidekick_priority=2);answers=[{"decision":"busy","job_id":ahead},{"decision":"accepted"}]
        worker.sidekick_json=lambda settings,*words,**kw:answers.pop(0)
        worker.sidekick_claim({"job_id":str(uuid.uuid4()),"operation":"check"},SETTINGS,{})
        self.assertEqual(self.calls,[("cancel",ahead)])
        rank=executor.Executor.sidekick_rank
        self.assertEqual([rank({"operation":"build_deploy"}),rank({"operation":"check"}),rank({"operation":"check","sidekick_priority":2}),rank({})],[0,1,2,-1])
    def test_a_check_requeued_after_a_restart_frees_its_own_old_hold_when_it_tests_here(self):
        """K6: the re-queued check re-enters with its own job id; taking this server's path (switch now off) it
        sends `end` for its own id, which frees only a hold of that id."""
        worker,_=self.worker(checks=False)
        job={"job_id":str(uuid.uuid4()),"operation":"check","requeued_after_restart":True}
        self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.calls,[("end",job["job_id"],"fallback")])
        self.calls.clear();worker.sidekick_for_check({"job_id":str(uuid.uuid4()),"operation":"check"});self.assertEqual(self.calls,[])
    def test_the_per_task_switch_is_for_the_measurements(self):
        """Condition 5: the planning session switches it on; measurements run on named tasks only."""
        worker,_=self.worker(checks=False)
        worker.sidekick_state=lambda:{"checks_tasks":["measure-1"]}
        self.assertTrue(worker.sidekick_checks_on({"task_id":"measure-1"}));self.assertFalse(worker.sidekick_checks_on({"task_id":"other"}))
    def test_a_check_waits_for_a_check_and_skips_a_release(self):
        worker,folder=self.worker()
        # K4: it waits only for a check that has started its suite, while this server's check slot is busy.
        worker.resources=types.SimpleNamespace(rows={"x":{"component":"engine-check","job_id":"other","state":"running"}})
        holder=self.receipt(folder,"check",active_phases=[{"phase":"test"}]);answers=[{"decision":"busy","job_id":holder},{"decision":"busy","job_id":holder},{"decision":"accepted"}]
        worker.sidekick_json=lambda settings,*words,**kw:answers.pop(0)
        job={"job_id":str(uuid.uuid4()),"operation":"check"};seen=[]
        with patch.object(executor.time,"sleep",lambda _:seen.append(dict(job.get("resource_waiting")or{}))):
            settings,state=worker.sidekick_for_check(job)
        self.assertTrue(state["held"]);self.assertEqual(seen[0]["resource"],"sidekick");self.assertEqual(seen[0]["owners"][0]["job_id"],holder)
        self.assertNotIn("resource_waiting",job)
        # A release holding it: no wait, this server instead (never a failure).
        release=self.receipt(folder,"build_deploy");worker.sidekick_json=lambda settings,*words,**kw:{"decision":"busy","job_id":release}
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        with patch.object(executor.time,"sleep",lambda _:self.fail("waited behind a release")):
            self.assertIsNone(worker.sidekick_for_check(job))
        self.assertEqual(job["sidekick"]["decision"],"declined")


class RunTests(Base):
    def setUp(self):
        self.worker_,self.folder=self.worker()
        self.worker_.sidekick_json=lambda settings,*words,**kw:{"decision":"accepted"}
        self.worker_.sidekick_remote=lambda job,app,out,settings:{"settings":settings,"image":"i","cargo_key":"k"}
        self.phases=[]
        def phase(job,name,kind,source,output,argv,profile,timeout=3600,network=False,cargo_home=None,sidekick=None):
            self.phases.append((name,profile,bool(sidekick)))
            if sidekick and getattr(self,"remote_error",None):raise self.remote_error
            return "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured\n"if name=="test"else"ok\n"
        self.worker_.phase=phase
        self.worker_.retain_test_manifest=Mock(return_value={"tests":[]})
        self.worker_.test_selection=Mock(return_value={"argv":["sh","-c","set -e"],"skipped":[],"run":[]})
    def test_steps_passed_before_the_executables_were_verified_do_not_count(self):
        """Condition 2: only steps that passed with the integrity checks (selection verified) are kept."""
        state={"manifest":{"tests":[]},"done":["doctests"],"partial":"x\n"}
        self.worker_.check_rest_here({"job_id":"j"},b"",Path("/a"),Path(tempfile.mkdtemp()),state)
        self.assertEqual(self.phases[-1][0],"test");self.assertNotIn("partial",state)
    def test_a_compile_check_runs_there_and_falls_back_here_without_failing(self):
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        log=self.worker_.sidekick_compile_check(job,Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r")
        self.assertIn("sidekick",log);self.assertEqual(self.phases,[("compile_test","r",True)])
        error=RuntimeError("ssh: connection lost");error.exit_code=255;self.remote_error=error
        self.assertIsNone(self.worker_.sidekick_compile_check({"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r"))
        # K2: only the compiler's verdict fails the check there; anything else (a kill, a lost container) runs here.
        self.remote_error=RuntimeError("container exited 137");self.remote_error.exit_code=137
        self.assertIsNone(self.worker_.sidekick_compile_check({"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r"))
        self.remote_error=RuntimeError("error[E0425]: cannot find value");self.remote_error.exit_code=101
        with self.assertRaises(RuntimeError):self.worker_.sidekick_compile_check({"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r")
    def test_a_killed_compiler_is_not_the_compilers_verdict(self):
        """K2b: cargo prints "could not compile" for a killed rustc too; that runs here, never fails the check there."""
        killed=RuntimeError("   Compiling webagent-v3 v0.1.0 (/build)\nerror: could not compile `webagent-v3` (bin \"webagent-v3\")\n\n"
                            "Caused by:\n  process didn't exit successfully: `rustc --crate-name webagent_v3 ...` (signal: 9, SIGKILL: kill)\n")
        verdict=RuntimeError("error: cannot find macro `foo` in this scope\n --> src/lib.rs:3:5\nerror: could not compile `x` (lib) due to 1 previous error\n")
        code=RuntimeError("error[E0425]: cannot find value `y` in this scope\nerror: could not compile `x`\n")
        bare=RuntimeError("error: could not compile `x`\n")
        self.assertEqual([executor.Executor.compiler_failure(e)for e in (killed,verdict,code,bare,ValueError("error[E0425]"))],
                         [False,True,True,False,False])
        # The short format of crate and clippy checks; a killed linker or a full disk is not the code's fault.
        end="\nerror: could not compile `x` (lib) due to 1 previous error\n"
        self.assertEqual([executor.Executor.compiler_failure(RuntimeError(text+end))for text in("src/a.rs:3:5: error: expected `;`",
            "src/a.rs:3:5: warning: unused","error: linking with `cc` failed: exit status: 1\n  ld terminated with signal 9","error: No space left on device")],
                         [True,False,False,False])
        self.remote_error=killed;self.remote_error.exit_code=101
        self.assertIsNone(self.worker_.sidekick_compile_check({"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r"))
    def filtered(self,outcomes,filters=("a",),budget=600,**settings):
        """sidekick_filtered with one scripted outcome (text or error) per remote step."""
        steps=iter(outcomes);self.argvs=[]
        def phase(job,name,kind,source,output,argv,profile,timeout=3600,**kw):
            self.assertTrue(kw["sidekick"]);self.argvs.append(argv);value=next(steps)
            if isinstance(value,BaseException):raise value
            return value
        self.worker_.phase=phase;self.worker_.sidekick_settings=lambda:{**SETTINGS,**settings}
        self.job={"job_id":str(uuid.uuid4()),"operation":"check"}
        return self.worker_.sidekick_filtered(self.job,Path("/a"),Path("/o"),["cargo","test","--no-run"],{name:"k"*63+str(n)for n,name in enumerate(filters)},lambda:budget)
    @staticmethod
    def failed(name):
        error=RuntimeError("running 1 test\ntest %s ... FAILED\ntest result: FAILED. 0 passed; 1 failed;\n"%name);error.exit_code=101;error.failed_tests=[name];return error
    def result(self):return self.worker_.sidekick_release.call_args[0][2]
    def test_filtered_tests_run_there_on_the_build_made_there(self):
        found=self.filtered(["built\n","one\n","two\n"],("a","b"))
        self.assertEqual([found["results"][n]["log"]for n in("a","b")],["one\n","two\n"])
        self.assertEqual(self.argvs[1],executor.filtered_run_argv(executor.test_run_argv("a",8),{}));self.assertEqual(self.result(),"passed")
    def test_a_failure_there_counts_only_when_it_also_fails_alone(self):
        row=self.filtered(["b\n",self.failed("t::a"),"alone ok\n"])["results"]["a"]
        self.assertIsNone(row["error"]);self.assertEqual(row["rerun"],["t::a"])
        row=self.filtered(["b\n",self.failed("t::a"),self.failed("t::a")])["results"]["a"]
        self.assertIsNotNone(row["error"]);self.assertEqual(self.result(),"failed")
        # Not trusted: left to this server.
        self.assertEqual(self.filtered(["b\n",self.failed("t::a"),self.failed("t::a")],trust_test_failures=False)["results"],{})
    def test_a_fault_there_keeps_what_was_decided_and_leaves_the_rest_to_this_server(self):
        lost=RuntimeError("connection lost");lost.exit_code=255
        self.assertIsNone(self.filtered([lost]));self.assertEqual(self.result(),"fallback")
        self.assertEqual(list(self.filtered(["b\n","one\n",lost],("a","b"))["results"]),["a"])
    def test_a_compile_error_there_is_the_result(self):
        with self.assertRaises(RuntimeError):self.filtered([RuntimeError("error[E0425]: no value")])
        self.assertEqual(self.result(),"failed")
    def test_running_out_of_the_checks_own_time_is_not_a_sidekick_fault(self):
        """A hanging test must not pause the sidekick for everyone, nor hang a second time here."""
        ended=RuntimeError("phase stopped: deadline");ended.exit_code=124;self.worker_.sidekick_outcome=Mock()
        ended.log="running 2 tests\ntest t::one ... ok\ntest t::hangs ... "
        with self.assertRaises(executor.CheckTimeUsed)as raised:self.filtered(["b\n",ended],budget=1)
        self.assertIn("last test reported: t::hangs",str(raised.exception));self.assertEqual(raised.exception.log,ended.log)
        self.worker_.sidekick_outcome.assert_not_called();self.assertEqual(self.result(),"failed")
    def test_tests_that_passed_there_before_the_time_was_up_are_not_run_again(self):
        ended=RuntimeError("phase stopped: deadline");ended.exit_code=124;program="unit-"+"a"*16
        ended.log=executor.TESTS_OF+program+"\nrunning 2 tests\ntest t::one ... ok\ntest t::slow ... "
        with self.assertRaisesRegex(executor.CheckTimeUsed,"1 tests that passed are kept"):self.filtered(["b\n",ended],budget=1)
        row=self.filtered(["b\n","rest\n"])["results"]["a"]
        self.assertEqual(self.argvs[1],executor.filtered_run_argv(executor.test_run_argv("a",8),{program:["t::one"]}))
        self.assertIn(executor.KEPT_TESTS,row["log"]);self.assertEqual(self.job["kept_tests_used"],1)
    def test_a_compile_check_out_of_its_own_time_is_not_a_sidekick_fault_either(self):
        self.worker_.sidekick_outcome=Mock();run=lambda limit:self.worker_.sidekick_compile_check(
            {"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path("/o"),["cargo","check"],"r",limit)
        self.remote_error=RuntimeError("phase stopped: deadline");self.remote_error.exit_code=124
        with self.assertRaisesRegex(executor.CheckTimeUsed,"still compiling"):run(1)
        self.worker_.sidekick_outcome.assert_not_called();self.assertEqual(self.result(),"failed")
        self.assertIsNone(run(600));self.worker_.sidekick_outcome.assert_called_once()  # ended early: a fault
    def test_a_lint_check_for_the_sidekick_leaves_the_compile_slot_alone(self):
        seen=[];self.worker_.dependencies=lambda job,*a,**k:seen.append(job["artifact_component"])or""
        for there in(True,False):
            self.worker_.tests_for_sidekick=lambda job:there
            job={"job_id":"j","artifact_component":"engine-check"};self.worker_.lint_dependencies(job,Path("/a"),Path("/o"),60)
            self.assertEqual(job["artifact_component"],"engine-check")
        self.assertEqual(seen,["check-dependencies:j","engine-check"])
    def test_a_release_taking_the_sidekick_sends_the_filtered_tests_here(self):
        def phase(job,*a,**kw):self.worker_.preempted[job["job_id"]]="r";raise PermissionError("cancelled")
        self.worker_.phase=phase;job={"job_id":str(uuid.uuid4()),"operation":"check"}
        self.assertIsNone(self.worker_.sidekick_filtered(job,Path("/a"),Path("/o"),["cargo"],{"a":None},lambda:60))
        self.assertTrue(job["sidekick"]["preempted"]);self.assertEqual(self.worker_.preempted,{})
    def test_a_combined_check_goes_there_only_while_this_server_is_busy(self):
        job={"job_id":str(uuid.uuid4()),"operation":"check"};busy=[False]
        self.worker_.runner.release_compiling=lambda:busy[0]
        self.assertTrue(self.worker_.tests_for_sidekick(job));self.assertFalse(self.worker_.tests_for_sidekick(job,combined=True))
        busy[0]=True;self.assertTrue(self.worker_.tests_for_sidekick(job,combined=True))
        self.worker_.config["scheduler"]["filtered_tests_on_sidekick"]=False;self.assertFalse(self.worker_.tests_for_sidekick(job))
    def test_a_pre_emption_mark_never_outlives_its_check(self):
        """K3: the mark goes when the check's sidekick part ends, whatever happened."""
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        self.worker_.preempted[job["job_id"]]="release-1"
        self.worker_.sidekick_compile_check(job,Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r")
        self.assertNotIn(job["job_id"],self.worker_.preempted)
        self.worker_.sidekick_test_half=lambda *a:(_ for _ in ()).throw(RuntimeError("boom"))
        job={"job_id":str(uuid.uuid4()),"operation":"check"};self.worker_.preempted[job["job_id"]]="r"
        self.worker_.evidence_test(job,b"",Path("/a"),Path(tempfile.mkdtemp()),Path("/s"),"d")
        self.assertNotIn(job["job_id"],self.worker_.preempted)
    def test_the_compile_check_gets_the_checks_time_budget(self):
        """K2: the sidekick phase gets the check's remaining time."""
        seen=[];self.worker_.phase=lambda *a,**k:seen.append(k.get("timeout"))or"ok\n"
        self.worker_.sidekick_compile_check({"job_id":str(uuid.uuid4()),"operation":"check"},Path("/a"),Path(tempfile.mkdtemp()),["cargo","check"],"r",timeout=321)
        self.assertEqual(seen,[321])
    def test_a_pre_empted_check_finishes_here_and_is_not_a_sidekick_failure(self):
        job={"job_id":str(uuid.uuid4()),"operation":"check"}
        def half(job_,blob,application,output,settings,state):
            self.worker_.preempted[job_["job_id"]]="release-1"
            state.update(core=("",RuntimeError("killed")),done=["doctests"],partial="kept\n")
            raise RuntimeError("container killed")
        self.worker_.sidekick_test_half=half
        outcomes=[];real=executor.Executor.sidekick_outcome
        self.worker_.sidekick_outcome=lambda settings,error=None:outcomes.append(error)
        log,_=self.worker_.evidence_test(job,b"",Path("/a"),Path(tempfile.mkdtemp()),Path("/s"),"d"),None
        self.assertTrue(job["sidekick"]["preempted"]);self.assertEqual(job["sidekick"]["decision"],"declined")
        self.assertTrue(all(isinstance(e,executor.SidekickDeclined)for e in outcomes if e is not None))
        # The killed core check and the live check ran here; the suite's rest ran here after the kept steps.
        here=[p for p in self.phases if not p[2]]
        self.assertIn(executor.CORE_CHECK_RECIPE,[p[1]for p in here]);self.assertIn(executor.LIVE_CHECK_RECIPE,[p[1]for p in here])
        self.assertIn("test",[p[0]for p in here]);self.assertNotIn(job["job_id"],self.worker_.preempted)


class ViewTests(unittest.TestCase):
    def test_progress_names_the_check_holding_the_sidekick(self):
        import sys;sys.path.insert(0,str(ROOT/"tests"))
        import test_admin_build as fixtures
        now=10000.0
        job={"job_id":"w","status":"running","operation":"check","check_task":"test","started_at":now-100,
             "phase_history":[{"phase":"checking_source","at":now-100}],
             "resource_waiting":{"state":"waiting","resource":"sidekick","reason":"sidekick_busy","since":now-60,"elapsed_seconds":60,
                                 "owners":[{"job_id":"abcdef12-3456","phase":"check","state":"running"}]}}
        value=fixtures.host.job_progress(job,{},now)
        self.assertEqual(value["verdict"],"waiting for the sidekick behind job abcdef12 (a check), 60 s so far");self.assertEqual(value["idle_seconds"],0)


if __name__=="__main__":unittest.main()
