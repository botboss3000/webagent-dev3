"""Phase 1: deterministic starting tier, audit state machine and card records."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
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


class PostBuildTests(unittest.TestCase):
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
        self.store.freeze_intent(
            self.aid, [{"id": "guide", "text": "Write the guide"}], "prebuild-auditor", "raw request"
        )

    def deployed(self):
        self.intent()
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")])
        self.store.mark_deployed(self.aid, "job-1")

    def test_auditor_spec_is_separate_and_read_only(self):
        spec = audit.auditor_spec("postbuild", model="frontier-model", family="family-a")
        self.assertEqual(spec["ability"], "postbuild_audit")
        self.assertEqual(spec["tools"], ["postbuild_audit_verdict"])
        self.assertEqual(spec["write_tools"], [])
        self.assertTrue(spec["read_only"])
        self.assertIn("never edit source", spec["instructions"])
        self.assertEqual(spec["model"], "frontier-model")
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            audit.auditor_spec("nope")

    def test_register_auditor_checks_role_ability_model_and_replaces(self):
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            self.store.register_auditor(self.aid, "prebuild", "agent-1", "postbuild_audit", "model-x")
        with self.assertRaisesRegex(audit.AuditError, "must use the postbuild_audit ability"):
            self.store.register_auditor(self.aid, "postbuild", "agent-1", "prebuild_audit", "model-x")
        with self.assertRaisesRegex(audit.AuditError, "model is required"):
            self.store.register_auditor(self.aid, "postbuild", "agent-1", "postbuild_audit", "  ")
        first = self.store.register_auditor(
            self.aid, "postbuild", "agent-1", "postbuild_audit", "model-x", "family-a"
        )
        self.assertEqual((first["agent_id"], first["family"]), ("agent-1", "family-a"))
        second = self.store.register_auditor(
            self.aid, "postbuild", "agent-2", "postbuild_audit", "model-y"
        )
        self.assertEqual(second["agent_id"], "agent-2")
        self.assertEqual([row["agent_id"] for row in self.store.auditors(self.aid)], ["agent-2"])

    def test_postbuild_flow_needs_registered_auditor_and_evidence_for_every_criterion(self):
        self.deployed()
        with self.assertRaisesRegex(audit.AuditError, "register the postbuild auditor"):
            self.store.start_postbuild(self.aid)
        self.store.register_auditor(self.aid, "postbuild", "agent-1", "postbuild_audit", "model-x")
        with self.assertRaisesRegex(audit.AuditError, "missing for criteria: guide"):
            self.store.start_postbuild(self.aid)
        saved = self.store.submit_evidence(
            self.aid, "guide", "Verified the guide renders", [{"check": "ui"}]
        )
        self.assertEqual(saved["checks"], [{"check": "ui"}])
        started = self.store.start_postbuild(self.aid)
        self.assertEqual(started["state"], "postbuilding")
        result = self.store.record_verdict(
            self.aid, "post", "postbuild-auditor", "pass", [finding("guide")]
        )
        self.assertEqual(result["audit"]["state"], "complete")
        view = self.store.snapshot(self.aid)
        self.assertEqual(view["postbuild_verdict"], "pass")
        self.assertEqual(view["auditors"][0]["role"], "postbuild")
        self.assertEqual(view["evidence"][0]["criterion"], "guide")

    def test_evidence_requires_frozen_criterion_valid_text_and_started_build(self):
        self.intent()
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.submit_evidence(self.aid, "invented", "something")
        with self.assertRaisesRegex(audit.AuditError, "after build work starts"):
            self.store.submit_evidence(self.aid, "guide", "too early")
        self.store.start_build(self.aid)
        with self.assertRaisesRegex(audit.AuditError, "1-4000"):
            self.store.submit_evidence(self.aid, "guide", "x" * 4001)
        with self.assertRaisesRegex(audit.AuditError, "list or object"):
            self.store.submit_evidence(self.aid, "guide", "checked", "text")


class PostbuildAbilityPackageTests(unittest.TestCase):
    PACKAGE = Path(__file__).resolve().parents[1] / "abilities/Core/postbuild_audit"

    def run_runner(self, request):
        completed = subprocess.run(
            [sys.executable, "-I", "-B", str(self.PACKAGE / "runner.py")],
            input=json.dumps(request), capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        return json.loads(completed.stdout)

    def test_package_matches_isolated_loader_contract(self):
        manifest = json.loads((self.PACKAGE / "plugin.json").read_text())
        ability = json.loads((self.PACKAGE / "postbuild_audit.json").read_text())
        schemas = json.loads((self.PACKAGE / "schemas.json").read_text())
        self.assertEqual(manifest["id"], "postbuild_audit")
        self.assertEqual(manifest["dispatch"], "isolated")
        self.assertEqual(manifest["protocol"], 1)
        self.assertEqual(manifest["interface"], 1)
        self.assertEqual(manifest["runtime"], "python3")
        self.assertEqual(manifest["entrypoint"], "runner.py")
        self.assertEqual(manifest["effect"], "write")
        self.assertEqual(manifest["build"]["toolchain"], "image-python3")
        names = [item["name"] for item in schemas]
        self.assertEqual(manifest["tools"], names)
        self.assertEqual(ability["tools"], names)
        self.assertEqual(len(names), len(set(names)))
        for schema in schemas:
            self.assertEqual(schema["type"], "function")
            self.assertEqual(schema["parameters"]["type"], "object")
            self.assertIs(schema["parameters"]["additionalProperties"], False)
        for path in manifest["build"]["inputs"] + manifest["build"]["assets"]:
            self.assertTrue((self.PACKAGE / path).is_file(), path)

    def test_runner_returns_canonical_verdict(self):
        request = {
            "protocol": 1, "invocation_id": "inv-1", "tool": "postbuild_audit_verdict",
            "arguments": {
                "criteria": [{"id": "guide", "text": "Write the guide"}],
                "verdict": "pass",
                "findings": [{"criterion": "guide", "verdict": "met", "evidence": " checked ",
                              "required_change": "", "user_input_needed": False}],
            },
        }
        result = self.run_runner(request)
        self.assertEqual((result["protocol"], result["invocation_id"], result["status"]),
                         (1, "inv-1", "success"))
        output = result["output"]
        self.assertEqual(output["verdict"], "pass")
        self.assertEqual(output["findings"][0]["evidence"], "checked")
        self.assertEqual(output["criteria_covered"], ["guide"])
        self.assertEqual(output["unmet_criteria"], [])

    def test_runner_refuses_inconsistent_or_unmapped_verdicts(self):
        criteria = [{"id": "guide", "text": "Write the guide"}]
        base = {"protocol": 1, "invocation_id": "inv-2", "tool": "postbuild_audit_verdict"}

        def refused(verdict, finding_item):
            result = self.run_runner({**base, "arguments": {
                "criteria": criteria, "verdict": verdict, "findings": [finding_item]}})
            self.assertEqual(result["status"], "failed")
            self.assertEqual(result["invocation_id"], "inv-2")
            return result["output"]["error"]

        self.assertIn("pass cannot include a not met", refused("pass", {
            "criterion": "guide", "verdict": "not met", "evidence": "missing",
            "required_change": "Write it", "user_input_needed": False}))
        self.assertIn("revise needs a not met finding", refused("revise", {
            "criterion": "guide", "verdict": "met", "evidence": "ok",
            "required_change": "", "user_input_needed": False}))
        self.assertIn("frozen intent record", refused("pass", {
            "criterion": "invented", "verdict": "met", "evidence": "ok",
            "required_change": "", "user_input_needed": False}))
        unknown = self.run_runner({**base, "tool": "other", "arguments": {}})
        self.assertEqual(unknown["status"], "failed")
        self.assertEqual(unknown["output"]["error"], "unknown tool")


class AmendmentTests(unittest.TestCase):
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
        self.store.freeze_intent(
            self.aid, [{"id": "guide", "text": "Write the guide"}], "prebuild-auditor", "raw request"
        )

    def request(self, criteria=None):
        return self.store.request_amendment(
            self.aid, "The guide needs a heading", "Readers lose the thread",
            ["Add a heading", "Split the guide", "Leave it"], criteria,
        )

    def test_amendment_needs_frozen_intent_found_why_and_one_to_three_alternatives(self):
        with self.assertRaisesRegex(audit.AuditError, "after the intent record is frozen"):
            self.request()
        self.intent()
        with self.assertRaisesRegex(audit.AuditError, "what was found"):
            self.store.request_amendment(self.aid, " ", "why", ["a"])
        with self.assertRaisesRegex(audit.AuditError, "why it is needed"):
            self.store.request_amendment(self.aid, "found", "", ["a"])
        with self.assertRaisesRegex(audit.AuditError, "1-3 alternatives"):
            self.store.request_amendment(self.aid, "found", "why", [])
        with self.assertRaisesRegex(audit.AuditError, "1-3 alternatives"):
            self.store.request_amendment(self.aid, "found", "why", ["a", "b", "c", "d"])
        self.assertEqual(self.store.amendments(self.aid), [])

    def test_how_only_change_is_approved_by_the_auditor_as_v2_with_approver_and_reason(self):
        self.intent()
        proposal = [{"id": "guide", "text": "Write the guide"}]
        request = self.request(proposal)
        self.assertEqual(request["status"], "requested")
        decided = self.store.decide_amendment(
            request["id"], "approve", "prebuild-auditor", "how-only clarification", proposal
        )
        self.assertEqual(decided["status"], "approved")
        self.assertEqual(decided["approver"], "prebuild-auditor")
        versions = self.store.intent_versions(self.aid)
        self.assertEqual([v["version"] for v in versions], [1, 2])
        self.assertEqual(versions[1]["approver"], "prebuild-auditor")
        self.assertEqual(versions[1]["reason"], "how-only clarification")
        self.assertEqual(self.store.snapshot(self.aid)["intent_version"], 2)

    def test_auditor_cannot_approve_a_what_changes_amendment(self):
        self.intent()
        proposal = [{"id": "guide", "text": "Write a short guide"}]
        request = self.request(proposal)
        with self.assertRaisesRegex(audit.AuditError, "what-changes amendments need the user's decision"):
            self.store.decide_amendment(request["id"], "approve", "prebuild-auditor", "shorter", proposal)
        self.assertEqual(self.store.amendment(request["id"])["status"], "requested")
        self.assertEqual(len(self.store.intent_versions(self.aid)), 1)
        added = [{"id": "guide", "text": "Write the guide"}, {"id": "index", "text": "Add an index"}]
        with self.assertRaisesRegex(audit.AuditError, "what-changes amendments need the user's decision"):
            self.store.decide_amendment(request["id"], "approve", "prebuild-auditor", "more", added)

    def test_what_changes_goes_to_an_audit_card_and_the_user_answer_creates_the_version(self):
        self.intent()
        proposal = [{"id": "guide", "text": "Write a short guide"}]
        request = self.request(proposal)
        waiting = self.store.decide_amendment(
            request["id"], "user_card", "prebuild-auditor", "changes what the user asked for"
        )
        self.assertEqual(waiting["status"], "awaiting_user")
        card = self.store.card(waiting["card_id"])
        self.assertEqual(card["criterion"], "guide")
        self.assertEqual(card["choices"], ["Approve change", "Reject change"])
        self.assertEqual(card["batch"], "amendment")
        self.assertEqual(self.store.snapshot(self.aid)["held_criteria"], ["guide"])
        with self.assertRaisesRegex(audit.AuditError, "already decided"):
            self.store.decide_amendment(request["id"], "reject", "prebuild-auditor", "again")
        self.store.answer_card(card["id"], {"choice": "Approve change", "text": "short is fine"}, "user-1")
        decided = self.store.amendment(request["id"])
        self.assertEqual(decided["status"], "approved")
        self.assertEqual(decided["approver"], "user-1")
        versions = self.store.intent_versions(self.aid)
        self.assertEqual(versions[-1]["criteria"], proposal)
        self.assertIn("user approved", versions[-1]["reason"])
        self.assertEqual(self.store.snapshot(self.aid)["intent_version"], 2)

    def test_user_rejection_and_auditor_rejection_leave_the_frozen_version_in_place(self):
        self.intent()
        proposal = [{"id": "guide", "text": "Write a short guide"}]
        first = self.request(proposal)
        waiting = self.store.decide_amendment(first["id"], "user_card", "prebuild-auditor", "what changes")
        self.store.answer_card(waiting["card_id"], {"choice": "Reject change"}, "user-1")
        self.assertEqual(self.store.amendment(first["id"])["status"], "rejected")
        second = self.request(proposal)
        rejected = self.store.decide_amendment(
            second["id"], "reject", "prebuild-auditor",
            "dropping a requirement to dodge difficulty",
        )
        self.assertEqual(rejected["status"], "rejected")
        self.assertIn("dodge difficulty", rejected["reason"])
        self.assertEqual([v["version"] for v in self.store.intent_versions(self.aid)], [1])
        self.assertEqual(self.store.snapshot(self.aid)["criteria"],
                         [{"id": "guide", "text": "Write the guide"}])


if __name__ == "__main__":
    unittest.main()
