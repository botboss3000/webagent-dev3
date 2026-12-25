"""Releases without a passed check merge too (build-service/README.md "Merged releases", user request 12-23): 17 of 20
queued releases had no check evidence, so every one built alone. Covers the head and members, the cap, a check that
failed on the same inputs, the off switch, a compile check's limit, records and counters, and the setting."""
import json
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm
from test_merge_light_route import COMPILE

host = qm.host
scheduler = qm.scheduler
SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def unchecked(size):
    return patch.dict(host.CONFIG["scheduler"], {"merge_unchecked_max_members": size})


class UncheckedMergeTests(unittest.TestCase):
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of
    compile_error = qm.QueueMergeTests.compile_error

    def setUp(self):
        qm.QueueMergeTests.setUp(self)
        on = unchecked(4)
        on.start()
        self.addCleanup(on.stop)

    def release(self, name, **extra):
        return self.queued({"v3/crates/%s/src/lib.rs" % name: name}, session="s" + name, **{"check_evidence": None, **extra})

    def test_an_unchecked_head_merges_with_unchecked_and_checked_releases(self):
        a, c = self.release("a"), self.release("c")
        d = self.release("d", check_evidence={"status": "passed"})
        self.start()
        group = self.group_of(a)
        self.assertEqual([a["job_id"], c["job_id"], d["job_id"]], group["merge_members"])
        self.assertEqual("unchecked", group["merge_route"])
        self.assertEqual(["unchecked", "unchecked", "test"], [j["merge"]["route"] for j in (a, c, d)])
        stats = json.loads((self.state / "coordination" / "merge-stats.json").read_text())
        self.assertEqual({"groups": 1, "failed": 0, "extra_builds": 0}, stats["unchecked"])

    def test_the_cap_holds(self):
        a, c, d = (self.release(name) for name in "acd")
        with unchecked(2):
            self.start()
        self.assertEqual([a["job_id"], c["job_id"]], self.group_of(a)["merge_members"])
        self.assertEqual("queued", d["status"])

    def test_one_builds_unchecked_releases_alone(self):
        a, c = self.release("a"), self.release("c")
        with unchecked(1):
            calls = self.start()
        self.assertIs(a, calls[0][1][0])
        self.assertNotIn("merge", a)
        self.assertEqual("queued", c["status"])

    def test_a_check_that_failed_on_these_inputs_keeps_its_release_out(self):
        a = self.release("a")
        c = self.release("c", evidence_choice={"source": "none", "reason": "check x failed on these inputs", "failed_check": "x"})
        d = self.release("d")
        self.start()
        self.assertEqual([a["job_id"], d["job_id"]], self.group_of(a)["merge_members"])
        self.assertEqual("queued", c["status"])
        self.assertIn("failed on these inputs", scheduler.merge_ineligible_reason(c, 4))

    def test_a_compile_check_never_allows_fewer_members_than_no_check(self):
        jobs = [self.release("a", check_evidence=dict(COMPILE)), self.release("c"), self.release("d")]
        self.start()
        self.assertEqual([j["job_id"] for j in jobs], self.group_of(jobs[0])["merge_members"])

    def test_a_failure_pinned_on_one_unchecked_release_fails_only_that_one(self):
        a, c = self.release("a"), self.release("c")
        self.start()
        group = self.group_of(a)
        blob = (self.state / group["job_id"] / "candidate.tar").read_bytes()
        self.runner.build = lambda *args: (_ for _ in ()).throw(self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs"))
        self.broker._run(group, blob)
        self.assertEqual("failed", a["status"])
        self.assertNotEqual("failed", c["status"])

    def test_one_strike_only_the_full_tests_let_a_blamed_task_merge_again(self):
        a, c = self.release("a"), self.release("c")
        self.start()
        group = self.group_of(a)
        blob = (self.state / group["job_id"] / "candidate.tar").read_bytes()
        self.runner.build = lambda *args: (_ for _ in ()).throw(self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs"))
        self.broker._run(group, blob)
        jobs = list(self.broker.jobs.values())
        self.assertEqual(group["job_id"], scheduler.merge_strike(a["task_id"], jobs))
        self.assertIsNone(scheduler.merge_strike(c["task_id"], jobs))
        again = {**a, "status": "queued", "merge": None, "merge_strike": group["job_id"]}
        for evidence, merges in ((None, False), (dict(COMPILE), False), ({"status": "passed", "check_task": "test"}, True)):
            with self.subTest(evidence=evidence):
                again["check_evidence"] = evidence
                self.assertEqual(merges, scheduler.merge_eligible(again, 4))
                reason = scheduler.merge_ineligible_reason(again, 4)
                if merges:
                    self.assertIsNone(reason)
                else:
                    self.assertIn("made merged build " + group["job_id"][:8] + " fail", reason)

    def test_a_struck_release_stays_out_and_the_others_still_merge(self):
        a = self.release("a")
        c = self.release("c", merge_strike="blamed-build")
        d = self.release("d")
        self.start()
        self.assertEqual([a["job_id"], d["job_id"]], self.group_of(a)["merge_members"])
        self.assertEqual("queued", c["status"])

    def test_setting(self):
        self.assertEqual(2, json.loads((SERVICE / "scheduler-defaults.json").read_text())["merge_unchecked_max_members"])
        self.assertEqual(2, scheduler.merge_unchecked_size({}))   # a live file from before this setting
        self.assertEqual((1, 1), (scheduler.merge_unchecked_size(None), scheduler.merge_unchecked_size({"merge_unchecked_max_members": 9})))
        self.assertIn("merge_unchecked_max_members", host._config_module.LIVE_KEYS)
        for bad in (0, 7, "2"):
            config = host._config_module.defaults()
            config["scheduler"] = {**config["scheduler"], "merge_unchecked_max_members": bad}
            with self.assertRaisesRegex(ValueError, "merge_unchecked_max_members"):
                host._config_module.validate(config)


class FailedCheckFlagTests(unittest.TestCase):
    """finish records a check that failed on exactly the released inputs, so that release stays out of merged builds."""
    from test_merge_light_route import FinishEvidenceTests as _evidence
    setUp = _evidence.setUp
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write
    checked = _evidence.checked

    def finished(self, label, **check):
        item, digest = self.checked(label, check_task="test", **check)
        result = self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest})
        return self.broker.jobs[result["job_id"]], item["last_check_job_id"]

    def test_a_failed_check_is_flagged(self):
        job, check_id = self.finished("red-finish", rust_tests={"status": "failed"})
        self.assertEqual(check_id, job["evidence_choice"]["failed_check"])
        self.assertFalse(scheduler.merge_checked(job, 4))

    def test_the_next_release_of_a_blamed_task_carries_the_strike(self):
        for label, blamed_here in (("strike-same", True), ("strike-other", False)):
            with self.subTest(label=label):
                item, digest = self.checked(label, check_task="check")
                self.broker.jobs["old-" + label] = {"job_id": "old-" + label, "operation": "build_deploy", "status": "failed",
                                                    "task_id": item["task_id"] if blamed_here else "another-task",
                                                    "merge_blamed": "group-1", "finished_at": 1, "created_at": 1}
                result = self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest})
                self.assertEqual("group-1" if blamed_here else None, self.broker.jobs[result["job_id"]].get("merge_strike"))

    def test_a_cancelled_check_is_not(self):
        job, _ = self.finished("cancelled-finish", status="cancelled")
        self.assertNotIn("failed_check", job["evidence_choice"])
        self.assertTrue(scheduler.merge_checked(job, 4))


if __name__ == "__main__":
    unittest.main()
