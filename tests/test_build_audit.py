"""Phase 1: deterministic starting tier, audit state machine and card records."""
import importlib.util
import json
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

spec = importlib.util.spec_from_file_location(
    "build_audit", Path(__file__).resolve().parents[1] / "build-service/audit.py"
)
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


def finding(criterion, verdict="met", change=""):
    return {"criterion": criterion, "verdict": verdict, "evidence": "checked", "required_change": change}



def tool_schemas(package, names):
    """Each tool's definition from its tool folder (tools/<name>/<name>.tool.json), which replaced schemas.json
    for isolated plugins on 12-18 (9578160a)."""
    return [json.loads((Path(package) / "tools" / name / (name + ".tool.json")).read_text()) for name in names]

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


class ThreadTests(unittest.TestCase):
    def test_a_store_opened_in_one_thread_serves_another(self):
        import threading
        with tempfile.TemporaryDirectory() as root:
            store = audit.AuditStore(Path(root) / "audit.sqlite")
            result = {}
            worker = threading.Thread(target=lambda: result.update(launches=store.pending_launches()))
            worker.start()
            worker.join()
            self.assertEqual(result, {"launches": []})


class TrackerTests(unittest.TestCase):
    """The performance tracker counts problems, test reviews and auditor results deterministically."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit("task-1", "session-1", None, ["src/a.rs"], "code change")["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Fix it"}], {"steps": []})
        self.store.freeze_intent(self.aid, [{"id": "fix", "text": "Fix it"}], "broker", "frozen")
        self.store.start_build(self.aid, "a" * 64)

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def test_problems_tests_and_fixes_are_counted(self):
        weak = {"criterion": "fix", "verdict": "not met", "evidence": "no test", "required_change": "Add a test",
                "cause": "missing guidance", "area": "tests",
                "tests": {"coverage": "missing", "missing_cases": ["fails on empty input"]}}
        self.store.record_verdict(self.aid, "pre", "agent-pre", "revise", [weak])
        self.store.record_verdict(self.aid, "pre", "agent-pre", "pass", [{
            "criterion": "fix", "verdict": "met", "evidence": "test added",
            "tests": {"coverage": "adequate", "missing_cases": []}}])
        snapshot = self.store.metrics(30)
        self.assertEqual(snapshot["problems"]["total"], 1)
        self.assertEqual(snapshot["problems"]["fixable"], 1)
        self.assertEqual(snapshot["problems"]["by_cause"]["missing guidance"], 1)
        self.assertEqual(snapshot["tests"]["missing"], 1)
        self.assertEqual(snapshot["tests"]["adequate"], 1)
        self.assertEqual(snapshot["tests"]["missing_cases"], 1)
        self.assertEqual(snapshot["totals"]["resolved_by_builder"], 1)
        self.assertEqual(snapshot["builders"][0]["session_id"], "session-1")
        auditor = snapshot["auditors"][0]
        self.assertEqual((auditor["role"], auditor["verdicts"]["revise"], auditor["verdicts"]["pass"]),
                         ("prebuild", 1, 1))
        self.assertEqual(self.store.metrics(30)["digest"], snapshot["digest"])
        with self.assertRaisesRegex(audit.AuditError, "window_days"):
            self.store.metrics(3)

    def test_an_old_skipped_row_is_no_auditor_verdict(self):
        """#602: one stored skipped verdict made the Performance page answer 503 for every window."""
        self.store.record_verdict(self.aid, "pre", "switched off", "pass", [{"criterion": "fix", "verdict": "met", "evidence": "ok"}])
        with self.store.db:
            self.store.db.execute("UPDATE verdicts SET verdict='skipped'")
        self.assertEqual(self.store.metrics(30)["auditors"], [])

    def test_weak_tests_must_name_cases(self):
        with self.assertRaisesRegex(audit.AuditError, "missing_cases"):
            self.store.record_verdict(self.aid, "pre", "agent-pre", "pass", [{
                "criterion": "fix", "verdict": "met", "evidence": "ok", "tests": {"coverage": "weak"}}])

    def test_summary_record_is_returned_with_metrics(self):
        digest = self.store.metrics(7)["digest"]
        self.store.record_summary("sess-9", "agent-x", 7, digest)
        self.assertEqual(self.store.metrics(7)["summary"]["session_id"], "sess-9")
        self.assertIsNone(self.store.metrics(30)["summary"])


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

    def test_changed_inputs_after_pass_send_the_audit_back(self):
        self.intent()
        self.store.start_build(self.aid, "a" * 64)
        self.assertFalse(self.store.bind_inputs(self.aid, "a" * 64))
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")])
        self.assertFalse(self.store.bind_inputs(self.aid, "a" * 64))
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        self.assertTrue(self.store.bind_inputs(self.aid, "b" * 64))
        snap = self.store.snapshot(self.aid)
        self.assertEqual((snap["state"], snap["audited_inputs"]), ("revising", "b" * 64))
        with self.assertRaisesRegex(audit.AuditError, "not passed"):
            self.store.before_deploy(self.aid)

    def test_gate_holds_while_a_reaudit_runs_and_revises_after_its_verdict(self):
        self.intent()
        self.store.start_build(self.aid, "a" * 64)
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")])
        self.assertTrue(self.store.bind_inputs(self.aid, "b" * 64))
        self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "brief")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "hold")
        self.store.finish_launches(self.aid, "prebuild", "finished")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise")

    def test_finding_must_name_a_frozen_criterion(self):
        self.intent()
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.record_verdict(self.aid, "pre", "auditor", "pass",
                                      [finding("invented")])

    def test_three_fix_rounds_then_one_card_per_criterion(self):
        self.intent()
        self.store.start_build(self.aid)
        for _ in range(audit.SEND_BACKS_BEFORE_USER - 1):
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
        regular = self.store.create_audit("task-2", "s2", None, ["crates/modules/access/feature.rs"], "code")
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

    def test_a_stage_card_holds_deploy_until_answered_and_proceed_advances(self):
        self.intent()
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        self.assertTrue(self.store.deployment_allowed(self.aid))
        card = self.store.open_card(self.aid, "guide", "pre", "Which way?",
                                    ["Proceed on best guess", "Stop this change"])
        self.assertFalse(self.store.deployment_allowed(self.aid))
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual((gate["decision"], gate["deploy"]), ("hold", False))
        self.assertEqual(self.store.snapshot(self.aid)["held_criteria"], ["guide"])
        self.assertEqual([item["id"] for item in self.store.open_cards()], [card["id"]])
        self.store.answer_card(card["id"], {"choice": "Proceed on best guess"}, "user-1")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        self.assertTrue(self.store.deployment_allowed(self.aid))
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "allow")
        self.assertEqual(self.store.open_cards(), [])

    def test_stop_on_a_stage_card_stops_and_never_deploys(self):
        self.intent()
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        card = self.store.open_card(self.aid, "guide", "pre", "Which way?",
                                    ["Proceed on best guess", "Stop this change"])
        self.store.answer_card(card["id"], {"choice": "Stop this change"}, "user-1")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "stopped")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "cancel")
        self.assertFalse(self.store.deployment_allowed(self.aid))

    def test_one_proceed_answer_waits_for_the_last_open_card(self):
        self.intent()
        first = self.store.open_card(self.aid, "guide", "pre", "First?",
                                     ["Proceed on best guess", "Stop this change"])
        second = self.store.open_card(self.aid, "guide", "pre", "Second?",
                                      ["Proceed on best guess", "Stop this change"])
        self.store.answer_card(first["id"], {"choice": "Proceed on best guess"}, "user-1")
        self.assertNotEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        self.assertEqual([item["id"] for item in self.store.open_cards()], [second["id"]])
        self.store.answer_card(second["id"], {"choice": "Proceed on best guess"}, "user-1")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")

    def test_low_tier_silence_proceeds_with_a_recorded_gap(self):
        self.intent()
        self.assertEqual(self.store.snapshot(self.aid)["tier"], "low")
        card = self.store.open_card(self.aid, "guide", "pre", audit.NO_VERDICT_QUESTIONS[1] + ", so nobody checked.",
                                    ["Proceed on best guess", "Stop this change"])
        expired = self.store.sweep_timeouts(audit._now() + audit.AUDITOR_TIMEOUT_SECONDS["low"] + 1)
        self.assertEqual([item["card_id"] for item in expired], [card["id"]])
        self.assertEqual(self.store.card(card["id"])["status"], "answered")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        self.assertEqual(self.store.snapshot(self.aid)["held_criteria"], [])
        gaps = self.store.gaps(self.aid)
        self.assertEqual([(gap["card_id"], gap["criterion"]) for gap in gaps],
                         [(card["id"], "guide")])
        self.assertEqual(self.store.open_cards(), [])

    def test_normal_tier_card_stays_open_past_the_low_deadline(self):
        other = self.store.create_audit("task-2", "session-2", None, ["src/feature.rs"], "code")
        rid = other["id"]
        self.store.snapshot_intent(rid, [{"role": "user", "text": "Add feature"}], {"steps": []})
        self.store.freeze_intent(rid, [{"id": "feature", "text": "Add feature"}], "a", "r")
        card = self.store.open_card(rid, "feature", "pre", "Which way?",
                                    ["Proceed on best guess", "Stop this change"])
        expired = self.store.sweep_timeouts(audit._now() + 10 ** 6)
        self.assertEqual([item for item in expired if item.get("card_id") == card["id"]], [])
        self.assertEqual(self.store.card(card["id"])["status"], "open")
        self.assertEqual(self.store.snapshot(rid)["held_criteria"], ["feature"])
        self.assertFalse(self.store.deployment_allowed(rid))

    def test_a_high_tier_timeout_opens_a_card_the_user_can_answer(self):
        other = self.store.create_audit("task-2", "session-2", None, ["crates/modules/access/feature.rs"], "code")
        rid = other["id"]
        self.store.snapshot_intent(rid, [{"role": "user", "text": "Add feature"}], {"steps": []})
        self.store.freeze_intent(rid, [{"id": "feature", "text": "Add feature"}], "a", "r")
        self.store.record_timeout(rid, "pre", "auditor")
        cards = [card for card in self.store.open_cards() if card["audit_id"] == rid]
        self.assertEqual([card["choices"] for card in cards], [["Proceed on best guess", "Stop this change"]])
        self.store.answer_card(cards[0]["id"], {"choice": "Proceed on best guess"}, "user-1")
        self.assertEqual(self.store.snapshot(rid)["state"], "prebuild_passed")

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
        # A late audit runs on the Build Auditor in its postbuild mode: no instructions in the message.
        self.assertEqual(spec["ability"], "prebuild_audit")
        self.assertEqual(spec["tools"], ["prebuild_audit_verdict"])
        self.assertEqual(spec["instructions"], "")
        self.assertEqual(spec["write_tools"], [])
        self.assertTrue(spec["read_only"])
        self.assertEqual(spec["model"], "frontier-model")
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            audit.auditor_spec("nope")

    def test_register_auditor_checks_role_ability_model_and_replaces(self):
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            self.store.register_auditor(self.aid, "third", "agent-1", "postbuild_audit", "model-x")
        with self.assertRaisesRegex(audit.AuditError, "must use the prebuild_audit ability"):
            self.store.register_auditor(self.aid, "postbuild", "agent-1", "postbuild_audit", "model-x")
        with self.assertRaisesRegex(audit.AuditError, "model is required"):
            self.store.register_auditor(self.aid, "postbuild", "agent-1", "prebuild_audit", "  ")
        first = self.store.register_auditor(
            self.aid, "postbuild", "agent-1", "prebuild_audit", "model-x", "family-a"
        )
        self.assertEqual((first["agent_id"], first["family"]), ("agent-1", "family-a"))
        second = self.store.register_auditor(
            self.aid, "postbuild", "agent-2", "prebuild_audit", "model-y"
        )
        self.assertEqual(second["agent_id"], "agent-2")
        self.assertEqual([row["agent_id"] for row in self.store.auditors(self.aid)], ["agent-2"])

    def test_postbuild_flow_needs_registered_auditor_and_evidence_for_every_criterion(self):
        self.deployed()
        with self.assertRaisesRegex(audit.AuditError, "register the postbuild auditor"):
            self.store.start_postbuild(self.aid)
        self.store.register_auditor(self.aid, "postbuild", "agent-1", "prebuild_audit", "model-x")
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
    PACKAGE = Path(__file__).resolve().parents[1] / "abilities/Administrator/postbuild_audit"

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
        schemas = tool_schemas(self.PACKAGE, manifest["tools"])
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
        self.assertEqual(ability["owner_tier"], ["administrator"])
        self.assertEqual(len(names), len(set(names)))
        for schema in schemas:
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
                              "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}],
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
            "required_change": "Write it", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}))
        self.assertIn("revise needs a not met, partly or unclear finding", refused("revise", {
            "criterion": "guide", "verdict": "met", "evidence": "ok",
            "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}))
        self.assertIn("frozen intent record", refused("pass", {
            "criterion": "invented", "verdict": "met", "evidence": "ok",
            "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}))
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

    def test_low_tier_silence_on_an_amendment_card_keeps_the_frozen_intent(self):
        self.intent()
        request = self.request([{"id": "guide", "text": "Write a short guide"}])
        waiting = self.store.decide_amendment(
            request["id"], "user_card", "prebuild-auditor", "what changes"
        )
        expired = self.store.sweep_timeouts(audit._now() + audit.AUDITOR_TIMEOUT_SECONDS["low"] + 1)
        self.assertEqual([item["card_id"] for item in expired], [waiting["card_id"]])
        self.assertEqual(self.store.amendment(request["id"])["status"], "rejected")
        self.assertEqual([v["version"] for v in self.store.intent_versions(self.aid)], [1])
        self.assertEqual(self.store.snapshot(self.aid)["held_criteria"], [])
        self.assertEqual(self.store.gaps(self.aid), [])
        self.assertEqual(self.store.open_cards(), [])


class PrebuildTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.audit = self.store.create_audit("task-1", "session-1", None, ["docs/a.md"], "docs change")
        self.aid = self.audit["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"title": "Guide"}]})
        self.store.freeze_intent(
            self.aid, [{"id": "guide", "text": "Write the guide"}], "prebuild-auditor", "raw request"
        )

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def finding(self, verdict="met", change="", user_input=False):
        return {"criterion": "guide", "verdict": verdict, "evidence": "checked",
                "required_change": change, "user_input_needed": user_input}

    def started(self, task, paths):
        created = self.store.create_audit(task, "session-1", None, paths, task)
        aid = created["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"title": "Guide"}]})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}],
                                 "prebuild-auditor", "raw request")
        self.store.start_build(aid)
        return aid

    def test_prebuild_role_registers_with_prebuild_ability_only(self):
        with self.assertRaisesRegex(audit.AuditError, "prebuild auditor must use the prebuild_audit ability"):
            self.store.register_auditor(self.aid, "prebuild", "agent-1", "postbuild_audit", "model-x")
        bound = self.store.register_auditor(self.aid, "prebuild", "agent-1", "prebuild_audit", "model-x")
        self.assertEqual(bound["role"], "prebuild")
        self.assertEqual(bound["ability"], "prebuild_audit")

    def test_auditor_spec_describes_prebuild_and_postbuild_agents(self):
        pre = audit.auditor_spec("prebuild", "model-frontier", "family-a")
        self.assertEqual(pre["name"], "Pre-build Auditor")
        self.assertEqual(pre["ability"], "prebuild_audit")
        self.assertEqual(pre["tools"], ["prebuild_audit_verdict"])
        self.assertEqual(pre["write_tools"], [])
        self.assertTrue(pre["read_only"])
        self.assertEqual(pre["instructions"], "")
        post = audit.auditor_spec("postbuild")
        self.assertEqual(post["ability"], "prebuild_audit")
        self.assertEqual(post["tools"], ["prebuild_audit_verdict"])
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            audit.auditor_spec("third")

    def test_prebuild_revise_holds_deploy_and_keeps_the_build_running_in_place(self):
        self.store.start_build(self.aid)
        result = self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise",
            [self.finding("not met", "Add a heading")],
        )
        self.assertEqual(result["audit"]["state"], "revising")
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual(gate["decision"], "revise")
        self.assertFalse(gate["deploy"])
        self.assertFalse(gate["cancel_job"])
        with self.assertRaisesRegex(audit.AuditError, "pre-build audit has not passed"):
            self.store.before_deploy(self.aid)

    def test_revise_refuses_a_release_carrying_the_same_inputs(self):
        self.store.start_build(self.aid, "digest-a")
        self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise",
            [self.finding("not met", "Add a heading")],
        )
        with self.assertRaisesRegex(audit.AuditError, "No changes since the send-back"):
            self.store.bind_inputs(self.aid, "digest-a")
        self.assertTrue(self.store.bind_inputs(self.aid, "digest-b"))

    def test_a_long_raw_request_keeps_criteria_and_evidence(self):
        snapshot = {"id": "aud-1", "task_id": "task-1", "tier": "low", "tier_reasons": ["docs"],
                    "intent_version": 1, "task_list": [{"title": "Write guide", "status": "done"}]}
        criteria = [{"id": "guide", "text": "Write the guide"}, {"id": "gate", "text": "Gate the release"}]
        evidence = [{"criterion": "guide", "evidence": "rendered the guide page"}]
        raw = [{"text": "x" * 30000}, {"text": "second request"}]
        message = audit.auditor_message(
            "prebuild", snapshot, raw, criteria,
            changed_paths=["v3/docs/a.md"], evidence=evidence, note="1 file",
        )
        self.assertIn("[guide] Write the guide", message)
        self.assertIn("[gate] Gate the release", message)
        self.assertIn("rendered the guide page", message)
        self.assertIn("Write guide (done)", message)
        self.assertIn("docs/a.md", message)
        self.assertLess(message.index("## Frozen intent record"), message.index("## Raw user request"))
        self.assertLessEqual(len(message), audit.AUDIT_MESSAGE_BYTES)

    def test_an_ask_verdict_opens_a_card_and_a_stranded_ask_gets_one(self):
        self.store.start_build(self.aid)
        finding = [{"criterion": "guide", "verdict": "unclear", "evidence": "Which heading?",
                    "required_change": "", "user_input_needed": True}]
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "ask", finding)
        open_cards = self.store.db.execute(
            "SELECT criterion FROM cards WHERE audit_id=? AND status='open'", (self.aid,)).fetchall()
        self.assertEqual([row[0] for row in open_cards], ["guide"])
        self.store.db.execute("UPDATE cards SET status='answered' WHERE audit_id=?", (self.aid,))
        self.store.db.commit()
        self.store.sweep_timeouts()
        recovered = self.store.db.execute(
            "SELECT criterion FROM cards WHERE audit_id=? AND status='open'", (self.aid,)).fetchall()
        self.assertEqual([row[0] for row in recovered], ["guide"])

    def test_prebuild_stop_cancels_the_job_before_deploy(self):
        self.store.start_build(self.aid)
        result = self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "stop",
            [self.finding("not met", "Do not ship this")],
        )
        self.assertEqual(result["audit"]["state"], "stopped")
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual(gate["decision"], "cancel")
        self.assertTrue(gate["cancel_job"])
        self.assertFalse(gate["deploy"])
        with self.assertRaisesRegex(audit.AuditError, "state stopped"):
            self.store.before_deploy(self.aid)
        self.assertFalse(self.store.deployment_allowed(self.aid))

    def test_prebuild_pass_allows_deploy_and_moves_to_post_deployment(self):
        self.store.start_build(self.aid)
        result = self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [self.finding()])
        self.assertEqual(result["audit"]["state"], "prebuild_passed")
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual(gate["decision"], "allow")
        self.assertTrue(gate["deploy"])
        self.assertFalse(gate["cancel_job"])
        self.store.before_deploy(self.aid)
        moved = self.store.mark_deployed(self.aid, "job-1")
        self.assertEqual(moved["state"], "deployed")

    def test_prebuild_ask_holds_deployment(self):
        self.store.start_build(self.aid)
        result = self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "ask", [self.finding("unclear", user_input=True)]
        )
        self.assertEqual(result["audit"]["state"], "awaiting_user")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "hold")

    def test_without_a_verdict_only_the_high_tier_waits_for_the_user(self):
        low = self.started("task-low", ["docs/a.md"])
        normal = self.started("task-normal", ["build-service/audit.py"])
        high = self.started("task-high", ["config/access/policy.json"])
        low_result = self.store.record_timeout(low, "pre", "prebuild-auditor")
        self.assertEqual(low_result["audit"]["tier"], "low")
        self.assertEqual(low_result["audit"]["state"], "prebuild_passed")
        self.assertEqual(low_result["audit"]["prebuild_verdict"], "pass")
        self.assertEqual(self.store.record_timeout(normal, "pre", "prebuild-auditor", "no connection")["audit"]["state"],
                         "prebuild_passed")
        gate = self.store.deploy_gate(normal)
        self.assertTrue(gate["deploy"])
        self.assertRegex(gate["reason"], "^not audited: .*no connection")
        for aid in (high,):
            result = self.store.record_timeout(aid, "pre", "prebuild-auditor")
            self.assertEqual(result["audit"]["state"], "awaiting_user")
            self.assertEqual(result["audit"]["prebuild_verdict"], "ask")
            self.assertEqual(self.store.deploy_gate(aid)["decision"], "hold")


