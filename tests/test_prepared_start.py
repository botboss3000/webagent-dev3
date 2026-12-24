"""#468: the slow part of starting a release runs before the broker lock; under it the broker only checks that nothing
it was made from changed, and otherwise does the work itself."""
import sys, threading, time, unittest
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).parent))
import test_admin_build as fixtures
import test_scheduler_broker
host = fixtures.host


class PreparedStartTests(unittest.TestCase):
    setUp0 = test_scheduler_broker.SchedulerBrokerTests.setUp
    call = test_scheduler_broker.SchedulerBrokerTests.call
    begin = test_scheduler_broker.SchedulerBrokerTests.begin
    write = test_scheduler_broker.SchedulerBrokerTests.write

    def setUp(self):
        self.setUp0()
        self.broker.prepare_starts = True
        self.submitted, self.unpacked = [], []
        real = host.release.extract
        def extract(root, *args):
            if (name := Path(root).name.split("-")[0]) in ("prepared", "release"):  # not begin's task tree
                self.unpacked.append((self.broker.lock.held_here(), name))
            return real(root, *args)
        for each in (patch.object(self.broker.pool, "submit", lambda fn, *args: self.submitted.append(args)),
                     patch.object(host.release, "extract", extract)):
            each.start();self.addCleanup(each.stop)

    def tearDown(self):
        self.settle();self.broker.shutdown();self.temporary.cleanup()

    def settle(self):
        """Wait until no preparation is left, its thread's clean-up included."""
        for _ in range(1000):
            record = self.broker.__dict__.get("_start_ahead")
            if record is None:
                for thread in threading.enumerate():
                    if thread.name == "start-prepare": thread.join(20)
                return
            record["thread"].join(0.01)
        self.fail("preparation did not end")

    def queue(self, label, order, path="README.md"):
        item = self.begin(label + "-release")
        self.write(item, path, "edited")
        folder = self.broker.state / str(host.uuid.uuid4())
        folder.mkdir()
        (folder / "base.tar").write_bytes(self.runner.blob)
        (folder / "task.tar").write_bytes(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))
        job = {"job_id":folder.name, "task_id":item["task_id"], "user_id":item["user_id"], "workspace":item["workspace"], "isolated":True,
               "status":"queued", "operation":"plugin_deploy", "created_at":order, "lease_until":time.time() + 120,
               "ownership_id":item["key"], "ownership_epoch":self.broker.scheduler.store.get(item["key"])["epoch"]}
        self.broker.jobs[folder.name] = job
        return job

    def start(self):
        with self.broker.lock: self.broker._start_next()

    def blocked(self):
        """Hold the preparation at its unpacking until the test lets it go."""
        reached, go = threading.Event(), threading.Event()
        real = host.release.extract  # the recording one
        def extract(root, *args):
            if Path(root).name.startswith("prepared-"):
                reached.set();go.wait(20)
            return real(root, *args)
        patcher = patch.object(host.release, "extract", extract);patcher.start();self.addCleanup(patcher.stop);self.addCleanup(go.set)
        return reached, go

    def tree(self, job):
        return {str(p.relative_to(job["release_root"])):p.read_bytes() for p in Path(job["release_root"]).rglob("*") if p.is_file()}

    def test_the_slow_work_runs_without_the_lock_and_gives_the_same_release(self):
        job = self.queue("prepared", 1)
        self.start()
        self.assertEqual(([], "queued", "is being prepared to start"), (self.submitted, job["status"], job["waiting_reason"]))
        self.settle()
        self.assertEqual([(False, "prepared")], self.unpacked)
        self.assertEqual(1, len(self.submitted))
        self.assertEqual("admitted", job["phase"])
        self.assertNotIn("waiting_reason", job)
        self.assertEqual("release", Path(job["release_root"]).name)
        self.assertEqual([], list((self.broker.state / job["job_id"]).glob("prepared-*")))
        # The direct path, from the same inputs, gives the same source.
        self.broker.active_jobs.clear();self.broker.prepare_starts = False
        job.update(status="cancelled")
        again = dict(job, job_id=str(host.uuid.uuid4()), status="queued", created_at=2)
        folder = self.broker.state / again["job_id"];folder.mkdir()
        for name in ("base.tar", "task.tar"): (folder / name).write_bytes((self.broker.state / job["job_id"] / name).read_bytes())
        self.broker.jobs[again["job_id"]] = again;self.start()
        self.assertEqual((job["inputs_sha256"], job["changed_paths"]), (again["inputs_sha256"], again["changed_paths"]))
        self.assertEqual(self.tree(again), self.tree(job))

    def test_a_checkout_that_changes_meanwhile_makes_the_broker_do_it_again(self):
        """Never start from an old read: the release's drift report must show the file as it is now."""
        reached, go = self.blocked()
        live = patch.object(self.broker, "_current_release_blob", lambda blob=self.runner.blob: blob)  # only the checkout moves
        live.start();self.addCleanup(live.stop)
        job = self.queue("stale", 1);self.start();self.assertTrue(reached.wait(20))
        files = host.release.entries(self.runner.blob, host.context_digest)
        files["v3/README.md"] = (files["v3/README.md"][0], b"changed in the checkout meanwhile")
        self.runner.blob = host.release.archive(files, host.context_digest)
        go.set();self.settle()
        self.assertEqual("queued", job["status"])  # prepared once more, again without the lock
        self.start();self.settle()
        self.assertEqual("needs_decision", job["status"], job.get("reason"))
        self.assertEqual(["README.md"], [row["path"] for row in job["synchronization"]["files"]])
        self.assertEqual([], self.submitted)

    def test_a_task_archive_that_changes_meanwhile_is_not_released_from_the_old_one(self):
        reached, go = self.blocked()
        job = self.queue("archive", 1);self.start();self.assertTrue(reached.wait(20))
        path = self.broker.state / job["job_id"] / "task.tar"
        files = host.release.entries(path.read_bytes(), host.context_digest)
        files["v3/README.md"] = (files["v3/README.md"][0], b"newer edit")
        path.write_bytes(host.release.archive(files, host.context_digest))
        go.set();self.settle()
        self.assertEqual([], self.submitted)
        self.start();self.settle()
        self.assertEqual([(False, "prepared")] * 2, self.unpacked)  # done again, without the lock
        self.assertEqual(b"newer edit", self.tree(job)["v3/README.md"])

    def test_a_cancel_meanwhile_wins_and_leaves_no_files(self):
        reached, go = self.blocked()
        job = self.queue("cancelled", 1);self.start();self.assertTrue(reached.wait(20))
        with self.broker.lock: job.update(status="cancelled")
        go.set();self.settle()
        self.assertEqual([], self.submitted)
        self.assertEqual([], list((self.broker.state / job["job_id"]).glob("prepared-*")))

    def test_lost_claims_meanwhile_stop_the_start(self):
        reached, go = self.blocked()
        job = self.queue("revoked", 1);self.start();self.assertTrue(reached.wait(20))
        with self.broker.lock: job["revoked"] = True
        go.set();self.settle()
        self.assertEqual(([], "failed"), (self.submitted, job["status"]))

    def test_a_failed_preparation_falls_back_and_another_release_waits_its_turn(self):
        with patch.object(self.broker, "_start_inputs", side_effect=OSError("fault")):
            job = self.queue("fallback", 1);self.start();self.settle()
        self.assertEqual("admitted", job["phase"])
        self.assertEqual([(True, "release")], self.unpacked)

    def test_two_releases_are_prepared_one_after_the_other(self):
        reached, go = self.blocked()
        first, second = self.queue("first", 1), self.queue("second", 2, "ui/main-panel/second.md")
        with patch.object(self.broker.scheduler, "job_scopes", return_value=set()), \
                patch.object(self.broker, "_wake_queue_at", lambda at: threading.Thread(target=self.start).start()):
            self.start();self.assertTrue(reached.wait(20))
            self.assertEqual("is being prepared to start", second["waiting_reason"])
            go.set()
            for _ in range(2000):
                if len(self.submitted) == 2: break
                time.sleep(0.01)
        self.assertEqual([first["job_id"], second["job_id"]], [args[0]["job_id"] for args in self.submitted])

    def test_a_stuck_preparation_is_given_up_and_the_release_starts_anyway(self):
        reached, go = self.blocked()
        job = self.queue("stuck", 1);self.start();self.assertTrue(reached.wait(20))
        stuck = self.broker._start_ahead
        self.broker.PREPARE_SECONDS = -1
        self.start()
        self.assertEqual(("admitted", 1), (job["phase"], len(self.submitted)))
        self.assertEqual([(True, "release")], self.unpacked)
        go.set();stuck["thread"].join(20)
        self.assertEqual(1, len(self.submitted))  # the late one starts nothing
        self.assertEqual([], list((self.broker.state / job["job_id"]).glob("prepared-*")))

    def test_a_slow_preparation_that_finished_is_still_used(self):
        reached, go = self.blocked()
        job = self.queue("slow", 1);self.start();self.assertTrue(reached.wait(20))
        self.broker.PREPARE_SECONDS = -1
        go.set();self.settle()
        self.assertEqual(("admitted", 1), (job["phase"], len(self.submitted)))
        self.assertEqual([(False, "prepared")], self.unpacked)

    def test_no_thread_or_no_rename_only_loses_the_head_start(self):
        job = self.queue("no-thread", 1)
        begin = host.threading.Thread.start
        def refuse(thread):
            if thread.name == "start-prepare": raise RuntimeError("can't start new thread")
            return begin(thread)
        with patch.object(host.threading.Thread, "start", refuse):
            self.start()
        self.assertEqual("admitted", job["phase"])
        self.broker.active_jobs.clear();job.update(status="cancelled")
        other = self.queue("no-rename", 2, "ui/main-panel/second.md");real = host.os.rename
        def rename(source, target):
            if "prepared-" in str(source): raise OSError("fault")
            return real(source, target)
        with patch.object(host.os, "rename", rename):
            self.start();self.settle()
        self.assertEqual("admitted", other["phase"], other.get("reason"))

    def test_a_restart_removes_unfinished_preparations(self):
        job = self.queue("restart", 1)
        left = self.broker.state / job["job_id"] / "prepared-0";left.mkdir();(left / "file").write_text("x")
        self.broker._drop_unfinished_preparations()
        self.assertFalse(left.exists())
        self.assertTrue((left.parent / "task.tar").exists())


if __name__ == "__main__":
    unittest.main()
