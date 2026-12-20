"""Test-skip shadow mode: the traced suite script, the narrow pass key, the would-skip record and its summary.
Nothing here skips a test; the suite's steps, markers and exit status stay as they were."""
import hashlib,importlib.util,io,json,os,re,shlex,shutil,subprocess,tarfile,tempfile,types,unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("shadow_executor",ROOT/"build-service/executor.py")
executor=importlib.util.module_from_spec(spec);spec.loader.exec_module(executor)
E=executor.Executor
A="tests/a-fedcba9876543210";B="tests/b-1111111111111111";R="tests/webagent_v3-0123456789abcdef"


def selection(run=(A,B,R)):
    entries=[{"file":f,"directory":"/build"if f==R else"/build/crates/"+f[6]}for f in run]
    return {"argv":E.suite_script(entries,[],"--test-threads=8"),"run":[{"file":f,"key":"k"}for f in run],"skipped":[]}


class TracedScriptTests(unittest.TestCase):
    def test_trace_adds_lines_but_keeps_steps_and_markers(self):
        plain,steps=E.sidekick_suite_argv(selection(),3)
        traced,traced_steps=E.sidekick_suite_argv(selection(),3,True)
        self.assertEqual(steps,traced_steps)
        marks=lambda text:[l for l in text.split("\n")if l.startswith("echo '"+executor.SUITE_MARK)]
        self.assertEqual(marks(plain[2]),marks(traced[2]))
        lines=traced[2].split("\n")
        self.assertEqual(lines[0],"set -e");self.assertTrue(lines[1].startswith("rm -rf /output/test-trace"))
        self.assertIn("export WT_LOG=/output/test-trace/a-fedcba9876543210.log LD_PRELOAD=$wt",lines)
        self.assertIn("export WT_LOG=/output/test-trace/webagent_v3-0123456789abcdef.log LD_PRELOAD=$wt;",traced[2])
        # The shim compiles before the lane starts; the trace is packed after the last marker.
        self.assertLess(traced[2].index("cc -shared"),traced[2].index(" & "if " & "in traced[2]else"&\n"))
        self.assertEqual(lines[-1].split(" ")[0],"(cd");self.assertEqual(lines[-2],"unset LD_PRELOAD WT_LOG")
        # The doctests are never traced; the sequential selection the sidekick compares is untouched.
        self.assertFalse(any("WT_LOG"in l and"--doc"in l for l in lines))
    def run_script(self,fail=None,cc=True):
        """The traced lane script under sh with stand-in executables that read workspace files."""
        argv,steps=E.sidekick_suite_argv(selection(),3,True)
        folder=Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree,folder,True)
        build=folder/"build";out=folder/"output";bin_=folder/"bin";(build/"crates/a").mkdir(parents=True);(build/"crates/b").mkdir(parents=True)
        out.mkdir();bin_.mkdir();(build/"config").mkdir();(build/"config/x.json").write_text("{}");(build/"data").mkdir();(build/"data/one").write_text("1")
        reads={A:"cat ../../config/x.json >/dev/null",B:"ls ../../data >/dev/null; [ -e ../../config/none.json ] || :",R:"cat config/x.json >/dev/null"}
        for step,body in reads.items():
            rc=1 if step==fail else 0
            (bin_/step[6:]).write_text("#!/bin/sh\n%s\necho \"test result: %s. 1 passed; %d failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.50s\"\nexit %d\n"%(body,"FAILED"if rc else"ok",rc,rc))
        text=argv[2].replace("/output/artifacts/tests/","sh "+str(bin_)+"/").replace("/output",str(out)).replace("/build",str(build))
        text=text.replace("cargo test --workspace --locked --offline --doc -- --test-threads=3",'echo "doctests preload=[${LD_PRELOAD:-}] log=[${WT_LOG:-}]"')
        text=re.sub(r'export LD_LIBRARY_PATH="[^"]*"',"export LD_LIBRARY_PATH=x",text).replace("/tmp/suite-lane-0.log",str(folder/"lane.log"))
        text=text.replace("/tmp/wt.",str(folder/"wt."))
        if not cc:text=text.replace("cc -shared","false -shared")
        done=subprocess.run(["sh","-c",text],capture_output=True,text=True,timeout=60,env={**os.environ,"WT_ROOT":str(build)})
        return done,out,build,steps
    @unittest.skipUnless(shutil.which("cc"),"needs a C compiler, as the compiler image has")
    def test_the_shim_records_each_executable_and_the_suite_still_passes(self):
        done,out,build,steps=self.run_script()
        self.assertEqual(done.returncode,0,done.stderr[-2000:])
        self.assertEqual(E.sidekick_partial(done.stdout,steps)[1],steps)
        logs=E.trace_archive(out/"test-trace.tar");self.assertIsNotNone(logs)
        paths={step:E.trace_paths(text.replace(str(build),"/build"))for step,text in logs.items()}
        self.assertIn("r",paths[A]["config/x.json"]);self.assertIn("d",paths[B]["data"]);self.assertIn("s",paths[B]["config/none.json"])
        self.assertIn("config/x.json",paths[R])
        # The doctests ran without the shim (no trace variables).
        self.assertIn("doctests preload=[] log=[]",done.stdout)
    @unittest.skipUnless(shutil.which("cc"),"needs a C compiler")
    def test_a_failing_step_fails_the_suite_exactly_as_before(self):
        done,out,build,steps=self.run_script(fail=B)
        self.assertNotEqual(done.returncode,0);self.assertEqual(E.sidekick_partial(done.stdout,steps)[1],["doctests",A])
        self.assertFalse((out/"test-trace.tar").exists())
    def test_without_a_compiler_the_suite_runs_untraced(self):
        done,out,build,steps=self.run_script(cc=False)
        self.assertEqual(done.returncode,0,done.stderr[-2000:]);self.assertEqual(E.sidekick_partial(done.stdout,steps)[1],steps)
        self.assertIsNone(E.trace_archive(out/"test-trace.tar"))
    def test_only_each_executable_runs_with_the_shim(self):
        """Walk the executed script: the doctests, every marker and every line after a step run without LD_PRELOAD."""
        for side in (0,3):
            argv,steps=E.sidekick_suite_argv(selection(),side,True);preload=False
            for line in argv[2].split("\n"):
                if line.startswith("export WT_LOG="):preload=True;continue
                if line=="unset LD_PRELOAD WT_LOG":preload=False;continue
                step=E.suite_step(line)
                if step and step!="doctests":self.assertTrue(preload,line);continue
                if step=="doctests"or line.startswith("echo ")or line.startswith("if wait")or line.startswith("(cd /output/test-trace"):
                    self.assertFalse(preload,line)
    @unittest.skipUnless(shutil.which("cc"),"needs a C compiler")
    def test_the_shim_writes_each_path_once_per_process(self):
        folder=Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree,folder,True)
        (folder/"wt.c").write_text(executor.TRACE_SHIM);(folder/"build").mkdir();(folder/"build/x").write_text("x")
        subprocess.run(["cc","-shared","-fPIC","-O2","-o",str(folder/"wt.so"),str(folder/"wt.c"),"-ldl"],check=True)
        # One process opens the same file 200 times (python3 is dynamically linked, like the test executables).
        code="import os\nfor _ in range(200):open(os.environ['WT_ROOT']+'/x').read()"
        subprocess.run(["python3","-c",code],check=True,env={**os.environ,"LD_PRELOAD":str(folder/"wt.so"),"WT_ROOT":str(folder/"build"),"WT_LOG":str(folder/"log")})
        lines=(folder/"log").read_text().splitlines()
        self.assertEqual(lines.count("r "+str(folder/"build/x")),1);self.assertEqual(len(lines),len(set(lines)))
    def test_trace_paths_normalise_and_keep_only_the_workspace(self):
        text="r /build/crates/a/../../config/x.json\ns /build/config/x.json\nd /build/data\nr /tmp/other\nr /buildx/y\n"
        self.assertEqual(E.trace_paths(text),{"config/x.json":"rs","data":"d"})


