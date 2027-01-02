"""Broker sidekick (remote Rust test half): live switch, pause, source mirroring, fetch bounds, kept steps and trust checks."""
import ast,contextlib,hashlib,importlib.util,io,json,os,re,tarfile,tempfile,time,types,unittest
from pathlib import Path
import unittest.mock
SERVICE=Path(__file__).parents[1]/"build-service"
def load(name):
    spec=importlib.util.spec_from_file_location("sidekick_"+name,SERVICE/(name+".py"))
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
executor=load("executor");helper=load("sidekick");bootstrap=load("sidekick_bootstrap")
SETTINGS={"enabled":True,"host":"100.126.37.96","user":"ar","key":"/etc/webagent/broker-sidekick/id_ed25519","known_hosts":"/etc/webagent/broker-sidekick/known_hosts"}
STATE=tempfile.TemporaryDirectory()
def worker(remote=SETTINGS,state=None):
    return executor.Executor(types.SimpleNamespace(compiler_runtime=lambda job:{"image":"sha256:"+"7"*64}),None,{"scheduler":{"sidekick":remote},"state_root":state or tempfile.mkdtemp(dir=STATE.name)})
def tar(files):
    stream=io.BytesIO()
    with tarfile.open(fileobj=stream,mode="w")as archive:
        for name,body in files.items():
            member=tarfile.TarInfo(name);member.size=len(body);member.mode=0o644;archive.addfile(member,io.BytesIO(body))
    stream.seek(0);return stream
