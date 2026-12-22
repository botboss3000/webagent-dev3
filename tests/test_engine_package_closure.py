"""Fixed package kernel bounds and Cargo test closure regressions."""
import hashlib,json,tempfile,threading,types,unittest,uuid
from pathlib import Path
from unittest.mock import patch
import test_scheduler_executor as fixtures
module=fixtures.module
class ClosureTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name);self.worker=module.Executor(None,None,{"state_root":str(self.root)})
        self.output=self.root/"output";self.artifacts=self.root/"artifacts";self.artifacts.mkdir();debug=self.output/"target/debug";debug.mkdir(parents=True)
        self.rows=[]
        for name,target,source,kind,test in [("deps/unit-0123456789abcdef","unit","/build/src/lib.rs",["lib"],True),("deps/service-0123456789abcdef","service","/build/crates/context-service/tests/service.rs",["test"],True),("webagent-context-service","webagent-context-service","/build/crates/context-service/src/main.rs",["bin"],False)]:
            path=debug/name;path.parent.mkdir(exist_ok=True);path.write_bytes(b"\x7fELF"+name.encode())
            self.rows.append({"reason":"compiler-artifact","package_id":"official","target":{"name":target,"src_path":source,"kind":kind},"profile":{"test":test},"executable":"/output/target/debug/"+name})
        self.write_metadata()
    def tearDown(self):self.temp.cleanup()
    def write_metadata(self):(self.output/"test-artifacts.json").write_text("".join(json.dumps(row)+"\n"for row in self.rows))
    def test_all_tests_and_exact_debug_support_retained(self):
        manifest=self.worker.retain_test_manifest(self.output,self.artifacts)
        self.assertEqual(len(manifest["tests"]),2);self.assertEqual(manifest["support"]["destination"],"target/debug/webagent-context-service")
        self.assertEqual((self.artifacts/manifest["support"]["file"]).read_bytes(),(self.output/"target/debug/webagent-context-service").read_bytes())
        self.assertEqual(self.worker.test_manifest(self.artifacts),manifest)
        replay=self.root/"replay";self.worker.restore_test_support(replay,self.artifacts,manifest)
        self.assertEqual((replay/"target/debug/webagent-context-service").read_bytes(),(self.output/"target/debug/webagent-context-service").read_bytes())
    def test_missing_official_debug_support_or_integration_rejected(self):
        for removed in (1,2):
            with self.subTest(removed=removed),tempfile.TemporaryDirectory()as dest:
                rows=self.rows;self.rows=[r for i,r in enumerate(rows)if i!=removed];self.write_metadata()
                with self.assertRaisesRegex(ValueError,"provenance"):self.worker.retain_test_manifest(self.output,Path(dest))
                self.rows=rows
    def test_wrong_support_package_or_profile_rejected(self):
        self.rows[-1]["package_id"]="other";self.write_metadata()
        with self.assertRaisesRegex(ValueError,"provenance"):self.worker.retain_test_manifest(self.output,self.artifacts)
    def test_wrong_support_test_profile_rejected(self):
        self.rows[-1]["profile"]["test"]=True;self.write_metadata()
        with self.assertRaises(ValueError):self.worker.retain_test_manifest(self.output,self.artifacts)
    def test_missing_integration_and_extra_runnable_rejected(self):
        manifest=self.worker.retain_test_manifest(self.output,self.artifacts)
        service=self.artifacts/next(item["file"]for item in manifest["tests"]if item["target_name"]=="service");saved=service.read_bytes();service.unlink()
        with self.assertRaisesRegex(ValueError,"changed"):self.worker.test_manifest(self.artifacts)
        service.write_bytes(saved);(self.artifacts/"tests/extra-0123456789abcdef").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError,"inventory"):self.worker.test_manifest(self.artifacts)
    def test_retained_missing_tampered_and_inventory_fail_closed(self):
        manifest=self.worker.retain_test_manifest(self.output,self.artifacts)
        support=self.artifacts/manifest["support"]["file"];original=support.read_bytes();support.chmod(0o755);support.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError,"changed"):self.worker.test_manifest(self.artifacts)
        support.write_bytes(original);support.unlink()
        with self.assertRaisesRegex(ValueError,"changed"):self.worker.test_manifest(self.artifacts)
    def many(self,count=12):
        """The retained closure with count test executables, as a workspace has (102 on 12-21)."""
        for index in range(count):
            name="deps/more%02d-%016x"%(index,index+1);path=self.output/"target/debug"/name;path.write_bytes(b"\x7fELF"+name.encode())
            self.rows.append({"reason":"compiler-artifact","package_id":"official","target":{"name":"more%02d"%index,"src_path":"/build/src/lib.rs","kind":["lib"]},"profile":{"test":True},"executable":"/output/target/debug/"+name})
        self.write_metadata();return self.worker.retain_test_manifest(self.output,self.artifacts)
    def test_each_folder_is_hashed_once(self):
        # 12-21 ea410210: the whole tests folder was hashed again for each of its files, 36.9 s twice per reusing release.
        whole=module.Executor.artifact_hashes;hashed=[]
        def counted(folder):hashed.append(folder.name);return whole(folder)
        with patch.object(module.Executor,"artifact_hashes",staticmethod(counted)):
            manifest=self.many();self.assertEqual([],hashed)  # keeping them hashes each file alone
            self.assertEqual(self.worker.test_manifest(self.artifacts),manifest)
        self.assertEqual(["debug","tests"],sorted(hashed))
        self.assertEqual({item["file"].removeprefix("tests/"):item["sha256"]for item in manifest["tests"]},whole(self.artifacts/"tests"))
    def test_a_changed_file_anywhere_in_the_test_folder_is_still_refused(self):
        manifest=self.many()
        for item in manifest["tests"]:
            path=self.artifacts/item["file"];saved=path.read_bytes();path.chmod(0o755)
            path.write_bytes(saved[:-1]+bytes([saved[-1]^1]))  # same size, one bit
            with self.assertRaisesRegex(ValueError,"Retained test output changed"):self.worker.test_manifest(self.artifacts)
            path.write_bytes(saved)
        self.assertEqual(self.worker.test_manifest(self.artifacts),manifest)
        first=self.artifacts/manifest["tests"][0]["file"];target=self.root/"elsewhere";target.write_bytes(first.read_bytes());first.unlink();first.symlink_to(target)
        with self.assertRaises(ValueError):self.worker.test_manifest(self.artifacts)
