"""A release left out of a merged build says why on its own receipt (merge_note; planner rule 12-21). Case of
12-21 09:56: root-split-a1 (no check evidence) started alone and combined-check-inapp, queued with passed evidence,
only read "waits for build deploy ..." with no word on why it was not merged."""
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
scheduler = qm.scheduler


class LeftOutNoteTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of

    def test_a_head_without_evidence_builds_alone_and_the_waiting_release_is_told_why(self):
        head = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="a1", check_evidence=None)
        waiting = self.queued({"v3/crates/c/src/lib.rs": "c"}, session="inapp")
        calls = self.start()
        self.assertIs(head, calls[0][1][0])                      # alone, as designed
        note = waiting["merge_note"]
        self.assertEqual(head["job_id"], note["head"])
        self.assertIn("no passed check evidence", note["reason"])
        self.assertIn(head["task_id"], note["reason"])
        self.assertNotIn("merge_note", head)

    def test_a_release_that_does_not_fit_is_told_why(self):
        head = self.queued({"v3/crates/a/src/lib.rs": "a1"}, session="one")
        overlap = self.queued({"v3/crates/a/src/lib.rs": "a2"}, session="two")   # same file: cannot join
        self.start()
        self.assertIn("did not fit the group headed by " + head["task_id"], overlap["merge_note"]["reason"])

    def test_members_of_a_formed_group_carry_no_note(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="one")
        c = self.queued({"v3/crates/c/src/lib.rs": "c"}, session="two")
        c["merge_note"] = {"reason": "not merged: an earlier start"}
        self.start()
        self.assertEqual([a["job_id"], c["job_id"]], self.group_of(a)["merge_members"])
        self.assertNotIn("merge_note", c)
        self.assertEqual([{"reason": "not merged: an earlier start"}], c["merge_note_history"])   # kept, not deleted

    def test_the_reason_stays_on_the_receipt_after_the_left_out_release_starts(self):
        # 12-21 M1/AA1: M1's note was deleted when it started, so nothing on its receipt said why it built alone.
        head = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="one", check_evidence=None)
        overlap = self.queued({"v3/crates/c/src/lib.rs": "c"}, session="two")
        self.start()
        reason = overlap["merge_note"]["reason"]
        head["status"] = "completed"                         # the head's build ends; the slot frees
        self.broker.active_jobs.discard(head["job_id"])
        self.start()
        self.assertIs(overlap, self.pool.calls[-1][1][0])
        self.assertNotIn("merge_note", overlap)
        self.assertEqual(reason, overlap["merge_note_history"][-1]["reason"])

    def test_the_history_keeps_the_newest_five(self):
        job = {}
        for n in range(7):
            job["merge_note"] = {"reason": "not merged: %d" % n}
            host.Broker._merge_note_keep(job)
        self.assertEqual(["not merged: %d" % n for n in range(2, 7)], [note["reason"] for note in job["merge_note_history"]])
        host.Broker._merge_note_keep(job)              # no current note: nothing changes
        self.assertEqual(5, len(job["merge_note_history"]))

    def test_merging_off_writes_nothing(self):
        self.queued({"v3/crates/a/src/lib.rs": "a"}, session="a1", check_evidence=None)
        waiting = self.queued({"v3/crates/c/src/lib.rs": "c"}, session="inapp")
        with patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": False}):
            self.start()
        self.assertNotIn("merge_note", waiting)

    def test_the_reason_names_what_is_missing(self):
        base = {"operation": "build_deploy", "isolated": True, "status": "queued", "check_evidence": {"status": "passed"}}
        self.assertIsNone(scheduler.merge_ineligible_reason(base))
        self.assertIn("no passed check evidence", scheduler.merge_ineligible_reason({**base, "check_evidence": None}))
        self.assertIn("builds alone after a merged build failed", scheduler.merge_ineligible_reason({**base, "merge": {"alone": True}}))
        self.assertIn("retry of", scheduler.merge_ineligible_reason({**base, "retry_of": "x"}))
        self.assertEqual("it is not an isolated release", scheduler.merge_ineligible_reason({**base, "isolated": False}))