class SettingsTests(unittest.TestCase):
    def test_sidekick_is_used_only_when_enabled_complete_and_not_stable(self):
        self.assertEqual(worker().sidekick({"release_mode":"dev"}),SETTINGS)
        self.assertIsNone(worker().sidekick({"release_mode":"stable"}))
        self.assertIsNone(worker({**SETTINGS,"enabled":False}).sidekick({}))
        self.assertIsNone(worker({k:v for k,v in SETTINGS.items()if k!="key"}).sidekick({}))
        self.assertIsNone(executor.Executor(None,None,{"scheduler":{},"state_root":STATE.name}).sidekick({}))
        legacy=executor.Executor(None,None,{"scheduler":{"remote_tests":SETTINGS},"state_root":tempfile.mkdtemp(dir=STATE.name)})
        self.assertEqual(legacy.sidekick({}),SETTINGS)
    def test_live_switch_and_automatic_pause(self):
        w=worker();job={}
        w.sidekick_update_state(lambda v:v.update(enabled=False,reason="maintenance"))
        self.assertIsNone(w.sidekick(job));self.assertEqual(job["sidekick"]["decision"],"switched_off")
        w.sidekick_update_state(lambda v:v.update(enabled=True))
        w.sidekick_outcome(SETTINGS,executor.SidekickDeclined("busy"));w.sidekick_outcome(SETTINGS,RuntimeError("tests failed"))
        self.assertEqual(w.sidekick_state().get("failures",0),0);self.assertEqual(w.sidekick({}),SETTINGS)
        for n in range(1,4):
            w.sidekick_outcome(SETTINGS,TimeoutError("link dropped"))
            job={};self.assertIsNone(w.sidekick(job))
            self.assertEqual(job["sidekick"]["decision"],"switched_off"if n==3 else"paused")
        self.assertIn("automatically after 3 failures",w.sidekick_state()["reason"])
        w.sidekick_update_state(lambda v:v.update(enabled=True,failures=0,paused_until=0));w.sidekick_outcome(SETTINGS)
        self.assertEqual(w.sidekick({}),SETTINGS)
    @staticmethod
    def lost():
        error=RuntimeError("connection closed");error.exit_code=255;return error
    def returning(self,w,answers,settings=SETTINGS):
        """Run the watcher of a lost connection at once, with these ssh results in turn; the number of questions asked."""
        asked=[]
        def run(argv,**options):
            asked.append(argv[-1]);code,out=answers[len(asked)-1];return types.SimpleNamespace(returncode=code,stdout=out)
        with unittest.mock.patch.object(executor.time,"sleep"),unittest.mock.patch.object(executor.subprocess,"run",run),unittest.mock.patch.object(
                executor.threading,"Thread",lambda target,args,name,daemon:types.SimpleNamespace(start=lambda:target(*args),is_alive=lambda:False)):
            w.sidekick_watch_return(settings,w.sidekick_state())
        self.assertEqual(asked,["status"]*len(asked));return len(asked)
    def end_failed(self,w,error):
        with unittest.mock.patch.object(w,"sidekick_watch_return"):w.sidekick_outcome(SETTINGS,error)
    def test_after_a_lost_connection_the_pause_ends_when_the_sidekick_answers(self):
        w=worker();self.end_failed(w,self.lost())
        with unittest.mock.patch.object(w,"sidekick_watch_return")as watching:self.assertIsNone(w.sidekick({}))
        watching.assert_called_once()  # also after a broker restart
        self.assertEqual(self.returning(w,[(255,b""),(0,b"no json"),(0,b"{}")]),3)
        self.assertEqual(w.sidekick({}),SETTINGS);self.assertEqual(w.sidekick_state()["failures"],1)
        # A second loss soon after is the same one: counted once, and that pause runs its full time.
        w.sidekick_update_state(lambda v:v.update(returned_at=time.time()-300));self.end_failed(w,self.lost())
        self.assertEqual(w.sidekick_state()["failures"],1);self.assertEqual(self.returning(w,[]),0)
        self.assertIsNone(w.sidekick({}))
        # Past the pause it is a new one.
        w.sidekick_update_state(lambda v:v.update(returned_at=time.time()-4000,counted_at=time.time()-4000,paused_until=0));self.end_failed(w,self.lost())
        self.assertEqual(w.sidekick_state()["failures"],2);self.assertEqual(self.returning(w,[(0,b"{}")]),1)
    def test_another_job_that_reports_the_same_loss_late_does_not_lengthen_the_pause(self):
        w=worker();self.end_failed(w,self.lost());self.returning(w,[(0,b"{}")]);self.end_failed(w,self.lost())
        self.assertEqual(w.sidekick_state()["failures"],1);self.assertEqual(self.returning(w,[(0,b"{}")]),1)
        self.assertEqual(w.sidekick({}),SETTINGS)
    def test_any_other_fault_keeps_the_whole_pause(self):
        slow=TimeoutError("fixed build task timeout");silent=TimeoutError("no reply");silent.sidekick_silent=True
        for error,lost in((slow,False),(ValueError("transfer failed"),False),(silent,True),(self.lost(),True)):
            w=worker();self.end_failed(w,error);self.assertIs(w.sidekick_state()["lost"],lost,error)
            self.assertEqual(self.returning(w,[(0,b"{}")]),int(lost))
        w=worker();self.end_failed(w,self.lost());self.assertEqual(self.returning(w,[],{**SETTINGS,"return_probe_seconds":0}),0)
    def test_a_control_call_without_an_answer_is_a_lost_connection(self):
        w=worker();w.runner.command=unittest.mock.Mock(side_effect=TimeoutError("x"))
        with self.assertRaises(TimeoutError)as seen:w.sidekick_call(SETTINGS,"status")
        self.assertTrue(w.sidekick_lost(seen.exception))
    def test_page_tests_come_back_the_same_way(self):
        w=worker();w.sidekick_update_state(lambda v:v.update(ui=True,ui_lost=True,ui_paused_until=time.time()+900))
        self.assertEqual(self.returning(w,[(0,b"{}")]),1);self.assertEqual(w.sidekick_state()["ui_paused_until"],0)
    def test_switch_state_never_lands_where_the_broker_reads_job_receipts(self):
        w=worker();w.sidekick_update_state(lambda v:v.update(enabled=False))
        root=Path(w.config["state_root"])
        self.assertEqual(list(root.glob("*.json")),[])
        self.assertEqual(w.sidekick_state_path(),root/"coordination/sidekick/state.json")
    def test_disconnect_exit_codes_count_and_test_failures_do_not(self):
        def failed(code):
            error=RuntimeError("fixed command failed");error.exit_code=code;return error
        self.assertTrue(executor.Executor.sidekick_infrastructure(failed(255)))
        self.assertFalse(executor.Executor.sidekick_infrastructure(failed(101)))
        self.assertFalse(executor.Executor.sidekick_infrastructure(executor.SidekickDeclined("off")))
    def test_a_suite_test_failure_is_final_and_names_the_failing_tests(self):
        """The first 600 characters of a failure were compiler warnings; the reason names the tests instead."""
        def failed(code,text):
            error=RuntimeError("fixed command failed: "+text);error.exit_code=code;return error
        out=("warning: unused variable: `agent_id`\n"*40+"test runtime_tests::a ... ok\ntest runtime_tests::b ... FAILED\n"
             "thread 'runtime_tests::b' panicked at src/runtime_tests.rs:10:5:\nfailures:\n    runtime_tests::b\ntest result: FAILED. 1 passed; 1 failed\n")
        w=worker();state={"done":["doctests"]}
        job={"sidekick":{}}
        self.assertTrue(w.sidekick_note(job,SETTINGS,failed(101,out),state,"suite",failed_step="suite"))
        self.assertEqual(job["sidekick"]["decision"],"failed");self.assertEqual(job["sidekick"]["failing_tests"],["runtime_tests::b"])
        self.assertTrue(job["sidekick"]["reason"].startswith("failing tests: runtime_tests::b; thread 'runtime_tests::b' panicked at"))
        self.assertEqual(job["sidekick"]["kept_steps"],1)
        # The panic's message (cut from the reason) and the container's pids counts are kept, bounded.
        job={"sidekick":{}};long_out=out.replace("panicked at src/runtime_tests.rs:10:5:\n","panicked at src/runtime_tests.rs:10:5:\nleft: \"failed\" right: \"timeout\"\n")+"sidekick container pids: limit hits 3, peak 1024\n"
        w.sidekick_note(job,SETTINGS,failed(101,long_out),state,"suite",failed_step="suite")
        self.assertIn('left: "failed" right: "timeout"',job["sidekick"]["panic_excerpt"])
        self.assertEqual(job["sidekick"]["container_pids"],"limit hits 3, peak 1024")
        many="\n".join("thread 't%d' panicked at x.rs:1:1:\n"%i+"m"*3000 for i in range(9))
        excerpt=executor.Executor.panic_excerpt(many)
        self.assertLessEqual(len(excerpt),8192+3*len("\n...\n"));self.assertEqual(excerpt.count("panicked at"),4)
        # The cgroup scope may appear only after the first poll: the lookup is retried until found.
        with tempfile.TemporaryDirectory()as root,unittest.mock.patch.object(helper,"run",return_value=types.SimpleNamespace(stdout="abc\n")):
            seen=helper.container_pids("c",None,Path(root))
            self.assertIsNone(seen["files"])
            scope=Path(root)/"system.slice/docker-abc.scope";scope.mkdir(parents=True)
            (scope/"pids.events").write_text("max 3\n");(scope/"pids.peak").write_text("1024\n")
            seen=helper.container_pids("c",seen,Path(root))
            self.assertEqual((seen["max"],seen["peak"]),(3,1024))
        # The setting off, a compile step, a disconnect or a timeout keeps the rerun here.
        job={}
        self.assertFalse(w.sidekick_note(job,dict(SETTINGS,trust_test_failures=False),failed(101,out),state,"suite"))
        self.assertEqual(job["sidekick"]["decision"],"fallback");self.assertEqual(job["sidekick"]["failing_tests"],["runtime_tests::b"])
        self.assertFalse(w.sidekick_note({},SETTINGS,failed(101,out),state,"compile"))
        self.assertFalse(w.sidekick_note({},SETTINGS,failed(255,out),state,"suite"))
        timeout=TimeoutError("fixed build task timeout");timeout.log=out
        self.assertFalse(w.sidekick_note({},SETTINGS,timeout,state,"suite"))
        self.assertFalse(w.sidekick_note({},SETTINGS,failed(101,"error[E0425]: cannot find value"),state,"suite"))
        # Other errors keep their start and end, bounded.
        reason=executor.Executor.sidekick_reason(ValueError("x"*2000+"the cause"))
        self.assertLessEqual(len(reason),600);self.assertTrue(reason.endswith("the cause"))
    def test_a_failure_the_server_recheck_passes_is_a_false_alarm_and_one_it_fails_stays_final(self):
        """Job b63208a5 failed on the NUC and the same source passed four minutes later: only the named
        tests re-run here, in the failing step's executable; they decide whether the job fails."""
        script=["set -e","cargo test --workspace --locked --offline --doc -- --test-threads=8","echo '@@sidekick-step-passed doctests'",
            "cd /build/v3 && /output/artifacts/tests/webagent_v3-0123456789abcdef --test-threads=8","echo x",
            "cd /build/v3/crates/a && /output/artifacts/tests/a-fedcba9876543210 --test-threads=8"]
        def run(output):
            w=worker();seen=[]
            def phase(job,name,kind,application,out,argv,recipe):
                seen.append(argv[2])
                if isinstance(output,Exception):raise output
                return output
            w.phase=phase
            job={"sidekick":{"decision":"failed","failing_tests":["policy::tests::a","policy::tests::b"]}}
            state={"script":script,"done":["doctests"],"partial":"doctests ok\n"}
            return w.sidekick_recheck(job,None,None,state),job["sidekick"],state,seen
        passed,record,state,seen=run("test policy::tests::a ... ok\ntest policy::tests::b ... ok\ntest result: ok. 2 passed\n")
        self.assertTrue(passed);self.assertEqual((record["decision"],record["recheck"]),("fallback","passed"))
        self.assertIn("cd /build/v3 && /output/artifacts/tests/webagent_v3-0123456789abcdef --exact policy::tests::a policy::tests::b --test-threads=",seen[0])
        self.assertEqual(state["done"],["doctests","tests/webagent_v3-0123456789abcdef"])
        self.assertTrue(state["partial"].startswith("doctests ok\ntest policy::tests::a ... ok"))
        # The remainder then runs only the steps after it.
        selection={"argv":["sh","-c","\n".join(script)]}
        self.assertEqual([executor.Executor.suite_step(l)for l in executor.Executor.suite_remainder(selection,state["done"])[2].split("\n")if executor.Executor.suite_step(l)],["tests/a-fedcba9876543210"])
        for output in (RuntimeError("test result: FAILED"),"test policy::tests::a ... ok\nrunning 0 tests\n"):
            passed,record,state,_=run(output)
            self.assertFalse(passed);self.assertEqual((record["decision"],record["recheck"]),("failed","failed"))
            self.assertEqual(state["done"],["doctests"])
        # The doctests, no names, or a list that may be cut off are not re-run.
        w=worker();w.phase=lambda *a:self.fail("ran")
        job={"sidekick":{"failing_tests":["x"]}}
        self.assertFalse(w.sidekick_recheck(job,None,None,{"script":script,"done":[]}));self.assertEqual(job["sidekick"]["recheck"],"not_possible")
        for tests in ([],["t%d"%i for i in range(10)]):
            self.assertFalse(w.sidekick_recheck({"sidekick":{"failing_tests":tests}},None,None,{"script":script,"done":["doctests"]}))
        # Replay scripts run the executables without a package folder.
        self.assertEqual(executor.Executor.failed_step_command(["/output/artifacts/tests/b-0000000000000001 --test-threads=8"],[]),"/output/artifacts/tests/b-0000000000000001")
    def test_a_server_suite_failure_reruns_its_failing_tests_alone_then_the_rest(self):
        """A suite run on this server that reports failing tests re-runs only those once; passing, the steps
        after that executable run and the job goes on, recorded in test_rerun; failing again, it fails."""
        script="set -e\ncd /build/v3 && /output/artifacts/tests/webagent_v3-0123456789abcdef --test-threads=8\ncd /build/v3/crates/a && /output/artifacts/tests/a-fedcba9876543210 --test-threads=8"
        selection={"argv":["sh","-c",script]}
        argv,steps=executor.Executor.sidekick_suite_argv(selection)
        error=RuntimeError("x");error.log="test policy::tests::a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n"
        def run(outputs):
            w=worker();seen=[];job={}
            def phase(job,name,kind,application,out,argv,recipe):
                seen.append(argv[2]);value=outputs.pop(0)
                if isinstance(value,Exception):raise value
                return value
            w.phase=phase
            try:return w.local_recheck(job,None,None,selection,steps,error),job["test_rerun"],seen
            except Exception as raised:return raised,job["test_rerun"],seen
        out,record,seen=run(["test policy::tests::a ... ok\n","test b ... ok\ntest result: ok. 1 passed\n"])
        self.assertEqual((record["recheck"],record["remainder"],record["failing_tests"]),("passed","passed",["policy::tests::a"]))
        self.assertIn("--exact policy::tests::a",seen[0]);self.assertIn("a-fedcba9876543210",seen[1]);self.assertNotIn("webagent_v3",seen[1])
        self.assertTrue(out.endswith("test result: ok. 1 passed\n"))
        again=RuntimeError("test result: FAILED")
        out,record,_=run([again])
        self.assertIs(out,error);self.assertEqual(record["recheck"],"failed")
        later=RuntimeError("y");later.log="test b ... FAILED\ntest result: FAILED.\n"
        out,record,_=run(["test policy::tests::a ... ok\n",later])
        self.assertIs(out,later);self.assertEqual(record["remainder"],"failed");self.assertNotIn("failed_step",record)
    def test_a_replay_here_reruns_the_first_failing_executables_tests_alone_and_needs_no_result_line(self):
        """Job 90685956: a terminal test failed once in a replay and failed the release; job a4569bc4: a program that
        prints no "test result:" line refused the replay although it passed."""
        names=["child-0000000000000001","terminals-0000000000000002","z-0000000000000003"]
        def failing(test):
            error=RuntimeError("x");error.log="\nrunning 6 tests\ntest %s ... FAILED\n\ntest result: FAILED. 5 passed; 1 failed\n"%test
            return error
        def run(outputs):
            w=worker();seen=[];job={}
            def phase(job,name,kind,application,out,argv,recipe):
                seen.append(" ".join(argv[2:]));value=outputs.pop(0)
                if isinstance(value,Exception):raise value
                return value
            w.phase=phase
            try:return w.replay_here(job,None,None,names),job.get("test_rerun"),seen
            except Exception as raised:return raised,job.get("test_rerun"),seen
        out,record,seen=run(["child: read\n","test t ... ok\n","test z ... ok\n"])
        self.assertEqual((out,record,len(seen)),("child: read\ntest t ... ok\ntest z ... ok\n",None,3))
        out,record,seen=run(["child: read\n",failing("t"),"test t ... ok\n","test z ... ok\n"])
        self.assertEqual(out,"child: read\ntest t ... ok\ntest z ... ok\n")
        self.assertEqual((record["recheck"],record["failing_tests"],record["failed_step"]),("passed",["t"],"tests/terminals-0000000000000002"))
        self.assertIn("/output/artifacts/tests/terminals-0000000000000002 --exact t --test-threads=",seen[2]);self.assertIn("z-0000000000000003",seen[3])
        # Failing again, or a second executable failing, stands; the programs after it do not run.
        first=failing("t");out,record,seen=run(["child\n",first,RuntimeError("test result: FAILED")])
        self.assertIs(out,first);self.assertEqual((record["recheck"],len(seen)),("failed",3))
        second=failing("z");out,record,seen=run(["child\n",failing("t"),"test t ... ok\n",second])
        self.assertIs(out,second);self.assertEqual(len(seen),4)
        self.assertEqual((record["failed_step"],record["remainder"]),("tests/z-0000000000000003","failed"))
        # A failure whose output names fewer tests than it counts is not re-run: the unnamed one would be missed.
        hidden=RuntimeError("x");hidden.log="test t ... FAILED\nnoise test u ... FAILED\ntest result: FAILED. 4 passed; 2 failed\n"
        out,record,seen=run(["child\n",hidden]);self.assertIs(out,hidden);self.assertEqual((record["recheck"],len(seen)),("not_possible",2))
        # A timeout, a stop or a crash without a test verdict is not re-run.
        for error in (TimeoutError("slow"),PermissionError("cancelled"),RuntimeError("signal 9")):
            out,record,seen=run(["child\n",error]);self.assertIs(out,error);self.assertIsNone(record);self.assertEqual(len(seen),2)
    def test_no_route_reruns_a_failure_whose_names_may_be_incomplete(self):
        """A failing test the output does not name would never run again, and the job would pass."""
        named="test t ... FAILED\n";name="t-0000000000000001"
        logs={"crashed, no result line":named,"counts more":named+"test result: FAILED. 4 passed; 2 failed\n",
              "counts more, text before it":named+"noise test result: FAILED. 4 passed; 2 failed\n",
              "two result lines":named+"test result: FAILED. 4 passed; 2 failed\ntest result: FAILED. 0 passed; 1 failed\n"}
        def routes(log):
            error=RuntimeError("x");error.log=log;ran=[]
            def fresh():
                w=worker();calls=[]
                def phase(job,step,kind,application,out,argv,recipe):
                    calls.append(argv)
                    if w.first:w.first=False;raise error
                    ran.append(argv);return "test t ... ok\n"
                w.phase=phase;w.first=False;w.sidekick_outcome=lambda *a:None;return w
            command="/output/artifacts/tests/"+name+" --test-threads=8"
            w=fresh();job={"sidekick":{}};w.sidekick_note(job,{},error,{},"suite")
            yield w.sidekick_recheck(job,None,None,{"script":[command],"done":[]}),ran
            w=fresh();selection={"argv":["sh","-c","set -e\ncd /build/v3 && "+command]}
            try:w.local_recheck({},None,None,selection,executor.Executor.sidekick_suite_argv(selection)[1],error);yield True,ran
            except RuntimeError:yield False,ran
            w=fresh();w.first=True
            try:w.replay_here({},None,None,[name]);yield True,ran
            except RuntimeError:yield False,ran
        for label,log in logs.items():
            for passed,ran in routes(log):self.assertEqual((passed,ran),(False,[]),label)
        self.assertEqual([passed for passed,_ in routes(named+"test result: FAILED. 4 passed; 1 failed\n")],[True]*3)
    def test_a_merged_build_blames_the_program_that_failed_last_not_one_that_passed_its_rerun(self):
        import test_admin_build as fixtures
        step=fixtures.host.failed_test_step;a,b="tests/a-0000000000000001","tests/b-0000000000000002"
        self.assertEqual(step({"sidekick":{"failed_step":a,"recheck":"failed"}}),a)
        self.assertEqual(step({"sidekick":{"failed_step":a,"recheck":"passed"},"test_rerun":{"failed_step":b,"recheck":"failed"}}),b)
        self.assertEqual(step({"sidekick":{"failed_step":a,"recheck":"failed"},"test_rerun":{"failed_step":b,"recheck":"passed","remainder":"failed"}}),b)
        self.assertIsNone(step({"sidekick":{"failed_step":a,"recheck":"passed"},"test_rerun":{"failed_step":b,"recheck":"passed","remainder":"passed"}}))
        self.assertIsNone(step({}))
    def test_the_job_view_counts_recent_releases_a_test_needed_a_rerun_in(self):
        import test_admin_build as fixtures
        flaky={"recheck":"passed","failing_tests":["policy::tests::a"]}
        jobs=[{"operation":"build_deploy","finished_at":i,**({"test_rerun":flaky}if i%2 else{})}for i in range(1,7)]
        report=fixtures.host.rerun_report(jobs[-2],jobs)
        self.assertEqual(report,{"tests":["policy::tests::a"],"releases":6,"counts":{"policy::tests::a":3}})
        self.assertIsNone(fixtures.host.rerun_report(jobs[0]|{"test_rerun":None},jobs))
    def test_control_replies_skip_the_log_scrubber_and_phase_logs_do_not(self):
        """The scrubber masks hash-like values; a masked hash broke the status JSON on the first real job."""
        seen=[]
        runner=types.SimpleNamespace(command=lambda argv,**kw:seen.append(kw)or'{"version": 3}',compiler_runtime=lambda job:{})
        w=executor.Executor(runner,None,{"scheduler":{"sidekick":SETTINGS},"state_root":tempfile.mkdtemp(dir=STATE.name)})
        self.assertEqual(w.sidekick_json(SETTINGS,"status"),{"version":3});self.assertTrue(seen[-1]["private_raw"])
        w.persist_phase_log=lambda job,logs:None
        w.sidekick_send_rg=lambda job,settings:{"rg":"a"*64}
        w._sidekick_workload({"job_id":"j"},"test",["x"],"engine:rust1.90:test",60,{"settings":SETTINGS,"image":"i","cargo_key":"k"})
        self.assertNotIn("private_raw",seen[-1])
    def test_a_failed_control_verb_keeps_its_exit_code_and_says_why(self):
        def command(argv,errors_file=None,**kwargs):
            errors_file.write(b"ssh: connect to host: No route to host\n")
            error=RuntimeError("fixed private command failed");error.exit_code=255;raise error
        w=executor.Executor(types.SimpleNamespace(command=command),None,{"state_root":tempfile.mkdtemp(dir=STATE.name)})
        with self.assertRaises(RuntimeError)as caught:w.sidekick_call(SETTINGS,"begin","j")
        self.assertEqual(str(caught.exception),"sidekick begin failed, exit 255: ssh: connect to host: No route to host")
        self.assertTrue(executor.Executor.sidekick_infrastructure(caught.exception))
    def test_ssh_pins_the_host_key_and_uses_only_the_broker_key(self):
        argv=executor.Executor.sidekick_argv(SETTINGS,"status")
        self.assertEqual(argv[-2:],["ar@100.126.37.96","status"])
        for option in ("BatchMode=yes","IdentitiesOnly=yes","StrictHostKeyChecking=yes","UserKnownHostsFile="+SETTINGS["known_hosts"]):self.assertIn(option,argv)
        self.assertEqual(argv[argv.index("-i")+1],SETTINGS["key"])
class SourceMirrorTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name)
        self.app=self.root/"app";(self.app/"src").mkdir(parents=True)
        (self.app/"src/main.rs").write_text("fn main(){}");(self.app/"Cargo.lock").write_text("lock")
        (self.app/"run.sh").write_text("#!/bin/sh");(self.app/"run.sh").chmod(0o755)
        self.mirror=self.root/"mirror"
    def tearDown(self):self.temp.cleanup()
    def sync(self):
        body,digest=executor.Executor.sidekick_tree(self.app)
        return helper.sync_source(io.BytesIO(body),self.mirror),digest
    def test_digest_matches_and_only_changed_files_get_new_mtimes(self):
        result,digest=self.sync()
        self.assertEqual(result["sha256"],digest)
        self.assertEqual((self.mirror/"run.sh").stat().st_mode&0o111,0o111)
        old=time.time()-3600
        for name in ("src/main.rs","Cargo.lock"):os.utime(self.mirror/name,(old,old))
        (self.app/"src/main.rs").write_text("fn main(){println!()}")
        (self.app/"extra.rs").write_text("");result,digest=self.sync()
        self.assertEqual(result["sha256"],digest);self.assertEqual(result["changed"],2)
        self.assertEqual(int((self.mirror/"Cargo.lock").stat().st_mtime),int(old))
        self.assertGreater((self.mirror/"src/main.rs").stat().st_mtime,old+60)
        (self.app/"extra.rs").unlink();result,digest=self.sync()
        self.assertFalse((self.mirror/"extra.rs").exists());self.assertEqual(result["removed"],1);self.assertEqual(result["sha256"],digest)
    def test_escaping_members_are_refused(self):
        for name in ("../escape","/abs"):
            with self.assertRaises(SystemExit):helper.sync_source(tar({name:b"x"}),self.mirror)
