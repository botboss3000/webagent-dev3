"""Changed live settings files are promoted before the new containers start, and rolled back with them."""
import json,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures
host=fixtures.host
LIVE=json.dumps({"version":1,"files":["config/*/*.json"]})
def blob(limit):
    return fixtures.context(extra={"v3/live-files.json":LIVE,"v3/config/access/limits.json":json.dumps({"max_connected":limit}),"v3/README.md":"r"})
class SettingsPromotionTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();root=Path(self.temp.name)
        self.checkout=root/"code";(self.checkout/"config/access").mkdir(parents=True)
        self.file=self.checkout/"config/access/limits.json";self.file.write_text(json.dumps({"max_connected":256}))
        self.runner=host.Runner.__new__(host.Runner);self.runner.source=self.checkout
        self.config=patch.object(host,"CONFIG",{**host.CONFIG,"state_root":str(root/"jobs")});self.config.start()
    def tearDown(self):
        self.config.stop();self.temp.cleanup()
    def test_promote_then_rollback_restores_the_previous_bytes(self):
        before,after=blob(256),blob(384)
        self.runner.promote_settings(before,after,["v3/config/access/limits.json"],before,"j1")
        self.assertEqual(json.loads(self.file.read_text()),{"max_connected":384})
        self.assertEqual(self.runner.restore_settings("j1"),["v3/config/access/limits.json"])
        self.assertEqual(json.loads(self.file.read_text()),{"max_connected":256})
        # The final promotion after a healthy start finds the file already promoted (no conflict).
        self.runner.promote_settings(before,after,["v3/config/access/limits.json"],before,"j2")
        self.assertEqual(host.release.promote_checkout(self.checkout,before,after,["v3/config/access/limits.json"],host.context_digest,standalone=True,base_blob=before),0)
    def test_rollback_keeps_mode_owner_and_group_and_a_bad_record_is_an_error_not_a_guess(self):
        import os
        before,after=blob(256),blob(384);self.file.chmod(0o664);info=self.file.stat()
        self.runner.promote_settings(before,after,["v3/config/access/limits.json"],before,"j4")
        self.assertEqual(self.runner.promoted_settings_left("j4"),["v3/config/access/limits.json"])
        self.runner.restore_settings("j4");again=self.file.stat()
        self.assertEqual((again.st_mode&0o777,again.st_uid,again.st_gid),(0o664,info.st_uid,info.st_gid))
        self.assertEqual(self.runner.promoted_settings_left("j4"),[])
        record=Path(host.CONFIG["state_root"])/"execution"/"j4"/"settings-before.json";record.write_text("{")
        with self.assertRaises(ValueError):self.runner.restore_settings("j4")
        with self.assertRaises(ValueError):self.runner.promoted_settings_left("j4")
    def test_rollback_never_overwrites_a_later_edit(self):
        before,after=blob(256),blob(384)
        self.runner.promote_settings(before,after,["v3/config/access/limits.json"],before,"j3")
        self.file.write_text(json.dumps({"max_connected":500}))
        self.assertEqual(self.runner.restore_settings("j3"),[])
        self.assertEqual(json.loads(self.file.read_text()),{"max_connected":500})
        self.assertEqual(self.runner.restore_settings("never-promoted"),[])
    def test_only_live_config_files_of_an_isolated_release_count(self):
        broker=host.Broker.__new__(host.Broker)
        job={"isolated":True,"changed_paths":["v3/config/access/limits.json","v3/README.md"]}
        self.assertEqual(broker._changed_settings(job,blob(384)),["v3/config/access/limits.json"])
        self.assertEqual(broker._changed_settings({**job,"changed_paths":["v3/README.md"]},blob(384)),[])
        self.assertEqual(broker._changed_settings({**job,"isolated":False},blob(384)),[])
    def test_settings_are_promoted_after_the_stop_and_before_any_start(self):
        source=(Path(__file__).parents[1]/"build-service/host.py").read_text()
        stop=source.index('self.runner.stop(TARGETS[0])');promote=source.index('self.runner.promote_settings(')
        start=source.index('self.runner.start(name)',promote);self.assertLess(stop,promote);self.assertLess(promote,start)
        self.assertNotIn('self.runner.start(name)',source[stop:promote])
        self.assertIn("promoting_settings",host.AUTO_RESTORE_PHASES)
        # Both the automatic and the operator restore pass through _reconcile: settings first, guarded, then the
        # checkout check (which leaves out only files still holding this job's promoted bytes).
        publication=(Path(__file__).parents[1]/"build-service/ui_publication.py").read_text()
        body=publication[publication.index("    def _reconcile(self,job,args,digest):"):]
        self.assertLess(body.index("restore_settings("),body.index("checkout_matches(before,changed)"))
        self.assertIn('except Exception as error:job["settings_restore_error"]',body)
        self.assertIn("except Exception:left=set()",body)
if __name__=="__main__":unittest.main()
