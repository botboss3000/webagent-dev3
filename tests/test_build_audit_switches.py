"""Per-stage build audit on/off switches: a switched-off stage is skipped and recorded as skipped, never passed."""
import importlib.util
import json
from pathlib import Path
import tempfile
import threading
import types
import unittest

ROOT = Path(__file__).resolve().parents[1]


def module(name, relative):
    spec = importlib.util.spec_from_file_location(name, ROOT / relative)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


audit = module("build_audit_switches", "build-service/audit.py")
host = module("build_host_switches", "build-service/host.py")

ON = {"prebuild": True, "postbuild": True, "second": True, "docs": True}


def never(*_args, **_kwargs):
    raise AssertionError("a switched-off stage must not launch an auditor")


class SwitchReadTests(unittest.TestCase):
    def test_switches_are_read_live_and_unreadable_files_keep_auditing_on(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "build-audit.json"
            self.assertEqual(audit.stage_switches(path), ON)
            path.write_text("not json")
            self.assertEqual(audit.stage_switches(path), ON)
            path.write_text(json.dumps({"enabled": {"prebuild": False, "postbuild": True, "second": False, "docs": True}}))
            self.assertEqual(audit.stage_switches(path), {"prebuild": False, "postbuild": True, "second": False, "docs": True})
            # A change to the file applies to the next read, with no restart.
            path.write_text(json.dumps({"enabled": dict(ON)}))
            self.assertEqual(audit.stage_switches(path), ON)

    def test_the_live_config_holds_one_switch_per_stage(self):
        value = json.loads((ROOT / "config/system/build-audit.json").read_text())
        self.assertEqual(set(value["enabled"]), set(audit.AUDIT_STAGES))


class SkipTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def building(self, paths=("src/a.rs",)):
        aid = self.store.create_audit("task-1", "session-1", None, list(paths), "change")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Fix it"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "fix", "text": "Fix it"}], "broker", "frozen")
        self.store.start_build(aid, "a" * 64)
        return aid

    def verdicts(self, aid):
        return [(row["stage"], row["verdict"]) for row in
                self.store.db.execute("SELECT stage, verdict FROM verdicts WHERE audit_id=? ORDER BY created_at", (aid,))]

    def broker(self, stages, job=None):
        fake = types.SimpleNamespace(
            audit=self.store, lock=threading.RLock(), jobs={"j1": job} if job else {},
            _save=lambda _job: None, _audit_config=lambda: {"prebuild": "agent-pre", "docs": "agent-docs"},
            _audit_stages=lambda: stages, _audit_enqueue_register=never, _audit_enqueue_launch=never,
            _docs_store=never)
        fake._audit_note_skipped = lambda j, s: host.Broker._audit_note_skipped(fake, j, s)
        fake._audit_job = lambda a: host.Broker._audit_job(fake, a)
        return fake

    def test_a_switched_off_prebuild_launches_no_auditor(self):
        fake = self.broker(dict(ON, prebuild=False))
        fake._audit_config = never
        self.assertIsNone(host.Broker._audit_enqueue_launch(fake, "audit-1", "prebuild"))

    def test_a_skipped_prebuild_is_recorded_as_skipped_and_lets_the_release_deploy(self):
        aid = self.building()
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1}
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker(dict(ON, prebuild=False), job), job))
        self.assertEqual(job["audit_skipped"], ["prebuild"])
        self.assertEqual(self.verdicts(aid), [("pre", "skipped")])
        row = self.store._audit(aid)
        self.assertEqual((row["state"], row["prebuild_verdict"]), ("prebuild_passed", "skipped"))

    def test_with_prebuild_on_the_gate_still_holds_for_the_auditor(self):
        aid = self.building()
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1, "cancel_request": True}
        self.assertFalse(host.Broker._audit_deploy_allowed(self.broker(ON, job), job))
        self.assertNotIn("audit_skipped", job)
        self.assertEqual(self.verdicts(aid), [])

    def test_post_and_second_stages_switched_off_complete_a_high_tier_audit_as_skipped(self):
        aid = self.building(["config/access/policy.json"])
        self.store.record_verdict(aid, "pre", "agent-pre", "pass", [{"criterion": "fix", "verdict": "met",
                                  "evidence": "ok", "required_change": "", "user_input_needed": False}])
        self.store.mark_deployed(aid, "j1")
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1}
        host.Broker._audit_advance(self.broker(dict(ON, postbuild=False, second=False), job), aid)
        self.assertEqual(self.store._audit(aid)["state"], "complete")
        self.assertEqual(self.verdicts(aid)[-2:], [("post", "skipped"), ("second", "skipped")])
        self.assertEqual(job["audit_skipped"], ["postbuild", "second"])

    def test_a_skip_is_refused_outside_its_stage(self):
        aid = self.building()
        with self.assertRaisesRegex(audit.AuditError, "post stage cannot be skipped in state building"):
            self.store.skip_stage(aid, "post")

    def test_docs_review_switched_off_queues_nothing_and_marks_the_job(self):
        job = {"job_id": "j1", "changed_paths": ["build-service/audit.py"]}
        host.Broker._docs_release_launch(self.broker(dict(ON, docs=False)), job)
        self.assertEqual(job["audit_skipped"], ["docs"])


if __name__ == "__main__":
    unittest.main()
