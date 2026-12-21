"""12-20: a running release whose config.py drops a key (worker_control under the first C1 text) built the config
an install writes without it, the new release refused that config, and no install could go through. The installer
now carries over the keys the new release's own config.py keeps from the live file (lifecycle.carry_live_keys)."""
import importlib.util,tempfile,types,unittest,unittest.mock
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

    def test_keys_validate_derives_are_never_carried_and_a_validated_config_validates_again(self):
        # 12-21: the stub load() above returned no derived keys, so these tests missed that the real load() returns
        # validate()'s output with service_uid/gid/home and source_uid, which the next validate() refused.
        spec=importlib.util.spec_from_file_location("config_live",Path(__file__).resolve().parents[1]/"build-service/config.py")
        config=importlib.util.module_from_spec(spec);spec.loader.exec_module(config)
        # The service accounts do not exist on a test runner: stand-in accounts only; validate and carry are real.
        uids={}
        def account(name):return types.SimpleNamespace(pw_name=name,pw_uid=uids.setdefault(name,2300+len(uids)),pw_gid=2300,pw_dir="/srv/build-home")
        patcher=unittest.mock.patch.object(config.pwd,"getpwnam",side_effect=account);patcher.start();self.addCleanup(patcher.stop)
        loaded=config.validate(config.defaults())  # the real shape load() returns
        self.assertTrue(set(config.DERIVED_KEYS)<=set(loaded))
        self.assertEqual(config.validate(dict(loaded)),loaded)  # idempotent
        self.reviewed.load=lambda path:loaded;self.reviewed.DERIVED_KEYS=config.DERIVED_KEYS
        # The installer's own view, built as lifecycle.install builds it: load() output kept to the default keys.
        value={k:x for k,x in loaded.items() if k in config.defaults()}
        value["service_dir"]="/var/lib/webagent/development/build-service/releases/"+"0"*64
        merged=lifecycle.carry_live_keys(value,self.reviewed,str(self.live))
        self.assertFalse(set(config.DERIVED_KEYS)&set(merged))
        config.validate(dict(merged))


if __name__=="__main__":unittest.main()