class PrebuildAbilityPackageTests(unittest.TestCase):
    package = Path(__file__).resolve().parents[1] / "abilities" / "Administrator" / "prebuild_audit"
    criteria = [{"id": "guide", "text": "Write the guide"}]

    def run_runner(self, payload):
        process = subprocess.run(
            [sys.executable, "-I", "-B", str(self.package / "runner.py")],
            input=json.dumps(payload), text=True, capture_output=True, check=True,
        )
        return json.loads(process.stdout)

    def request(self, tool="prebuild_audit_verdict", verdict="pass", findings=None):
        return {
            "protocol": 1, "invocation_id": "inv-1", "tool": tool,
            "arguments": {
                "criteria": self.criteria, "verdict": verdict,
                "findings": findings if findings is not None else [
                    {"criterion": "guide", "verdict": "met", "evidence": "read",
                     "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}
                ],
            },
        }

    def test_task_view_takes_path_and_the_offset_of_a_cut_note(self):
        """#472: a long diff comes in pages; the runner lets the offset a cut note names through, only with path."""
        view = lambda arguments: self.run_runner({"protocol": 1, "invocation_id": "inv-1",
                                                  "tool": "prebuild_audit_task_view", "arguments": arguments})["status"]
        self.assertEqual(view({}), "success")
        self.assertEqual(view({"path": "docs/a.md"}), "success")
        self.assertEqual(view({"path": "docs/a.md", "offset": 120}), "success")
        self.assertEqual(view({"offset": 120}), "failed")
        self.assertEqual(view({"path": "docs/a.md", "offset": -1}), "failed")
        self.assertEqual(view({"path": "docs/a.md", "other": 1}), "failed")

    def test_package_manifest_plugin_and_schemas_match_the_isolated_contract(self):
        manifest = json.loads((self.package / "prebuild_audit.json").read_text())
        plugin = json.loads((self.package / "plugin.json").read_text())
        schemas = tool_schemas(self.package, ["prebuild_audit_verdict"])
        self.assertEqual(manifest["kind"], "ability")
        # The auditor's read-only task_view tool joined the verdict tool on 12-16 (de516514).
        self.assertEqual(manifest["tools"], ["prebuild_audit_dispute_result", "prebuild_audit_task_view", "prebuild_audit_verdict"])
        self.assertEqual(manifest["owner_tier"], ["administrator"])
        self.assertEqual(plugin["id"], "prebuild_audit")
        self.assertEqual(plugin["dispatch"], "isolated")
        self.assertEqual(plugin["protocol"], 1)
        self.assertEqual(plugin["interface"], 1)
        self.assertEqual(plugin["runtime"], "python3")
        self.assertEqual(plugin["entrypoint"], "runner.py")
        self.assertEqual(plugin["effect"], "write")
        self.assertEqual(plugin["tools"], ["prebuild_audit_dispute_result", "prebuild_audit_task_view", "prebuild_audit_verdict"])
        self.assertNotIn("schemas", plugin)
        self.assertEqual(schemas[0]["name"], "prebuild_audit_verdict")
        self.assertEqual(schemas[0]["parameters"]["type"], "object")
        self.assertFalse(schemas[0]["parameters"]["additionalProperties"])
        for asset in plugin["build"]["assets"]:
            self.assertTrue((self.package / asset).is_file(), asset)
        self.assertTrue((self.package / plugin["entrypoint"]).is_file())

    def test_runner_validates_a_pass_verdict(self):
        response = self.run_runner(self.request())
        self.assertEqual(response["status"], "success")
        self.assertEqual(response["output"]["verdict"], "pass")
        self.assertEqual(response["output"]["criteria_covered"], ["guide"])
        self.assertEqual(response["output"]["unmet_criteria"], [])

    def test_runner_refuses_unsupported_verdicts_and_unknown_tools(self):
        unmet = [{"criterion": "guide", "verdict": "not met", "evidence": "saw",
                  "required_change": "fix", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}]
        failed = self.run_runner(self.request(verdict="pass", findings=unmet))
        self.assertEqual(failed["status"], "failed")
        self.assertEqual(failed["output"]["error"], "pass cannot include a not met criterion")
        no_change = [{"criterion": "guide", "verdict": "not met", "evidence": "saw",
                      "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}]
        failed = self.run_runner(self.request(verdict="revise", findings=no_change))
        self.assertEqual(failed["status"], "failed")
        self.assertEqual(failed["output"]["error"], "revise needs a not met, partly or unclear finding with a required change")
        for status in ("partly", "unclear"):
            open_point = [dict(no_change[0], verdict=status, required_change="Add the index", harm="none")]
            self.assertEqual(self.run_runner(self.request(verdict="revise", findings=open_point))["status"], "success")
        unknown = [{"criterion": "nobody-asked", "verdict": "met", "evidence": "read",
                    "required_change": "", "user_input_needed": False,
                     "tests": {"coverage": "not needed", "missing_cases": []}}]
        failed = self.run_runner(self.request(findings=unknown))
        self.assertEqual(failed["status"], "failed")
        self.assertIn("frozen intent record", failed["output"]["error"])
        failed = self.run_runner(self.request(tool="other_tool"))
        self.assertEqual(failed["status"], "failed")
        self.assertEqual(failed["output"]["error"], "unknown tool")


class FeedbackTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit(
            "task-1", "session-1", None, ["docs/a.md"], "docs change"
        )["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"title": "Guide"}]})
        self.store.freeze_intent(self.aid, [{"id": "guide", "text": "Write the guide"}],
                                 "prebuild-auditor", "raw request")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def judged(self, task, cause="missing guidance"):
        """Another task's audit whose auditor names the same cause in docs."""
        aid = self.store.create_audit(task, "session-1", None, ["docs/a.md"], "docs change")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write"}], {})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write"}], "prebuild-auditor", "raw request")
        self.store.start_build(aid)
        result = self.store.record_verdict(aid, "pre", "auditor", "revise", [
            {"criterion": "guide", "verdict": "not met", "evidence": "no template", "required_change": "add it to " + task,
             "cause": cause, "area": "docs"}])
        self.store.record_verdict_feedback(aid, result["findings"])
        return aid, result["findings"]

    def test_only_a_cause_seen_in_three_audits_becomes_an_issue_with_its_findings(self):
        aid, findings = self.judged("task-a")
        self.store.record_verdict_feedback(aid, findings)
        self.store.record_verdict_feedback(aid, findings)
        self.judged("task-b")
        self.assertEqual(self.store.pending_feedback(), [])  # four findings, but only two audits
        self.judged("task-c")
        pending = self.store.pending_feedback()
        self.assertEqual([item["issue_request"]["action"] for item in pending], ["submit"])
        request = pending[0]["issue_request"]
        self.assertEqual(request["error_signature"], "audit-feedback:missing guidance:docs")
        self.assertEqual(pending[0]["labels"], ["audit-feedback"])
        for task in ("task-a", "task-b", "task-c"):
            self.assertIn("task " + task + ", guide: add it to " + task, request["proposed_change"])
        self.store.feedback_filed(pending[0]["occurrence_id"], 41)
        again = self.store.pending_feedback()
        self.assertEqual({(i["issue_request"]["action"], i["issue_request"]["entry"]) for i in again}, {("occurrence", 41)})
        for item in again:
            self.store.feedback_filed(item["occurrence_id"], 41)
        self.assertEqual(self.store.pending_feedback(), [])
        self.assertEqual(self.store.feedback()[0]["issue_entry"], 41)

    def test_a_cause_no_change_can_settle_is_counted_but_never_filed(self):
        for cause in ("model limitation", "unclear intent"):
            for n in range(3):
                self.judged(cause[:5] + str(n), cause)
        self.assertEqual(self.store.pending_feedback(), [])
        self.assertEqual({row["cause"]: row["occurrences"] for row in self.store.feedback()},
                         {"model limitation": 3, "unclear intent": 3})

    def test_findings_without_a_cause_or_a_change_file_nothing(self):
        findings = [{"criterion": "guide", "verdict": "met", "evidence": "fine",
                     "cause": "auditor false positive", "area": "docs"},
                    {"criterion": "guide", "verdict": "partly", "evidence": "half"},
                    {"criterion": "guide", "verdict": "partly", "evidence": "half",
                     "cause": "missing or weak tool", "area": "docs"}]
        result = self.store.record_verdict(self.aid, "pre", "auditor", "pass", findings)
        self.assertEqual(self.store.record_verdict_feedback(self.aid, result["findings"]), [])
        self.assertEqual(self.store.pending_feedback(), [])

    def test_a_finding_cause_must_be_known_and_carry_an_area(self):
        bad = [{"criterion": "guide", "verdict": "not met", "evidence": "x", "cause": "bad luck",
                "area": "docs"}]
        with self.assertRaisesRegex(audit.AuditError, "finding cause"):
            self.store.record_verdict(self.aid, "pre", "auditor", "stop", bad)
        bad[0].update(cause="missing guidance", area=" ")
        with self.assertRaisesRegex(audit.AuditError, "needs an area"):
            self.store.record_verdict(self.aid, "pre", "auditor", "stop", bad)

    def test_one_record_per_cause_and_area_counts_occurrences(self):
        first = self.store.record_audit_feedback(self.aid, "guide", "missing guidance", "docs", "no template")
        self.assertEqual((first["feedback"]["occurrences"], first["feedback"]["issue_entry"]), (1, None))
        linked = self.store.link_feedback(first["feedback"]["id"], 42)
        self.assertEqual((linked["issue_entry"], linked["status"]), (42, "filed"))
        second = self.store.record_audit_feedback(self.aid, "guide", "missing guidance", "docs", "still missing")
        self.assertEqual(second["feedback"]["occurrences"], 2)
        self.store.record_audit_feedback(self.aid, "guide", "missing guidance", "web/chat", "")
        self.store.record_audit_feedback(self.aid, "guide", "model limitation", "docs", "")
        self.assertEqual(len(self.store.feedback()), 3)
        self.assertEqual(len(self.store.feedback_occurrences(first["feedback"]["id"])), 2)

    def test_feedback_validates_cause_criterion_and_area(self):
        with self.assertRaisesRegex(audit.AuditError, "feedback cause must be one of"):
            self.store.record_audit_feedback(self.aid, "guide", "bad luck", "docs")
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.record_audit_feedback(self.aid, "other", "missing guidance", "docs")
        with self.assertRaisesRegex(audit.AuditError, "feedback area"):
            self.store.record_audit_feedback(self.aid, "guide", "missing guidance", "  ")
        with self.assertRaisesRegex(audit.AuditError, "unknown audit feedback"):
            self.store.link_feedback("fb-nope", 1)
        created = self.store.record_audit_feedback(self.aid, "guide", "unclear intent", "docs")
        with self.assertRaisesRegex(audit.AuditError, "positive tracker entry"):
            self.store.link_feedback(created["feedback"]["id"], 0)
        self.assertEqual(self.store.feedback_item(created["feedback"]["id"])["status"], "open")

    def test_accuracy_tracks_user_overrides_and_bugs_after_pass(self):
        self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")]
        )
        event = self.store.record_accuracy(
            self.aid, "user_override", "user accepted a partly criterion", "guide"
        )
        self.assertEqual(event["kind"], "user_override")
        self.store.record_accuracy(self.aid, "bug_after_pass", "regression found in production")
        with self.assertRaisesRegex(audit.AuditError, "accuracy kind must be"):
            self.store.record_accuracy(self.aid, "something", "note")
        with self.assertRaisesRegex(audit.AuditError, "1-2000 characters"):
            self.store.record_accuracy(self.aid, "bug_after_pass", " ")
        with self.assertRaisesRegex(audit.AuditError, "frozen intent record"):
            self.store.record_accuracy(self.aid, "user_override", "note", "other")
        stats = self.store.accuracy_stats()
        self.assertEqual((stats["verdicts"], stats["passes"]), (1, 1))
        self.assertEqual((stats["user_overrides"], stats["bugs_after_pass"]), (1, 1))
        self.assertEqual(stats["pass_accuracy"], 0.0)
        self.assertEqual(len(self.store.accuracy(self.aid)), 2)


class TierLogTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def test_tier_decisions_log_starting_tier_and_auditor_raise(self):
        created = self.store.create_audit(
            "task-1", "session-1", None, ["docs/guide.md", "web/app.css"], "docs"
        )
        aid = created["id"]
        self.assertEqual(created["tier"], "low")
        log = self.store.tier_log(aid)
        self.assertEqual(len(log), 1)
        self.assertEqual(log[0]["tier"], "low")
        self.assertEqual(log[0]["files"], ["docs/guide.md", "web/app.css"])
        self.assertIn("documentation path", log[0]["reasons"])
        raised = self.store.raise_tier(aid, "high", "touches audit policy")
        self.assertEqual(raised["tier"], "high")
        log = self.store.tier_log(aid)
        self.assertEqual([row["tier"] for row in log], ["low", "high"])
        self.assertIn("touches audit policy", log[1]["reasons"][0])
        self.assertEqual(len(raised["tier_decisions"]), 2)
        with self.assertRaisesRegex(audit.AuditError, "not lower"):
            self.store.raise_tier(aid, "normal", "try lowering")
        with self.assertRaisesRegex(audit.AuditError, "unknown audit"):
            self.store.tier_log("aud-nope")


class SecondAuditorTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def high_audit(self, task):
        created = self.store.create_audit(
            task, "session-1", None, ["config/access/policy.json"], task
        )
        aid = created["id"]
        self.assertEqual(created["tier"], "high")
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Gate the change"}],
                                   {"sections": [{"title": "Access"}]})
        self.store.freeze_intent(aid, [{"id": "gate", "text": "Gate the change"}],
                                 "prebuild-auditor", "raw request")
        return aid

    def test_second_role_uses_postbuild_ability_with_a_read_only_black_box_spec(self):
        aid = self.high_audit("task-1")
        with self.assertRaisesRegex(
            audit.AuditError, "second auditor must use the postbuild_audit ability"
        ):
            self.store.register_auditor(
                aid, "second", "agent-2", "prebuild_audit", "model-b"
            )
        spec = audit.auditor_spec("second", "model-b", "family-b")
        self.assertEqual(spec["name"], "Second Auditor")
        self.assertEqual(spec["ability"], "postbuild_audit")
        self.assertEqual(spec["tools"], ["postbuild_audit_verdict"])
        self.assertEqual(spec["write_tools"], [])
        self.assertTrue(spec["read_only"])
        self.assertIn("black-box", spec["instructions"])
        self.assertEqual((spec["model"], spec["family"]), ("model-b", "family-b"))

    def test_plan_prefers_another_model_family(self):
        aid = self.high_audit("task-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        plan = self.store.plan_second_auditor(aid, [
            {"model": "model-a2", "family": "family-a"},
            {"model": "model-b", "family": "family-b"},
        ])
        self.assertEqual((plan["model"], plan["family"]), ("model-b", "family-b"))
        self.assertFalse(plan["same_family"])
        self.assertIsNone(plan["warning"])
        self.assertEqual(self.store.snapshot(aid)["second_auditor_plan"]["id"], plan["id"])

    def test_single_family_falls_back_with_a_warning(self):
        aid = self.high_audit("task-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        plan = self.store.plan_second_auditor(aid, [
            {"model": "model-a", "family": "family-a"},
            {"model": "model-a2", "family": "family-a"},
        ])
        self.assertTrue(plan["same_family"])
        self.assertEqual(plan["model"], "model-a2")
        self.assertIn("only one frontier model family is connected (family-a)", plan["warning"])
        self.assertIn("falls back to model-a2", plan["warning"])
        self.assertEqual(self.store.second_auditor_plan(aid)["warning"], plan["warning"])

    def test_plan_is_only_for_the_high_tier_and_validates_candidates(self):
        low = self.store.create_audit("task-low", "session-1", None, ["docs/a.md"], "docs")
        with self.assertRaisesRegex(audit.AuditError, "required only for the high tier"):
            self.store.plan_second_auditor(low["id"], [{"model": "m", "family": "f"}])
        aid = self.high_audit("task-1")
        with self.assertRaisesRegex(audit.AuditError, "needs frontier model candidates"):
            self.store.plan_second_auditor(aid, [])
        with self.assertRaisesRegex(audit.AuditError, "needs a model family"):
            self.store.plan_second_auditor(aid, [{"model": "m"}])

    def test_high_tier_postbuild_waits_for_the_second_auditor_and_review(self):
        aid = self.high_audit("task-1")
        self.store.start_build(aid)
        self.store.record_verdict(aid, "pre", "prebuild-auditor", "pass", [finding("gate")])
        self.store.mark_deployed(aid, "job-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        self.store.submit_evidence(aid, "gate", "Verified", [{"check": "staging"}])
        with self.assertRaisesRegex(audit.AuditError, "register the second auditor for the high tier"):
            self.store.start_postbuild(aid)
        self.assertEqual(self.store.snapshot(aid)["state"], "deployed")
        self.store.register_auditor(
            aid, "second", "agent-2", "postbuild_audit", "model-b", "family-b"
        )
        self.store.start_postbuild(aid)
        passed = self.store.record_verdict(
            aid, "post", "postbuild-auditor", "pass", [finding("gate")]
        )
        self.assertEqual(passed["audit"]["state"], "second_review")
        self.assertEqual(passed["audit"]["postbuild_verdict"], "pass")
        self.assertIsNone(passed["audit"]["second_verdict"])
        done = self.store.record_verdict(
            aid, "second", "second-auditor", "pass", [finding("gate")]
        )
        self.assertEqual(done["audit"]["state"], "complete")
        self.assertEqual(done["audit"]["second_verdict"], "pass")

    def test_second_verdict_needs_second_review_and_revise_returns_to_revising(self):
        aid = self.high_audit("task-1")
        self.store.start_build(aid)
        self.store.record_verdict(aid, "pre", "prebuild-auditor", "pass", [finding("gate")])
        self.store.mark_deployed(aid, "job-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        self.store.submit_evidence(aid, "gate", "Verified", [{"check": "staging"}])
        self.store.register_auditor(
            aid, "second", "agent-2", "postbuild_audit", "model-b", "family-b"
        )
        self.store.start_postbuild(aid)
        with self.assertRaisesRegex(audit.AuditError, "second auditor verdict is valid only after"):
            self.store.record_verdict(
                aid, "second", "second-auditor", "pass", [finding("gate")]
            )
        self.store.record_verdict(aid, "post", "postbuild-auditor", "pass", [finding("gate")])
        revised = self.store.record_verdict(
            aid, "second", "second-auditor", "revise", [finding("gate", "not met", "Fix the gate")]
        )
        self.assertEqual(revised["audit"]["state"], "revising")
        self.assertEqual(revised["audit"]["second_verdict"], "revise")
        with self.assertRaisesRegex(audit.AuditError, "stage must be pre, post or second"):
            self.store.record_verdict(
                aid, "third", "second-auditor", "pass", [finding("gate")]
            )

    def test_second_timeout_holds_the_high_tier(self):
        aid = self.high_audit("task-1")
        self.store.start_build(aid)
        self.store.record_verdict(aid, "pre", "prebuild-auditor", "pass", [finding("gate")])
        self.store.mark_deployed(aid, "job-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        self.store.submit_evidence(aid, "gate", "Verified", [{"check": "staging"}])
        self.store.register_auditor(
            aid, "second", "agent-2", "postbuild_audit", "model-b", "family-b"
        )
        self.store.start_postbuild(aid)
        self.store.record_verdict(aid, "post", "postbuild-auditor", "pass", [finding("gate")])
        result = self.store.record_timeout(aid, "second", "second-auditor")
        self.assertEqual(result["audit"]["state"], "awaiting_user")
        self.assertEqual(result["audit"]["second_verdict"], "ask")

    def test_normal_tier_postbuild_pass_completes_without_a_second_auditor(self):
        created = self.store.create_audit(
            "task-normal", "session-1", None, ["build-service/audit.py"], "code"
        )
        aid = created["id"]
        self.assertEqual(created["tier"], "normal")
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Gate the change"}],
                                   {"sections": []})
        self.store.freeze_intent(aid, [{"id": "gate", "text": "Gate the change"}],
                                 "prebuild-auditor", "raw request")
        self.store.start_build(aid)
        self.store.record_verdict(aid, "pre", "prebuild-auditor", "pass", [finding("gate")])
        self.store.mark_deployed(aid, "job-1")
        self.store.register_auditor(
            aid, "postbuild", "agent-1", "prebuild_audit", "model-a", "family-a"
        )
        self.store.submit_evidence(aid, "gate", "Verified", None)
        self.store.start_postbuild(aid)
        result = self.store.record_verdict(
            aid, "post", "postbuild-auditor", "pass", [finding("gate")]
        )
        self.assertEqual(result["audit"]["state"], "complete")


class ShadowControlTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit(
            "task-1", "session-1", None, ["docs/a.md"], "docs change"
        )["id"]

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def test_path_rules_flag_high_tier_paths_and_agree_with_a_flagged_auditor(self):
        result = self.store.record_shadow(
            self.aid,
            {"paths": ["config/access/policy.json"], "diff_text": "", "diff_lines": 10,
             "coverage": 0.9},
            "revise",
        )
        by_control = {item["control"]: item for item in result["controls"]}
        self.assertEqual(set(by_control), set(audit.SHADOW_CONTROLS))
        self.assertTrue(by_control["path_rules"]["triggered"])
        self.assertTrue(by_control["path_rules"]["agreed"])
        self.assertFalse(by_control["coverage_gate"]["triggered"])
        self.assertEqual(result["total"], 4)
        self.assertEqual(result["agreed"], 1)

    def test_permission_detectors_flag_permission_code_in_the_diff(self):
        result = self.store.record_shadow(
            self.aid,
            {"paths": ["docs/a.md"], "diff_text": "+ if user.is_admin and can_manage(x):",
             "diff_lines": 20, "coverage": 0.8},
            "pass",
        )
        by_control = {item["control"]: item for item in result["controls"]}
        self.assertTrue(by_control["permission_detectors"]["triggered"])
        self.assertIn("is_admin", by_control["permission_detectors"]["detail"])
        self.assertFalse(by_control["permission_detectors"]["agreed"])
        self.assertFalse(by_control["path_rules"]["triggered"])
        self.assertTrue(by_control["path_rules"]["agreed"])

    def test_coverage_and_diff_size_limits_flag_low_or_missing_values(self):
        low = self.store.record_shadow(
            self.aid,
            {"paths": ["docs/a.md"], "diff_text": "", "diff_lines": 401, "coverage": 0.2},
            "revise",
        )
        by_control = {item["control"]: item for item in low["controls"]}
        self.assertTrue(by_control["coverage_gate"]["triggered"])
        self.assertIn("0.2", by_control["coverage_gate"]["detail"])
        self.assertTrue(by_control["diff_size_limit"]["triggered"])
        self.assertIn("401", by_control["diff_size_limit"]["detail"])
        self.assertTrue(by_control["coverage_gate"]["agreed"])
        self.assertTrue(by_control["diff_size_limit"]["agreed"])
        missing = self.store.record_shadow(self.aid, {"paths": ["docs/a.md"]}, "pass")
        by_control = {item["control"]: item for item in missing["controls"]}
        self.assertTrue(by_control["coverage_gate"]["triggered"])
        self.assertEqual(by_control["coverage_gate"]["detail"], "no coverage reported")
        self.assertTrue(by_control["diff_size_limit"]["triggered"])
        self.assertEqual(by_control["diff_size_limit"]["detail"], "no diff size reported")
        self.assertFalse(by_control["coverage_gate"]["agreed"])

    def test_shadow_records_do_not_change_the_audit_state_or_gate(self):
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"title": "Guide"}]})
        self.store.freeze_intent(self.aid, [{"id": "guide", "text": "Write the guide"}],
                                 "prebuild-auditor", "raw request")
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass", [finding("guide")])
        before = self.store.snapshot(self.aid)
        self.store.record_shadow(
            self.aid,
            {"paths": ["docs/a.md"], "diff_text": "", "diff_lines": 900, "coverage": 0.1},
            "pass",
        )
        after = self.store.snapshot(self.aid)
        self.assertEqual(after["state"], before["state"])
        self.assertTrue(self.store.deployment_allowed(self.aid))
        self.store.before_deploy(self.aid)
        self.assertEqual(len(after["shadow_controls"]), 4)
        self.assertFalse(all(item["agreed"] for item in after["shadow_controls"]))

    def test_shadow_validates_verdict_change_and_inputs(self):
        with self.assertRaisesRegex(audit.AuditError, "unknown audit"):
            self.store.record_shadow("aud-nope", {"paths": ["docs/a.md"]}, "pass")
        with self.assertRaisesRegex(audit.AuditError, "auditor verdict must be pass"):
            self.store.record_shadow(self.aid, {"paths": ["docs/a.md"]}, "maybe")
        with self.assertRaisesRegex(audit.AuditError, "shadow change must be an object"):
            self.store.record_shadow(self.aid, "text", "pass")
        with self.assertRaisesRegex(audit.AuditError, "diff_lines must be a non-negative integer"):
            self.store.record_shadow(self.aid, {"paths": ["docs/a.md"], "diff_lines": -1}, "pass")
        with self.assertRaisesRegex(audit.AuditError, "coverage must be between 0 and 1"):
            self.store.record_shadow(self.aid, {"paths": ["docs/a.md"], "coverage": 1.2}, "pass")
        with self.assertRaisesRegex(audit.AuditError, "change paths must be a list"):
            self.store.record_shadow(self.aid, {"paths": "docs/a.md"}, "pass")
        self.assertEqual(self.store.shadow_controls(self.aid), [])