class ShadowRecordTests(unittest.TestCase):
    def setUp(self):
        self.folder=Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree,self.folder,True)
        self.app=self.folder/"app";(self.app/"config").mkdir(parents=True);(self.app/"config/x.json").write_text("{}");(self.app/"data").mkdir()
        self.worker=executor.Executor(types.SimpleNamespace(),None,{"state_root":str(self.folder/"state"),"scheduler":{"test_skip_shadow":True}})
        self.worker.test_proof=lambda blob:{"policy":"p","toolchain":"t","executor_sha256":"changes at every install","source_sha256":"s"}
        self.manifest={"tests":[{"file":A,"sha256":"a"*64},{"file":B,"sha256":"b"*64}]}
    def run_release(self,traces=None,first_done=None,passed=True,sha_b="b"*64):
        output=self.folder/("out-"+os.urandom(4).hex());output.mkdir()
        if traces is not None:
            with tarfile.open(output/"test-trace.tar","w")as tar:
                for name,body in {**{"test-trace/"+k[6:]+".log":v for k,v in traces.items()},"test-trace/.enabled":""}.items():
                    data=body.encode();info=tarfile.TarInfo(name);info.size=len(data);tar.addfile(info,io.BytesIO(data))
        self.manifest["tests"][1]["sha256"]=sha_b
        sel=selection((A,B));text="".join("finished in 2.0s\n@@sidekick-step-passed %s\n"%s for s in(["doctests",A,B]if passed else first_done or[]))
        job={"job_id":os.urandom(16).hex()}
        return self.worker.record_test_skip_shadow(job,b"",self.app,output,sel,self.manifest,text,first_done,passed),job
    def test_unchanged_files_would_skip_and_a_changed_or_listed_folder_does_not(self):
        traces={A:"r /build/config/x.json\n",B:"d /build/data\ns /build/config/none.json\n"}
        first,_=self.run_release(traces)
        self.assertEqual((first["would_skip"],first["traced"]),(0,True))
        second,_=self.run_release(traces)
        self.assertEqual(second["would_skip"],2);self.assertEqual(second["would_save_seconds"],4.0)
        # A file it read changes, a file appears in a folder it listed, a file it checked for is created.
        (self.app/"config/x.json").write_text("{\"changed\":1}")
        third,_=self.run_release(traces)
        rows={e["file"]:e for e in third["entries"]}
        self.assertFalse(rows[A]["would_skip"]);self.assertIn("config/x.json",rows[A]["reason"]);self.assertTrue(rows[B]["would_skip"])
        (self.app/"data/new").write_text("");self.assertFalse({e["file"]:e for e in self.run_release(traces)[0]["entries"]}[B]["would_skip"])
        self.run_release(traces);(self.app/"config/none.json").write_text("")
        self.assertFalse({e["file"]:e for e in self.run_release(traces)[0]["entries"]}[B]["would_skip"])
    def test_a_directory_opened_without_opendir_counts_by_its_listing(self):
        """walkdir, ignore and glob open a folder with openat and list it with fdopendir: logged as r, not d."""
        traces={A:"r /build/data\n",B:""}
        self.run_release(traces);self.assertEqual(self.run_release(traces)[0]["would_skip"],2)
        (self.app/"data/new").write_text("")
        self.assertFalse({e["file"]:e for e in self.run_release(traces)[0]["entries"]}[A]["would_skip"])
    def test_two_entries_with_one_identity_do_not_judge_each_other_on_this_run(self):
        """Proof run aba506b0: the first of two identical executables wrote its record before the second was judged."""
        self.manifest["tests"][1]["sha256"]="a"*64
        first,_=self.run_release({A:"",B:""},sha_b="a"*64)
        self.assertEqual(first["would_skip"],0)
    def test_a_changed_executable_or_an_untraced_run_records_no_skip_basis(self):
        traces={A:"",B:""}
        self.run_release(traces)
        self.assertEqual({e["file"]:e["would_skip"]for e in self.run_release(None,sha_b="c"*64)[0]["entries"]},{A:True,B:False})
        # A run without traces evaluates but records nothing new: B is still unknown.
        self.assertFalse({e["file"]:e for e in self.run_release(None,sha_b="c"*64)[0]["entries"]}[B]["would_skip"])
    def test_a_would_skip_that_then_fails_is_counted_as_a_wrong_skip(self):
        self.run_release({A:"",B:""})
        result,job=self.run_release(None,first_done=["doctests",A],passed=False)
        self.assertEqual(result["wrong_skips"],[{"file":B,"outcome":"failed"}])
        self.assertEqual({e["file"]:e["outcome"]for e in result["entries"]},{A:"passed",B:"failed"})
        flake,_=self.run_release(None,first_done=["doctests",A],passed=True)
        self.assertEqual(flake["wrong_skips"],[{"file":B,"outcome":"failed_then_passed_on_rerun"}])
        summary=executor.shadow_summary(self.folder/"state")
        self.assertEqual((summary["releases"],summary["wrong_skips"]),(3,2));self.assertEqual(summary["wrong_skip_list"][0]["job_id"],job["job_id"])
        self.assertEqual(summary["would_skip"],4)
    def test_the_executor_hash_is_not_part_of_the_narrow_key(self):
        one=self.worker.shadow_identity(b"","a"*64,[])
        self.worker.test_proof=lambda blob:{"policy":"p","toolchain":"t","executor_sha256":"another install","source_sha256":"x"}
        self.assertEqual(one,self.worker.shadow_identity(b"","a"*64,[]))
        self.worker.test_proof=lambda blob:{"policy":"p","toolchain":"other","executor_sha256":"x","source_sha256":"x"}
        self.assertNotEqual(one,self.worker.shadow_identity(b"","a"*64,[]))
    def test_off_records_nothing_and_errors_never_raise(self):
        self.worker.config["scheduler"]={"test_skip_shadow":False}
        job={"job_id":"j"};self.assertIsNone(self.worker.record_test_skip_shadow(job,b"",self.app,self.folder,selection((A,)),self.manifest,"",None,True))
        self.assertNotIn("test_skip_shadow",job)
        self.worker.config["scheduler"]={"test_skip_shadow":True};job={"job_id":"k"};self.worker.test_skip_shadow=lambda *a:1/0
        self.assertIsNone(self.worker.record_test_skip_shadow(job,b"",self.app,self.folder,selection((A,)),self.manifest,"",None,True))
        self.assertIn("ZeroDivisionError",job["test_skip_shadow"]["error"])


