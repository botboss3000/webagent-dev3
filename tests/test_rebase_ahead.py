"""#563: a rebase is worked out, and its new draft folder built, before the broker lock; under it the broker only checks
that the draft, its base, live source, the checkout and the named files are the same, and otherwise does it as before."""
import sys, time, unittest
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).parent))
import test_admin_build as fixtures
import test_scheduler_broker
host = fixtures.host


class RebaseAheadTests(unittest.TestCase):
    call = test_scheduler_broker.SchedulerBrokerTests.call
    begin = test_scheduler_broker.SchedulerBrokerTests.begin
    action = test_scheduler_broker.SchedulerBrokerTests.action
    tearDown = test_scheduler_broker.SchedulerBrokerTests.tearDown

    def setUp(self):
        test_scheduler_broker.SchedulerBrokerTests.setUp(self)
        settle = patch.object(host, "TREE_SETTLE_SECONDS", -1);settle.start();self.addCleanup(settle.stop)
        self.runner.blob = fixtures.context(extra={"v3/README.md":"one\n", "v3/docs/a.md":"a\n"})
        self.item = self.begin("rebase-ahead-task")
        self.tree = Path(self.item["workspace_path"]).parent
        (self.tree / "v3/README.md").write_text("mine\n")
        self.live({"v3/docs/a.md":b"moved\n"})
        self.built = []
        real = host.Broker._stage_draft_base
        def stage(broker, *args, **kwargs):
            self.built.append(broker.lock.held_here())
            return real(broker, *args, **kwargs)
        each = patch.object(host.Broker, "_stage_draft_base", stage);each.start();self.addCleanup(each.stop)

    def live(self, changes):
        files = host.release.entries(self.runner.blob, host.context_digest)
        files.update({name:(0o644, body) for name, body in changes.items()})
        self.runner.blob = host.release.archive(files, host.context_digest)

    def files(self):
        return {name:(self.tree / name).read_text() for name in ("v3/README.md", "v3/docs/a.md")}

    def meanwhile(self, change):
        """Run change after the work before the lock and before the locked step."""
        real = self.broker._handle
        done = []
        def handle(request):
            if not done and (request.get("arguments") or {}).get("action") == "rebase":
                done.append(1);change()
            return real(request)
        each = patch.object(self.broker, "_handle", handle);each.start();self.addCleanup(each.stop)

    def left(self):
        return [p.name for p in self.tree.parent.iterdir() if p.name != self.tree.name and p.name.startswith(self.tree.name)]

    def test_the_new_draft_is_built_before_the_lock(self):
        result, _ = self.action("rebase-ahead-task", "rebase")
        self.assertEqual("rebased", result["status"])
        self.assertEqual([False], self.built)
        self.assertEqual({"v3/README.md":"mine\n", "v3/docs/a.md":"moved\n"}, self.files())
        self.assertEqual([], self.left())
        self.assertEqual("current", self.action("rebase-ahead-task", "rebase")[0]["status"])

    def test_the_result_is_the_same_as_a_rebase_under_the_lock(self):
        digest = lambda: host.context_digest(host.release.snapshot(self.tree, host.TASK_CONTEXT, host.context_digest))[0]
        other = self.begin("rebase-inline-task");tree = Path(other["workspace_path"]).parent
        self.action("rebase-ahead-task", "rebase");ahead = digest(), (self.tree / "baseline.tar").read_bytes()
        (tree / "v3/README.md").write_text("mine\n")
        (tree / "baseline.tar").write_bytes(fixtures.context(extra={"v3/README.md":"one\n", "v3/docs/a.md":"a\n"}))
        (tree / "v3/docs/a.md").write_text("a\n")
        with patch.object(self.broker, "_rebase_ahead", return_value=None):
            self.assertEqual("rebased", self.action("rebase-inline-task", "rebase")[0]["status"])
        self.tree = tree
        self.assertEqual(ahead, (digest(), (tree / "baseline.tar").read_bytes()))
        self.assertEqual([False, True], self.built)

    def test_a_draft_written_to_just_now_is_waited_for_before_the_lock(self):
        held = []
        with patch.object(host, "TREE_SETTLE_SECONDS", 0.3), \
                patch.object(host.time, "sleep", side_effect=lambda s, real=time.sleep: (held.append(self.broker.lock.held_here()), real(s + 0.05))):
            (self.tree / "v3/README.md").write_text("mine\n")
            self.assertEqual("rebased", self.action("rebase-ahead-task", "rebase")[0]["status"])
        self.assertEqual(([False], [False]), (held, self.built))

    def test_a_rebase_that_will_be_refused_does_not_wait(self):
        waits = []
        with patch.object(host, "TREE_SETTLE_SECONDS", 2.0), patch.object(host.time, "sleep", side_effect=waits.append):
            (self.tree / "v3/README.md").write_text("mine\n")
            with self.assertRaises(ValueError):
                self.action("rebase-ahead-task", "rebase", expected_revision=99)
            with patch.object(self.broker, "_rebase_refused", side_effect=OSError("store")):
                self.action("rebase-ahead-task", "rebase")
        self.assertEqual([], waits)
        taken = [host._TREE_AHEAD_SLOTS.acquire(blocking=False) for _ in range(4)]
        for each in taken:
            if each: host._TREE_AHEAD_SLOTS.release()
        self.assertEqual([True] * 4, taken)  # every slot is back, also after that error

    def test_a_release_that_goes_live_during_the_build_is_built_onto_before_the_lock(self):
        real, builds = host.Broker._stage_draft_base, []
        def stage(broker, *args, **kwargs):
            builds.append(1)
            if len(builds) == 1:
                self.live({"v3/docs/a.md":b"moved again\n"})
            return real(broker, *args, **kwargs)
        with patch.object(host.Broker, "_stage_draft_base", stage):
            self.assertEqual("rebased", self.action("rebase-ahead-task", "rebase")[0]["status"])
        self.assertEqual([False, False], self.built)
        self.assertEqual("moved again\n", self.files()["v3/docs/a.md"])
        self.assertEqual([], self.left())

    def test_an_edit_meanwhile_is_kept(self):
        self.meanwhile(lambda: (self.tree / "v3/README.md").write_text("mine, edited again\n"))
        self.assertEqual("rebased", self.action("rebase-ahead-task", "rebase")[0]["status"])
        self.assertEqual([False, True], self.built)
        self.assertEqual({"v3/README.md":"mine, edited again\n", "v3/docs/a.md":"moved\n"}, self.files())
        self.assertEqual([], self.left())

    def test_live_source_that_moves_meanwhile_is_the_one_used(self):
        self.meanwhile(lambda: self.live({"v3/docs/a.md":b"moved twice\n"}))
        result, _ = self.action("rebase-ahead-task", "rebase")
        self.assertEqual(host.context_digest(self.runner.blob)[0], result["rebased_onto"])
        self.assertEqual({"v3/README.md":"mine\n", "v3/docs/a.md":"moved twice\n"}, self.files())

    def test_named_files_are_settled_ahead_too_and_a_conflict_changes_nothing(self):
        self.live({"v3/README.md":b"theirs\n"})
        self.assertEqual("conflict", self.action("rebase-ahead-task", "rebase")[0]["status"])
        self.assertEqual("mine\n", self.files()["v3/README.md"])
        self.assertEqual([], self.left())
        result, _ = self.action("rebase-ahead-task", "rebase", take_live=["README.md"])
        self.assertEqual(("rebased", [False]), (result["status"], self.built))
        self.assertEqual({"v3/README.md":"theirs\n", "v3/docs/a.md":"moved\n"}, self.files())

    def test_a_refused_rebase_leaves_no_folder(self):
        value = self.broker.scheduler.store.get(self.item["key"])
        with self.assertRaisesRegex(ValueError, "Stale ownership"):
            self.call("build_work", {"task_id":"rebase-ahead-task", "action":"rebase", "request_id":"stale-rebase-1",
                                     "expected_revision":value["revision"] + 5, "expected_epoch":value["epoch"]})
        self.assertEqual(([], []), (self.built, self.left()))  # nothing was built for it
        self.assertEqual("a\n", self.files()["v3/docs/a.md"])

    def test_an_old_copy_nobody_can_confirm_refuses_a_rebase_with_named_files_too(self):
        old = self.tree.parent / (self.tree.name + ".premerge");old.mkdir()
        with self.assertRaisesRegex(ValueError, "Rebase refused: an old draft copy"):
            self.action("rebase-ahead-task", "rebase", take_live=["docs/a.md"])
        self.assertEqual(([old.name], "mine\n"), (self.left(), self.files()["v3/README.md"]))

    def test_waiting_preflights_leave_a_rebase_its_read_ahead(self):
        for _ in range(2): self.assertTrue(host._PREFLIGHT_TREE_SLOTS.acquire(blocking=False))
        try:
            self.broker.handle({"name":"v3_build_work", "arguments":{"action":"preflight", "task_id":"rebase-ahead-task"},
                                "trusted":self.trusted, "workspace":self.workspace})
            self.assertEqual("rebased", self.action("rebase-ahead-task", "rebase")[0]["status"])
            self.assertEqual([False], self.built)
        finally:
            for _ in range(2): host._PREFLIGHT_TREE_SLOTS.release()
        for slots, count in ((host._TREE_AHEAD_SLOTS, 4), (host._PREFLIGHT_TREE_SLOTS, 2)):
            taken = [slots.acquire(blocking=False) for _ in range(count)]
            for each in taken:
                if each: slots.release()
            self.assertEqual([True] * count, taken)

    def test_a_restart_removes_a_folder_left_behind(self):
        left = self.tree.parent / (self.tree.name + ".ahead-0");left.mkdir()
        self.broker._drop_unfinished_preparations()
        self.assertFalse(left.exists());self.assertTrue(self.tree.exists())

    def test_preflight_reads_the_draft_before_the_lock(self):
        held, real = [], host.release.snapshot
        def snapshot(root, *args):
            if Path(root) == self.tree: held.append(self.broker.lock.held_here())
            return real(root, *args)
        with patch.object(host.release, "snapshot", snapshot):
            self.broker.handle({"name":"v3_build_work", "arguments":{"action":"preflight", "task_id":"rebase-ahead-task"},
                                "trusted":self.trusted, "workspace":self.workspace})
        self.assertEqual([False], held)


if __name__ == "__main__":
    unittest.main()