class RequestSelectionTests(unittest.TestCase):
    """The audit judges the requests the task list cites, not just the newest message."""

    RAW = [{"role": "user", "text": "Hide subagent sessions?", "label": "u4"},
           {"role": "user", "text": "it should be hidden", "label": "u5"},
           {"role": "user", "text": "why is it still showing?", "label": "u6"}]
    TASKS = {"sections": [
        {"id": "s0", "title": "Old", "status": "done", "requests": ["u4"], "steps": []},
        {"id": "s1", "title": "Hide child sessions", "status": "open", "requests": [],
         "steps": [{"id": "s1.5", "status": "in_progress", "requests": ["u5"]},
                   {"id": "s1.6", "status": "cancelled", "requests": ["u6"]}]}]}

    def test_requests_cited_by_the_open_sections_steps_are_judged(self):
        cited, labels, others, source = audit.select_requests(self.RAW, [], self.TASKS, None)
        self.assertEqual([m["text"] for m in cited], ["it should be hidden"])
        self.assertEqual((labels, source), (["u5"], "task_list"))
        self.assertEqual([m["label"] for m in others], ["u4", "u6"])

    def test_finish_citations_win_and_nothing_cited_falls_back_to_the_newest_only(self):
        self.assertEqual(audit.select_requests(self.RAW, ["u4"], self.TASKS, None)[3], "finish")
        cited, labels, _, source = audit.select_requests(self.RAW, [], {"sections": []}, None)
        self.assertEqual(([m["label"] for m in cited], labels, source), (["u6"], [], "newest"))

    def test_the_source_is_recorded_and_named_to_the_auditor(self):
        with tempfile.TemporaryDirectory() as root:
            store = audit.AuditStore(Path(root) / "audit.db")
            aid = store.create_audit("t", "chat", None, ["docs/a.md"], "t")["id"]
            store.snapshot_intent(aid, self.RAW[-1:], {}, [], "", [], "newest")
            self.assertEqual(store.intent_record(aid)["request_source"], "newest")
            message = audit.auditor_message("prebuild", store.snapshot(aid), self.RAW[-1:],
                                            [{"id": "request-u6", "text": "x"}], request_source="newest")
            self.assertIn("only the user's newest message was used", message)
            store.close()


