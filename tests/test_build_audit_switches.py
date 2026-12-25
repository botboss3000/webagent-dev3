"""Build audit stages with no auditor assigned (None on the Builds page) are passed over silently: no verdict, no job mark, no worker text."""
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
OFF = {"prebuild": False, "postbuild": False, "second": False, "docs": False}


def never(*_args, **_kwargs):
    raise AssertionError("a stage with no auditor must not launch one")


class StageReadTests(unittest.TestCase):
    def test_a_stage_runs_only_while_an_auditor_is_assigned_and_is_read_live(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "build-audit.json"
            self.assertEqual(audit.stage_switches(path), OFF)
            path.write_text("not json")
            self.assertEqual(audit.stage_switches(path), OFF)
            path.write_text(json.dumps({"prebuild": "", "postbuild": "agent-post", "second": "", "docs": "agent-docs"}))
            self.assertEqual(audit.stage_switches(path), {"prebuild": False, "postbuild": True, "second": False, "docs": True})
            # A change to the file applies to the next read, with no restart.
            path.write_text(json.dumps({"prebuild": "a", "postbuild": "b", "second": "c", "docs": "d"}))
            self.assertEqual(audit.stage_switches(path), ON)

    def test_a_docs_only_setting_keeps_docs_reviews_but_audits_no_build(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "build-audit.json"
            path.write_text(json.dumps({"prebuild": "", "postbuild": "", "second": "", "docs": "agent-docs"}))
            config = audit.assignments(path)
            self.assertEqual(config["docs"], "agent-docs")
            item = {"user_id": "t480"}
            fake = types.SimpleNamespace(_audit_config=lambda: config)
            self.assertFalse(host.Broker._audit_applies(fake, item))
            fake = types.SimpleNamespace(_audit_config=lambda: dict(config, postbuild="agent-post"))
            self.assertTrue(host.Broker._audit_applies(fake, item))

    def test_the_live_config_has_no_separate_switches(self):
        value = json.loads((ROOT / "config/system/build-audit.json").read_text())
        self.assertNotIn("enabled", value)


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
        return [(row["stage"], row["verdict"], row["auditor"]) for row in
                self.store.db.execute("SELECT stage, verdict, auditor FROM verdicts WHERE audit_id=? ORDER BY created_at", (aid,))]

    def broker(self, stages, job=None, config=None):
        config = config if config is not None else {"prebuild": "agent-pre", "docs": "agent-docs"}
        fake = types.SimpleNamespace(
            audit=self.store, lock=threading.RLock(), jobs={"j1": job} if job else {},
            _save=lambda _job: None, _audit_config=lambda: config,
            _audit_stages=lambda: stages, _audit_enqueue_register=never, _audit_enqueue_launch=never,
            _docs_store=never)
        fake._audit_skip_unassigned = lambda audit_id: host.Broker._audit_skip_unassigned(fake, audit_id)
        fake.work = {}
        fake._audit_operator_item = lambda audit_id: host.Broker._audit_operator_item(fake, audit_id)
        fake._audit_gate = lambda *a, **k: host.Broker._audit_gate(fake, *a, **k)
        fake._audit_hold_clock = lambda job, gate: host.Broker._audit_hold_clock(fake, job, gate)
        return fake

    def test_a_role_with_no_auditor_launches_none(self):
        fake = self.broker(dict(ON, prebuild=False), config={"prebuild": None, "postbuild": "agent-post"})
        self.assertIsNone(host.Broker._audit_enqueue_launch(fake, "audit-1", "prebuild"))

    def test_a_prebuild_with_no_auditor_leaves_no_verdict_and_lets_the_release_deploy(self):
        aid = self.building()
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1}
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker(dict(ON, prebuild=False), job), job))
        self.assertNotIn("audit_skipped", job)
        self.assertEqual(self.verdicts(aid), [])
        row = self.store._audit(aid)
        self.assertEqual((row["state"], row["prebuild_verdict"]), ("prebuild_passed", "skipped"))

    def test_with_a_prebuild_auditor_the_gate_still_holds_for_it(self):
        aid = self.building()
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1, "cancel_request": True}
        self.assertFalse(host.Broker._audit_deploy_allowed(self.broker(ON, job), job))
        self.assertNotIn("audit_skipped", job)
        self.assertEqual(self.verdicts(aid), [])

    def test_post_and_second_with_no_auditor_complete_a_high_tier_audit_silently(self):
        aid = self.building(["config/access/policy.json"])
        self.store.record_verdict(aid, "pre", "agent-pre", "pass", [{"criterion": "fix", "verdict": "met",
                                  "evidence": "ok", "required_change": "", "user_input_needed": False}])
        self.store.mark_deployed(aid, "j1")
        job = {"job_id": "j1", "audit_id": aid, "user_id": "builder", "created_at": 1}
        host.Broker._audit_advance(self.broker(dict(ON, postbuild=False, second=False), job), aid)
        self.assertEqual(self.store._audit(aid)["state"], "complete")
        self.assertEqual([row[:2] for row in self.verdicts(aid)], [("pre", "pass")])
        self.assertNotIn("audit_skipped", job)

    def test_a_release_with_no_postbuild_auditor_is_not_asked_for_evidence(self):
        aid = self.building()
        self.store.record_verdict(aid, "pre", "agent-pre", "pass", [{"criterion": "fix", "verdict": "met",
                                  "evidence": "ok", "required_change": "", "user_input_needed": False}])
        self.store.mark_deployed(aid, "j1")
        job = {"job_id": "j1", "audit_id": aid, "task_id": "task-1"}
        self.assertIsNone(host.Broker._audit_evidence_next(self.broker(dict(ON, postbuild=False)), job))
        self.assertIn("Missing: fix", host.Broker._audit_evidence_next(self.broker(ON), job))

    def test_a_skip_is_refused_outside_its_stage(self):
        aid = self.building()
        with self.assertRaisesRegex(audit.AuditError, "post stage cannot be skipped in state building"):
            self.store.skip_stage(aid, "post")

    def test_docs_review_with_no_auditor_queues_nothing_and_leaves_no_mark(self):
        job = {"job_id": "j1", "changed_paths": ["build-service/audit.py"]}
        host.Broker._docs_release_launch(self.broker(ON, config={"prebuild": "agent-pre", "docs": None}), job)
        self.assertNotIn("audit_skipped", job)

    def test_with_no_auditor_at_all_a_release_is_not_marked(self):
        job = {"job_id": "j1", "changed_paths": ["build-service/audit.py"]}
        fake = self.broker(OFF)
        fake._audit_config = lambda: None
        host.Broker._docs_release_launch(fake, job)
        self.assertNotIn("audit_skipped", job)


if __name__ == "__main__":
    unittest.main()
