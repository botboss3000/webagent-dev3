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

    def moved(self, name, status="queued", mine="A\nb\nc\nd\ne\n", file="docs/r.md"):
        """Another release lands beside this check's draft; returns the check and its task."""
        open_draft = self.begin(name + "-open")
        released = self.begin(name + "-rel")
        self.write(open_draft, file, mine)
        self.write(released, file, "a\nb\nc\nd\nE\n")
        job = self.stopped_check(open_draft)
        job["status"] = status
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/" + file]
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
        job, item = self.moved("running-conflict", status="running", mine="a\nb\nc\nd\nX\n", file="README.md")
        self.assertEqual("running", job["status"])  # its result still counts for the bytes it ran on
        job["status"] = "queued"
        self.assertFalse(self.broker._restore_queued_check(job))
        self.assertIn("changed the same lines", job["reason"])

    def test_an_edit_by_the_owner_ends_a_stopped_check(self):
        self.edited("queued")

    def test_an_edit_by_the_owner_ends_a_check_put_back_after_the_move(self):
        self.edited("running")

    def test_the_same_lines_end_a_stopped_check_and_its_release(self):
        job, item = self.moved("stopped-conflict", mine="a\nb\nc\nd\nX\n", file="README.md")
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
        self.write(open_draft, "README.md", "X\nb\nc\nd\ne\n")
        self.write(released, "README.md", "Y\nb\nc\nd\ne\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/README.md"]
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

class ConflictTests(unittest.TestCase):
    """#886: a conflict in docs pages alone ends no check. #911: a conflict is told once, for the release that brought it."""
    _move = RemergeMovesQueuedCheckTests
    from test_then_release import CombinedCarryTests as _carry
    _base = _carry._base
    setUp, tearDown, call, begin = _carry.setUp, _carry.tearDown, _carry.call, _carry.begin
    write, publish, notes, stored, digest = _carry.write, _carry.publish, _carry.notes, _carry.stored, _carry.digest
    queued_check = _move.queued_check

    def land(self, name, path, text):
        """Another task's release of one file lands; returns the notices it caused, as (task, text)."""
        released = self.begin(name)
        self.write(released, path, text)
        self.write(released, "README.md", name + "\n")  # the fixture commits this file
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/" + path]
        said = []
        with patch.object(self.broker, "_draft_notice", lambda owner, text, **k: said.append((owner["task_id"], text))):
            self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        return said

    def test_a_docs_conflict_keeps_the_checks_and_ends_only_the_release_order(self):
        draft = self.begin("docs-open")
        self.write(draft, "docs/r.md", "X\nb\nc\nd\ne\n")
        queued, running = self.queued_check(draft), self.queued_check(draft)
        running["status"] = "running"
        said = self.land("docs-rel", "docs/r.md", "Y\nb\nc\nd\ne\n")
        self.assertEqual(("queued", "running"), (queued["status"], running["status"]))
        self.assertNotIn("then_release", draft)
        self.assertTrue(any("docs/r.md lines 1-1" in text for task, text in said if task == "docs-open"), said)
        running["status"] = "queued"  # put back for a release: it starts over
        self.assertTrue(self.broker._restore_queued_check(running), running.get("reason"))

    def test_a_later_release_is_not_blamed_for_an_earlier_conflict(self):
        draft = self.begin("blame-open")
        self.write(draft, "docs/r.md", "X\nb\nc\nd\ne\n")
        self.write(draft, "docs/other.md", "mine\n")
        first = self.land("blame-first", "docs/r.md", "Y\nb\nc\nd\ne\n")
        self.assertEqual(1, sum("blame-first changed the same lines" in text for _, text in first), first)
        later = self.land("blame-later", "docs/r.md", "Y\nb\nc\nd\nE\n")
        self.assertFalse([text for _, text in later if "changed the same lines" in text], later)

    def test_every_conflict_names_its_place(self):
        import importlib.util, pathlib
        spec = importlib.util.spec_from_file_location("conflict_places_release", pathlib.Path(__file__).resolve().parents[1] / "build-service/release.py")
        release = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(release)
        file = lambda text: (0o644, text)
        row = lambda *sides: release.conflict_row("v3/a.rs", *sides)
        places = lambda *sides: release.conflict_places([row(*sides)])
        self.assertEqual("a.rs lines 2-2", places(file(b"a\nb\nc\n"), file(b"a\nX\nc\n"), file(b"a\nY\nc\n")))
        self.assertEqual("a.rs (both added it)", places(None, file(b"a\n"), file(b"b\n")))
        self.assertEqual("a.rs (one side deleted it)", places(file(b"a\n"), file(b"b\n"), None))
        no_lines = "a.rs (no line numbers: not a text file, or only its last line ending differs)"
        self.assertEqual(no_lines, places(file(b"\xff"), file(b"\xfe"), file(b"\xfd")))
        self.assertEqual(no_lines, places(file(b"a\nb\n"), file(b"a\nb"), file(b"a\nX\n")))
        # Edits that only lie near each other still name the closest pair, never "?".
        self.assertEqual("a.rs lines 1-3", places(file(b"a\nb\nc\nd\n"), file(b"X\nb\nc\nd\n"), file(b"a\nb\nY\nd\n")))


if __name__ == "__main__":
    unittest.main()