class SettingTests(unittest.TestCase):
    def test_the_setting_is_a_boolean_default_off(self):
        spec=importlib.util.spec_from_file_location("shadow_config",ROOT/"build-service/config.py")
        config=importlib.util.module_from_spec(spec);spec.loader.exec_module(config)
        self.assertIs(config.scheduler_defaults()["test_skip_shadow"],False)
        with self.assertRaises(ValueError):config.validate({**config.defaults(),"scheduler":{**config.scheduler_defaults(),"test_skip_shadow":"no"}})

    def test_the_live_switch_wins_per_job_and_needs_no_restart(self):
        with tempfile.TemporaryDirectory()as state:
            worker=executor.Executor(types.SimpleNamespace(),None,{"state_root":state,"scheduler":{}})
            self.assertFalse(worker.shadow_on({"task_id":"t"}))
            executor.shadow_switch(state,"task","proof-task",reason="first real run")
            self.assertTrue(worker.shadow_on({"task_id":"proof-task"}));self.assertFalse(worker.shadow_on({"task_id":"other"}))
            job={"task_id":"other"};self.assertFalse(worker.shadow_on(job))
            executor.shadow_switch(state,"on");self.assertTrue(worker.shadow_on({"task_id":"other"}))
            # A job decides once, so its suite and its record agree even if the switch changes meanwhile.
            self.assertFalse(worker.shadow_on(job))
            executor.shadow_switch(state,"off");self.assertFalse(worker.shadow_on({"task_id":"x"}));self.assertFalse(worker.shadow_on({"task_id":"proof-task"}))
            # Off wins over the installed setting too, until cleared.
            worker.config["scheduler"]={"test_skip_shadow":True};self.assertFalse(worker.shadow_on({"task_id":"y"}));worker.config["scheduler"]={}
            executor.shadow_switch(state,"clear");self.assertIsNone(executor.shadow_switch(state,"status")["switch"])
            worker.config["scheduler"]={"test_skip_shadow":True};self.assertTrue(worker.shadow_on({"task_id":"x"}))
            with self.assertRaises(ValueError):executor.shadow_switch(state,"task","bad id;")


if __name__=="__main__":unittest.main()