class InstallerPhaseTests(unittest.TestCase):
    """Production installer builds: their own source folder and caches, and the network the bundlers need."""
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name)
        self.saved={k:getattr(helper,k)for k in ("STATE","OUTPUT","SOURCE","INSTALLER_SOURCE","INSTALLER_CACHE","LOCK","STATUS","run","image_present","held")}
        helper.STATE=root;helper.OUTPUT=root/"work/output";helper.SOURCE=root/"work/source";helper.INSTALLER_SOURCE=root/"work/installer-source"
        helper.INSTALLER_CACHE=root/"installer-cache";helper.LOCK=root/"job.lock";helper.STATUS=root/"status.json"
        helper.LOCK.write_text(json.dumps({"job_id":"1"*36,"at":time.time()}))
        helper.held=lambda job:True;helper.image_present=lambda image:True
    def tearDown(self):
        for k,v in self.saved.items():setattr(helper,k,v)
        self.temp.cleanup()
    def test_installer_source_never_touches_the_test_half_source(self):
        (helper.SOURCE/"v3").mkdir(parents=True);(helper.SOURCE/"v3/keep.rs").write_text("warm")
        result=helper.sync_source(tar({"Cargo.toml":b"[package]"}),helper.INSTALLER_SOURCE)
        self.assertTrue((helper.INSTALLER_SOURCE/"Cargo.toml").is_file());self.assertTrue((helper.SOURCE/"v3/keep.rs").is_file())
        self.assertIn("sync-installer-source",helper.VERBS);self.assertIn("installers",helper.PHASES);self.assertEqual(result["changed"],1)
    def test_compile_and_test_containers_get_the_task_cap(self):
        self.assertEqual(helper.pids_limit(helper.DEFAULTS),1024)
        self.assertEqual(helper.pids_limit({**helper.DEFAULTS,"pids_limit":2048}),2048)
        for bad in (255,16385,"2048",True,None):self.assertEqual(helper.pids_limit({**helper.DEFAULTS,"pids_limit":bad}),1024)
        source=(SERVICE/"sidekick.py").read_text()
        self.assertIn('"--pids-limit",str(pids_limit(cfg)),"--user"',source);self.assertNotIn('"--pids-limit","256"',source)
    def test_the_test_phase_mounts_the_requested_tools_and_refuses_a_missing_one(self):
        sha=hashlib.sha256(b"rg").hexdigest();create=[]
        def run(argv,timeout=60,**kwargs):
            if argv[:2]==["docker","create"]:create.append(argv)
            return types.SimpleNamespace(returncode=0,stdout="0",stderr="")
        saved={name:getattr(helper,name)for name in ("run","require","image_present","keep_image","status","LOCK","BINARIES","OUTPUT")}
        folder=tempfile.TemporaryDirectory();self.addCleanup(folder.cleanup)
        lock=Path(folder.name)/"lock";lock.write_text('{"at":1}');helper.BINARIES=Path(folder.name)/"binaries";helper.OUTPUT=Path(folder.name)/"output"
        held=helper.BINARIES/sha;stdin,popen=helper.sys.stdin,helper.subprocess.Popen
        helper.run=run;helper.LOCK=lock;helper.image_present=lambda image:True
        helper.require=helper.keep_image=lambda *a:None;helper.status=lambda **k:None
        helper.subprocess.Popen=lambda *a,**k:types.SimpleNamespace(poll=lambda:0)
        def start(tools):
            body=json.dumps({"argv":["x"],"image":"sha256:"+"8"*64,"cargo_key":None,"incremental":"0","tools":tools}).encode()
            helper.sys.stdin=types.SimpleNamespace(buffer=io.BytesIO(body))
            with self.assertRaises(SystemExit)as done:helper.cmd_run(["1"*36,"test","60"])
            return done.exception.code
        try:
            self.assertEqual(start({"rg":sha}),3);self.assertEqual(create,[])  # not held: the server takes over
            for bad in ({"../rg":sha},{"rg":"../x"},["rg"]):self.assertEqual(start(bad),2)
            held.parent.mkdir();held.write_bytes(b"")
            self.assertEqual(start({"rg":sha}),3);self.assertFalse(held.exists())  # emptied by a power loss: sent again
            held.write_bytes(b"rg")
            self.assertEqual(start({"rg":sha}),0)
            self.assertIn("nofile=4096:4096",create[-1])  # as on the server (executor.TEST_OPEN_FILES)
        finally:
            for name,value in saved.items():setattr(helper,name,value)
            helper.sys.stdin,helper.subprocess.Popen=stdin,popen
        self.assertIn("type=bind,src=%s,dst=/usr/local/bin/rg,readonly"%held,create[0])
    def test_installers_phase_has_network_and_its_own_mounts(self):
        helper.INSTALLER_SOURCE.mkdir(parents=True);calls=[]
        def run(argv,timeout=60,**kwargs):
            calls.append(argv);return types.SimpleNamespace(returncode=0,stdout="0",stderr="")
        helper.run=run
        class Started:
            def __init__(self,*a,**k):pass
            def poll(self):return 0
        saved=helper.subprocess.Popen;helper.subprocess.Popen=Started
        try:
            with self.assertRaises(SystemExit)as done:
                helper.run_installers("1"*36,{"argv":["sh","-c","true"],"image":"sha256:"+"8"*64},60)
        finally:helper.subprocess.Popen=saved
        self.assertEqual(done.exception.code,0)
        create=next(c for c in calls if c[:2]==["docker","create"])
        self.assertNotIn("--network",create);self.assertNotIn("RUSTFLAGS="+helper.RUSTFLAGS,create)
        mounts=[create[i+1]for i,a in enumerate(create)if a=="--mount"]
        self.assertEqual(mounts,["type=bind,src=%s,dst=/src"%helper.INSTALLER_SOURCE,"type=bind,src=%s,dst=/output"%(helper.OUTPUT/"installers"),
            "type=bind,src=%s,dst=/cache"%helper.INSTALLER_CACHE])
        self.assertIn(["docker","image","tag","sha256:"+"8"*64,helper.INSTALLER_TAG+":"+"8"*12],calls)
