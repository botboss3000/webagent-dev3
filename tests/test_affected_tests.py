"""An unfiltered check=test runs only the tests its change can affect; a release never does (README "Affected tests"). Real
source files on disk, package metadata in Cargo's own shape, and the real suite selection and evidence_test."""
import importlib.util,json,tempfile,threading,types,unittest,uuid
from pathlib import Path
from unittest.mock import Mock
ROOT=Path(__file__).resolve().parents[1]
def load(name,file):
    spec=importlib.util.spec_from_file_location(name,ROOT/"build-service"/file);module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
executor=load("affected_executor","executor.py");config=load("affected_config","config.py")
E=executor.Executor
# folder: (source, path dependencies, extra targets)
CRATES={"":("fn main(){}",["crates/shop","crates/chat"],[]),
    "crates/base":("pub fn base(){}",[],[]),
    "crates/shop":("use base::base;",["crates/base"],[]),
    "crates/chat":('// docs/guide.md explains this\npub fn chat(){}',[],[]),
    "crates/runner":('fn t(){Command::new("helper-program")}',[],[]),
    "crates/helper":("fn main(){}",[],["helper-program"]),
    "crates/pages":('const PAGE:&str="web/pages/a.js";',[],[])}
def package_id(folder):return "id:"+(folder or"root")
def name(folder):return folder.split("/")[-1]or"app"


