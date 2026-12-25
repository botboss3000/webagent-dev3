"""Host helper install gate, step 2 (warning only): an install with no passed front check on exactly its bytes is noted, never refused."""
import hashlib,json,tempfile,unittest
from pathlib import Path
from test_host_helper import helper_module,operator_name
class UncheckedInstallTests(unittest.TestCase):
    TREE="ab"*32
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name)
        self.code=root/"jobs/coordination/trees"/self.TREE/"v3/build-service";self.code.mkdir(parents=True)
        (self.code/"host.py").write_bytes(b"code");(self.code/"__pycache__").mkdir()
        self.front=root/"install/build-service/front-checks";config=root/"build.json"
        config.write_text(json.dumps({"install_root":str(root/"install/build-service"),"state_root":str(root/"jobs")}))
        profile={**helper_module.DEFAULTS,"state":str(root/"state"),"build_config":str(config),"operator_account":operator_name()}
        self.helper=helper_module.Helper(profile,clock=lambda:1000.0,runner=lambda *a,**k:None)
    def tearDown(self):self.temp.cleanup()
    def write(self,**front):
        self.front.mkdir(parents=True,exist_ok=True);(self.front/(self.TREE+".json")).write_text(json.dumps(front))
    def digest(self,body=b"code"):return hashlib.sha256(b"host.py\0"+body+b"\0").hexdigest()
    def receipt(self,passed=True,body=b"code",merged=()):
        """The receipt lifecycle.front_check writes, with its real key names (code_sha256 = code digest:tests digest)."""
        return dict(tree=self.TREE,code_sha256=self.digest(body)+":"+"0"*32,changed=["host.py"],merged=list(merged),
                    tests=["test_host_helper"],at=1000.0,passed=passed)
    def test_missing_front_check_file_warns_and_names_why(self):
        warning=self.helper.unchecked_install(self.TREE)
        self.assertIn("no front-check result",warning);self.assertIn("install-front-check not installed yet",warning)
    def test_passed_check_on_the_same_bytes_gives_no_warning(self):
        self.write(**self.receipt());self.assertIsNone(self.helper.unchecked_install(self.TREE))
    def test_other_bytes_warn(self):
        self.write(**self.receipt());(self.code/"host.py").write_bytes(b"changed")
        self.assertIn("other bytes",self.helper.unchecked_install(self.TREE))
    def test_failed_check_warns(self):
        self.write(**self.receipt(passed=False));self.assertIn("did not pass",self.helper.unchecked_install(self.TREE))
    def test_stacked_install_compares_the_merged_bytes(self):
        merged=self.front.parent/"merged"/self.TREE;merged.mkdir(parents=True);(merged/"host.py").write_bytes(b"stacked")
        self.write(**self.receipt(body=b"stacked",merged=["other-tree"]));self.assertIsNone(self.helper.unchecked_install(self.TREE))
        (merged/"host.py").write_bytes(b"moved on");self.assertIn("stacked",self.helper.unchecked_install(self.TREE))
    def test_unreadable_result_warns_never_raises(self):
        self.front.mkdir(parents=True);(self.front/(self.TREE+".json")).write_text("{not json")
        self.assertIn("could not be read",self.helper.unchecked_install(self.TREE))
    def test_stacked_without_merged_copy_says_so(self):
        self.write(**self.receipt(merged=["other-tree"]))
        self.assertIn("no merged copy",self.helper.unchecked_install(self.TREE))
    def test_digest_matches_lifecycle_code_digest(self):
        """unchecked_install copies lifecycle.code_digest: one folder must give one digest, or every install warns."""
        import importlib.util
        spec=importlib.util.spec_from_file_location("icw_lifecycle",Path(__file__).resolve().parents[1]/"build-service/lifecycle.py")
        lifecycle=importlib.util.module_from_spec(spec);spec.loader.exec_module(lifecycle)
        (self.code/"other.py").write_bytes(b"more");(self.code/"host.cpython-314.pyc").write_bytes(b"bytecode")
        self.write(**self.receipt());front=json.loads((self.front/(self.TREE+".json")).read_text())
        front["code_sha256"]=lifecycle.code_digest(self.code)+":"+"0"*32;self.write(**front)
        self.assertIsNone(self.helper.unchecked_install(self.TREE))
        # Night S (B1): the helper reads the folder without following links, so a link only warns (stage() refuses it).
        (self.code/"link.py").symlink_to(self.code/"host.py")
        self.assertIn("symbolic link",self.helper.unchecked_install(self.TREE))
    def test_bytecode_is_left_out_as_the_staged_copy_leaves_it_out(self):
        """Review 12-25: the staged copy holds no .pyc, so a top-level .pyc in the folder must not change the digest."""
        self.write(**self.receipt());self.assertIsNone(self.helper.unchecked_install(self.TREE))
        (self.code/"host.cpython-314.pyc").write_bytes(b"bytecode");self.assertIsNone(self.helper.unchecked_install(self.TREE))
if __name__=="__main__":unittest.main()
