"""12-21: a scheduler key written by a newer release's installer must not stop an older broker (a rollback, or an older
installer reading the file): validate refuses unknown keys unless the caller tolerates them as a newer release's,
load() tolerates them and names them once, and the install checks tolerate only keys the other release knows."""
import importlib.util,inspect,types,unittest
from pathlib import Path
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
def module(name,path):
    spec=importlib.util.spec_from_file_location(name,path);value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value)
    return value
config=module("newer_keys_config",ROOT/"build-service/config.py")
lifecycle=module("newer_keys_lifecycle",ROOT/"build-service/lifecycle.py")


def settings(**scheduler):
    """A valid installed config, with stand-in accounts (the check container has none)."""
    value=config.defaults(ROOT)
    value.update(instance="development",service_account="webagent-build",source_owner="ar",api_container="webagent-dev-v3",
                 loop_container="webagent-dev-v3-loop",bind_address="127.0.0.1",port=8091,public_origin="http://127.0.0.1:8091",
                 install_root="/var/lib/webagent/development/build-service",service_dir="/var/lib/webagent/development/build-service/releases/"+"0"*64)
    value["scheduler"]={**value.get("scheduler",{}),**scheduler}
    return value


class NewerKeyTests(unittest.TestCase):
    def setUp(self):
        account=types.SimpleNamespace(pw_uid=4001,pw_gid=4001,pw_dir="/home/stand-in",pw_name="stand-in")
        stand_in=patch.object(config.pwd,"getpwnam",return_value=account);stand_in.start();self.addCleanup(stand_in.stop)

    def test_an_unknown_scheduler_key_is_refused_by_name_unless_tolerated(self):
        value=settings(a_future_release_seconds=30)
        with self.assertRaisesRegex(ValueError,"unknown a_future_release_seconds"):config.validate(value)
        for tolerated in (["a_future_release_seconds"],True):
            try:out=config.validate(value,newer_keys=tolerated)
            except ValueError as error:self.fail(error)
            except OSError as error:self.skipTest("host paths: "+str(error)[:80])
            # It passes through unread, so an installer that rewrites the file keeps it.
            self.assertEqual(out["scheduler"]["a_future_release_seconds"],30)
        with self.assertRaisesRegex(ValueError,"unknown typo_key"):
            config.validate(settings(typo_key=1,a_future_release_seconds=30),newer_keys=["a_future_release_seconds"])

    def test_every_key_this_release_reads_is_listed(self):
        defaults=config.scheduler_defaults()
        self.assertFalse(set(defaults)-config.SCHEDULER_KEYS-{"install_drain_seconds"},"a default the key list does not know")

    def test_every_key_in_the_reviewed_defaults_file_is_listed(self):
        """A group that adds a scheduler setting adds it to SCHEDULER_KEYS too, or its own release would refuse it."""
        import json
        reviewed=json.loads((ROOT/"build-service/scheduler-defaults.json").read_text())
        self.assertEqual(sorted(set(reviewed)-config.SCHEDULER_KEYS-{"install_drain_seconds"}),[])

    def test_a_hand_edit_is_checked_strictly(self):
        """lifecycle.py validate (the check before restarting on an edited file) refuses an unknown key; only the
        start tolerates it."""
        self.assertIn("newer_keys=True",str(inspect.signature(config.load)))
        source=inspect.getsource(lifecycle.main)
        self.assertIn('config=cfg.load(args.config,newer_keys=())',source[source.index('args.action=="validate"'):])
        with self.assertRaisesRegex(ValueError,"unknown merge_wiat_seconds"):config.validate(settings(merge_wiat_seconds=5),newer_keys=())

    def test_the_broker_start_tolerates_and_names_newer_keys(self):
        source=inspect.getsource(config.load)
        self.assertIn("validate(json.loads(raw),newer_keys=newer_keys)",source)
        self.assertIn("NEWER_KEYS_SEEN",source)

    def test_install_checks_tolerate_only_what_the_other_release_knows(self):
        newer=types.SimpleNamespace(SCHEDULER_KEYS=config.SCHEDULER_KEYS|{"a_future_release_seconds"})
        calls=[]
        lenient=types.SimpleNamespace(SCHEDULER_KEYS=config.SCHEDULER_KEYS,validate=lambda value,newer_keys=():calls.append(newer_keys))
        value={"scheduler":{"a_future_release_seconds":5,"park_after_minutes":15}}
        self.assertEqual(lifecycle.validate_beside(lenient,value,newer),["a_future_release_seconds"])
        self.assertEqual(calls,[["a_future_release_seconds"]])
        # A key neither release knows is not tolerated: the real validate refuses it.
        calls.clear();self.assertEqual(lifecycle.validate_beside(lenient,{"scheduler":{"typo_key":1}},newer),[])
        self.assertEqual(calls,[[]])
        # An older release without the tolerance validates strictly, as before.
        strict=types.SimpleNamespace(SCHEDULER_KEYS=config.SCHEDULER_KEYS,validate=lambda value:calls.append("strict"))
        calls.clear();self.assertEqual(lifecycle.validate_beside(strict,value,newer),[]);self.assertEqual(calls,["strict"])


if __name__=="__main__":unittest.main()
