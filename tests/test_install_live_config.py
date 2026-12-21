"""12-20: a running release whose config.py drops a key (worker_control under the first C1 text) built the config
an install writes without it, the new release refused that config, and no install could go through. The installer
now carries over the keys the new release's own config.py keeps from the live file (lifecycle.carry_live_keys)."""
import importlib.util,tempfile,types,unittest
from pathlib import Path

spec=importlib.util.spec_from_file_location("lifecycle_live_config",Path(__file__).resolve().parents[1]/"build-service/lifecycle.py")
lifecycle=importlib.util.module_from_spec(spec);spec.loader.exec_module(lifecycle)


class CarryLiveKeysTests(unittest.TestCase):
    def setUp(self):
        self.live=Path(tempfile.mkdtemp())/"build-service.json";self.live.write_text("{}")
        self.read=[]
        def load(path):
            self.read.append(path)
            return {"instance":"live","worker_control":"/var/lib/control.sock","scheduler":{"x":1}}
        self.reviewed=types.SimpleNamespace(load=load)
    def test_a_key_the_running_installer_dropped_is_kept_from_the_live_file(self):
        value={"instance":"development","service_dir":"/new","scheduler":{"y":2}}
        merged=lifecycle.carry_live_keys(value,self.reviewed,str(self.live))
        self.assertEqual(merged["worker_control"],"/var/lib/control.sock")
        # The installer's own values win: they set the new release's service_dir and instance.
        self.assertEqual((merged["instance"],merged["service_dir"],merged["scheduler"]),("development","/new",{"y":2}))
        self.assertEqual(self.read,[str(self.live)])  # read by the NEW release's config.py
    def test_without_a_live_file_the_value_is_unchanged(self):
        value={"instance":"development"}
        self.assertEqual(lifecycle.carry_live_keys(value,self.reviewed,None),value)
        self.assertEqual(lifecycle.carry_live_keys(value,self.reviewed,str(self.live)+".missing"),value)
        self.assertEqual(self.read,[])
    def test_a_key_the_new_release_retired_is_not_brought_back(self):
        # The new release's load() leaves out what it retired, so nothing it does not read is added.
        self.reviewed.load=lambda path:{"instance":"live"}
        self.assertEqual(lifecycle.carry_live_keys({"instance":"d"},self.reviewed,str(self.live)),{"instance":"d"})


if __name__=="__main__":unittest.main()
