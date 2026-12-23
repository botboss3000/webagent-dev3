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
        with patch.object(self.broker, "_move_queued_checks",
                          lambda *a, **k: move(*a, **{**k, **({"new": "0" * 64} if "new" in k else {})})):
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
