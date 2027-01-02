"""#420 (build-service/README.md "Which check finish --if-checked relies on"): finish --if-checked weighs red and green
checks per kind; a broker-side failure that named no failing test is neither."""
import time
import unittest

import test_queue_merge as qm
from test_then_release import ThenReleaseTests


class EvidencePerKindTests(unittest.TestCase):
    """#420: a red check blocks only when newer than the newest pass of its own kind."""
    _evidence = ThenReleaseTests._evidence
    setUp = ThenReleaseTests.setUp
    tearDown = ThenReleaseTests.tearDown
    call = ThenReleaseTests.call
    begin = ThenReleaseTests.begin
    write = ThenReleaseTests.write
    digest = ThenReleaseTests.digest

    def finish(self, label, *checks):
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        digest = self.digest(item)
        now = time.time()
        for age, job_id, kind, extra in checks:
            self.broker.jobs[job_id] = {"job_id": job_id, "operation": "check", "status": "completed", "inputs_sha256": digest,
                                        "check_task": kind, "task_id": item["task_id"], "created_at": now - age,
                                        "ownership_id": item["key"], **extra}
        item["last_check_job_id"] = min(checks)[1]
        self.broker.pool = qm.Recorder()
        return lambda: self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                                "if_checked": True})

    RED, GREEN = {"rust_tests": {"status": "failed"}}, {"rust_tests": {"status": "passed"}}
    TEST_FAIL = {"status": "failed", "failure_kind": "test", "failing_tests": ["suite::case"]}
    SETUP_FAIL = {"status": "failed", "failure_kind": "authority", "failing_tests": [], "reason": "Permission denied: runner"}

    def test_an_old_fail_and_a_new_pass_release_naming_the_check(self):
        result = self.finish("kind-old-red", (30, "old-red1", "test", self.RED), (5, "new-pass", "test", self.GREEN))()
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual("new-pass", job["evidence_choice"]["job_id"])
        self.assertEqual(["old-red1"], job["evidence_choice"]["outweighed_failed"])

    def test_an_old_pass_and_a_new_fail_are_refused(self):
        with self.assertRaisesRegex(ValueError, "new-red1 .*failed on these inputs"):
            self.finish("kind-new-red", (30, "old-pass", "test", self.GREEN), (5, "new-red1", "test", self.RED))()

    def test_kinds_are_separate(self):
        compiled = {"feature_profile": "default", "tests_compiled": True}
        with self.assertRaisesRegex(ValueError, "old-red2 .*failed on these inputs"):
            self.finish("kind-separate", (30, "old-red2", "test", self.RED), (5, "new-comp", "check", compiled))()

    def test_cancelled_and_stale_checks_count_as_neither(self):
        result = self.finish("kind-stopped", (30, "the-pass", "test", self.GREEN),
                             (10, "cancel-1", "test", {**self.RED, "status": "cancelled"}),
                             (5, "stale-01", "test", {**self.RED, "status": "stale"}))()
        self.assertEqual("the-pass", self.broker.jobs[result["job_id"]]["evidence_choice"]["job_id"])

    def test_a_partial_ui_test_pass_never_outweighs_a_red_one(self):
        with self.assertRaisesRegex(ValueError, "ui-red01 .*failed on these inputs"):
            self.finish("kind-ui-partial", (30, "ui-red01", "ui_test", {"ui_test_result": {"status": "failed"}}),
                        (5, "ui-part1", "ui_test", {"ui_test_result": {"status": "passed", "partial": True}}))()

    def test_a_setup_failure_never_counts_older_or_newer(self):
        for label, setup_age in (("setup-older", 30), ("setup-newer", 5)):
            with self.subTest(label):
                result = self.finish(label, (setup_age, label[:8] + "-s", "test", self.SETUP_FAIL),
                                     (15, label[:8] + "-p", "test", self.GREEN))()
                choice = self.broker.jobs[result["job_id"]]["evidence_choice"]
                self.assertEqual(label[:8] + "-p", choice["job_id"])
                self.assertNotIn("outweighed_failed", choice)  # never red, so nothing was outweighed

    def test_a_real_test_failure_newer_than_the_pass_still_blocks(self):
        with self.assertRaisesRegex(ValueError, "testfail .*failed on these inputs"):
            self.finish("real-new-red", (30, "the-pass", "test", self.GREEN), (5, "testfail", "test", self.TEST_FAIL))()

    def test_a_contract_failure_naming_no_test_stays_red(self):
        # The catch-all kind, where a clippy or unmarked compile error lands.
        with self.assertRaisesRegex(ValueError, "contract .*failed on these inputs"):
            self.finish("contract-red", (30, "the-pass", "test", self.GREEN),
                        (5, "contract", "test", {"status": "failed", "failure_kind": "contract", "failing_tests": []}))()

    def test_a_lighter_pass_never_outweighs_a_heavier_failure(self):
        compiled = {"part": "compile:default", "status": "passed", "tests_compiled": True}
        heavy = {"check_parts": ["compile:default", "test:all"],
                 "check_parts_result": [compiled, {"part": "test:all", "status": "failed"}]}
        light = {"check_parts": ["compile:default"], "check_parts_result": [compiled]}
        # The light one alone qualifies (control): over a failure of its own size it would release.
        result = self.finish("light-alone", (30, "lightred", "combined", {"check_parts": ["compile:default"],
                             "check_parts_result": [{**compiled, "status": "failed"}]}), (5, "lightok1", "combined", light))()
        self.assertEqual("lightok1", self.broker.jobs[result["job_id"]]["evidence_choice"]["job_id"])
        with self.assertRaisesRegex(ValueError, "heavyred .*failed on these inputs"):
            self.finish("lighter-pass", (30, "heavyred", "combined", heavy), (5, "lightpas", "combined", light))()
        with self.assertRaisesRegex(ValueError, "filtered .*failed on these inputs"):
            self.finish("narrower-pass", (30, "filtered", "test", {**self.RED, "test_filter": "suite::a"}),
                        (5, "narrowps", "test", {**self.GREEN, "test_filter": "suite::b"}))()

    def test_an_equal_or_wider_pass_outweighs(self):
        result = self.finish("equal-pass", (30, "eq-red01", "test", {**self.RED, "test_filter": "suite::a"}),
                             (5, "eq-pass1", "test", {**self.GREEN, "test_filter": "suite::a"}))()
        self.assertEqual(["eq-red01"], self.broker.jobs[result["job_id"]]["evidence_choice"]["outweighed_failed"])
        result = self.finish("wider-pass", (30, "wd-red01", "test", {**self.RED, "test_filter": "suite::a"}),
                             (5, "wd-pass1", "test", self.GREEN))()
        self.assertEqual(["wd-red01"], self.broker.jobs[result["job_id"]]["evidence_choice"]["outweighed_failed"])

    def test_a_newer_pass_clears_a_failed_check_that_is_no_evidence_itself(self):
        """#1023, #1033: a lint, single-package, ability or combined failure blocked the release although the same check passed afterwards."""
        red = {"status": "failed", "failure_kind": "contract", "failing_tests": []}
        cases = (("crate", {}), ("fmt", {}), ("clippy", {}), ("check", {"feature_profile": "core"}),
                 ("combined", {"check_parts": ["test:shop"]}), ("python_test", {"python_test_selection": ["test_a"]}),
                 ("plugin", {}), ("dependencies", {}), ("test_group", {"test_group": "multi_loop", "test_repeat": 3}),
                 # A compile part that passed, but not the core-features part the release runs too.
                 ("combined", {"check_parts": ["compile:default"], "core_part_required": True, "check_parts_result": [
                     {"part": "compile:default", "status": "passed", "tests_compiled": True}]}))
        for number, (check, ran) in enumerate(cases):
            kind, tag = f"{check}-{number}", f"{number}-{check[:4]}"
            failed, passed = (40, "r-" + tag, check, {**ran, **red}), (20, "p-" + tag, check, ran)
            full = (30, "f-" + tag, "test", self.GREEN)
            with self.subTest(kind=kind, case="cleared"):
                choice = self.broker.jobs[self.finish("clear-" + kind, failed, full, passed)()["job_id"]]["evidence_choice"]
                self.assertEqual((full[1], [failed[1]]), (choice["job_id"], choice["outweighed_failed"]))
            with self.subTest(kind=kind, case="newer failure"), self.assertRaisesRegex(ValueError, failed[1] + " .*failed on these inputs"):
                self.finish("again-" + kind, (10, *failed[1:]), full, passed)()
            with self.subTest(kind=kind, case="no evidence by itself"), self.assertRaisesRegex(ValueError, "refused: "):
                self.finish("alone-" + kind, failed, passed)()

    def test_a_pass_of_another_lint_profile_or_selection_clears_nothing(self):
        red, full = {"status": "failed", "failure_kind": "contract", "failing_tests": []}, (30, "fullpass", "test", self.GREEN)
        for label, failed, passed in (("lint", ("clippy", {}), ("fmt", {})),
                                      ("profile", ("check", {"feature_profile": "core"}), ("check", {"feature_profile": "stable"})),
                                      ("parts", ("combined", {"check_parts": ["test:a", "test:b"]}), ("combined", {"check_parts": ["test:a"]})),
                                      ("core-part", ("combined", {"check_parts": ["compile:default", "compile:core"]}),
                                       ("combined", {"check_parts": ["compile:default"], "core_part_required": True})),
                                      ("group", ("test_group", {"test_group": "multi_loop"}), ("test_group", {"test_group": "browser"})),
                                      ("repeats", ("test_group", {"test_group": "multi_loop", "test_repeat": 30}),
                                       ("test_group", {"test_group": "multi_loop", "test_repeat": 1})),
                                      ("source", ("crate", {}), ("crate", {"check_source": "published"}))):
            with self.subTest(label), self.assertRaisesRegex(ValueError, "the-fail .*failed on these inputs"):
                self.finish("other-" + label, (40, "the-fail", failed[0], {**failed[1], **red}), full, (5, "the-pass", *passed))()

    def test_an_affected_only_pass_is_compile_evidence_and_never_hides_a_wider_failure(self):
        part = {**self.GREEN, "affected_tests": {"scope": "affected", "packages": ["shop"], "left_for_release": ["chat"]}}
        result = self.finish("affected-pass", (5, "affected", "test", part))()
        evidence = self.broker.jobs[result["job_id"]]["check_evidence"]
        self.assertEqual(("compile", True, True), (evidence["route"], evidence["tests_compiled"], evidence["affected_tests_only"]))
        # Its task made a merged build fail before: only the full tests let it merge again, also when the pass was reused
        # from a receipt that names no packages (executor.single_check).
        for label, tests, merges in (("affected-struck", {"scope": "affected", "packages": [], "left_for_release": []}, False),
                                     ("full-struck", {"scope": "full", "reason": "shared build file"}, True)):
            finish = self.finish(label, (5, label[:8], "test", {**self.GREEN, "affected_tests": tests}))
            task = self.broker.jobs[label[:8]]["task_id"]
            self.broker.jobs["old-" + label] = {"job_id": "old-" + label, "operation": "build_deploy", "status": "failed", "task_id": task,
                                                "merge_blamed": "group-1", "finished_at": 1, "created_at": 1}
            job = self.broker.jobs[finish()["job_id"]]
            self.assertEqual("group-1", job["merge_strike"])
            self.assertEqual("test" if merges else "compile", job["check_evidence"]["route"])
            self.assertEqual(merges, qm.host.scheduler_module.merge_checked(job, 4))
        # A full suite on these inputs is preferred, although older.
        result = self.finish("affected-full", (30, "fullpass", "test", self.GREEN), (5, "affecte2", "test", part))()
        evidence = self.broker.jobs[result["job_id"]]["check_evidence"]
        self.assertEqual(("fullpass", "test"), (evidence["job_id"], evidence["route"]))
        # A failure of the same selection is outweighed, one of the full suite is not.
        self.finish("affected-same", (30, "affe-red", "test", {**part, **self.RED}), (5, "affecte3", "test", part))()
        with self.assertRaisesRegex(ValueError, "full-red .*failed on these inputs"):
            self.finish("affected-over-full", (30, "full-red", "test", self.RED), (5, "affecte4", "test", part))()


if __name__ == "__main__":
    unittest.main()
