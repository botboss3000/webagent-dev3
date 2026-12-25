"""End-to-end demo audit: a trivial docs change through the whole audit pipeline."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("build_audit", ROOT / "build-service/audit.py")
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


class DemoAuditTests(unittest.TestCase):
    """One trivial change audited from raw request to completed post-build audit."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def run_runner(self, package, request):
        completed = subprocess.run(
            [sys.executable, "-I", "-B", str(ROOT / "abilities/Administrator" / package / "runner.py")],
            input=json.dumps(request), capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        return json.loads(completed.stdout)

    def test_trivial_docs_change_passes_prebuild_postbuild_and_shadow_controls(self):
        created = self.store.create_audit(
            "demo-docs-typo", "demo-session", "demo-job-1", ["docs/build-audit.md"],
            "Fix the typo in the build audit doc",
        )
        aid = created["id"]
        self.assertEqual(created["tier"], "low")
        self.assertEqual(created["state"], "intent_draft")

        self.store.snapshot_intent(
            aid,
            [{"role": "user", "text": "Fix the typo 'teh' to 'the' in docs/build-audit.md."}],
            {"sections": [{"title": "Fix the typo", "steps": [
                {"label": "Correct the typo in docs/build-audit.md",
                 "verification": "grep the sentence and confirm it reads correctly"}]}]},
        )
        frozen = self.store.freeze_intent(
            aid,
            [{"id": "typo-fixed",
              "text": "The typo 'teh' is corrected to 'the' in docs/build-audit.md."}],
            "prebuild-auditor", "Validated against the raw user request",
        )
        self.assertEqual(frozen["intent_version"], 1)
        criteria = [{"id": item["id"], "text": item["text"]} for item in frozen["criteria"]]

        prebuild = audit.auditor_spec("prebuild", "frontier-a", "family-a")
        self.assertTrue(prebuild["read_only"])
        self.assertEqual(prebuild["write_tools"], [])
        self.store.register_auditor(
            aid, "prebuild", "agent-prebuild", "prebuild_audit", "frontier-a", "family-a"
        )
        self.store.start_build(aid)

        pre_response = self.run_runner("prebuild_audit", {
            "protocol": 1, "invocation_id": "demo-pre-1", "tool": "prebuild_audit_verdict",
            "arguments": {
                "criteria": criteria, "verdict": "pass",
                "findings": [{
                    "criterion": "typo-fixed", "verdict": "met",
                    "evidence": "The single-line edit fixes the sentence without changing scope.",
                    "required_change": "", "user_input_needed": False,
                    # Every finding carries the auditor's test review since 12-16 (e50c6fe9).
                    "tests": {"coverage": "not needed", "missing_cases": []},
                }],
            },
        })
        self.assertEqual(pre_response["status"], "success")
        prebuild_result = self.store.record_verdict(
            aid, "pre", "prebuild-auditor", pre_response["output"]["verdict"],
            pre_response["output"]["findings"],
        )
        self.assertEqual(prebuild_result["audit"]["state"], "prebuild_passed")
        gate = self.store.deploy_gate(aid)
        self.assertEqual(gate["decision"], "allow")
        self.assertTrue(gate["deploy"])
        self.assertFalse(gate["cancel_job"])
        self.store.before_deploy(aid)

        self.store.mark_deployed(aid, "demo-job-1")
        postbuild = audit.auditor_spec("postbuild", "frontier-b", "family-b")
        self.assertTrue(postbuild["read_only"])
        self.store.register_auditor(
            aid, "postbuild", "agent-postbuild", "postbuild_audit", "frontier-b", "family-b"
        )
        self.store.submit_evidence(
            aid, "typo-fixed", "Checked the edited sentence in docs/build-audit.md.",
            [{"check": "read the changed sentence", "result": "passes"}],
        )
        self.store.start_postbuild(aid)
        self.assertEqual(self.store.snapshot(aid)["state"], "postbuilding")

        post_response = self.run_runner("postbuild_audit", {
            "protocol": 1, "invocation_id": "demo-post-1", "tool": "postbuild_audit_verdict",
            "arguments": {
                "criteria": criteria, "verdict": "pass",
                "findings": [{
                    "criterion": "typo-fixed", "verdict": "met",
                    "evidence": "The deployed doc now reads 'the' and the sentence is correct.",
                    "required_change": "", "user_input_needed": False,
                    # Every finding carries the auditor's test review since 12-16 (e50c6fe9).
                    "tests": {"coverage": "not needed", "missing_cases": []},
                }],
            },
        })
        self.assertEqual(post_response["status"], "success")
        postbuild_result = self.store.record_verdict(
            aid, "post", "postbuild-auditor", post_response["output"]["verdict"],
            post_response["output"]["findings"],
        )
        self.assertEqual(postbuild_result["audit"]["state"], "complete")

        shadow = self.store.record_shadow(
            aid, {"paths": ["docs/build-audit.md"], "diff_text": "- teh\n+ the",
                  "diff_lines": 2, "coverage": 0.9},
            "pass",
        )
        self.assertEqual(shadow["total"], 4)
        self.assertEqual(shadow["agreed"], 4)
        self.assertFalse(any(item["triggered"] for item in shadow["controls"]))

        view = self.store.snapshot(aid)
        self.assertEqual(view["state"], "complete")
        self.assertEqual(view["tier"], "low")
        self.assertEqual([item["id"] for item in view["criteria"]], ["typo-fixed"])
        self.assertEqual(sorted(item["role"] for item in view["auditors"]),
                         ["postbuild", "prebuild"])
        self.assertEqual(len(view["evidence"]), 1)
        self.assertEqual(len(view["shadow_controls"]), 4)
        self.assertEqual(view["held_criteria"], [])


if __name__ == "__main__":
    unittest.main()


class DisputeJourneyTests(unittest.TestCase):
    """R3a: a send-back, the builder's dispute, the check withdraws the finding, the builder finishes again unchanged
    and the release goes live."""

    def test_send_back_dispute_withdrawn_finish_again_released(self):
        with tempfile.TemporaryDirectory() as root:
            store = audit.AuditStore(Path(root) / "audit.db")
            try:
                aid = store.create_audit("demo-task", "demo-session", None, ["src/a.rs"], "demo")["id"]
                store.snapshot_intent(aid, [{"role": "user", "text": "Build the index"}], {})
                store.freeze_intent(aid, [{"id": "c1", "text": "Build the index"}], "broker", "frozen")
                store.start_build(aid, "chg1:draft")
                pre = store.enqueue_launch(aid, "prebuild", "agent-pre", "judge")["id"]
                store.record_verdict(aid, "pre", "agent-pre", "revise", [{
                    "criterion": "c1", "verdict": "not met", "evidence": "the index is never built",
                    "required_change": "build the index", "harm": "broken behaviour", "confidence": "proven"}],
                    launch_id=pre)
                store.finish_launches(aid, "prebuild", "finished")
                self.assertEqual(store.deploy_gate(aid)["decision"], "revise")
                claims = audit.dispute_claims([{"number": 1, "reason": "src/a.rs line 2 calls build_index()"}])
                self.assertEqual(store.check_dispute(aid, claims), "first")
                launch = store.open_dispute(aid, claims, "agent-pre", "message", 900)
                self.assertEqual(store.deploy_gate(aid)["decision"], "hold")
                answer = store.record_dispute(launch["id"], [{
                    "number": 1, "result": "withdrawn", "evidence": "line 2 builds it", "quote_from": "src/a.rs",
                    "quote": "build_index();"}])
                self.assertEqual((answer["verdict"], answer["state"]), ("pass", "prebuild_passed"))
                self.assertFalse(store.bind_inputs(aid, "chg1:draft"))  # finish again, unchanged
                self.assertTrue(store.deploy_gate(aid)["deploy"])
                store.mark_deployed(aid, "job-1")
                self.assertEqual(store.snapshot(aid)["state"], "deployed")
            finally:
                store.close()