class PageTestTests(unittest.TestCase):
    """Page test runs on the sidekick: the server's own container recipe, a slot apart from the job hold, and only a
    clean pass counts. The real sidekick program runs behind a pretend Docker."""
    IMAGE="sha256:"+"9"*64;JOB="c"*8+"-0000-0000-0000-"+"0"*12
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name);state=root/"sidekick"
        self.release=load("release");names=("STATE","LOCK","STATUS","ACCEPTING","UI_SOURCE","UI_RESULTS","UI_LOCK","run","free_bytes","ui_counters")
        self.saved={k:getattr(helper,k)for k in names};self.popen=helper.subprocess.Popen;self.stdin=helper.sys.stdin
        helper.STATE=state;helper.LOCK=state/"job.lock";helper.STATUS=state/"status.json";helper.ACCEPTING=state/"accepting.json"
        helper.UI_SOURCE=state/"ui/source";helper.UI_RESULTS=state/"ui/results";helper.UI_LOCK=state/"ui.lock"
        helper.free_bytes=lambda:10**13;helper.ui_counters=lambda name:{"cpu_seconds":4.5,"oom":self.oom}
        self.docker=[];self.oom=False;self.code=0;self.present=True;self.raw=[]
        def run(argv,timeout=60,**kw):
            self.docker.append(argv)
            text=self.IMAGE if argv[1:3]==["image","inspect"]and self.present else'[{"test":"t"}]'if argv[1]=="exec"else""
            return types.SimpleNamespace(stdout=text,returncode=0,stderr="")
        helper.run=run
        def popen(argv,**kw):
            self.docker.append(argv);return types.SimpleNamespace(poll=lambda:self.code,returncode=self.code)
        helper.subprocess.Popen=popen
        self.mount=root/"mount";(self.mount/"v3/web").mkdir(parents=True);(self.mount/"v3/web/a.test.mjs").write_text("ok");(self.mount/".ui-trace.cjs").write_text("t")
        self.arguments=self.release.ui_test_command(self.mount,self.IMAGE,1100,1100,["it works"],["v3/web/a.test.mjs"],2)
        self.w=worker();self.w.runner.job_context=types.SimpleNamespace();self.w.runner.command=self.command
        self.w.sidekick_sync=lambda settings,record:{"images":[self.IMAGE]}
        self.w.sidekick_update_state(lambda v:v.update(ui=True))
    def tearDown(self):
        for k,v in self.saved.items():setattr(helper,k,v)
        helper.subprocess.Popen=self.popen;helper.sys.stdin=self.stdin;self.temp.cleanup()
    def command(self,argv,stdin=None,**kw):
        """Runner.command of the SSH argv: the sidekick's verb runs here; its exit code is the command's."""
        words=argv[argv.index(SETTINGS["user"]+"@"+SETTINGS["host"])+1:];self.raw.append(words[0]);out=io.StringIO()
        helper.sys.stdin=types.SimpleNamespace(buffer=io.BytesIO(stdin or b""))
        with contextlib.redirect_stdout(out),contextlib.redirect_stderr(out):
            out.buffer=None
            try:helper.VERBS[words[0]](words[1:])
            except SystemExit as stopped:
                error=RuntimeError("fixed command failed: "+out.getvalue());error.exit_code=stopped.code;raise error
        return out.getvalue()
    def offer(self):
        job={"job_id":self.JOB};return self.w.sidekick_ui(job,self.arguments,300),job.get("ui_test_usage",[{}])[-1]
    def test_a_clean_pass_counts_and_brings_the_traces_back(self):
        helper.STATE.mkdir();helper.LOCK.write_text(json.dumps({"job_id":"other","at":time.time()}))  # beside a Rust test half
        reply,usage=self.offer()
        self.assertEqual(reply,("",'[{"test":"t"}]',2));self.assertEqual((usage["where"],usage["passed"],usage["cpu_seconds"]),("sidekick",True,4.5))
        self.assertEqual((helper.UI_SOURCE/"v3/web/a.test.mjs").read_text(),"ok");self.assertEqual(list(helper.UI_RESULTS.iterdir()),[])
        self.assertEqual(json.loads(helper.LOCK.read_text())["job_id"],"other")
    def test_the_container_is_the_servers_own_recipe(self):
        self.offer();create=next(a for a in self.docker if a[:2]==["docker","create"]);entry=self.arguments.index("--entrypoint")
        recipe=[a.replace(str(self.mount),str(helper.UI_SOURCE))for a in self.arguments[3:entry]]
        self.assertEqual(create[create.index("--network"):create.index("--entrypoint")],recipe)
        ran=next(a for a in self.docker if a[1]=="exec"and"--test"in a);self.assertEqual(ran[4:],self.arguments[entry+3:])
        self.assertNotIn(helper.LABEL+"="+self.JOB,create)  # a job hold's clean-up never ends a page test run
        own=re.search(r"^READ_UI_TRACES = (\(.*?\))\n",(SERVICE/"host.py").read_text(),re.M|re.S)[1]
        self.assertEqual(helper.READ_UI_TRACES,ast.literal_eval(own))
    def test_failing_tests_and_a_taken_slot_run_here_and_pause_nothing(self):
        self.code=1;reply,usage=self.offer();self.assertIs(reply.ui_record,usage);self.assertEqual(usage["reason"],"tests failed");self.assertFalse(usage["passed"])
        self.assertEqual((reply.exit_code,reply.ui_traces),(1,'[{"test":"t"}]'))  # the caller keeps what passed
        self.assertEqual(list(helper.UI_RESULTS.iterdir()),[]);del reply
        import gc;gc.collect()  # the first run's process has ended on a real sidekick, and its slot with it
        self.code=0;guard,_,_=helper.ui_slot();reply,usage=self.offer();guard.close()
        self.assertIsNone(reply);self.assertIn("slot busy",usage["reason"]);self.assertFalse(self.w.sidekick_state().get("ui_paused_until"))
        self.assertIsNotNone(self.offer()[0])
    def test_two_runs_share_the_sidekick_with_their_own_slot_and_files_at_once(self):
        settings={**SETTINGS,"enabled":True,"page_tests_max":2,"page_test_files":3}
        with unittest.mock.patch.object(self.w,"sidekick",return_value=settings):
            guard,_,_=helper.ui_slot();reply,usage=self.offer();guard.close()
        self.assertIsNotNone(reply);self.assertEqual(usage["files_at_once"],3)
        create=next(a for a in self.docker if a[:2]==["docker","create"]);ran=next(a for a in self.docker if a[1]=="exec"and"--test"in a)
        self.assertIn("--test-concurrency=3",ran);self.assertEqual(create[create.index("--memory")+1],"3g")
        self.assertIn("broker-sidekick.ui.slot=1",create);self.assertTrue(any("source-1,dst=/candidate"in a for a in create))
        self.assertFalse(helper.UI_SOURCE.exists())  # the other run's files are untouched
        removed=[a for a in self.docker if a[:3]==["docker","ps","-aq"]];self.assertEqual(removed[-1][-1],"label=broker-sidekick.ui.slot=1")
    def test_a_taken_slot_is_waited_for_only_while_this_server_is_busy(self):
        waits=[];guard=[helper.ui_slot()[0]]
        def wait(seconds):waits.append(seconds);guard[0].close();return False
        self.w.runner.job_context.event=types.SimpleNamespace(wait=wait,is_set=lambda:False)
        self.w.runner.resources=types.SimpleNamespace(load_snapshot=lambda:{"phases":["cccccccc:ui_test:1000"]})
        self.assertIsNone(self.offer()[0]);self.assertEqual(waits,[])  # only this job's own step: it runs here at once
        self.w.runner.resources.load_snapshot=lambda:{"phases":["dddddddd:compile_test:9000"]}
        reply,usage=self.offer();self.assertIsNotNone(reply);self.assertEqual(waits,[10]);self.assertIn("waited_seconds",usage)
        guard=[helper.ui_slot()[0]];self.w.runner.job_context.event.wait=lambda s:True  # cancelled while it waits
        with self.assertRaises(PermissionError):self.offer()
        guard[0].close()
    def test_a_fault_runs_here_and_pauses_only_page_tests(self):
        self.oom=True;reply,usage=self.offer();self.assertIsNone(reply);self.assertFalse(usage["passed"]);self.assertIn("out of memory",usage["reason"])
        self.oom=False;calls=len(self.raw);self.assertIsNone(self.offer()[0]);self.assertEqual(len(self.raw),calls)
        self.assertIsNotNone(self.w.sidekick({}));self.assertIn("out of memory",self.w.sidekick_state()["ui_last_error"])
    def test_a_proven_pass_survives_unreadable_traces(self):
        """Traces over the control reply's bound, or a lost connection after the run, only forgo traced reuse."""
        real=self.w.sidekick_json
        def reply(settings,*words,**kw):
            if words[0]=="ui-result":raise ValueError("private inspect exceeds bound")
            return real(settings,*words,**kw)
        self.w.sidekick_json=reply;result,usage=self.offer()
        self.assertEqual(result,("",None,2));self.assertTrue(usage["passed"]);self.assertNotIn("ui_paused_until",self.w.sidekick_state())
    def test_an_unexpected_error_there_is_a_fault_not_failing_tests(self):
        real=helper.run
        def slow(argv,**kw):
            if argv[:2]==["docker","create"]:raise helper.subprocess.TimeoutExpired("docker create",60)
            return real(argv,**kw)
        helper.run=slow;reply,usage=self.offer()
        self.assertIsNone(reply);self.assertIn("TimeoutExpired",usage["reason"]);self.assertGreater(self.w.sidekick_state()["ui_paused_until"],time.time())
    def test_page_tests_still_going_at_their_limit_end_there_but_a_silent_run_starts_over_here(self):
        real=self.w.runner.command
        for progressing in(True,False):
            def command(argv,**kw):
                if"ui"not in argv:return real(argv,**kw)
                self.assertEqual((argv[-1],kw["timeout"]),("990",330))  # told the longest; ended by this server
                error=TimeoutError("fixed build task timeout after 450s");error.progressing=progressing;raise error
            self.w.runner.command=command;self.w.runner.longest_time=lambda job,timeout:900
            if progressing:
                with self.assertRaisesRegex(TimeoutError,"after 450s"):self.offer()
                self.assertNotIn("ui_paused_until",self.w.sidekick_state())
            else:
                self.assertIsNone(self.offer()[0]);self.assertIn("ui_paused_until",self.w.sidekick_state())
    def test_the_sidekick_is_always_told_more_than_this_servers_own_limit(self):
        host=load("host");runner=self.w.runner;runner.more_time_step=host.Runner.more_time_step
        runner.longest_time=lambda job,timeout:host.Runner.longest_time(runner,job,timeout)
        for percent,times in((0,1),(50,1),(100,3),(100,5)):
            job={"operation":"check","build_settings":{"more_time_percent":percent,"more_time_times":times}}
            with self.subTest(percent=percent,times=times):
                self.assertGreaterEqual(int(self.w.sidekick_seconds(job,300))-runner.longest_time(job,330),60)
    def test_a_sidekick_that_never_answers_a_control_command_leaves_the_page_tests_to_this_server(self):
        def silent(settings,record):
            error=TimeoutError("fixed build task timeout after 30s");error.progressing=False;raise error  # as Runner.command ends it
        self.w.sidekick_sync=silent
        self.assertIsNone(self.offer()[0]);self.assertGreater(self.w.sidekick_state()["ui_paused_until"],time.time())
    def test_a_stopped_job_stays_stopped(self):
        def stop(argv,**kw):raise PermissionError("host job stop requested")
        self.w.runner.command=stop
        with self.assertRaises(PermissionError):self.offer()
    def test_off_by_default_and_for_stable_releases(self):
        self.assertIsNone(self.w.sidekick_ui({"job_id":self.JOB,"release_mode":"stable"},self.arguments,300))
        self.w.sidekick_update_state(lambda v:v.pop("ui"));self.assertIsNone(self.offer()[0]);self.assertEqual(self.raw,[])
    def test_other_requests_are_refused(self):
        body={"image":self.IMAGE,"user":"1100:1100","files_at_once":2,"arguments":["--test"],"sha256":"x"}
        for change in ({"user":"0:0"},{"files_at_once":9},{"arguments":["-e","x"]},{"arguments":["/candidate/v3/web/../../x"]},{"image":"node"}):
            helper.sys.stdin=types.SimpleNamespace(buffer=io.BytesIO(json.dumps({**body,**change}).encode()+b"\n"))
            with contextlib.redirect_stderr(io.StringIO()),self.assertRaises(SystemExit)as done:helper.cmd_ui([self.JOB,"a"*32,"60"])
            self.assertEqual(done.exception.code,2)
        self.assertFalse([a for a in self.docker if a[:2]==["docker","create"]])
