"""Artifact pruner: defers while a build is in a release step, may overlap compile/test steps, never crashes on job records."""
import importlib.util,json,os,tempfile,unittest,unittest.mock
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
class CloseoutHoldTests(unittest.TestCase):
    def plan(self,now,task=None,job=None):
        """A completed isolated release finished at t=0 whose files are older than the age grace."""
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);jid="0845a771-30b4-4e94-9149-ec723040144f";key="a"*64
            for path in (root/jid,root/"coordination/trees"/key):path.mkdir(parents=True);os.utime(path,(0,0))
            jobs={jid:{"job_id":jid,"status":"completed","isolated":True,"finished_at":0,**(job or {})},
                  "b"*8:{"job_id":"b"*8,"status":"completed","isolated":True,"finished_at":now},"c"*8:{"job_id":"c"*8,"status":"completed","isolated":True,"finished_at":now}}
            items={key:{"task_id":"docs","status":"closed","job_id":jid,"finished_at":0,**(task or {})}}
            # Real files dated t=0 (12-21: a Path.stat stub carrying only st_mtime broke exists()/is_symlink() under the
            # check container's Python 3.12, whose pathlib reads st_mode through stat()).
            return {p.name for p in prune.plan(root,items,jobs,[],now,grace=86400)},prune.closeout_holds(items,jobs,now,86400)
    def test_a_pending_closeout_keeps_its_release_files_until_the_grace_ends(self):
        kept,held=self.plan(7300)
        self.assertEqual(kept,set());self.assertEqual(list(held.values()),["docs"])
        removed,held=self.plan(86401)
        self.assertEqual(removed,{"0845a771-30b4-4e94-9149-ec723040144f","a"*64});self.assertEqual(held,{})
    def test_released_waived_or_abandoned_closeouts_are_not_held(self):
        for task,job in [({}, {"write_claim_release":{"commit":"d"*40}}),({"closeout_waived":{"by":"broker"}},{}),({"status":"abandoned"},{})]:
            self.assertEqual(self.plan(7300,task,job)[1],{},(task,job))
if __name__=="__main__":unittest.main()
