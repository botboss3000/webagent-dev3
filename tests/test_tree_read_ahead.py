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

    def edited(self, label, text="one\n"):
        """An open task whose README.md says text, settled; and its digest."""
        item = self.begin(label)
        self.write(item, "README.md", text)
        self.settle()
        return item, self.digest(item)

    def digest(self, item):
        return host.context_digest(host.release.snapshot(self.tree(item), host.TASK_CONTEXT, host.context_digest))[0]

    def apply(self, item, digest, request_id, old="one", new="two"):
        body = "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-%s\n+%s\n" % (old, new)
        return self.call("v3_source_apply", {"task_id": item["task_id"], "request_id": request_id, "patch": body,
                                             "expected_inputs_sha256": digest})

    def draft(self, item):
        return (Path(item["workspace_path"]) / "README.md").read_text()

    @staticmethod
    def move(item, text):
        path = Path(item["workspace_path"]) / "docs/moved.md"
        path.parent.mkdir(exist_ok=True)
        path.write_text(text)

    def slots_free(self):
        taken = [host._EDIT_TREE_SLOTS.acquire(blocking=False) for _ in range(5)]
        for each in taken[:4]:
            host._EDIT_TREE_SLOTS.release()
        return taken == [True] * 4 + [False]

    def test_an_apply_reads_the_draft_before_the_lock_and_once(self):
        item, digest = self.edited("ahead-apply")
        with self.reads() as reads:
            self.assertEqual("success", self.apply(item, digest, "ahead-apply-1")["status"])
            self.assertEqual("two\n", self.draft(item))
            self.assertEqual([(self.tree(item), False)], reads)
            reads.clear()  # the same request again is answered from its receipt
            self.assertEqual("success", self.apply(item, digest, "ahead-apply-1")["status"])
            self.assertEqual([], reads)
        self.assertTrue(self.slots_free())

    def test_two_applies_at_once_on_one_draft_the_second_is_refused_as_stale(self):
        """Both read the draft before either holds the lock; the first one's edit must not be lost or overwritten."""
        item, digest = self.edited("ahead-apply-both")
        both, real, done = threading.Barrier(2, timeout=20), self.broker._handle, []

        def together(request):
            if request["name"] == "v3_source_apply":
                self.assertIsNotNone(host._TREE_AHEAD.value)
                both.wait()
            return real(request)

        def send(new):
            try:
                done.append((new, self.apply(item, digest, "ahead-both-" + new, new=new)["status"]))
            except ValueError as error:
                done.append((new, str(error)))
        with patch.object(self.broker, "_handle", together):
            threads = [threading.Thread(target=send, args=(new,)) for new in ("left", "right")]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join(30)
        results = {status: new for new, status in done}
        self.assertEqual({"success", "stale source inputs"}, set(results))
        self.assertEqual(results["success"] + "\n", self.draft(item))
        self.assertTrue(self.slots_free())

    def test_two_sessions_apply_at_once_each_to_its_own_draft(self):
        mine, digest = self.edited("ahead-apply-mine")
        session = "11111111-1111-4111-8111-111111111111"

        def other(name, arguments):
            return self.broker.handle({"id": "other", "name": name, "arguments": arguments, "timeout_seconds": 60, "workspace": session,
                                       "trusted": {**self.trusted, "session_id": session}})
        other("v3_build_work", {"action": "begin", "task_id": "ahead-apply-theirs", "summary": "other", "mode": "isolated"})
        theirs = next(i for i in self.broker.work.values() if i["task_id"] == "ahead-apply-theirs")
        self.assertNotEqual(mine["workspace_path"], theirs["workspace_path"])
        self.settle()
        text, their_digest = self.draft(theirs), self.digest(theirs)
        body = "diff --git a/docs/theirs.md b/docs/theirs.md\nnew file mode 100644\n--- /dev/null\n+++ b/docs/theirs.md\n@@ -0,0 +1 @@\n+x\n"
        both, real, done = threading.Barrier(2, timeout=20), self.broker._handle, {}

        def together(request):
            if request["name"] == "v3_source_apply":
                both.wait()
            return real(request)

        def send(name, function):
            try:
                done[name] = function()["status"]
            except Exception as error:  # noqa: BLE001 - shown by the assertion
                done[name] = repr(error)
        with patch.object(self.broker, "_handle", together), self.reads() as reads:
            jobs = [("mine", lambda: self.apply(mine, digest, "ahead-two-mine")),
                    ("theirs", lambda: other("v3_source_apply", {"task_id": "ahead-apply-theirs", "request_id": "ahead-two-theirs",
                                                                 "patch": body, "expected_inputs_sha256": their_digest}))]
            threads = [threading.Thread(target=send, args=job) for job in jobs]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join(30)
        self.assertEqual({"mine": "success", "theirs": "success"}, done)
        self.assertEqual([], self.locked(reads))
        self.assertEqual(("two\n", text), (self.draft(mine), self.draft(theirs)))
        self.assertTrue((Path(theirs["workspace_path"]) / "docs/theirs.md").is_file())
        self.assertFalse((Path(mine["workspace_path"]) / "docs/theirs.md").exists())

    def test_a_draft_that_moves_during_the_read_is_read_again_and_the_old_digest_refused(self):
        item, digest = self.edited("ahead-apply-moved")
        real, moves = self.broker._tree_read_ahead, []

        def moving(tree):
            found = real(tree)
            if not moves:
                moves.append(1)
                self.move(item, "moved meanwhile\n")
            return found
        with patch.object(self.broker, "_tree_read_ahead", moving), self.reads() as reads:
            with self.assertRaisesRegex(ValueError, "stale source inputs"):
                self.apply(item, digest, "ahead-moved-1")
        self.assertEqual([], self.locked(reads))  # the second read, still before the lock, was used
        self.assertEqual("one\n", self.draft(item))
        self.assertEqual("success", self.apply(item, self.digest(item), "ahead-moved-2")["status"])
        self.assertTrue(self.slots_free())

    def test_a_draft_that_keeps_moving_is_read_three_times_at_most_then_under_the_lock(self):
        item, digest = self.edited("ahead-apply-restless")
        real, tries = self.broker._tree_read_ahead, []

        def moving(tree):
            found = real(tree)
            tries.append(1)
            self.move(item, "move %d\n" % len(tries))
            return found
        with patch.object(self.broker, "_tree_read_ahead", moving), self.reads() as reads:
            with self.assertRaisesRegex(ValueError, "stale source inputs"):
                self.apply(item, digest, "ahead-restless-1")
        self.assertEqual((3, [self.tree(item)]), (len(tries), self.locked(reads)))
        self.assertTrue(self.slots_free())

    def test_a_draft_folder_that_vanishes_during_the_read_gives_the_slot_back(self):
        """Another request swaps the folder under the lock while this one still compares it (before the lock)."""
        item, digest = self.edited("ahead-apply-vanish")
        real, tree = self.broker._tree_read_ahead, self.tree(item)
        aside = tree.with_name(tree.name + ".aside")

        def vanishing(folder):
            found = real(folder)
            folder.rename(aside)
            return found
        for name, extra in (("v3_source_apply", {"request_id": "ahead-vanish-1", "patch": "x"}),
                            ("v3_cargo_task", {"request_id": "ahead-vanish-2", "task": "check"})):
            request = {"name": name, "trusted": self.trusted, "workspace": self.workspace,
                       "arguments": {"task_id": item["task_id"], "expected_inputs_sha256": digest, **extra}}
            with patch.object(self.broker, "_tree_read_ahead", vanishing):
                self.assertIsNone(self.broker._tree_prewarm(request))
            aside.rename(tree)
            self.settle()
            self.assertTrue(self.slots_free())

    def test_a_draft_moved_under_the_lock_by_the_claims_is_read_again(self):
        """Taking the claims may move the draft to current source: the read-ahead no longer counts for the second look."""
        item, digest = self.edited("ahead-apply-grant")
        real = self.broker.scheduler.guard

        def granted(*args, **kwargs):
            self.move(item, "from the new base\n")
            return real(*args, **kwargs)
        with patch.object(self.broker.scheduler, "guard", granted), patch.object(self.broker, "_base_commits", return_value=[]), self.reads() as reads:
            result = self.apply(item, digest, "ahead-grant-1")
        self.assertEqual(("success", True), (result["status"], result.get("rebased")))
        self.assertEqual([self.tree(item)], self.locked(reads))
        self.assertEqual("two\n", self.draft(item))

    def test_an_apply_whose_task_ends_during_the_read_changes_nothing_and_gives_its_slot_back(self):
        item, digest = self.edited("ahead-apply-cancel")
        real, tree = self.broker._tree_read_ahead, self.tree(item)

        def ended(folder):
            found = real(folder)
            self.call("v3_build_work", {"action": "abandon", "task_id": "ahead-apply-cancel"})
            return found
        with patch.object(self.broker, "_tree_read_ahead", ended), self.assertRaisesRegex(ValueError, "registered open bridge task"):
            self.apply(item, digest, "ahead-cancel-1")
        self.assertNotIn("ahead-cancel-1", self.stored(item).get("applies", {}))
        self.assertFalse((tree / "v3/README.md").is_file() and self.draft(item) == "two\n")
        self.assertTrue(self.slots_free())

    def test_a_check_and_a_status_read_the_draft_before_the_lock(self):
        item, digest = self.edited("ahead-check-start")
        self.broker._tree_digests = {}
        ask = {"task_id": item["task_id"], "task": "check", "expected_inputs_sha256": digest, "request_id": "ahead-check-1"}
        with self.reads() as reads, patch.object(self.broker, "_start_next"):
            row = self.call("v3_build_work", {"action": "status", "task_id": item["task_id"]})["own"][0]
            self.assertEqual(digest, row["workspace_inputs_sha256"])
            job = self.call("v3_cargo_task", ask)["job_id"]
            self.assertEqual([(self.tree(item), False)] * 2, reads)
            reads.clear()  # the same check asked again is answered from its job
            self.assertEqual(job, self.call("v3_cargo_task", ask)["job_id"])
            self.assertEqual([], reads)
        self.assertTrue(self.slots_free())

    def test_a_status_never_shows_the_digest_of_a_draft_that_changed_meanwhile(self):
        item, _ = self.edited("ahead-status-moved")
        self.broker._tree_digests, real = {}, host.release.snapshot

        def racing(root, *args, **kwargs):
            blob = real(root, *args, **kwargs)
            (Path(item["workspace_path"]) / "README.md").write_text("two\n")
            return blob
        with patch.object(host.release, "snapshot", racing):
            self.broker._status_ahead({"name": "build_work", "trusted": self.trusted, "arguments": {"action": "status"}})
        self.assertEqual({}, self.broker._tree_digests)
        row = self.call("v3_build_work", {"action": "status", "task_id": item["task_id"]})["own"][0]
        self.assertEqual(self.digest(item), row["workspace_inputs_sha256"])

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