class AffectedTests(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup);self.root=Path(temp.name)
        self.app=self.root/"app";self.output=self.root/"output";self.output.mkdir();self.packages=[]
        for folder,(source,uses,programs)in CRATES.items():self.crate(folder,source,uses,programs)
        self.scheduler={}
        runner=types.SimpleNamespace(execution_source_digest=lambda root:"d",job_context=threading.local(),resource_progress=lambda job:None)
        self.worker=E(runner,None,{"state_root":str(self.root/"state"),"scheduler":self.scheduler});(self.root/"state").mkdir()
        self.worker.test_pass_key=lambda blob,row,*rest:row["file"].replace("/","-")
    def crate(self,folder,source,uses=(),programs=(),kinds=None):
        path=self.app/folder/"src/lib.rs";path.parent.mkdir(parents=True,exist_ok=True);path.write_text(source)
        self.packages.append({"id":package_id(folder),"name":name(folder),"source":None,"manifest_path":str(Path("/build")/folder/"Cargo.toml"),
            "dependencies":[{"name":name(u),"path":"/build/"+u,"kind":(kinds or{}).get(u)}for u in uses]+[{"name":"serde"}],
            "targets":[{"name":name(folder),"kind":["lib"],"test":True},*({"name":p,"kind":["bin"],"test":True}for p in programs)]})
        (self.output/"dependency-metadata.json").write_text(json.dumps({"packages":[*self.packages,{"id":"x","name":"serde","source":"registry"}]}))
    def job(self,*changed,**more):
        return {"job_id":str(uuid.uuid4()),"operation":"check","check_task":"test","changed_paths":["v3/"+c for c in changed],**more}
    def ran(self,*changed,**more):
        found=self.worker.affected_tests(self.job(*changed,**more),self.app,self.output)
        return found["packages"]if found["scope"]=="affected"else found["reason"]
    def rows(self):
        return [{"file":"tests/%s-%016x"%(name(f),n),"package_id":package_id(f),"sha256":"a"*64}for n,f in enumerate(CRATES)]

    def test_a_rust_change_reaches_its_package_and_everything_that_uses_it(self):
        self.assertEqual(["app","base","shop"],self.ran("crates/base/src/lib.rs"))
        self.assertEqual(["app","shop"],self.ran("crates/shop/src/removed.rs"))
        self.assertEqual(["app"],self.ran("src/lib.rs"))
        # A package that starts a program of another one, without a Cargo dependency.
        self.assertEqual(["helper","runner"],self.ran("crates/helper/src/lib.rs"))
        found=self.worker.affected_tests(self.job("crates/shop/src/lib.rs"),self.app,self.output)
        self.assertEqual(["base","chat","helper","pages","runner"],found["left_for_release"])
    def test_development_and_build_dependencies_count(self):
        self.crate("crates/late","pub fn l(){}",["crates/pages","crates/chat"],kinds={"crates/pages":"dev","crates/chat":"build"})
        self.assertEqual(["late","pages"],self.ran("crates/pages/src/lib.rs"))
        self.assertEqual(["app","chat","late"],self.ran("crates/chat/Cargo.toml"))
    def test_another_file_reaches_who_names_it_or_its_folder_and_who_lists_folders(self):
        self.assertEqual(["pages"],self.ran("web/pages/a.js"));self.assertEqual(["pages"],self.ran("web/other.css"))
        self.assertEqual(["app","chat"],self.ran("crates/chat/src/text.md"))     # its own package may include it
        # Only a comment names the guide: nothing shows who reads it, so everything runs.
        self.assertIn("nothing shows which tests read docs/guide.md",self.ran("docs/guide.md"))
        self.crate("crates/base",'fn all(p:&Path){std::fs::read_dir(p);}')
        self.packages.pop(1)
        (self.output/"dependency-metadata.json").write_text(json.dumps({"packages":self.packages}))
        (self.app/"crates/shop/src/lib.rs").write_text('fn t(){base::all(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))}')
        self.assertEqual(["app","shop"],self.ran("docs/guide.md"))               # the caller hands the lister the tree
    def test_whatever_cannot_be_placed_runs_the_full_suite(self):
        for path in ("Cargo.toml","Cargo.lock","build.rs","Dockerfile",".cargo/config.toml"):
            self.assertIn("shared build file",self.ran("crates/shop/src/lib.rs",path))
        self.assertIn("not known",self.ran())
        self.assertIn("outside the application",self.worker.affected_tests({**self.job(),"changed_paths":["ui/x.js"]},self.app,self.output)["reason"])
        self.assertIn("own change",self.ran("src/lib.rs",check_source="published"))
        (self.output/"dependency-metadata.json").unlink()
        self.assertIn("could not be worked out",self.ran("src/lib.rs"))
    def test_only_a_check_leaves_programs_out_and_both_suite_scripts_agree(self):
        job=self.job("crates/shop/src/lib.rs");job["affected_tests"]=self.worker.affected_tests(job,self.app,self.output)
        manifest={"tests":self.rows(),"support":{"sha256":"b"*64}}
        chosen=self.worker.test_selection(job,b"",self.app,self.output,manifest,run_all=True)
        self.assertEqual({"app","shop"},{row["file"][6:-17]for row in chosen["run"]});self.assertIn("--workspace --locked --offline --doc",chosen["argv"][2])
        self.assertEqual(chosen["argv"],self.worker.early_suite_argv(self.output,self.rows(),job))
        for other in ({"operation":"build_deploy"},{"check_task":"early_release"},{"check_task":"merge_precheck"}):
            whole=self.worker.test_selection({**job,**other},b"",self.app,self.output,manifest,run_all=True)
            self.assertEqual(len(CRATES),len(whole["run"]))
        # A program that cannot be placed: the whole suite, and the record says so.
        manifest["tests"][0]["file"]="tests/odd";whole=self.worker.test_selection(job,b"",self.app,self.output,manifest,run_all=True)
        self.assertEqual(["cargo","test","--workspace"],whole["argv"][:3]);self.assertEqual("full",job["affected_tests"]["scope"])
    def check(self,job):
        worker=self.worker;ran=[]
        def phase(job,phase_name,kind,source,output,argv,profile,*args,**kwargs):
            if phase_name=="test":ran.append(argv[2]);return "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
            return "ok\n"
        worker.phase=phase;worker.sidekick=Mock(return_value=None);worker.retain_test_manifest=Mock(return_value={"tests":self.rows(),"support":{}})
        worker.test_proof=lambda blob,job=None:{"source_sha256":"same"};worker.runner.execution_application_blob=lambda blob:blob
        metadata=(self.output/"dependency-metadata.json").read_text()
        def dependencies(job,application,output,**kwargs):(output/"dependency-metadata.json").write_text(metadata);return ""
        worker.dependencies=dependencies
        def extract(root,blob):
            import shutil
            shutil.copytree(self.app,root/"v3")
        log=worker.check(job,b"","test",3600,extract)
        (self.root/"state"/(job["job_id"]+".json")).write_text(json.dumps({**job,"status":"completed"}))
        return log,ran
    def test_the_check_says_what_it_ran_and_is_never_taken_as_a_full_suite(self):
        job=self.job("crates/shop/src/lib.rs",lease_until=0);log,ran=self.check(job)
        self.assertEqual(1,len(ran));self.assertIn("tests/shop-",ran[0]);self.assertNotIn("tests/chat-",ran[0])
        self.assertIn("2 of 7 packages",log);self.assertIn("left for the release",log)
        self.assertEqual("affected",job["evidence_check"]["tests"])
        self.assertFalse((self.root/"state/test-pass-ledger").exists()and list((self.root/"state/test-pass-ledger").iterdir()))
        # The same change again: reused. The same source as another change, or with the setting off: runs.
        self.assertEqual([],self.check(self.job("crates/shop/src/lib.rs",lease_until=0))[1])
        self.assertIn("tests/chat-",self.check(self.job("crates/chat/src/lib.rs",lease_until=0))[1][0])
        self.scheduler["check_reactions"]={"affected_tests":False}
        job=self.job("crates/shop/src/lib.rs",lease_until=0);log,ran=self.check(job)
        self.assertIn("tests/chat-",ran[0]);self.assertIn("affected_tests is off",log);self.assertEqual("release_suite",job["evidence_check"]["tests"])
    def test_a_reused_result_says_what_the_first_check_ran(self):
        first=self.job("crates/shop/src/lib.rs",lease_until=0);self.check(first)
        again=self.job("crates/shop/src/lib.rs",lease_until=0);self.assertEqual([],self.check(again)[1])
        self.assertEqual("affected",again["affected_tests"]["scope"]);self.assertEqual(first["affected_tests"],again["affected_tests"])
        self.assertEqual({"tests":"affected","reused_from":first["job_id"]},again["evidence_check"])
        # A receipt that does not say what it ran never counts as the full suite.
        receipt=self.root/"state"/(first["job_id"]+".json");kept=json.loads(receipt.read_text());kept.pop("affected_tests");receipt.write_text(json.dumps(kept))
        silent=self.job("crates/shop/src/lib.rs",lease_until=0);self.assertEqual([],self.check(silent)[1])
        self.assertEqual(("affected","affected"),(silent["affected_tests"]["scope"],silent["evidence_check"]["tests"]))
        # A full run stays a full run.
        first=self.job("Cargo.lock",lease_until=0);self.assertIn("tests/chat-",self.check(first)[1][0])
        again=self.job("Cargo.lock",lease_until=0);self.assertEqual([],self.check(again)[1])
        self.assertEqual(("full","release_suite"),(again["affected_tests"]["scope"],again["evidence_check"]["tests"]))
    def test_the_setting_is_on_by_default_live_and_a_switch(self):
        self.assertIs(True,config.scheduler_defaults()["check_reactions"]["affected_tests"])
        self.assertIn("check_reactions",config.ADOPT_KEYS)


if __name__=="__main__":unittest.main()
