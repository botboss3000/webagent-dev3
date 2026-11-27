"""Artifact pruner: defers while a build is in a release step, may overlap compile/test steps, never crashes on job records."""
import importlib.util,json,tempfile,unittest
from pathlib import Path
SPEC=importlib.util.spec_from_file_location("artifact_prune",Path(__file__).parents[1]/"build-service/artifact_prune.py")
prune=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(prune)
class BuildBusyTests(unittest.TestCase):
    def busy(self,**job):
        with tempfile.TemporaryDirectory()as root:
            (Path(root)/"0845a771-30b4-4e94-9149-ec723040144f.json").write_text(json.dumps(job))
            return prune.build_busy(Path(root))
    def step(self,name):return {"id":"a"*32,"phase":name,"recipe":"r","started_at":1.0}
    def test_active_steps_are_records_and_compile_or_test_steps_may_overlap(self):
        # The 2026-11-27 crash: active_phases holds dicts; set() of them raised TypeError.
        self.assertIsNone(self.busy(status="running",phase="building_api",active_phases=[self.step("compile_test"),self.step("test")]))
        self.assertIsNone(self.busy(status="running",phase="building_api",active_phases=[]))
    def test_release_steps_and_phases_hold_pruning_back(self):
        self.assertEqual(self.busy(status="running",phase="building_api",active_phases=[self.step("compile_release"),self.step("early_rollback_save")]),
                         "build in a release or rollback phase")
        self.assertEqual(self.busy(status="running",phase="recreating"),"build in a release or rollback phase")
        self.assertEqual(self.busy(status="needs_decision"),"decision-waiting build")
        # An entry it cannot read counts as unsafe.
        self.assertEqual(self.busy(status="running",phase="building_api",active_phases=["compile_test"]),"build in a release or rollback phase")
        self.assertIsNone(self.busy(status="completed",phase="finished",active_phases=[self.step("early_rollback_save")]))
if __name__=="__main__":unittest.main()