class EvidenceChoiceTests(unittest.TestCase):
    """finish says which check evidence it used or why none (12-21: root-split-a1's check=test evidence was refused
    because one import moved after the check passed, and nothing on its receipt said so)."""
    from test_merge_light_route import FinishEvidenceTests as _evidence
    setUp = _evidence.setUp
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write
    checked = _evidence.checked

    def finish(self, item, digest, **extra):
        return self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest, **extra})

    def stale(self, label):
        """A passed check=test whose kept source holds the README before one more edit."""
        item, digest = self.checked(label, check_task="test", rust_tests={"status": "passed"})
        check = self.broker.jobs[item["last_check_job_id"]]
        kept = self.broker.state / "checks" / check["job_id"] / "source" / "v3"
        kept.mkdir(parents=True)
        (kept / "README.md").write_text(label + "\n")
        check["changed_paths"] = ["v3/README.md"]
        self.write(item, "README.md", label + " moved import\n")
        tree = Path(item["workspace_path"]).parent
        return item, self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)), check

    def test_if_checked_names_the_files_changed_after_the_check(self):
        item, digest, check = self.stale("evidence-stale-strict")
        with self.assertRaisesRegex(ValueError, "inputs changed after check " + check["job_id"][:8]
                                    + r" \(1 file differs: v3/README.md\)"):
            self.finish(item, digest, if_checked=True)

    def test_without_the_flag_the_release_queues_and_its_receipt_says_why(self):
        item, digest, check = self.stale("evidence-stale-plain")
        result = self.finish(item, digest)
        job = self.broker.jobs[result["job_id"]]
        self.assertNotIn("check_evidence", job)
        self.assertEqual("none", job["evidence_choice"]["source"])
        self.assertIn("inputs changed after check " + check["job_id"][:8], job["evidence_choice"]["reason"])
        self.assertEqual(job["evidence_choice"], result["evidence_choice"])
        # The merge note of a release queued behind it quotes that reason.
        self.assertIn("inputs changed after check", scheduler.merge_ineligible_reason(job))

    def test_an_operator_finish_without_the_flag_attaches_nothing_and_says_it_would_have(self):
        item, digest = self.checked("evidence-plain-ok", check_task="test", rust_tests={"status": "passed"})
        job = self.broker.jobs[self.finish(item, digest)["job_id"]]
        self.assertNotIn("check_evidence", job)
        self.assertIn("would have qualified", job["evidence_choice"]["reason"])

    def test_an_in_app_finish_that_omits_the_flag_uses_matching_evidence(self):
        item, digest = self.checked("evidence-in-app", check_task="test", rust_tests={"status": "passed"})
        self.trusted = {**self.trusted, "local_caller": False}
        job = self.broker.jobs[self.finish(item, digest)["job_id"]]
        self.assertEqual(("passed", "test"), (job["check_evidence"]["status"], job["check_evidence"]["route"]))
        self.assertEqual("if_checked_default", job["evidence_choice"]["source"])

    def edited(self, label, *paths, **check):
        """A check that recorded its code digest, then one more edit of each path."""
        item, _ = self.checked(label, **{"check_task": "test", "rust_tests": {"status": "passed"}, "ownership_id": None, **check})
        job = self.broker.jobs[item["last_check_job_id"]]
        tree = Path(item["workspace_path"]).parent
        job.update(ownership_id=item["key"], code_sha256=host.code_digest(self.broker.scheduler_task_snapshot(tree)))
        for path in paths:
            self.write(item, path, label + " edited later\n")
        return item, self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)), job

    def test_a_docs_page_changed_after_a_passed_check_keeps_it(self):
        """#1018: 2027-01-01 a 35-minute check was lost to one corrected docs page."""
        compiled = {"feature_profile": "default", "tests_compiled": True}
        for kind, extra in (("test", {}), ("check", compiled)):
            with self.subTest(kind=kind):
                item, digest, check = self.edited("docs-after-" + kind, "docs/r.md", check_task=kind, **extra)
                self.assertNotEqual(digest, check["inputs_sha256"])
                job = self.broker.jobs[self.finish(item, digest, if_checked=True)["job_id"]]
                self.assertEqual(check["job_id"], job["check_evidence"]["job_id"])
                self.assertEqual((digest, check["inputs_sha256"]),
                                 (job["check_evidence"]["inputs_sha256"], job["check_evidence"]["checked_inputs_sha256"]))
                self.assertIs(True, job["evidence_choice"]["docs_changed_since"])

    def test_any_other_file_changed_after_the_check_still_refuses_it(self):
        for number, path in enumerate(("README.md", "src/main.rs", "docs/data.json", "abilities/x/skills/x.skill.md")):
            with self.subTest(path=path):
                item, digest, check = self.edited("other-after-%d" % number, "docs/r.md", path)
                with self.assertRaisesRegex(ValueError, "inputs changed after check " + check["job_id"][:8]):
                    self.finish(item, digest, if_checked=True)

    def test_a_docs_edit_hides_no_failed_check(self):
        for kind in ("test", "crate", "fmt", "clippy"):
            with self.subTest(kind=kind):
                item, digest, check = self.edited("docs-after-red-" + kind, "docs/r.md")
                red = {**check, "job_id": "red-" + kind, "check_task": kind, "status": "failed", "failure_kind": "contract",
                       "rust_tests": {"status": "failed"} if kind == "test" else None, "created_at": check["created_at"] + 1}
                self.broker.jobs[red["job_id"]] = red
                with self.assertRaisesRegex(ValueError, red["job_id"][:8] + " .*failed on these inputs"):
                    self.finish(item, digest, if_checked=True)

    def test_a_broker_test_check_still_needs_the_exact_inputs(self):
        check = {"check_task": "python_test", "inputs_sha256": "a", "code_sha256": "never read"}
        self.assertFalse(host.check_counts(check, {}, "b", b""))


if __name__ == "__main__":
    unittest.main()