class AskCardTests(unittest.TestCase):
    """Ask cards carry the auditor's own question, and later user messages re-judge them."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit("task-1", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Hide child sessions", "at": 1}], {})
        self.store.freeze_intent(self.aid, [{"id": "hide", "text": "Hide child sessions"}], "broker", "raw")
        self.store.start_build(self.aid)

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def ask(self, **extra):
        item = {"criterion": "hide", "verdict": "unclear", "evidence": "word " * 80,
                "required_change": "", "user_input_needed": True, **extra}
        return self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "ask", [item])

    def cards(self):
        return self.store.open_cards()

    def test_the_auditors_question_and_choices_make_the_card(self):
        self.ask(question="Your messages asked to hide child sessions. The change also renames them. Did you want that?",
                 choices=["Yes, keep the rename", "No, remove the rename"])
        card = self.cards()[0]
        self.assertTrue(card["question"].startswith("Your messages asked"))
        self.assertEqual(card["choices"], ["Yes, keep the rename", "No, remove the rename", "Something else…"])

    def test_without_a_question_the_generic_card_never_ends_mid_word(self):
        self.ask()
        question = self.cards()[0]["question"]
        self.assertLessEqual(len(question), 200)
        self.assertTrue(question.endswith("word…"), question)

    def test_a_question_needs_two_or_three_short_choices(self):
        with self.assertRaisesRegex(audit.AuditError, "2-3 choices"):
            self.ask(question="Keep it?", choices=["Yes"])

    def test_a_later_message_is_kept_apart_and_re_runs_the_auditor_whose_new_verdict_closes_the_card(self):
        self.ask(question="Keep the rename?", choices=["Yes", "No"])
        later = time.time() + 5
        result = self.store.add_later_messages(self.aid, [
            {"role": "user", "text": "Hide child sessions", "at": 1},
            {"role": "user", "text": "ok proceed building it as hiding children sessions", "at": later}])
        self.assertEqual([m["text"] for m in result["added"]], ["ok proceed building it as hiding children sessions"])
        self.assertEqual(result["rejudge"], "prebuild")
        # A repeat send adds nothing; the frozen intent is unchanged.
        self.assertEqual(self.store.add_later_messages(self.aid, [{"text": "ok proceed building it as hiding "
                                                                  "children sessions", "at": later}])["added"], [])
        record = self.store.intent_record(self.aid)
        self.assertEqual([m["text"] for m in record["raw_messages"]], ["Hide child sessions"])
        message = audit.auditor_message("prebuild", self.store.snapshot(self.aid), record["raw_messages"],
                                        [{"id": "hide", "text": "Hide child sessions"}],
                                        later_messages=record["later_messages"])
        self.assertIn("## Later user messages", message)
        self.assertIn("ok proceed building it as hiding children sessions", message)
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "pass",
                                  [{"criterion": "hide", "verdict": "met", "evidence": "user confirmed",
                                    "required_change": "", "user_input_needed": False}])
        self.assertEqual(self.cards(), [])
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")

    def test_a_later_message_without_an_open_ask_is_kept_but_runs_nothing(self):
        result = self.store.add_later_messages(self.aid, [{"text": "also add a toggle", "at": time.time() + 5}])
        self.assertEqual((len(result["added"]), result["rejudge"]), (1, None))

    def test_a_card_answer_goes_back_to_the_auditor_as_a_later_message(self):
        self.ask(question="Keep the rename?", choices=["Yes, keep it", "No, remove it"])
        answered = self.store.answer_card(self.cards()[0]["id"], {"choice": "No, remove it", "text": "only hide"}, "u")
        self.assertEqual(answered["rejudge"], "prebuild")
        later = self.store.intent_record(self.aid)["later_messages"]
        self.assertIn("No, remove it. only hide", later[-1]["text"])
        self.assertEqual(self.store.snapshot(self.aid)["state"], "awaiting_user")

    def test_proceed_on_a_generic_ask_card_still_proceeds(self):
        self.ask()
        self.store.answer_card(self.cards()[0]["id"], {"choice": "Proceed on best guess"}, "u")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")

    def test_round_limit_card_asks_plainly(self):
        item = {"criterion": "hide", "verdict": "not met", "evidence": "still shown",
                "required_change": "hide them", "user_input_needed": False}
        for _ in range(audit.SEND_BACKS_BEFORE_USER):
            self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "revise", [item])
        question = self.cards()[0]["question"]
        self.assertEqual("This change was sent back 3 times. Still open: finding 3: still shown. What should happen?",
                         question)


class SendBackTests(unittest.TestCase):
    """R1b: change fingerprints, numbered findings, the third send-back's question and its three answers."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.audit("main", "src/a.rs")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def audit(self, name, path):
        aid = self.store.create_audit(name, "chat-" + name, None, [path], name)["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": name}], {})
        self.store.freeze_intent(aid, [{"id": "guide", "text": name}], "broker", "frozen")
        self.store.start_build(aid, "in-1")
        return aid

    def send_back(self, aid, launch, findings=None):
        return self.store.record_verdict(aid, "pre", "auditor", "revise",
                                         findings or [finding("guide", "not met", "fix it")], launch_id=launch)

    def asked(self, aid=None):
        aid = aid or self.aid
        for n in range(audit.SEND_BACKS_BEFORE_USER):
            self.send_back(aid, "l%d" % n)
        return [c for c in self.store.cards(aid, "open") if c["batch"] == "finding"][0]

    def test_change_fingerprint_rules(self):
        lines = ["line %d" % n for n in range(100)]
        text = lambda rows: "\n".join(rows).encode()
        edit = lambda rows, n, value: rows[:n] + [value] + rows[n + 1:]
        fp = lambda before, after, modes=(0o644, 0o644), name="v3/a.py": audit.change_fingerprint(
            [(name, None if before is None else (modes[0], before), None if after is None else (modes[1], after))])
        first = fp(text(lines), text(edit(lines, 50, "changed")))
        above = ["new top %d" % n for n in range(20)]
        self.assertEqual(first, fp(text(above + lines), text(above + edit(lines, 50, "changed"))))
        moved = lines[:10] + lines[60:70] + lines[10:60] + lines[70:]
        others = [
            fp(text(lines), text(edit(edit(lines, 50, "changed"), 52, "also"))),
            fp(text(lines), text(moved)),
            fp(text(lines), text(edit(lines, 50, "    line 50"))),
            fp(text(lines), text(lines), (0o644, 0o755)),
            fp(b"\0bin", b"\0bon"),
            fp(None, text(lines)),
            fp(text(lines), None),
        ]
        self.assertEqual(len({first, *others}), len(others) + 1)
        self.assertTrue(first.startswith("chg1:"))

    def test_the_same_edit_in_another_identical_block_is_a_different_change(self):
        # Repeated blocks, as in repeated JSON entries or match arms: the edit's text and context are the same in each.
        block = ["{", '  "name": "x",', '  "on": false,', '  "size": 1,', "}"]
        rows = ["head"] + block * 6 + ["tail"]  # blocks 2 to 5 have identical surroundings too
        text = lambda r: "\n".join(r).encode()
        fp = lambda before, after: audit.change_fingerprint([("v3/a.json", (0o644, text(before)), (0o644, text(after)))])
        def turned_on(rows, which):
            out, seen = list(rows), 0
            for i, line in enumerate(out):
                if line == '  "on": false,':
                    seen += 1
                    if seen == which:
                        out[i] = '  "on": true,'
            return out
        second, third = fp(rows, turned_on(rows, 2)), fp(rows, turned_on(rows, 3))
        self.assertNotEqual(second, third)
        # A pure rebase that shifts the lines, but not which block it is, keeps the pass.
        shifted = ["new %d" % n for n in range(7)] + rows
        self.assertEqual(second, fp(shifted, turned_on(shifted, 2)))
        # Lines added above the blocks that hold another identical block move the occurrence: a different change.
        extra = block + rows
        self.assertNotEqual(second, fp(extra, turned_on(extra, 2)))
        # A block that occurs once is unchanged from before: no occurrence is added.
        once = ["a %d" % n for n in range(20)]
        self.assertEqual(audit._hunk_rows(["@@ -8,7 +8,7 @@", " a 7"], once), ["@@", " a 7"])

    def test_the_third_send_back_asks_the_user_whatever_the_finding(self):
        self.send_back(self.aid, "l1")
        self.send_back(self.aid, "l2", [finding("guide", "not met", "a"), finding("guide", "partly", "b")])
        self.assertEqual(self.store.cards(self.aid, "open"), [])
        result = self.send_back(self.aid, "l3", [dict(finding("other", "not met", "rename"), evidence="wrong name"),
                                                 finding("guide")])
        cards = self.store.cards(self.aid, "open")
        self.assertEqual(len(cards), 1)
        card = cards[0]
        self.assertEqual((card["batch"], card["choices"], card["criterion"], card["findings"]),
                         ("finding", audit.FINDING_CHOICES, "guide", [4]))
        self.assertEqual(card["question"],
                         "This change was sent back 3 times. Still open: finding 4: wrong name. What should happen?")
        self.assertEqual(result["cards_for_user"], ["guide"])
        self.assertEqual(self.store.snapshot(self.aid)["state"], "awaiting_user")

    def test_a_correction_is_not_another_send_back(self):
        self.send_back(self.aid, "l1")
        self.send_back(self.aid, "l1", [finding("guide", "not met", "fix it better")])
        self.send_back(self.aid, "l2")
        self.assertEqual(self.store._send_backs(self.aid), 2)
        self.assertEqual(self.store.cards(self.aid, "open"), [])

    def test_the_three_answers_to_a_finding_question(self):
        expected = {"Proceed anyway": ("allowed", "prebuild_passed"), "Fix it first": ("fix first", "revising"),
                    "Stop this change": ("open", "stopped")}
        for choice, (status, state) in expected.items():
            aid = self.audit(choice, "src/b.rs")
            card = self.asked(aid)
            self.store.answer_card(card["id"], {"choice": choice})
            found = self.store.db.execute("SELECT status FROM audit_findings WHERE audit_id=? AND number=3",
                                          (aid,)).fetchone()[0]
            self.assertEqual((found, self.store.snapshot(aid)["state"]), (status, state), choice)
            overrides = self.store.db.execute("SELECT COUNT(*) FROM accuracy WHERE audit_id=? AND kind='user_override'",
                                              (aid,)).fetchone()[0]
            self.assertEqual(overrides, choice == "Proceed anyway")
        self.assertTrue(self.store.deploy_gate(self.store.latest_for_task("Proceed anyway")["id"])["deploy"])

    def test_stopping_a_change_closes_its_other_questions(self):
        card = self.asked()
        row = self.store._audit(self.aid)
        with self.store.db:
            other = self.store._insert_card(row, "guide", "pre", "Which way?", ["A", "B"], "ask", audit._now())
        self.store.answer_card(card["id"], {"choice": "Stop this change"})
        self.assertEqual(self.store.cards(self.aid, "open"), [])
        self.assertEqual(self.store.card(other)["outcome"]["text"], audit.TEXT_STOPPED)
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "cancel")

    def test_text_alone_does_not_answer_a_finding_question(self):
        card = self.asked()
        with self.assertRaisesRegex(audit.AuditError, "choose Proceed anyway"):
            self.store.answer_card(card["id"], {"text": "do it"})
        self.assertEqual(self.store.card(card["id"])["status"], "open")
        self.store.answer_card(card["id"], {"choice": "Fix it first", "text": "do it"})
        later = self.store.intent_record(self.aid)["later_messages"][-1]
        self.assertEqual(later["text"], 'The user answered "Fix it first" about finding 3: do it')

    def test_silence_never_answers_a_finding_question(self):
        aid = self.audit("low", "docs/a.md")
        card = self.asked(aid)
        self.store.sweep_timeouts(audit._now() + 10 ** 6)
        self.assertEqual(self.store.card(card["id"])["status"], "open")
        self.assertFalse(self.store.deploy_gate(aid)["deploy"])

    def test_silence_never_answers_an_ask_beside_a_proven_finding(self):
        ask = dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])
        proven = dict(finding("guide", "not met", "keep the lock"), harm="broken behaviour", confidence="proven")
        held, free = self.audit("held", "docs/a.md"), self.audit("free", "docs/b.md")
        self.store.record_verdict(held, "pre", "auditor", "ask", [ask, proven])
        self.store.record_verdict(free, "pre", "auditor", "ask", [ask])
        self.store.sweep_timeouts(audit._now() + 10 ** 6)
        self.assertEqual(len(self.store.cards(held, "open")), 1)
        self.assertFalse(self.store.deploy_gate(held)["deploy"])
        self.assertEqual(self.store.cards(free, "open"), [])

    def test_a_timeout_never_releases_a_sent_back_draft(self):
        self.send_back(self.aid, "l1")
        self.store.submit_evidence(self.aid, "guide", "checked it again")
        self.assertTrue(self.store.sent_back(self.aid))
        result = self.store.record_timeout(self.aid, "pre", "auditor", reason="crashed")
        self.assertEqual((result["findings"], self.store.snapshot(self.aid)["state"]), ([], "revising"))
        self.assertTrue(self.store.bind_inputs(self.aid, "in-2"))
        self.assertFalse(self.store.sent_back(self.aid))

    def test_a_late_verdict_closes_the_no_verdict_question(self):
        aid = self.audit("high", "crates/modules/access/a.rs")
        self.store.record_timeout(aid, "pre", "auditor", reason="crashed")
        self.assertFalse(self.store.deploy_gate(aid)["deploy"])
        self.store.record_verdict(aid, "pre", "auditor", "pass", [finding("guide")])
        self.assertTrue(self.store.deploy_gate(aid)["deploy"])

    def test_turning_the_auditor_off_closes_a_finding_question(self):
        card = self.asked()
        self.store.skip_stage(self.aid, "pre")
        self.assertEqual(self.store.cards(self.aid, "open"), [])
        self.assertEqual(self.store.card(card["id"])["outcome"]["text"], audit.TEXT_OFF)
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "allow")

    def test_older_rows_and_tables_gain_the_new_columns(self):
        for table, column in (("verdicts", "launch_id"), ("cards", "findings"), ("audits", "decisions"),
                              ("audits", "wait_seconds"), ("audits", "late_audit")):
            self.assertIn(column, {row[1] for row in self.store.db.execute("PRAGMA table_info(" + table + ")")})
        self.assertEqual(self.store.card(self.store.open_card(self.aid, "guide", "pre", "Q?", ["A", "B"])["id"])
                         ["findings"], [])


