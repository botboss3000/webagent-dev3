"""Phase 1: deterministic starting tier, audit state machine and card records."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "build_audit", Path(__file__).resolve().parents[1] / "build-service/audit.py"
)
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


def finding(criterion, verdict="met", change=""):
    return {"criterion": criterion, "verdict": verdict, "evidence": "checked", "required_change": change}


class StartingTierTests(unittest.TestCase):
    def test_docs_copy_and_styling_start_low(self):
        self.assertEqual(audit.starting_tier(["docs/guide.md", "web/app.css", "web/copy/en.json"])[0], "low")

    def test_ordinary_code_starts_normal(self):
        self.assertEqual(audit.starting_tier(["src/feature.rs", "build-service/audit.py"])[0], "normal")

    def test_each_sensitive_area_starts_high(self):
        for path in ("config/access/policy.settings.json", "src/api/credential_routes.rs",
                     "src/roles.rs", "src/payments/checkout.rs", "src/data/delete_job.rs",
                     "abilities/Administrator/host_admin/tools/build_work/build_work.tool.json"):
            self.assertEqual(audit.starting_tier([path])[0], "high", path)

    def test_mixed_scope_is_high_and_lists_only_sensitive_files(self):
        tier, reasons, files = audit.starting_tier(["docs/a.md", "src/auth_gate.rs"])
        self.assertEqual((tier, files), ("high", ["src/auth_gate.rs"]))
        self.assertIn("permission or role gate", reasons)

    def test_paths_are_normalized(self):
        self.assertEqual(audit.normalize_paths(["./docs//a.md", "docs/a.md"]), ["docs/a.md"])


class StateMachineTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.audit = self.store.create_audit("task-1", "session-1", None, ["docs/a.md"], "docs change")
        self.aid = self.audit["id"]

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def intent(self):
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"title": "Guide"}]})
        return self.store.freeze_intent(
            self.aid, [{"id": "guide", "text": "Write the guide"}], "prebuild-auditor", "raw request"
        )

    def test_build_cannot_start_before_freeze_and_deploy_waits_for_pass(self):
        with self.assertRaisesRegex(audit.AuditError, "frozen"):
            self.store.start_build(self.aid)
        with self.assertRaisesRegex(audit.AuditError, "not passed"):
            self.store.before_deploy(self.aid)
        self.intent()
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")])
        self.store.before_deploy(self.aid)
        self.store.mark_deployed(self.aid, "job-1")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "deployed")

    def test_finding_must_name_a_frozen_criterion(self):
        self.intent()
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.record_verdict(self.aid, "pre", "auditor", "pass",
                                      [finding("invented")])

    def test_three_fix_rounds_then_one_card_per_criterion(self):
        self.intent()
        self.store.start_build(self.aid)
        for _ in range(3):
            result = self.store.record_verdict(
                self.aid, "pre", "prebuild-auditor", "revise", [finding("guide", "not met", "Fix it")]
            )
            self.assertEqual(result["cards_for_user"], [])
        result = self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise", [finding("guide", "not met", "Fix it")]
        )
        self.assertEqual(result["cards_for_user"], ["guide"])
        self.assertEqual(len(self.store.cards(self.aid)), 1)
        self.assertEqual(result["audit"]["held_criteria"], ["guide"])
        self.assertFalse(self.store.deployment_allowed(self.aid))

    def test_ask_holds_and_stop_never_deploys(self):
        self.intent()
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [finding("guide", "unclear", "Clarify")])
        self.assertFalse(self.store.deployment_allowed(self.aid))
        self.store.record_verdict(self.aid, "pre", "auditor", "stop", [finding("guide", "not met", "Stop")])
        self.assertEqual(self.store.snapshot(self.aid)["state"], "stopped")
        self.assertFalse(self.store.deployment_allowed(self.aid))

    def test_timeout_policy_depends_on_tier(self):
        self.intent()
        result = self.store.record_verdict(
            self.aid, "pre", "auditor", "ask", [finding("guide", "unclear")], timed_out=True
        )
        self.assertEqual(result["audit"]["state"], "prebuild_passed")
        regular = self.store.create_audit("task-2", "s2", None, ["src/feature.rs"], "code")
        rid = regular["id"]
        self.store.snapshot_intent(rid, [{"role": "user", "text": "Add feature"}], {"steps": []})
        self.store.freeze_intent(rid, [{"id": "feature", "text": "Add feature"}], "a", "r")
        held = self.store.record_verdict(
            rid, "pre", "auditor", "pass", [finding("feature")], timed_out=True
        )
        self.assertEqual(held["audit"]["state"], "awaiting_user")
        self.assertFalse(self.store.deployment_allowed(rid))

    def test_card_is_tied_to_criterion_has_one_to_four_choices_and_accepts_free_text(self):
        self.intent()
        card = self.store.open_card(self.aid, "guide", "pre", "Which style?", ["Short", "Long"])
        self.assertEqual(card["status"], "open")
        with self.assertRaisesRegex(audit.AuditError, "one of the displayed"):
            self.store.answer_card(card["id"], {"choice": "Other"})
        answered = self.store.answer_card(card["id"], {"choice": "Short", "text": "keep it brief"}, "user-1")
        self.assertEqual(answered["status"], "answered")
        self.assertEqual(answered["outcome"]["choice"], "Short")
        with self.assertRaisesRegex(audit.AuditError, "already answered"):
            self.store.answer_card(card["id"], {"text": "again"})
        with self.assertRaisesRegex(audit.AuditError, "1-4 choices"):
            self.store.open_card(self.aid, "guide", "pre", "Too many?", ["a", "b", "c", "d", "e"])
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.open_card(self.aid, "nope", "pre", "Which?", ["Yes"])

    def test_prebuild_can_only_raise_tier(self):
        raised = self.store.raise_tier(self.aid, "normal", "more than docs")
        self.assertEqual(raised["tier"], "normal")
        raised = self.store.raise_tier(self.aid, "high", "touches a permission edge")
        self.assertEqual(raised["tier"], "high")
        with self.assertRaisesRegex(audit.AuditError, "not lower"):
            self.store.raise_tier(self.aid, "normal", "try to lower")
        self.assertEqual(self.store.snapshot(self.aid)["tier"], "high")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "intent_draft")

    def test_snapshot_hides_auditor_wording_from_the_builder(self):
        self.intent()
        self.store.record_verdict(self.aid, "pre", "auditor", "revise", [finding("guide", "not met", "Fix it")])
        view = self.store.snapshot(self.aid)
        self.assertNotIn("Fix it", repr(view))
        self.assertNotIn("checked", repr(view))


if __name__ == "__main__":
    unittest.main()