class FetchTests(unittest.TestCase):
    def setUp(self):self.temp=tempfile.TemporaryDirectory();self.output=Path(self.temp.name)
    def tearDown(self):self.temp.cleanup()
    def test_test_file_list_stays_in_the_fixed_debug_target(self):
        metadata=self.output/"test-artifacts.json"
        rows=[{"reason":"compiler-artifact","executable":"/output/target/debug/deps/webagent_v3-0123456789abcdef"},{"reason":"compiler-artifact","executable":None},{"reason":"build-finished"}]
        metadata.write_text("\n".join(json.dumps(r)for r in rows))
        self.assertEqual(executor.Executor.sidekick_test_files(metadata),["target/debug/deps/webagent_v3-0123456789abcdef"])
        metadata.write_text(json.dumps({"reason":"compiler-artifact","executable":"/output/target/debug/../../etc/passwd"}))
        with self.assertRaises(ValueError):executor.Executor.sidekick_test_files(metadata)
    def test_fetch_accepts_exactly_the_requested_files(self):
        w=worker();job={"job_id":"0"*8+"-0000-0000-0000-"+"0"*12}
        def reply(files):
            def call(settings,*words,stdin=None,timeout=0,output_file=None):output_file.write(tar(files).getvalue());return""
            return call
        w.sidekick_call=reply({"target/debug/a":b"a"});w.sidekick_fetch(SETTINGS,job,self.output,["target/debug/a"])
        self.assertEqual((self.output/"target/debug/a").read_bytes(),b"a")
        w.sidekick_call=reply({"target/debug/a":b"a","target/debug/b":b"b"})
        with self.assertRaises(ValueError):w.sidekick_fetch(SETTINGS,job,self.output,["target/debug/a"])
        self.assertEqual([p.name for p in self.output.iterdir()if p.suffix==".tar"],[])
class HalfTests(unittest.TestCase):
    """The sidekick half with its remote verbs and local steps replaced by recorders."""
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.output=Path(self.temp.name)/"output";self.app=Path(self.temp.name)/"app"
        (self.output/"cargo/registry").mkdir(parents=True);self.app.mkdir();(self.app/"main.rs").write_text("x")
        self.job={"job_id":"1"*8+"-0000-0000-0000-"+"0"*12,"dependency_cache":{"key":"a"*64}}
        self.w=worker();self.calls=[];self.staged=None
        manifest={"tests":[{"file":"tests/t-0123456789abcdef","sha256":"f"*64}]}
        self.w.sidekick_fetch=lambda settings,job,output,names:(output/"test-artifacts.json").write_text(json.dumps({"reason":"compiler-artifact","executable":"/output/target/debug/deps/t-0123456789abcdef","package_id":"p","profile":{"test":True}}))
        self.w.retain_test_manifest=lambda output,artifacts:manifest
        self.w.linked_reference=lambda job,app,output,state:state.update(linked="l",proof={"ok":1})or""
        self.w.test_selection=lambda job,blob,app,output,manifest,run_all=False:{"argv":["suite"],"run":[],"skipped":[]}
        self.w.early_suite_argv=lambda output,rows,job=None:["suite"]
        self.suite_error=None;self.code="old";self.core_error=None
        def phase(job,phase,*args,sidekick=None,**kw):
            core=executor.CORE_CHECK_RECIPE in args
            self.calls.append(("phase","core"if core else phase,sidekick is not None))
            if core and self.core_error:raise self.core_error
            if phase=="test"and self.suite_error:raise self.suite_error
            return phase+" log\n"
        self.w.phase=phase
        self.w.sidekick_program=lambda:b"program"
        self.released=[];self.w.sidekick_release=lambda settings,job,result:self.released.append(result)
    def tearDown(self):self.temp.cleanup()
    def call(self,settings,*words,stdin=None,timeout=0,output_file=None):
        self.calls.append(words[0])
        if words[0]=="begin":return json.dumps({"decision":self.begin})
        if words[0]=="status":return json.dumps({"images":["sha256:"+"7"*64],"version":executor.SIDEKICK_PROTOCOL,"accepting":self.accepting,"code_sha256":self.code})
        if words[0]=="update":self.code=words[1];return json.dumps({"updated":words[1]})
        if words[0]=="sync-source":return json.dumps({"sha256":executor.Executor.sidekick_tree(self.app)[1],"changed":1})
        if words[0]=="has-cargo":return json.dumps({"present":True})
        if words[0]=="stage":return json.dumps(self.staged or {"tests/t-0123456789abcdef":"f"*64})
        raise AssertionError(words)
    def run_half(self,begin="accepted",staged=None,accepting=True,state=None):
        self.begin=begin;self.staged=staged;self.accepting=accepting;self.w.sidekick_call=self.call;state={}if state is None else state
        self.w.sidekick_claim(self.job,SETTINGS,state)
        return self.w.sidekick_test_half(self.job,b"blob",self.app,self.output,SETTINGS,state),state
    def test_passing_half_runs_both_phases_remotely_in_order(self):
        logs,state=self.run_half()
        self.assertIn("broker sidekick",logs)
        verbs=[c for c in self.calls if isinstance(c,str)]
        # The release's own sidekick.py is pushed when the sidekick runs another version.
        self.assertEqual(verbs,["status","update","status","begin","status","sync-source","has-cargo","stage"])
        self.calls.clear();self.run_half()
        self.assertNotIn("update",[c for c in self.calls if isinstance(c,str)])
        phases=[c for c in self.calls if isinstance(c,tuple)]
        # The core-features check runs on the sidekick beside the suite (two threads: either may record first).
        self.assertEqual(phases[0],("phase","compile_test",True));self.assertCountEqual(phases[1:],[("phase","test",True),("phase","core",True)])
        self.assertEqual(self.job["sidekick"]["decision"],"passed");self.assertEqual(self.job["focused_verification"]["status"],"not_applicable")
        self.assertIn("selection",state);self.assertEqual(state["core"],("compile_test log\n",None))
        self.assertEqual(self.job["cargo_timings"]["reports"]["compile_test"],[])
    def test_a_core_check_failure_on_the_sidekick_is_left_for_the_caller(self):
        # The suite still passes there; the caller re-runs the check here before it can fail the release.
        self.core_error=RuntimeError("core features failed")
        logs,state=self.run_half()
        self.assertIn("broker sidekick",logs);self.assertIs(state["core"][1],self.core_error)
    def test_a_core_check_compile_error_on_the_sidekick_is_not_compiled_again_here(self):
        """12-21 c69000fe: the core check failed on the sidekick with E0433 (31 s), then the server compiled it again
        and failed the same way (143 s). A compile error is the compiler's own verdict (K2) and stands; a kill, a
        timeout or a lost container still runs the check here."""
        import inspect
        verdict=RuntimeError("fixed command failed\nerror[E0433]: failed to resolve: use of undeclared crate\nerror: could not compile `webagent-v3`")
        killed=RuntimeError("fixed command failed\nerror: could not compile `webagent-v3` (bin) (signal: 9, SIGKILL: kill)")
        self.assertTrue(executor.Executor.compiler_failure(verdict))
        self.assertFalse(executor.Executor.compiler_failure(killed))
        self.assertFalse(executor.Executor.compiler_failure(ValueError("Core features check did not finish on the sidekick")))
        source=(Path(__file__).resolve().parents[1]/"build-service/executor.py").read_text()
        # The release path re-runs only what did not end on the compiler's verdict ...
        self.assertIn("if core_error is not None and test_failure is None and not Executor.compiler_failure(core_error):",source)
        # ... and so does an evidence check's fallback (core and live).
        self.assertIn("value[1]is None or Executor.compiler_failure(value[1])",source)
    def test_busy_sidekick_or_changed_binaries_stop_the_half_for_a_local_run(self):
        with self.assertRaises(executor.SidekickDeclined):self.run_half(begin="busy")
        with self.assertRaises(executor.SidekickDeclined):self.run_half(accepting=False)
        self.calls.clear()
        with self.assertRaisesRegex(ValueError,"differ from the retained manifest"):self.run_half(staged={"tests/t-0123456789abcdef":"0"*64})
        # The early suite may have started; its result never counts and the sidekick is cancelled.
        self.assertIn("cancelled",self.released)
    def test_a_disconnect_keeps_the_steps_already_passed(self):
        script="set -e\ncargo test --workspace --locked --offline --doc -- --test-threads=8\nexport X=1\ncd /build && /output/artifacts/tests/a-0123456789abcdef --test-threads=8\ncd /build/crates/b && /output/artifacts/tests/b-0123456789abcdef --test-threads=8"
        self.w.test_selection=lambda *a,**k:{"argv":["sh","-c",script],"run":[],"skipped":[]}
        self.w.early_suite_argv=lambda output,rows,job=None:["sh","-c",script]
        error=RuntimeError("fixed command failed: doc ok\n"+executor.SUITE_MARK+"doctests\ntest result: ok. 3 passed; 0 failed\n"+executor.SUITE_MARK+"tests/a-0123456789abcdef\nb half output");error.exit_code=255
        self.suite_error=error;state={}
        with self.assertRaises(RuntimeError):self.run_half(state=state)
        self.assertEqual(state["done"],["doctests","tests/a-0123456789abcdef"]);self.assertNotIn("b half",state["partial"])
        rest=executor.Executor.suite_remainder(state["selection"],state["done"])[2]
        self.assertNotIn("--doc",rest);self.assertNotIn("tests/a-",rest);self.assertIn("tests/b-",rest);self.assertIn("export X=1",rest)