class PackageTests(unittest.TestCase):
    def run_package(self,first=None,last=None):
        cap=4026531840;identity="a"*64;calls=[];finished=[];entries=[];stats=iter([first or {"container_id":identity,"memory_max":cap,"swap_max":0,"oom_kills":0},last or {"container_id":identity,"memory_max":cap,"swap_max":0,"oom_kills":0}])
        resources=types.SimpleNamespace(enabled=True,lock=threading.RLock(),rows={},attached=lambda *a:None)
        def enter(name,*args,**kwargs):resources.rows[name]={};entries.append(kwargs)
        resources.enter=enter
        def command(argv,**kwargs):calls.append(argv);return identity if argv[1]=="create"else""
        def request(args):
            if args["operation"]=="identity":return {"container_id":identity,"state":"created","phase":"package"}
            if args["operation"]=="seal":
                if args["expected_id"]!=identity:raise AssertionError("Wrong seal identity")
                return {"container_id":identity,"unit_swap_max":0}
            if args["operation"]!="stats":raise AssertionError("Unexpected resource request")
            return next(stats)
        runner=types.SimpleNamespace(command=command,resource_request=request,job_context=types.SimpleNamespace(),resource_progress=lambda _:None)
        worker=module.Executor(runner,resources,{"instance":"dev","state_root":"/tmp"});worker.finish_phase=lambda *args:finished.append(args)
        job={"job_id":str(uuid.uuid4()),"package_memory_cap":cap}
        with patch.object(module.subprocess,"run"):
            try:
                with worker.packager(job,"api"):calls.append(["work"])
            finally:self.calls=calls;self.finished=finished;self.entries=entries;self.job=job
    def test_kernel_cap_precedes_work_and_bounded_admission(self):
        self.run_package();create=self.calls[0]
        self.assertEqual(create[create.index("--memory")+1],"4026531840");self.assertEqual(create[create.index("--memory-swap")+1],"4026531840")
        self.assertEqual(self.entries[0],{"timeout":600,"hard_cap":4026531840});self.assertTrue(self.finished[-1][-1]);self.assertEqual(self.job["package_cap_outcomes"][0]["outcome"],"completed")
    def test_wrong_ancestor_or_swap_rejects_before_build(self):
        for bad in ({"container_id":"b"*64,"memory_max":4026531840,"swap_max":0},{"container_id":"a"*64,"memory_max":4026531840,"swap_max":1}):
            with self.assertRaises(ValueError):self.run_package(first=bad)
            self.assertNotIn(["work"],self.calls);self.assertFalse(self.finished[-1][-1])
    def test_oom_never_success_or_learning(self):
        with self.assertRaisesRegex(RuntimeError,"OOM"):self.run_package(last={"container_id":"a"*64,"memory_max":4026531840,"swap_max":0,"oom_kills":1,"oom_events":1})
        self.assertFalse(self.finished[-1][-1]);self.assertEqual(self.job["package_cap_outcomes"][0]["outcome"],"oom")

    def test_event_only_oom_never_success_or_learning(self):
        with self.assertRaisesRegex(RuntimeError,"OOM"):self.run_package(last={"container_id":"a"*64,"memory_max":4026531840,"swap_max":0,"oom_kills":0,"oom_events":1})
        self.assertFalse(self.finished[-1][-1]);self.assertEqual(self.job["package_cap_outcomes"][0]["outcome"],"oom")
