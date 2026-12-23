"""12-20: installs did not wait for checks because the running root host helper was older than the broker (a broker
install does not update it). The broker now says so: a Steward incident and a note on the broker release."""
import tempfile,types,unittest
from pathlib import Path
import test_admin_build as fixtures

host=fixtures.host
RELEASE=Path(host.__file__).with_name("host_helper.py")


class HelperDriftTests(unittest.TestCase):
    def broker(self,body):
        folder=Path(tempfile.mkdtemp());running=folder/"host_helper.py";running.write_bytes(body)
        fake=types.SimpleNamespace(RUNNING_HELPER=running)
        fake.helper_drift=lambda:host.Broker.helper_drift(fake)
        return fake
    def test_a_matching_helper_is_current_and_raises_nothing(self):
        fake=self.broker(RELEASE.read_bytes())
        self.assertTrue(fake.helper_drift()["current"])
        self.assertEqual(host.Broker._helper_incidents(fake,0),{})
    def test_an_older_helper_is_named_on_the_builds_page(self):
        fake=self.broker(b"# an older helper\n")
        drift=fake.helper_drift()
        self.assertFalse(drift["current"]);self.assertIn("host helper is older than the broker",drift["text"])
        incidents=host.Broker._helper_incidents(fake,0)
        (key,incident),=incidents.items()
        self.assertEqual(incident["rule"],"helper_outdated");self.assertTrue(incident["waiting_on_user"])
        self.assertEqual(incident["detail"]["release_sha256"],drift["release_sha256"])
    def test_a_broker_run_from_a_file_descriptor_finds_its_release_helper(self):
        # The live broker runs host.py as /proc/self/fd/N; its release folder is WEBAGENT_BUILD_MODULE_ROOT.
        root=Path(tempfile.mkdtemp());(root/"host_helper.py").write_bytes(b"# the release's helper\n")
        fake=self.broker(b"# an older helper\n")
        from unittest.mock import patch
        with patch.object(host,"__file__","/proc/self/fd/11"),patch.object(host,"_module_root",root):
            drift=fake.helper_drift()
        self.assertFalse(drift["current"]);self.assertIn("host helper is older",drift["text"])
        with patch.object(host,"__file__","/proc/self/fd/11"),patch.object(host,"_module_root",root):
            self.assertTrue(self.broker(b"# the release's helper\n").helper_drift()["current"])
    def test_an_older_file_service_is_named_too(self):
        fake=self.broker(RELEASE.read_bytes())
        folder=Path(tempfile.mkdtemp());fake.RUNNING_FILES=folder/"host_files.py"
        fake.RUNNING_FILES.write_bytes(RELEASE.with_name("host_files.py").read_bytes())
        self.assertTrue(fake.helper_drift()["current"])
        fake.RUNNING_FILES.write_bytes(b"# an older file service\n")
        drift=fake.helper_drift()
        self.assertFalse(drift["current"]);self.assertIn("file service is older",drift["text"])
        (key,incident),=host.Broker._helper_incidents(fake,0).items()
        self.assertIn("File Manager",incident["summary"])
    def test_an_older_helper_and_file_service_are_both_named(self):
        fake=self.broker(b"# an older helper\n")
        folder=Path(tempfile.mkdtemp());fake.RUNNING_FILES=folder/"host_files.py"
        fake.RUNNING_FILES.write_bytes(b"# an older file service\n")
        drift=fake.helper_drift()
        self.assertFalse(drift["current"]);self.assertIn("host helper and host file service are older",drift["text"])
        (key,incident),=host.Broker._helper_incidents(fake,0).items()
        self.assertIn("File Manager",incident["summary"]);self.assertIn("host helper",incident["summary"])
    def test_an_unreadable_helper_is_not_reported(self):
        fake=types.SimpleNamespace(RUNNING_HELPER=Path("/nonexistent/host_helper.py"))
        self.assertIsNone(host.Broker.helper_drift(fake))


if __name__=="__main__":unittest.main()