class StaleHoldTests(unittest.TestCase):
    """The hold (job.lock) is freed on every end, a lost end is retried, and a hold left by a job that finished
    on the server reads as free and is repaired, while a queued, running or unknown job keeps it. The real
    sidekick program runs each verb in a temporary state folder."""
    X="a"*8+"-0000-0000-0000-"+"0"*12;Y="b"*8+"-0000-0000-0000-"+"0"*12
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name)
        self.saved={k:getattr(helper,k)for k in ("STATE","OUTPUT","REPLAY","LOCK","STATUS","ACCEPTING","run","free_bytes")}
        helper.STATE=root/"sidekick";helper.OUTPUT=root/"sidekick/work/output";helper.REPLAY=root/"sidekick/work/replay"
        helper.LOCK=helper.STATE/"job.lock";helper.STATUS=helper.STATE/"status.json";helper.ACCEPTING=helper.STATE/"accepting.json"
        self.docker=[];helper.run=lambda argv,timeout=60,**kw:self.docker.append(argv)or types.SimpleNamespace(stdout="",returncode=0)
        helper.free_bytes=lambda:10**13
        self.w=worker(state=str(root/"jobs"));Path(self.w.config["state_root"]).mkdir()
        self.w.sidekick_call=lambda settings,*words,**kw:self.verb(*words)
        self.down=0;self.sent=[];self.saved_run=executor.subprocess.run;executor.subprocess.run=self.transport
    def tearDown(self):
        for k,v in self.saved.items():setattr(helper,k,v)
        executor.subprocess.run=self.saved_run;self.temp.cleanup()
    def verb(self,*words):
        out=io.StringIO()
        with contextlib.redirect_stdout(out):helper.VERBS[words[0]](list(words[1:]))
        return out.getvalue()
    def transport(self,argv,**kw):
        """subprocess.run of the SSH argv: the words after user@host are the verb; down>0 drops that many calls."""
        words=argv[argv.index(SETTINGS["user"]+"@"+SETTINGS["host"])+1:];self.sent.append(words)
        if self.down:
            self.down-=1
            if self.on_drop:self.on_drop()
            return types.SimpleNamespace(returncode=255,stdout=b"",stderr=b"Timeout, server not responding")
        self.verb(*words);return types.SimpleNamespace(returncode=0,stdout=b"{}",stderr=b"")
    on_drop=None
    def begin(self,job):return json.loads(self.verb("begin",job))["decision"]
    def receipt(self,job,status):(Path(self.w.config["state_root"])/(job+".json")).write_text(json.dumps({"job_id":job,"status":status}))
    def holder(self):return (json.loads(helper.LOCK.read_text())if helper.LOCK.exists()else{}).get("job_id")
    def test_every_end_of_a_held_job_frees_the_sidekick(self):
        for result,verb in (("passed","end"),("fallback","end"),("cancelled","cancel"),("failed","cancel")):
            self.assertEqual(self.begin(self.X),"accepted")
            self.assertIsNone(self.w.sidekick_release(SETTINGS,{"job_id":self.X},result))
            self.assertEqual(self.sent[-1][0],verb);self.assertIsNone(self.holder())
            self.assertEqual(json.loads(helper.STATUS.read_text())["state"],"idle")
    def test_a_lost_end_is_retried_until_the_sidekick_answers(self):
        self.assertEqual(self.begin(self.X),"accepted");self.down=2
        retry=self.w.sidekick_release({**SETTINGS,"release_retry_seconds":0},{"job_id":self.X},"fallback")
        retry.join(30);self.assertFalse(retry.is_alive())
        self.assertEqual([w[0]for w in self.sent],["end"]*3);self.assertIsNone(self.holder())
    def test_a_retried_end_never_frees_a_hold_another_job_took(self):
        self.assertEqual(self.begin(self.X),"accepted");self.down=1
        # While X's end is lost, the hold passes to Y (as after the sidekick's stale-lock age).
        self.on_drop=lambda:helper.write_json(helper.LOCK,{"job_id":self.Y,"at":time.time()})
        retry=self.w.sidekick_release({**SETTINGS,"release_retry_seconds":0},{"job_id":self.X},"cancelled")
        retry.join(30);self.assertEqual(self.holder(),self.Y);self.assertEqual(self.docker,[["docker","ps","-aq","--filter","label="+helper.LABEL]])
    def test_a_hold_of_a_finished_job_reads_as_free_and_is_repaired(self):
        for status in ("failed","completed","cancelled","interrupted","uncertain","needs_decision"):
            self.assertEqual(self.begin(self.X),"accepted");self.receipt(self.X,status);record={}
            self.assertIsNone(self.w.sidekick_status(SETTINGS,record)["busy"])
            self.assertEqual(record,{"repaired_hold":self.X});self.assertIsNone(self.holder())
            self.assertEqual(json.loads(helper.STATUS.read_text())["state"],"idle")
    def test_a_queued_running_or_unknown_job_keeps_its_hold(self):
        self.assertEqual(self.begin(self.X),"accepted")
        for status in ("queued","running",None):
            if status:self.receipt(self.X,status)
            else:(Path(self.w.config["state_root"])/(self.X+".json")).unlink()
            record={}
            self.assertEqual(self.w.sidekick_status(SETTINGS,record)["busy"]["job_id"],self.X);self.assertEqual(record,{})
            # The guard that stops two jobs sharing the sidekick is unchanged.
            self.assertEqual(self.begin(self.Y),"busy")
        (Path(self.w.config["state_root"])/(self.X+".json")).write_text("{")
        self.assertEqual(self.w.sidekick_status(SETTINGS,{})["busy"]["job_id"],self.X)
    def test_a_new_job_claims_a_sidekick_a_finished_job_left_held(self):
        self.assertEqual(self.begin(self.X),"accepted");self.receipt(self.X,"failed");state={};job={"job_id":self.Y}
        self.w.sidekick_claim(job,SETTINGS,state)
        self.assertTrue(state["held"]);self.assertEqual(self.holder(),self.Y);self.assertEqual(job["sidekick"]["repaired_hold"],self.X)
