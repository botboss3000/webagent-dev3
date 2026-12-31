"""Per-test UI waivers let only exact named failures through, and partial checks never read as a full pass."""
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
publication = host.ui_publication_module
A, B = "v3/ui/a.test.mjs", "v3/ui/b.test.mjs"
SWIPE = "phone edge swipes switch between the main page and the chat, kept in the address"


def failure(*pairs):
    return RuntimeError("fixed command failed: ok 1\n✖ failing tests:\n\n" + "".join(
        "test at " + path.removeprefix("v3/") + ":932:1\n✖ " + name + " (8602.19ms)\n  page.waitForFunction: Timeout\n"
        "      at /candidate/" + path + ":975:16\n" for path, name in pairs))


class ParserTests(unittest.TestCase):
    def test_names_each_failing_test_with_its_file(self):
        self.assertEqual(publication.failing_tests(str(failure((A, SWIPE), (B, "other")))), [(A, SWIPE), (B, "other")])

    def test_doubt_returns_none(self):
        self.assertIsNone(publication.failing_tests("fixed command failed: timeout"))
        self.assertIsNone(publication.failing_tests("✖ failing tests:\n\ntest at ui/a.test.mjs:1:1\nno marker\n"))


class RunnerTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(); self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for name, body in {A: "import './a.js';", B: "import './a.js';", "v3/ui/a.js": "export const a=1;"}.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True); (self.root / name).write_text(body)
        self.calls = []; self.outcome = None
        self.runner = types.SimpleNamespace(job_context=types.SimpleNamespace(job={"job_id": "j"}),
                                            ui_test_timeout=lambda tests, job=None: 120, index_command=self.index_command)
        self.config = {**host.CONFIG, "scheduler": {**host.CONFIG.get("scheduler", {}), "ui_test_image": "sha256:" + "1" * 64}}
        state = patch.object(host, "STATE", self.root / "state"); state.start(); self.addCleanup(state.stop)

    def index_command(self, argv, **kwargs):
        self.calls.append(argv)
        if self.outcome: raise self.outcome
        return "ok", "[]"

    def run_tests(self, **extra):
        files = {str(p.relative_to(self.root)): (0o644, p.read_bytes()) for p in self.root.rglob("*")
                 if p.is_file() and "state" not in p.relative_to(self.root).parts}
        evidence = {**host.ui_policy_module.dependencies(files, ["v3/ui/a.js"]), "runtime_images": {}, **extra}
        with patch.object(host, "CONFIG", self.config):
            return host.Runner.validate_selected_tests(self.runner, "j", self.root, evidence)

    def test_exactly_waived_failure_passes_with_waivers_and_is_not_reused(self):
        self.outcome = failure((A, SWIPE))
        result = self.run_tests(ui_waivers=[{"test": A, "name": SWIPE, "reason": "known flaky swipe fixture"}])
        self.assertEqual(result["status"], "passed_with_waivers")
        self.assertEqual(result["waived"][0]["outcome"], "failed")
        self.assertEqual((result["fixtures"][A]["status"], result["fixtures"][B]["status"]), ("waived", "passed"))
        self.outcome = None
        self.assertIn(A, self.run_tests()["executed_tests"])  # the waived file was not recorded for reuse

    def test_unwaived_failure_still_fails(self):
        self.outcome = failure((A, SWIPE), (B, "other"))
        with self.assertRaises(RuntimeError):
            self.run_tests(ui_waivers=[{"test": A, "name": SWIPE, "reason": "known flaky swipe fixture"}])

    def test_waiver_that_was_not_needed_reports_passed(self):
        result = self.run_tests(ui_waivers=[{"test": A, "name": SWIPE, "reason": "known flaky swipe fixture"}])
        self.assertEqual((result["status"], result["waived"][0]["outcome"]), ("passed", "passed"))

    def test_named_tests_run_partial_with_pattern_and_record_nothing(self):
        result = self.run_tests(test_names=[SWIPE])
        self.assertTrue(result["partial"]); self.assertEqual(result["fixtures"][A]["status"], "partial")
        self.assertIn("--test-name-pattern=^" + host.re.escape(SWIPE) + "$", self.calls[-1])
        self.assertIn(A, self.run_tests()["executed_tests"])


class SurfaceTests(unittest.TestCase):
    def test_ids_normalise_and_refuse_outside_ui_trees(self):
        self.assertEqual(host.Broker._ui_test_id("web/shell/x.test.mjs::" + SWIPE), ("v3/web/shell/x.test.mjs", SWIPE))
        self.assertEqual(host.Broker._ui_test_id("v3/ui/a.test.mjs"), ("v3/ui/a.test.mjs", None))
        for bad in ("src/main.rs::x", "web/../x.mjs", "web/a.test.mjs::", 7):
            with self.assertRaises(ValueError): host.Broker._ui_test_id(bad)

    def test_a_node_test_file_is_picked_whole(self):
        # Node tests (.test.cjs) used to be refused here ("omit ui_tests"); they are now picked as whole files, and only
        # a per-test name is refused, since node --test has no exact-name filter in this check.
        self.assertEqual(host.Broker._ui_test_id("web/chat/core/transcript-anchor.test.cjs"), ("v3/web/chat/core/transcript-anchor.test.cjs", None))
        with self.assertRaisesRegex(ValueError, "A node test file runs whole: pick web/chat/core/transcript-anchor.test.cjs without ::name"):
            host.Broker._ui_test_id("web/chat/core/transcript-anchor.test.cjs::" + SWIPE)

    def test_summary_never_reads_as_a_plain_full_pass(self):
        waived = {"status": "passed_with_waivers", "executed_tests": [A], "reused_tests": [],
                  "waived": [{"test": A, "name": SWIPE, "outcome": "failed", "reason": "known flaky swipe fixture"}]}
        self.assertIn("PASSED WITH WAIVERS", host.ui_check_summary(waived))
        self.assertIn("waived " + A + "::" + SWIPE + " (failed)", host.ui_check_summary(waived))
        partial = {"status": "passed", "executed_tests": [A], "reused_tests": [], "partial": True, "skipped_tests": [B]}
        self.assertTrue(host.ui_check_summary(partial).startswith("PARTIAL run, not a full gate"))
        # Skipped fixtures are counted, not named, so the notice's tail still shows the tests that ran.
        self.assertIn("skipped 1 other fixtures", host.ui_check_summary(partial))
        self.assertNotIn(B, host.ui_check_summary(partial))


if __name__ == "__main__":
    unittest.main()


class FinishAdviceTests(unittest.TestCase):
    def test_finish_advises_a_ui_check_only_for_untested_web_changes(self):
        web, done = ["v3/web/shell/shell.js"], {"task_id": "t1", "check_task": "ui_test", "status": "completed", "inputs_sha256": "d1"}
        self.assertIn("check ui_test before finish", host.ui_test_advice([], "t1", "d1", web))
        self.assertIsNone(host.ui_test_advice([done], "t1", "d1", web))
        self.assertIsNotNone(host.ui_test_advice([done], "t1", "d2", web))
        self.assertIsNotNone(host.ui_test_advice([{**done, "ui_test_result": {"partial": True}}], "t1", "d1", web))
        self.assertIsNone(host.ui_test_advice([], "t1", "d1", ["v3/docs/x.md"]))
