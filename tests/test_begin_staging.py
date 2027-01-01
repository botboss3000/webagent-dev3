"""#563/#561: begin unpacks its draft before the broker lock, the release plan reads each archive once, and reopen
never marks a task open whose draft is gone."""
from pathlib import Path
import threading
import unittest
from unittest.mock import patch

import test_admin_build as fixtures
import test_build_service as service

host = fixtures.host
release = host.release


class BeginStagingTests(unittest.TestCase):
    setUp = service.AutomaticBrokerIdentityTests.setUp
    tearDown = service.AutomaticBrokerIdentityTests.tearDown
    call = service.AutomaticBrokerIdentityTests.call

    def begin(self, name):
        return self.call("v3_build_work", {"action": "begin", "task_id": name, "summary": "Fixture", "mode": "isolated"})

    def unpacking(self, during=lambda: None):
        """Record whether each unpack ran under the broker lock; `during` runs before the first one."""
        held, original = [], release.extract

        def extract(*args, **kwargs):
            held.append(self.broker.lock.held_here())
            if len(held) == 1:
                during()
            return original(*args, **kwargs)
        return held, patch.object(release, "extract", side_effect=extract)

    def staging(self):
        return list((self.broker.work_dir / "trees-staging").iterdir())

    def test_a_new_draft_is_unpacked_without_the_broker_lock(self):
        held, spy = self.unpacking()
        with spy:
            begun = self.begin("stage-direct")
        self.assertEqual(held, [False])
        tree = Path(begun["workspace_path"]).parent
        self.assertEqual(begun["workspace_inputs_sha256"], host.context_digest((tree / "baseline.tar").read_bytes())[0])
        self.assertEqual(begun["workspace_inputs_sha256"], host.context_digest(release.snapshot(tree, host.TASK_CONTEXT, host.context_digest))[0])
        self.assertEqual(self.staging(), [])
        # A repeated begin answers from the task and unpacks nothing.
        with spy:
            self.assertEqual(self.begin("stage-direct")["workspace_path"], begun["workspace_path"])
        self.assertEqual(held, [False])

    def test_a_source_that_moved_meanwhile_is_unpacked_again_from_the_new_source(self):
        moved = fixtures.context("two", extra={"v3/README.md": "moved\n"})
        held, spy = self.unpacking(lambda: setattr(self.broker.runner, "blob", moved))
        with spy, patch.object(self.broker, "_current_release_blob", side_effect=lambda: self.broker.runner.blob):
            begun = self.begin("stage-moved")
        self.assertEqual(held, [False, True])
        self.assertEqual((Path(begun["workspace_path"]) / "README.md").read_text(), "moved\n")
        self.assertEqual(self.staging(), [])

    def test_two_begins_at_once_each_get_their_own_draft(self):
        both, results = threading.Barrier(2, timeout=20), {}
        original = release.extract

        def extract(*args, **kwargs):
            both.wait()  # reached by both only when neither holds the broker lock
            return original(*args, **kwargs)
        with patch.object(release, "extract", side_effect=extract):
            threads = [threading.Thread(target=lambda n=n: results.update({n: self.begin(n)})) for n in ("stage-one", "stage-two")]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join(30)
        self.assertEqual(set(results), {"stage-one", "stage-two"})
        self.assertEqual(len({r["workspace_path"] for r in results.values()}), 2)
        for result in results.values():
            self.assertTrue((Path(result["workspace_path"]) / "README.md").is_file())
        self.assertEqual(self.staging(), [])

    def test_a_refused_begin_and_a_failed_staging_leave_nothing_behind(self):
        with self.assertRaisesRegex(ValueError, "requires summary"):
            self.call("v3_build_work", {"action": "begin", "task_id": "stage-refused", "summary": "", "mode": "isolated"})
        self.assertEqual(self.staging(), [])
        real, calls = self.broker._begin_unpack, []

        def unpack(folder, blob):
            calls.append(folder)
            if len(calls) == 1:
                folder.mkdir()
                raise OSError("disk")
            return real(folder, blob)
        with patch.object(self.broker, "_begin_unpack", side_effect=unpack):
            self.assertTrue(Path(self.begin("stage-fallback")["workspace_path"]).is_dir())
        self.assertEqual(len(calls), 2)
        self.assertEqual(self.staging(), [])

    def test_reopen_without_its_draft_is_refused_before_the_task_is_marked_open(self):
        import shutil
        begun = self.begin("reopen-gone")
        item = next(i for i in self.broker.work.values() if i["task_id"] == "reopen-gone")
        value = self.broker.scheduler.store.get(item["key"])
        item.update(status="closed", job_id="gone-job")
        shutil.rmtree(Path(begun["workspace_path"]).parent)
        with patch.object(type(self.broker.scheduler), "failed_release", return_value=True), \
                self.assertRaisesRegex(ValueError, "Cannot reopen: this task's draft is missing.*Begin a new task"):
            self.call("build_work", {"action": "reopen", "task_id": "reopen-gone", "expected_revision": value["revision"],
                                     "expected_epoch": value["epoch"], "request_id": "reopen-gone-1"})
        self.assertEqual((item["status"], item["job_id"]), ("closed", "gone-job"))


class PlanReadsTests(unittest.TestCase):
    setUp = service.AutomaticBrokerIdentityTests.setUp
    tearDown = service.AutomaticBrokerIdentityTests.tearDown

    def test_the_release_plan_reads_its_archives_a_fixed_number_of_times(self):
        """#563: every changed file hashed the 40 MB archives again, up to six times each."""
        base = fixtures.context()

        def reads(count):
            files = {"v3/src/extra_%d.rs" % n: "fn a() {}\n" for n in range(count)}
            candidate = fixtures.context(extra=files)
            with patch.object(release, "entries", wraps=release.entries) as entries:
                plan = self.broker._release_plan(sorted(files), sorted(files), candidate, base, {"user_id": "u"})
            self.assertEqual(plan["operation"], "build_deploy")
            return entries.call_count
        self.assertEqual(reads(1), reads(20))


class LaneTests(unittest.TestCase):
    def test_broker_only_files_publish_without_an_app_build_but_production_and_app_start_do_not(self):
        review, allowed = host.Broker.host_source_scope(None)
        for name in ("audit.py", "workspace_executor.py", "ui-test.Dockerfile"):
            self.assertIn(name, review)
            self.assertIn("v3/build-service/" + name, allowed)
        for name in ("production.py", "deploy.py"):
            self.assertNotIn("v3/build-service/" + name, allowed)


if __name__ == "__main__":
    unittest.main()
