"""#451: a queued, unstarted check (and its release-when-passed) follows a clean draft re-merge; after a same-lines
conflict, or when the owner's draft changed during the merge, it ends at once with the reason."""
import time
import unittest
import uuid
from unittest.mock import patch


class RemergeMovesQueuedCheckTests(unittest.TestCase):
    """#451: a queued, unstarted check (and its release-when-passed) follows a clean re-merge; otherwise it ends now."""
    from test_then_release import CombinedCarryTests as _carry
    _base = _carry._base
    setUp = _carry.setUp
    tearDown = _carry.tearDown
    call = _carry.call
    begin = _carry.begin
    write = _carry.write
    publish = _carry.publish
    notes = _carry.notes
    stored = _carry.stored
    digest = _carry.digest

    def queued_check(self, item):
        job_id = str(uuid.uuid4())
        job = {"job_id": job_id, "request_key": "check-" + job_id, "operation": "check", "status": "queued",
               "phase": "queued_check", "check_task": "test", "task_id": item["task_id"], "inputs_sha256": self.digest(item),
               "ownership_id": item["key"], "user_id": item["user_id"], "workspace": item["workspace"], "created_at": time.time(),
               "then_release": {"requested_at": time.time(), "local": True, "ownership_epoch": item.get("ownership_epoch")}}
        self.broker.jobs[job_id] = job
        self.broker.check_runs[job_id] = (job, item, None, b"", job["inputs_sha256"], "test", 600, None)
        item["then_release"] = {"check": job_id, "at": time.time()}
        return job

    def test_a_clean_merge_moves_the_check_and_its_release_order(self):
        open_draft = self.begin("move-clean-open")
        released = self.begin("move-clean-ui")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.queued_check(open_draft)
        before = job["inputs_sha256"]
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        after = self.digest(open_draft)
        self.assertNotEqual(before, after)
        self.assertEqual(("queued", after), (job["status"], job["inputs_sha256"]))
        self.assertEqual(before, job["moved_inputs"][-1]["from"])
        self.assertNotIn(job["job_id"], self.broker.check_runs)  # rebuilt from the merged draft at its turn
        self.assertEqual(job["job_id"], open_draft["then_release"]["check"])

    def stopped_check(self, item):
        """A check that ran, was stopped for a release and is queued again (cb365f98)."""
        job = self.queued_check(item)
        job.update(phase_history=[{"phase": "checking_source", "at": 1}], execution_history=[{"phase": "compile_test"}],
                   preemptions=[{"by": "release", "at": time.time()}])
        return job

    def moved(self, name, status="queued", mine="A\nb\nc\nd\ne\n"):
        """Another release lands beside this check's draft; returns the check and its task."""
        open_draft = self.begin(name + "-open")
        released = self.begin(name + "-rel")
        self.write(open_draft, "docs/r.md", mine)
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.stopped_check(open_draft)
        job["status"] = status
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        return job, open_draft

    def test_a_stopped_check_runs_again_on_the_version_the_broker_moved_its_draft_to(self):
        job, item = self.moved("stopped-clean")
        self.assertTrue(self.broker._restore_queued_check(job), job.get("reason"))
        self.assertEqual(("queued", self.digest(item)), (job["status"], job["inputs_sha256"]))
        self.assertEqual(job["job_id"], item["then_release"]["check"])  # it keeps its release

    def test_a_check_running_while_its_draft_moved_runs_again_when_put_back(self):
        job, item = self.moved("running-clean", status="running")
        self.assertNotEqual(self.digest(item), job["inputs_sha256"])
        job["status"] = "queued"
        self.assertTrue(self.broker._restore_queued_check(job), job.get("reason"))
        self.assertEqual(self.digest(item), job["inputs_sha256"])
        self.assertEqual(item["task_id"].replace("-open", "-rel"), job["moved_inputs"][-1]["release_task"])

    def edited(self, status):
        job, item = self.moved("edit-" + status, status=status)
        path = next(p for p in (self.broker.work_dir / "trees" / item["key"]).rglob("docs/r.md"))
        path.write_text("A\nb\nmine\nd\nE\n")
        job["status"] = "queued"
        self.assertFalse(self.broker._restore_queued_check(job))
        self.assertEqual("cancelled", job["status"])
        self.assertIn("the task changed since", job["reason"])

    def test_an_edit_before_the_broker_moves_the_draft_ends_a_stopped_check(self):
        open_draft, released = self.begin("before-open"), self.begin("before-rel")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.stopped_check(open_draft)
        path = next((self.broker.work_dir / "trees" / open_draft["key"]).rglob("docs/r.md"))
        path.write_text("A\nmine\nc\nd\ne\n")
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual("A\nmine\nc\nd\nE\n", path.read_text())  # the draft itself was moved
        self.assertEqual("cancelled", job["status"])
        self.assertIn("edited after the check was asked for", job["reason"])
        self.assertNotIn("then_release", open_draft)

    def test_the_same_lines_end_a_check_that_ran_then_and_is_put_back(self):
        job, item = self.moved("running-conflict", status="running", mine="a\nb\nc\nd\nX\n")
        self.assertEqual("running", job["status"])  # its result still counts for the bytes it ran on
        job["status"] = "queued"
        self.assertFalse(self.broker._restore_queued_check(job))
        self.assertIn("changed the same lines", job["reason"])

    def test_an_edit_by_the_owner_ends_a_stopped_check(self):
        self.edited("queued")

    def test_an_edit_by_the_owner_ends_a_check_put_back_after_the_move(self):
        self.edited("running")

    def test_the_same_lines_end_a_stopped_check_and_its_release(self):
        job, item = self.moved("stopped-conflict", mine="a\nb\nc\nd\nX\n")
        self.assertEqual("cancelled", job["status"])
        self.assertIn("changed the same lines", job["reason"])
        self.assertNotIn("then_release", item)

    def test_a_wrong_precomputed_digest_ends_the_check_as_stale(self):
        """#474: the digest is computed outside the lock; a wrong one ends the check, never runs it on other bytes."""
        open_draft = self.begin("move-stale-open")
        released = self.begin("move-stale-rel")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        move = self.broker._move_queued_checks
        def wrong(other, *a, **k):
            if "new" in k:
                k["new"] = other["broker_moves"][-1]["to"] = "0" * 64
            return move(other, *a, **k)
        with patch.object(self.broker, "_move_queued_checks", wrong):
            self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual(("queued", "0" * 64), (job["status"], job["inputs_sha256"]))
        self.assertFalse(self.broker._restore_queued_check(job))
        self.assertEqual("cancelled", job["status"])
        self.assertIn("the task changed since; nothing ran", job["reason"])

    def test_a_conflict_ends_the_check_now_with_the_reason(self):
        open_draft = self.begin("move-conflict-open")
        released = self.begin("move-conflict-rel")
        self.write(open_draft, "docs/r.md", "X\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "Y\nb\nc\nd\ne\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual("cancelled", job["status"])
        self.assertIn("changed the same lines", job["reason"])
        self.assertNotIn("then_release", open_draft)
        self.assertIn("changed the same lines", job["then_release_outcome"])

    def test_owner_bytes_changed_during_the_merge_end_the_check(self):
        open_draft = self.begin("move-owner-open")
        released = self.begin("move-owner-rel")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        stamps = iter(range(100))
        with patch.object(self.broker, "_draft_fingerprint", lambda tree: next(stamps)):
            self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual("cancelled", job["status"])
        self.assertIn("the draft changed while", job["reason"])
        self.assertNotIn("then_release", open_draft)



if __name__ == "__main__":
    unittest.main()