class ReplayTests(unittest.TestCase):
    """Retained tests replayed on the sidekick: only missing executables are sent; staged hashes must match."""
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name)
        self.app=root/"app";self.app.mkdir();(self.app/"main.rs").write_text("x")
        self.output=root/"output";self.artifacts=self.output/"artifacts";(self.artifacts/"tests").mkdir(parents=True);(self.artifacts/"test-support/debug").mkdir(parents=True)
        (self.artifacts/"tests/a-0123456789abcdef").write_bytes(b"A");(self.artifacts/"test-support/debug/webagent-context-service").write_bytes(b"S")
        import hashlib as h
        self.manifest={"tests":[{"file":"tests/a-0123456789abcdef","sha256":h.sha256(b"A").hexdigest()}],
            "support":{"file":"test-support/debug/webagent-context-service","destination":"target/debug/webagent-context-service","sha256":h.sha256(b"S").hexdigest()}}
        self.w=worker();self.calls=[];self.sent=None;self.held=set();self.error=None
        self.job={"job_id":"2"*8+"-0000-0000-0000-"+"0"*12,"sidekick":{"started_at":time.time()}}
        def phase(job,phase,*args,sidekick=None,**kw):
            self.calls.append(("phase",phase,sidekick.get("output")))
            if self.error:raise self.error
            return "test result: ok. 3 passed; 0 failed\n"
        self.w.phase=phase
    def tearDown(self):self.temp.cleanup()
    def call(self,settings,*words,stdin=None,timeout=0,output_file=None):
        self.calls.append(words[0])
        if words[0]=="status":return json.dumps({"images":["sha256:"+"7"*64]})
        if words[0]=="sync-source":return json.dumps({"sha256":executor.Executor.sidekick_tree(self.app)[1]})
        if words[0]=="have":return json.dumps([x for x in json.loads(stdin)if x not in self.held])
        if words[0]=="put-binaries":self.sent=stdin.read();return "{}"
        if words[0]=="stage-replay":return json.dumps({d:(sha if not self.bad else "0"*64)for sha,d in json.loads(stdin)})
        raise AssertionError(words)
    def run_replay(self,bad=False,state=None):
        self.bad=bad;self.w.sidekick_call=self.call;state={}if state is None else state
        return self.w.sidekick_replay(self.job,self.app,self.output,self.artifacts,self.manifest,SETTINGS,state),state
    def test_replay_sends_only_missing_executables_and_runs_in_the_replay_folder(self):
        logs,_=self.run_replay()
        self.assertIn("replayed on the broker sidekick",logs);self.assertEqual(self.job["sidekick"]["binaries_sent"],2)
        self.assertIn(("phase","test","replay"),self.calls)
        self.held={r["sha256"]for r in self.manifest["tests"]}|{self.manifest["support"]["sha256"]};self.calls.clear()
        self.run_replay();self.assertNotIn("put-binaries",self.calls);self.assertEqual(self.job["sidekick"]["binaries_sent"],0)
    def test_changed_staged_executables_never_run(self):
        with self.assertRaisesRegex(ValueError,"differ from the retained manifest"):self.run_replay(bad=True)
        self.assertNotIn(("phase","test","replay"),self.calls)
    def test_a_disconnect_keeps_replayed_steps(self):
        error=RuntimeError("fixed command failed: test result: ok. 3 passed; 0 failed\n"+executor.SUITE_MARK+"tests/a-0123456789abcdef\n");error.exit_code=255
        self.error=error;state={}
        with self.assertRaises(RuntimeError):self.run_replay(state=state)
        self.assertEqual(state["done"],["tests/a-0123456789abcdef"])
class EarlySuiteTests(unittest.TestCase):
    def test_the_early_script_equals_the_selection_the_manifest_gives(self):
        with tempfile.TemporaryDirectory()as d:
            out=Path(d);w=worker()
            (out/"dependency-metadata.json").write_text(json.dumps({"packages":[{"id":"p","source":None,"manifest_path":"/build/crates/x/Cargo.toml"}]}))
            rows=[{"file":"tests/x-0123456789abcdef","package_id":"p"}]
            early=w.early_suite_argv(out,rows)
            run=[{"file":"tests/x-0123456789abcdef","directory":"/build/crates/x"}]
            self.assertEqual(early,executor.Executor.suite_script(run,[],"--test-threads=8"))
            metadata=out/"t.json"
            metadata.write_text("\n".join(json.dumps(r)for r in [{"reason":"compiler-artifact","executable":"/output/target/debug/deps/x-0123456789abcdef","package_id":"p","profile":{"test":True}},
                {"reason":"compiler-artifact","executable":"/output/target/debug/webagent-mcp","package_id":"p","profile":{"test":False}}]))
            self.assertEqual(executor.Executor.sidekick_test_rows(metadata),[{"file":"tests/x-0123456789abcdef","package_id":"p","source":"target/debug/deps/x-0123456789abcdef"}])
class StagePlaceTests(unittest.TestCase):
    def test_sidekick_phases_get_their_stage_time_and_label(self):
        import test_admin_build as fixtures
        host=fixtures.host
        job={"status":"completed","phase_timings":[
            {"phase":"compile_test","seconds":11,"where":"sidekick","started_at":100},
            {"phase":"test","seconds":130,"where":"sidekick","started_at":120}],
            "execution_history":[{"phase":"compile_release","started_at":100,"elapsed_seconds":17}]}
        spans=host.stage_spans(job)
        self.assertEqual(spans["compile tests"],[100,111]);self.assertEqual(spans["run tests"],[120,250])
        self.assertEqual(host.stage_places(job),{"compile tests":"sidekick","run tests":"sidekick"})
        job["execution_history"].append({"phase":"test","started_at":260,"elapsed_seconds":20})
        self.assertEqual(host.stage_places(job)["run tests"],"sidekick → server")
    def test_the_core_check_beside_the_suite_is_in_no_stage(self):
        import test_admin_build as fixtures
        host=fixtures.host
        core="engine:rust1.90:compile_test:core-v1"
        job={"status":"completed","phase_timings":[
            {"phase":"compile_test","recipe":"engine:rust1.90:compile_test","seconds":11,"where":"sidekick","started_at":100},
            {"phase":"test","seconds":130,"where":"sidekick","started_at":120},
            {"phase":"compile_test","recipe":core,"seconds":43,"where":"sidekick","started_at":121}],
            "execution_history":[{"phase":"compile_test","recipe":core,"started_at":300,"elapsed_seconds":40}]}
        self.assertEqual(host.stage_spans(job)["compile tests"],[100,111])
        self.assertEqual(host.stage_places(job)["compile tests"],"sidekick")
        self.assertEqual(core,executor.CORE_CHECK_RECIPE)
    def test_a_running_replay_is_judged_as_a_replay_once_packaging_starts(self):
        import test_admin_build as fixtures
        job={"operation":"build_deploy","status":"running","started_at":0,
             "phase_timings":[{"phase":"packaging_api","started_at":10,"seconds":30,"outcome":"completed"}],
             "active_phases":[{"phase":"test","started_at":5}]}
        self.assertTrue(fixtures.host.job_progress(job,{},100)["class"].startswith("build_deploy/artifacts-reused/"))
class BootstrapTests(unittest.TestCase):
    def test_update_checks_the_hash_and_keeps_previous_programs(self):
        import sys,hashlib
        with tempfile.TemporaryDirectory()as d:
            bootstrap.CODE=Path(d)/"code";body=b"VERSION=3\n"
            self.assertEqual(bootstrap.current(),bootstrap.FALLBACK)
            for content,ok in ((body,True),(b"other",False)):
                stdin=sys.stdin;sys.stdin=types.SimpleNamespace(buffer=io.BytesIO(content))
                try:
                    if ok:bootstrap.update(hashlib.sha256(body).hexdigest())
                    else:
                        with self.assertRaises(SystemExit):bootstrap.update(hashlib.sha256(body).hexdigest())
                finally:sys.stdin=stdin
            self.assertEqual(bootstrap.current().read_bytes(),body)
# validate() looks up the service and source accounts; the broker's check container has neither (12-21: these
# tests failed on every release with KeyError getpwnam 'webagent-build'), so they get stand-ins.
def stand_in_account(name, uids={}):
    import types
    return types.SimpleNamespace(pw_name=name, pw_uid=uids.setdefault(name, 2300 + len(uids)), pw_gid=2300, pw_dir="/srv/build-home")


class ConfigTests(unittest.TestCase):
    def test_enabled_sidekick_needs_protected_key_paths(self):
        source=(SERVICE/"config.py").read_text()
        self.assertIn('"remote_tests","sidekick","production"',source)
        self.assertEqual(json.loads((SERVICE/"scheduler-defaults.json").read_text())["sidekick"]["enabled"],False)
        self.assertIn('"sidekick.py"',(SERVICE/"install.py").read_text())
    def test_production_release_settings_are_bounded(self):
        config=load("config")
        patcher=unittest.mock.patch.object(config.pwd,"getpwnam",side_effect=stand_in_account);patcher.start();self.addCleanup(patcher.stop)
        defaults=json.loads((SERVICE/"scheduler-defaults.json").read_text())["production"]
        self.assertEqual(defaults,{"sidekick":True,"server_cpus":4,"server_memory_bytes":10*1024**3})
        base={**config.defaults(),"scheduler":{}}
        for policy,ok in (({"sidekick":False},True),({"server_cpus":12,"server_memory_bytes":16*1024**3},True),
                          ({"sidekick":"no"},False),({"server_cpus":0},False),({"server_memory_bytes":1024},False),({"other":1},False)):
            value={**base,"scheduler":{"production":policy}}
            if ok:self.assertEqual(config.validate(value)["scheduler"]["production"],policy)
            else:
                with self.assertRaises(ValueError):config.validate(value)
if __name__=="__main__":unittest.main()
