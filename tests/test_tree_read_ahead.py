"""Task-tree reads before the broker lock (#474; build-service/README.md "Task-tree reads before the lock"). A step
under the lock that needs a whole task tree takes only the tree's stat fingerprint when the tree was read just before
the lock and has not changed since. A change (even one that sets its mtime back), a swapped folder, or a tree changed
too recently to tell means the tree is read again under the lock, as before."""
import contextlib
import os
import shutil
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
import test_broker_fixes_10
import test_build_service
import test_scheduler_broker

host = fixtures.host
SETTLE = 0.05  # the settle window here (TREE_SETTLE_SECONDS is 2 s live); settle() waits past it


class TreeReadAheadTests(unittest.TestCase):
    # Borrowed fixtures (module-level aliases of these classes would run their tests here too).
    _base = test_scheduler_broker.SchedulerBrokerTests
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin
    write = _base.write
    publish = _base.publish
    closeout = _base.closeout
    land = test_build_service.DraftRemergeTests.land
    stored = test_build_service.DraftRemergeTests.stored
    running = test_broker_fixes_10.BrokerFixTenTests.running

    def setUp(self):
        test_build_service.DraftRemergeTests.setUp(self)
        window = patch.object(host, "TREE_SETTLE_SECONDS", SETTLE)
        window.start()
        self.addCleanup(window.stop)

    @staticmethod
    def settle():
        time.sleep(SETTLE * 3)

    @staticmethod
    def tree(item):
        return Path(item["workspace_path"]).parent

    @staticmethod
    def readme(blob):
        return host.release.entries(blob, host.context_digest)["v3/README.md"][1].decode()

    @staticmethod
    def last_step():
        return host._PERF["steps"][-1]["step"]

    @contextlib.contextmanager
    def reads(self):
        """Every full read of a tree while this runs: (root, whether the reading thread held the broker lock)."""
        seen, real = [], host.release.snapshot

        def spy(root, *args, **kwargs):
            seen.append((Path(root), getattr(self.broker.lock, "holder_ident", None) == threading.get_ident()))
            return real(root, *args, **kwargs)
        with patch.object(host.release, "snapshot", spy):
            yield seen

    def locked(self, reads):
        trees = self.broker.work_dir / "trees"
        return [root for root, held in reads if held and trees in root.parents]

    def test_an_unchanged_tree_is_read_before_the_lock_and_only_fingerprinted_under_it(self):
        item = self.begin("ahead-same")
        self.write(item, "README.md", "one\n")
        other = self.begin("ahead-other")
        self.settle()
        tree = self.tree(item)
        ahead = self.broker._tree_read_ahead(tree)
        self.assertEqual("tree_read_ahead", self.last_step())
        with self.reads() as reads, self.broker.lock:
            blob = self.broker._tree_snapshot(tree, ahead)
        self.assertEqual([], reads)
        self.assertEqual("tree_snapshot.reused", self.last_step())
        self.assertEqual(host.release.snapshot(tree, host.TASK_CONTEXT, host.context_digest), blob)
        self.assertEqual("one\n", self.readme(blob))
        # A read-ahead is only ever used for its own tree.
        with self.reads() as reads:
            self.broker._tree_snapshot(self.tree(other), ahead)
        self.assertEqual([self.tree(other)], [root for root, _ in reads])

    def test_an_edit_that_sets_the_mtime_back_is_read_again(self):
        item = self.begin("ahead-mtime")
        self.write(item, "README.md", "one\n")
        self.settle()
        tree, readme = self.tree(item), Path(item["workspace_path"]) / "README.md"
        ahead = self.broker._tree_read_ahead(tree)
        before = readme.stat()
        readme.write_text("two\n")  # same size, same inode, then the old mtime back: only ctime tells
        os.utime(readme, ns=(before.st_atime_ns, before.st_mtime_ns))
        after = readme.stat()
        self.assertEqual((before.st_ino, before.st_size, before.st_mtime_ns), (after.st_ino, after.st_size, after.st_mtime_ns))
        self.settle()  # older than the window, so the fingerprint is taken and must differ by itself
        self.assertIsNotNone(self.broker._draft_fingerprint(tree, time.time() - SETTLE))
        blob = self.broker._tree_snapshot(tree, ahead)
        self.assertEqual("tree_snapshot.read_again", self.last_step())
        self.assertEqual("two\n", self.readme(blob))

    def test_a_tree_changed_within_the_settle_window_is_never_read_ahead(self):
        # Two same-size writes within one clock tick share their times; a tree that changed in the last
        # TREE_SETTLE_SECONDS cannot be told apart from a later edit, so nothing is read ahead for it.
        item = self.begin("ahead-fresh")
        self.write(item, "README.md", "fresh\n")
        tree = self.tree(item)
        with patch.object(host, "TREE_SETTLE_SECONDS", 2.0):
            self.assertIsNone(self.broker._draft_fingerprint(tree, time.time() - 2.0))
            self.assertIsNone(self.broker._tree_read_ahead(tree))
            with self.reads() as reads, self.broker.lock:
                blob = self.broker._tree_snapshot(tree)  # no read-ahead: read under the lock, as before
        self.assertEqual([(tree, True)], reads)
        self.assertEqual("fresh\n", self.readme(blob))
        # The re-merge's own form (no window) still fingerprints a fresh tree.
        self.assertIsNotNone(self.broker._draft_fingerprint(tree))
        # A read-ahead taken before an edit inside the window is not used either.
        self.settle()
        ahead = self.broker._tree_read_ahead(tree)
        self.write(item, "README.md", "edit\n")
        self.assertEqual("edit\n", self.readme(self.broker._tree_snapshot(tree, ahead)))
        self.assertEqual("tree_snapshot.read_again", self.last_step())

    def test_a_swapped_folder_with_the_same_names_sizes_and_mtimes_is_read_again(self):
        item = self.begin("ahead-swap")
        self.write(item, "README.md", "aaaa\n")
        self.settle()
        tree = self.tree(item)
        ahead = self.broker._tree_read_ahead(tree)
        copy = tree.with_name(tree.name + ".copy")
        shutil.copytree(tree, copy, symlinks=True)  # copy2 and copystat keep every mtime
        (copy / "v3" / "README.md").write_text("bbbb\n")
        for name in ("v3/README.md", "v3", ""):
            shutil.copystat(tree / name, copy / name, follow_symlinks=False)
        os.rename(tree, tree.with_name(tree.name + ".old"))
        os.rename(copy, tree)
        self.settle()
        blob = self.broker._tree_snapshot(tree, ahead)
        self.assertEqual("tree_snapshot.read_again", self.last_step())
        self.assertEqual("bbbb\n", self.readme(blob))

    def test_a_tree_holding_a_symbolic_link_is_never_read_ahead(self):
        # Night R T1: the walk records a link without following it, so a change behind it would go unseen.
        item = self.begin("ahead-link")
        self.write(item, "README.md", "linked\n")
        target = self.broker.work_dir / "link-target"
        target.mkdir()
        os.symlink(target, Path(item["workspace_path"]) / "crates-link")
        self.settle()
        tree = self.tree(item)
        self.assertIsNone(self.broker._draft_fingerprint(tree, time.time()))
        self.assertIsNone(self.broker._tree_read_ahead(tree))
        self.assertIsNotNone(self.broker._draft_fingerprint(tree))  # the re-merge's own form is unchanged

    def test_a_missing_tree_has_no_read_ahead_and_the_remerge_form_still_raises(self):
        missing = self.broker.work_dir / "trees" / "no-such-tree"
        self.assertIsNone(self.broker._tree_read_ahead(missing))
        self.assertIsNone(self.broker._draft_fingerprint(missing, time.time()))
        with self.assertRaises(OSError):
            self.broker._draft_fingerprint(missing)

    def test_a_release_closeout_reads_no_task_tree_under_the_broker_lock(self):
        # 12-23 08:15-08:20: a closeout held the lock 70.8 s, reading the task tree in scheduler.verified.
        reads = []

        def settled_closeout(job):  # the closeout alone; the fixture's own file_write before it is not under test
            self.settle()
            with self.reads() as seen:
                self.broker._rebuild_closeout(job)
            reads.extend(seen)
        self.broker.settled_closeout = settled_closeout
        self.closeout("ahead-closeout", closer="settled_closeout")
        self.assertEqual([], self.locked(reads))
        self.assertTrue(any(root.parent == self.broker.work_dir / "trees" for root, held in reads if not held))
        steps = [step["step"] for step in host._PERF["steps"]]
        self.assertIn("tree_read_ahead", steps)
        self.assertIn("tree_snapshot.reused", steps)
        self.assertGreater(host._PERF["locks"]["closeout.release_claims"]["count"], 0)

    def test_a_rebase_reads_the_draft_before_the_lock(self):
        draft = self.begin("ahead-rebase-open")
        released = self.begin("ahead-rebase-released")
        self.write(draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/other.md", "x\n")
        self.land(released, "docs/other.md")
        self.settle()
        current = self.broker.scheduler.store.get(self.stored(draft)["key"])
        with self.reads() as reads, patch.object(self.broker, "_current_release_blob", return_value=self.runner.blob):
            result = self.call("build_work", {"action": "rebase", "task_id": "ahead-rebase-open", "request_id": "ahead-rebase-1",
                                              "expected_revision": current["revision"], "expected_epoch": current["epoch"]})
        self.assertEqual("rebased", result["status"])
        self.assertEqual([], self.locked(reads))
        workspace = Path(self.stored(draft)["workspace_path"])
        self.assertEqual(("x\n", "A\nb\nc\nd\ne\n"), ((workspace / "docs/other.md").read_text(), (workspace / "docs/r.md").read_text()))

    def test_a_read_ahead_no_locked_step_used_is_counted_with_its_cost(self):
        # Review desk: a rebase refused for a stale revision reads nothing under the lock, so its read-ahead
        # was for nothing; performance.json shows that read as tree_snapshot.prewarm_unused.
        draft = self.begin("ahead-current")
        self.write(draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.settle()
        current = self.broker.scheduler.store.get(self.stored(draft)["key"])
        with patch.object(self.broker, "_current_release_blob", return_value=self.runner.blob):
            with self.assertRaisesRegex(ValueError, "Stale ownership"):
                self.call("build_work", {"action": "rebase", "task_id": "ahead-current", "request_id": "ahead-current-1",
                                         "expected_revision": current["revision"] + 5, "expected_epoch": current["epoch"]})
        ahead, unused = (next(step for step in reversed(host._PERF["steps"]) if step["step"] == name)
                         for name in ("tree_read_ahead", "tree_snapshot.prewarm_unused"))
        self.assertEqual("tree_snapshot.prewarm_unused", self.last_step())
        self.assertEqual((ahead["seconds"], ahead["read"]), (unused["seconds"], unused["read"]))

    def test_a_write_during_the_read_ahead_is_read_again_under_the_lock(self):
        item = self.begin("ahead-race")
        self.write(item, "README.md", "one\n")
        self.settle()
        real = host.release.snapshot

        def racing(root, *args, **kwargs):
            blob = real(root, *args, **kwargs)
            (Path(item["workspace_path"]) / "README.md").write_text("two\n")
            return blob
        with patch.object(host.release, "snapshot", racing):
            ahead = self.broker._tree_read_ahead(self.tree(item))
        self.settle()
        self.assertEqual("one\n", self.readme(ahead[2]))
        with self.broker.lock:
            self.assertEqual("two\n", self.readme(self.broker._tree_snapshot(self.tree(item), ahead)))

    def test_a_read_ahead_ends_with_its_request_and_holds_one_of_few_slots(self):
        """Not left to the thread's next request, not even after an error; a nested request keeps its caller's; with
        every slot taken the request goes on without one."""
        item = self.begin("ahead-slots")
        self.settle()
        request = {"id": "x", "name": "build_work", "workspace": item["workspace"], "trusted": self.trusted,
                   "arguments": {"action": "rebase", "task_id": item["task_id"]}}
        slots, seen = threading.BoundedSemaphore(1), []

        def inner(asked):
            seen.append(host._TREE_AHEAD.value)
            if len(seen) == 1:
                self.broker.handle({**asked, "arguments": {"action": "rebase", "task_id": "another"}})
                self.assertIs(seen[0], host._TREE_AHEAD.value)
            raise RuntimeError("request failed")

        def nested(asked):
            try:
                return inner(asked)
            except RuntimeError:
                if len(seen) == 2 and asked["arguments"]["task_id"] == "another":
                    return {}
                raise
        with patch.object(host, "_TREE_AHEAD_SLOTS", slots), patch.object(self.broker, "_handle", nested):
            with self.assertRaisesRegex(RuntimeError, "request failed"):
                self.broker.handle(request)
            self.assertIsNotNone(seen[0])
            self.assertIs(seen[0], seen[1])
            self.assertIsNone(host._TREE_AHEAD.value)
            self.assertTrue(slots.acquire(blocking=False), "the slot was given back")
            self.assertIsNone(self.broker._tree_prewarm(request))
            slots.release()

    def test_only_the_callers_own_task_is_read_ahead(self):
        # Review desk: no request reads another owner's tree before the lock; a take_over reads under it as before.
        item = self.begin("ahead-owner")
        self.write(item, "README.md", "mine\n")
        self.settle()
        current = self.broker.scheduler.store.get(item["key"])
        request = {"name": "build_work", "trusted": self.trusted, "workspace": self.workspace,
                   "arguments": {"action": "rebase", "task_id": "ahead-owner", "expected_revision": current["revision"],
                                 "expected_epoch": current["epoch"], "request_id": "ahead-owner-1"}}
        self.addCleanup(host._TREE_AHEAD_SLOTS.release)  # handle gives it back in a real request
        self.assertEqual(self.tree(item), self.broker._tree_prewarm(request)[0])
        self.assertIsNone(self.broker._tree_prewarm({**request, "workspace": "another-session"}))
        self.assertIsNone(self.broker._tree_prewarm({**request, "trusted": {**self.trusted, "user_id": "someone-else"}}))
        self.assertIsNone(self.broker._tree_prewarm({**request, "arguments": {"action": "take_over", "task_id": "ahead-owner"}}))
        with self.broker.lock:  # this thread holds the lock already: nothing is gained by reading ahead
            self.assertIsNone(self.broker._tree_prewarm(request))

    def test_a_check_compares_its_inputs_at_the_end_without_reading_the_tree_under_the_lock(self):
        item = self.begin("ahead-check")
        self.write(item, "README.md", "checked\n")
        self.settle()
        tree = self.tree(item)
        blob = host.release.snapshot(tree, host.TASK_CONTEXT, host.context_digest)
        digest = host.context_digest(blob)[0]
        job = self.running(item, "e0000000-0000-4000-8000-0000000004a4", digest)
        job.update(status="queued")
        self.broker.runner.cargo_task = lambda *args, **kwargs: "ok\n"
        with self.reads() as reads:
            self.broker._execute_check(job, item, tree, blob, digest, "check", 60, threading.Event())
        self.assertEqual("completed", job["status"])
        self.assertEqual([], self.locked(reads))

    def test_a_check_whose_tree_changed_while_it_ran_still_ends_stale(self):
        item = self.begin("ahead-check-stale")
        self.write(item, "README.md", "checked\n")
        self.settle()
        tree = self.tree(item)
        blob = host.release.snapshot(tree, host.TASK_CONTEXT, host.context_digest)
        digest = host.context_digest(blob)[0]
        job = self.running(item, "e0000000-0000-4000-8000-0000000004a5", digest)
        job.update(status="queued")

        def cargo(*args, **kwargs):
            (Path(item["workspace_path"]) / "README.md").write_text("edited mid-check\n")
            return "ok\n"
        self.broker.runner.cargo_task = cargo
        self.broker._execute_check(job, item, tree, blob, digest, "check", 60, threading.Event())
        self.assertEqual("stale", job["status"])


if __name__ == "__main__":
    unittest.main()
