"""A docs-only release skips the post-deploy served-UI check; any other change still runs it."""
import sys,unittest
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parent))
import test_admin_build as fixtures

class DocsOnlyReleaseUiCheckTests(unittest.TestCase):
    def test_docs_only_release_makes_no_served_ui_request(self):
        with patch.object(fixtures.host.http.client,"HTTPConnection",side_effect=AssertionError("served UI fetched")):
            fixtures.host.Runner.verify_ui(None,["v3/docs/build-audit.md","v3/docs/index.md"])
    def test_a_non_docs_path_still_checks_the_served_ui(self):
        for changed in (["v3/docs/a.md","v3/ui/a.css"],["v3/docs/notes.txt"],[]):
            with patch.object(fixtures.host.http.client,"HTTPConnection",side_effect=RuntimeError("fetched")):
                with self.assertRaisesRegex(RuntimeError,"fetched"):fixtures.host.Runner.verify_ui(None,changed)

class RefusedBeginCreatesNoTaskTests(unittest.TestCase):
    """#203: a begin the broker refuses must not leave a task behind under its label."""
    def broker(self,folder):
        from types import SimpleNamespace
        from unittest.mock import Mock
        return SimpleNamespace(_incoming_lease=Mock(),work_dir=Path(folder),work={},
                               scheduler=Mock(failed_release=Mock(return_value=False),write_record=Mock()),
                               handle=Mock(side_effect=LookupError("created")))
    def call(self,broker,**extra):
        request={"name":"build_work","trusted":{"user_id":"admin"},"workspace":"session-1"}
        args={"action":"begin","broker_id":"new","label":"docs-never-block","summary":"One outcome.","request_id":"begin-req-01",**extra}
        return fixtures.host.Broker.broker_arguments(broker,request,args)
    def test_unsupported_begin_argument_is_refused_before_the_task_exists(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            broker=self.broker(folder)
            with self.assertRaisesRegex(ValueError,"unsupported: expected_inputs_sha256"):
                self.call(broker,expected_inputs_sha256=None)
            broker.handle.assert_not_called();self.assertEqual({},broker.work)
            # The corrected retry with the same label reaches task creation instead of "already used".
            with self.assertRaisesRegex(LookupError,"created"):self.call(broker)
            broker.handle.assert_called_once()

if __name__=="__main__":unittest.main()