if __name__ == "__main__":
    unittest.main()


class DisputeTests(unittest.TestCase):
    """R3a: a builder contests numbered findings of a send-back; a dispute check or the user decides them."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit("task-1", "chat-1", None, ["src/a.rs"], "task")["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Fix the guide"}], {})
        self.store.freeze_intent(self.aid, [{"id": "c1", "text": "Fix the guide"}], "broker", "frozen")
        self.store.start_build(self.aid, "chg1:a")
        self.pre = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")["id"]
        self.send_back()

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    @staticmethod
    def item(harm, evidence, change, confidence="proven", criterion="c1"):
        return {"criterion": criterion, "verdict": "not met", "evidence": evidence, "required_change": change,
                "harm": harm, "confidence": confidence}

    def send_back(self, launch=None, items=None):
        result = self.store.record_verdict(self.aid, "pre", "agent-pre", "revise", items or [
            self.item("broken behaviour", "the index is never built", "build the index"),
            self.item("security", "the route skips the owner check", "check the owner"),
            self.item("broken behaviour", "a slow path maybe", "cache it", confidence="suspected"),
        ], launch_id=launch or self.pre)
        self.store.finish_launches(self.aid, "prebuild", "finished")  # the host does it after recording
        return result

    def status(self, number):
        return self.store.db.execute("SELECT status FROM audit_findings WHERE audit_id=? AND number=?",
                                     (self.aid, number)).fetchone()[0]

    def dispute(self, *numbers, timeout=900):
        claims = audit.dispute_claims([{"number": n, "reason": "proof for %d" % n} for n in numbers])
        kind = self.store.check_dispute(self.aid, claims)
        if kind == "again":
            return self.store.ask_about_findings(self.aid, claims)
        return self.store.open_dispute(self.aid, claims, "agent-pre", "the dispute message", timeout)

    def results(self, *items):
        launch = self.store.open_launch(self.aid, "dispute")
        return self.store.record_dispute(launch["id"], list(items))

    @staticmethod
    def result(number, result, **extra):
        return {"number": number, "result": result, "evidence": "checked %d." % number, **extra}

    def state(self):
        return self.store.snapshot(self.aid)["state"]

    def test_a_dispute_opens_one_check_and_holds_the_release(self):
        launch = self.dispute(1)
        self.assertEqual(self.status(1), "disputed")
        self.assertEqual((launch["role"], launch["stage"], launch["mode"]), ("dispute", "dispute", "dispute"))
        self.assertEqual(len(self.store.db.execute("SELECT id FROM auditor_launches WHERE role='dispute'").fetchall()), 1)
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual((gate["decision"], gate["reason"]), ("hold", audit.DISPUTE_HOLD))
        self.assertEqual(self.state(), "revising")

    def test_each_refusal_names_what_to_do(self):
        with self.subTest("D0"):
            for bad in ([], [{"number": 1}], [{"number": True, "reason": "x"}], [{"number": 1, "reason": " "}],
                        [{"number": 1, "reason": "a"}, {"number": 1, "reason": "b"}], [{"number": 0, "reason": "x"}],
                        [{"number": 1, "reason": "x" * 2001}], [{"number": n, "reason": "x"} for n in range(1, 18)]):
                with self.assertRaisesRegex(audit.AuditError, "^" + re.escape(audit.D0) + "$"):
                    audit.dispute_claims(bad)
        with self.subTest("D8"):
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: this audit has no finding 9. The findings "
                                        "that hold this release are 1, 2.$"):
                self.dispute(9)
        with self.subTest("D4"):
            launch = self.dispute(1)
            hhmm = time.strftime("%H:%M", time.localtime(launch["deadline_at"]))
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: a dispute of this send-back is still being "
                                        "checked, until " + hhmm + ". Wait for its answer.$"):
                self.dispute(2)
        self.results(self.result(1, "stands"))
        with self.subTest("D6"):
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: this send-back was already disputed once. "
                                        "Fix finding 2, then finish again.$"):
                self.dispute(2)
        with self.subTest("D5"):
            self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge again")
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: an auditor is judging the changed version "
                                        "now. Wait for its answer.$"):
                self.dispute(1)
            self.store.finish_launches(self.aid, "prebuild", "superseded")
        with self.subTest("D9"):
            second = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")["id"]
            self.store.finish_launches(self.aid, "prebuild", "finished")
            self.send_back(second, [self.item("data loss", "rows are dropped", "keep the rows")])
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: finding 1 is from an earlier send-back. The "
                                        "findings that hold this release are 3.$"):
                self.dispute(1)
        with self.subTest("D11"):
            self.store.db.execute("UPDATE audit_findings SET status='fix first' WHERE number=3")
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: the user chose Fix it first for finding 3. "
                                        "Fix it, then finish again.$"):
                self.dispute(3)
        with self.subTest("D10"):
            self.store.db.execute("UPDATE audit_findings SET status='withdrawn' WHERE number=3")
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: finding 3 is already settled \\(withdrawn\\).$"):
                self.dispute(3)
        with self.subTest("D7"):
            self.store.db.execute("UPDATE audits SET state='building' WHERE id=?", (self.aid,))
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: nothing is sent back. The build audit is in "
                                        "state building.$"):
                self.dispute(3)
        with self.subTest("D3"):
            self.store.db.execute("UPDATE audits SET state='awaiting_user' WHERE id=?", (self.aid,))
            with self.assertRaisesRegex(audit.AuditError, "^Not disputed: a question about this release waits for the "
                                        "user \\(no card yet\\). The answer decides.$"):
                self.dispute(3)
            card = self.store.open_card(self.aid, "c1", "pre", "Which?", ["A", "B"])
            with self.assertRaisesRegex(audit.AuditError, "\\(" + card["id"] + "\\)"):
                self.dispute(3)

    def test_a_mixed_call_names_the_finding_never_contested(self):
        self.dispute(1)
        self.results(self.result(1, "stands"))
        with self.assertRaisesRegex(audit.AuditError, "Fix finding 2, then"):
            self.dispute(1, 2)
        self.store.db.execute("UPDATE audit_findings SET status='withdrawn' WHERE number=2")
        with self.assertRaisesRegex(audit.AuditError, "already settled \\(withdrawn\\)"):
            self.dispute(2)

    def test_all_withdrawn_passes_without_changing_the_verdict(self):
        self.dispute(1, 2)
        answer = self.results(self.result(1, "withdrawn", quote_from="src/a.rs", quote="build_index()"),
                              self.result(2, "withdrawn", quote_from="request", quote="Fix the guide"))
        self.assertEqual((answer["verdict"], answer["state"]), ("pass", "prebuild_passed"))
        snap = self.store.snapshot(self.aid)
        self.assertEqual((snap["prebuild_verdict"], snap["dispute_verdict"]), ("revise", "pass"))
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])
        self.assertEqual(self.store.builder_text(self.aid), "The build audit no longer holds this release (finding 1: "
                         "withdrawn; finding 2: withdrawn). Change nothing and finish again: build_release "
                         "action=reopen, then action=finish.")

    def test_an_undisputed_finding_still_holds(self):
        self.dispute(1)
        self.results(self.result(1, "withdrawn", quote_from="request", quote="Fix the guide"))
        self.assertEqual(self.state(), "revising")
        text = self.store.builder_text(self.aid, local=True)
        self.assertEqual(text, "The build audit's dispute check is done. Not disputed, still to fix: finding 2. Fix it, "
                         "then finish again: tools/broker-cycle.py reopen task-1, then finish.\n"
                         "Finding 1 withdrawn: checked 1")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise")
        self.assertTrue(self.store.deploy_gate(self.aid)["reason"].startswith("pre-build audit asked for changes. "))

    def test_unproven_security_asks_the_user(self):
        self.dispute(2)
        self.results(self.result(2, "unproven"))
        self.assertEqual((self.status(2), self.state()), ("user decides", "awaiting_user"))
        card = self.store.cards(self.aid, "open")[0]
        self.assertTrue(card["question"].startswith("Nobody could prove or rule out finding 2 (security): "))
        self.assertEqual(card["findings"], [2])
        other = DisputeTests("test_unproven_security_asks_the_user")
        other.setUp()
        try:
            other.dispute(1)
            other.results(other.result(1, "unproven"))
            self.assertEqual(other.status(1), "unproven")
            self.assertEqual(other.store.cards(other.aid, "open"), [])
        finally:
            other.tearDown()

    def test_user_decides_opens_one_card_per_finding(self):
        self.dispute(1, 2)
        self.results(self.result(1, "user decides", question="Is the index wanted? " + "x" * 170),
                     self.result(2, "user decides", question="Is the owner check wanted?"))
        # Opened in one step, they share a time: order them by finding.
        cards = sorted(self.store.cards(self.aid, "open"), key=lambda card: card["findings"])
        self.assertEqual([c["findings"] for c in cards], [[1], [2]])
        for card in cards:
            self.assertLessEqual(len(card["question"]), audit.FINDING_QUESTION_CHARS)
            self.assertEqual(card["choices"], audit.FINDING_CHOICES)
            self.assertEqual((card["batch"], card["stage"]), ("finding", "pre"))
        self.assertTrue(cards[1]["question"].startswith("Finding 2 of the build audit depends on you. Is the owner "
                                                        "check wanted? The finding: the route skips the owner check."))

    def test_no_answer_means_the_finding_stands(self):
        launch = self.dispute(1)
        self.store.sweep_timeouts(now=launch["deadline_at"] + 1)
        self.assertEqual((self.status(1), self.state()), ("stands", "revising"))
        row = self.store.dispute_row(launch["id"])
        self.assertEqual((row["verdict"], row["timed_out"], row["auditor"]), ("revise", True, audit.NO_FREE_AUDITOR))
        self.assertEqual(self.store.builder_text(self.aid), "The dispute check gave no answer in time, so finding 1 "
                         "stands. Fix it, then finish again: build_release action=reopen, then action=finish. "
                         "Contesting it again asks the user.")
        self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        self.store.db.execute("UPDATE audit_findings SET status='open',contested_at=NULL WHERE number=2")
        second = self.store.open_dispute(self.aid, [{"number": 2, "reason": "proof"}], "agent-pre", "m", 900)
        self.store.sweep_timeouts(now=second["deadline_at"] + 1)
        self.assertEqual(self.store.cards(self.aid, "open"), [])
        self.assertEqual(self.status(2), "stands")

    def test_a_failed_check_retries_on_the_same_clock_then_stands(self):
        first = self.dispute(1)
        timeouts = []
        self.store.record_timeout = lambda *a, **k: timeouts.append(a)
        for attempt in range(audit.AUDITOR_RETRIES + 1):
            launch = self.store.open_launch(self.aid, "dispute")
            self.assertEqual(launch["deadline_at"], first["deadline_at"])
            self.store.db.execute("UPDATE auditor_launches SET status='launched',acknowledged_at=1,not_before=NULL "
                                  "WHERE id=?", (launch["id"],))
            self.store.fail_launch(launch["id"], "the chat crashed")
        self.assertIsNone(self.store.open_launch(self.aid, "dispute"))
        self.assertEqual((self.status(1), self.state()), ("stands", "revising"))
        self.assertEqual(timeouts, [])
        row = self.store.db.execute("SELECT findings,auditor FROM verdicts WHERE stage='dispute'").fetchone()
        self.assertIn("the dispute check could not run (the chat crashed)", row["findings"])
        self.assertEqual(row["auditor"], "agent-pre")

    def test_contesting_a_standing_finding_asks_the_user(self):
        self.dispute(1)
        self.results(self.result(1, "stands"))
        self.dispute(1)
        self.assertIsNone(self.store.open_launch(self.aid, "dispute"))
        card = self.store.cards(self.aid, "open")[0]
        self.assertTrue(card["question"].startswith("The build auditor and the builder disagree about finding 1. "))
        self.assertIn("The check said it stands: checked 1.", card["question"])
        self.assertEqual((self.status(1), self.state()), ("user decides", "awaiting_user"))

    def answer(self, choice, text=""):
        card = self.store.cards(self.aid, "open")[0]
        return self.store.answer_card(card["id"], {"choice": choice, "text": text}, "user-1")

    def asked_about(self, *numbers):
        self.dispute(*numbers)
        self.results(*[self.result(n, "user decides", question="Wanted?") for n in numbers])

    def test_the_card_answers_after_a_dispute(self):
        self.store.db.execute("UPDATE audit_findings SET status='withdrawn' WHERE number=2")
        self.asked_about(1)
        self.answer("Proceed anyway")
        self.assertEqual((self.status(1), self.state()), ("allowed", "prebuild_passed"))
        self.assertIn("(finding 1: allowed; finding 2: withdrawn)", self.store.builder_text(self.aid))
        self.store.db.execute("UPDATE audit_findings SET status='user decides' WHERE number=1")
        self.store._insert_card(self.store._audit(self.aid), "c1", "pre", "Q", audit.FINDING_CHOICES, "finding",
                                time.time(), [1])
        self.answer("Fix it first", "Please add the index.")
        self.assertEqual(self.state(), "revising")
        self.assertEqual(self.store.builder_text(self.aid), 'The user chose "Fix it first" for finding 1. Please add '
                         'the index. Fix it, then finish again: build_release action=reopen, then action=finish.')
        self.store.db.execute("UPDATE audit_findings SET status='user decides' WHERE number=1")
        self.store._insert_card(self.store._audit(self.aid), "c1", "pre", "Q", audit.FINDING_CHOICES, "finding",
                                time.time(), [1])
        self.answer("Stop this change")
        self.assertEqual(self.state(), "stopped")

    def test_proceed_on_one_finding_never_releases_the_others(self):
        self.asked_about(1, 2)
        self.answer("Proceed anyway")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "hold")
        self.answer("Fix it first")
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise")
        other = DisputeTests("test_proceed_on_one_finding_never_releases_the_others")
        other.setUp()
        try:
            other.asked_about(1)
            other.answer("Proceed anyway")
            self.assertEqual((other.state(), other.store.deploy_gate(other.aid)["decision"]), ("revising", "revise"))
            self.assertIn("Not disputed, still to fix: finding 2.", other.store.builder_text(other.aid))
        finally:
            other.tearDown()

    def test_a_changed_finish_ends_the_dispute(self):
        launch = self.dispute(1)
        self.assertTrue(self.store.bind_inputs(self.aid, "chg1:b"))
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "superseded")

    def test_an_unchanged_finish_names_the_dispute(self):
        with self.assertRaisesRegex(audit.AuditError, "^No changes since the send-back. Fix what the findings name, or "
                                    "dispute a finding you can prove wrong: buildctl.py audit task-1 --dispute N "
                                    "\"reason and proof\". Then finish again.$"):
            self.store.bind_inputs(self.aid, "chg1:a", local=True)
        launch = self.dispute(1)
        hhmm = time.strftime("%H:%M", time.localtime(launch["deadline_at"]))
        with self.assertRaisesRegex(audit.AuditError, "^No changes since the send-back, and its dispute is still being "
                                    "checked, until " + hhmm + ". Wait for its answer, or fix what the findings name "
                                    "and finish again.$"):
            self.store.bind_inputs(self.aid, "chg1:a")
        self.results(self.result(1, "stands"))
        with self.assertRaisesRegex(audit.AuditError, "^No changes since the send-back. Fix what the findings name, "
                                    "then finish again.$"):
            self.store.bind_inputs(self.aid, "chg1:a")

    def test_evidence_does_not_buy_another_audit(self):
        self.store.submit_evidence(self.aid, "c1", "check job 1 passed", ["python_test"])
        with self.assertRaisesRegex(audit.AuditError, "^No changes since the send-back"):
            self.store.bind_inputs(self.aid, "chg1:a")

    def test_a_won_dispute_finishes_unchanged(self):
        self.dispute(1, 2)
        self.results(self.result(1, "withdrawn", quote_from="request", quote="Fix the guide"),
                     self.result(2, "withdrawn", quote_from="request", quote="Fix the guide"))
        self.assertFalse(self.store.bind_inputs(self.aid, "chg1:a"))
        self.assertEqual(self.state(), "prebuild_passed")

    def test_dispute_rows_never_open_ask_cards(self):
        launch = self.dispute(1)
        self.store.db.execute("INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at,"
                              "launch_id) VALUES('ver-x',?,'dispute','a','ask','[]',0,?,?)",
                              (self.aid, time.time() + 5, launch["id"]))
        self.store.db.execute("UPDATE audits SET state='awaiting_user' WHERE id=?", (self.aid,))
        self.store.finish_launches(self.aid, "dispute", "finished")
        self.store.finish_launches(self.aid, "prebuild", "finished")
        self.store._recover_asks()
        self.assertIsNone(self.store._ask_role(self.aid))

    def test_the_release_note_names_the_users_decision(self):
        self.store.db.execute("UPDATE audit_findings SET status='withdrawn' WHERE number=2")
        self.asked_about(1)
        self.answer("Proceed anyway")
        note = self.store.pass_note(self.aid)
        self.assertTrue(note.startswith("released by the user's decision on finding 1\n" + audit.FOLLOW_UPS + "\n"))
        self.assertIn("- [c1] cache it", note)

    def test_texts_fit_their_limit_and_keep_the_commands(self):
        second = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")["id"]
        self.store.finish_launches(self.aid, "prebuild", "finished")
        self.send_back(second, [self.item("broken behaviour", "e" * 3000, "c" * 1200) for _ in range(16)])
        for local in (False, True):
            text = self.store.builder_text(self.aid, local=local, limit=1000)
            self.assertLessEqual(len(text), 1000)
            self.assertIn(audit.dispute_how("task-1", local), text)
            self.assertTrue(text.endswith("Then finish again: " + audit.finish_again("task-1", local) + "."))
            self.assertIn("more; run: buildctl.py audit task-1", text)

    def test_metrics_count_disputes(self):
        self.dispute(1)
        self.results(self.result(1, "withdrawn", quote_from="request", quote="Fix the guide"))
        launch = self.store.open_dispute(self.aid, [{"number": 2, "reason": "proof"}], "agent-pre", "m", 900)
        self.store.sweep_timeouts(now=launch["deadline_at"] + 1)
        post = self.store.create_audit("task-2", "chat-2", None, ["src/b.rs"], "b")["id"]
        self.store.snapshot_intent(post, [{"role": "user", "text": "b"}], {})
        self.store.freeze_intent(post, [{"id": "c1", "text": "b"}], "broker", "frozen")
        self.store.db.execute("INSERT INTO audit_findings(audit_id,number,verdict_id,position,status) VALUES(?,1,"
                              "'ver-post','0','open')", (post,))
        self.store.db.execute("INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at) "
                              "VALUES('ver-post',?,'post','a','revise','[]',0,?)", (post, time.time()))
        self.store.add_wait(self.aid, 700)
        first = self.store.metrics(30)
        pipeline = first["pipeline"]
        self.assertEqual(pipeline["send_backs"], 1)
        self.assertEqual(pipeline["blocking_findings"], 2)
        self.assertEqual(pipeline["disputes"], {"opened": 1, "stands": 0, "withdrawn": 1, "unproven": 0,
                                                "user decides": 0, "no answer": 1})
        self.assertEqual(pipeline["wait_seconds"], {"count": 1, "median": 700.0, "p90": 700.0, "over_600": 1})
        self.assertEqual(set(pipeline), {"send_backs", "blocking_findings", "disputes", "wait_seconds",
                                         "slot_wait_seconds", "finish_to_verdict_seconds", "released", "not_audited",
                                         "pauses", "late"})
        self.assertEqual(self.store.metrics(30, now=first["generated_at"] + 1)["digest"], first["digest"])
        self.assertEqual(audit.p90([5, 1, 3, 2, 4, 6, 7, 8, 9, 10]), 9)

    def test_switching_audits_off_ends_a_dispute(self):
        launch = self.dispute(1)
        self.store.skip_stage(self.aid, "pre")
        self.assertEqual(self.state(), "prebuild_passed")
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "superseded")

    def test_only_an_other_finding_was_disputed(self):
        for result, state in (("withdrawn", "prebuild_passed"), ("user decides", "awaiting_user")):
            other = DisputeTests("test_only_an_other_finding_was_disputed")
            other.setUp()
            try:
                second = other.store.enqueue_launch(other.aid, "prebuild", "agent-pre", "judge")["id"]
                other.store.finish_launches(other.aid, "prebuild", "finished")
                other.send_back(second, [other.item("broken behaviour", "a wrong name", "rename", criterion="other"),
                                         finding("c1")])
                other.dispute(3)
                extra = {"quote_from": "request", "quote": "Fix the guide"} if result == "withdrawn" else {"question": "Rename?"}
                other.results(other.result(3, result, **extra))
                self.assertEqual(other.state(), state)
                if result == "user decides":
                    card = other.store.cards(other.aid, "open")[0]
                    self.assertEqual((card["stage"], card["criterion"]), ("pre", "c1"))
            finally:
                other.tearDown()

    def test_a_send_back_that_waits_for_the_user_says_so(self):
        for n in range(2):
            launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")["id"]
            self.store.finish_launches(self.aid, "prebuild", "finished")
            self.send_back(launch, [self.item("broken behaviour", "still broken %d" % n, "fix it")])
        self.assertEqual(self.state(), "awaiting_user")
        self.assertEqual(self.store.builder_text(self.aid), "pre-build audit asked for changes. Findings:\n"
                         "- finding 4 [c1] not met: still broken 1 Required change: fix it (broken behaviour, proven)\n"
                         "This change was sent back 3 times, so the user is asked what to do. Change nothing until "
                         "the user answers.")

    def test_a_text_sent_while_the_release_runs_says_when_to_reopen(self):
        self.assertIn("Then finish again: once this release has ended, build_release action=reopen",
                      self.store.builder_text(self.aid, live_job=True))
        self.assertIn("Then finish again: build_release action=reopen",
                      self.store.builder_text(self.aid, live_job=False))
        self.assertIn("Then finish again: run the install again.",
                      self.store.builder_text(self.aid, install=True, live_job=True))
        self.dispute(1)
        self.results(self.result(1, "stands"))
        self.assertIn("finish again: once this release has ended, tools/broker-cycle.py reopen task-1",
                      self.store.builder_text(self.aid, local=True, live_job=True))
