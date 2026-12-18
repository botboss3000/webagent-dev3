"""Check queue: a newer check supersedes the task's queued one, a stale check keeps its place, and wait reasons name the running job."""
from pathlib import Path
import tempfile
import threading
import time
import unittest

import test_admin_build as fixtures

host = fixtures.host


def check(job_id, task="task-a", status="queued", created=100.0, kind="check", user="u", **extra):
    return {"job_id": job_id, "operation": "check", "task_id": task, "user_id": user, "workspace": "w",
            "check_task": kind, "feature_profile": "default", "status": status, "created_at": created,
            "phase": "queued_check", "log": "", **extra}


class CheckQueueTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())

    def tearDown(self):
        self.broker.shutdown(); self.temp.cleanup()

    def add(self, *jobs):
        for job in jobs:
            self.broker.jobs[job["job_id"]] = job

    def test_a_new_check_supersedes_the_tasks_queued_check_and_takes_its_place(self):
        event = threading.Event()
        self.add(check("old-queued", created=100.0), check("running", status="running", created=90.0),
                 check("other-task", task="task-b", created=95.0), check("other-kind", kind="test", created=96.0))
        self.broker.check_runs["old-queued"] = ("call",)
        self.broker.job_cancellations["old-queued"] = event
        new = check("new-check", created=500.0)
        self.assertEqual(self.broker._take_check_place(new), ["old-queued"])
        old = self.broker.jobs["old-queued"]
        self.assertEqual((old["status"], old["phase"]), ("cancelled", "superseded"))
        self.assertIn("new-check", old["reason"])
        self.assertEqual(old["check_result"]["superseded_by"], "new-check")
        self.assertTrue(event.is_set())
        self.assertNotIn("old-queued", self.broker.check_runs)
        self.assertEqual(new["created_at"], 100.0)
        # Running checks, other tasks and other check kinds are never touched.
        for job_id in ("running", "other-task", "other-kind"):
            self.assertNotEqual(self.broker.jobs[job_id]["status"], "cancelled")

    def test_a_resubmitted_stale_check_keeps_its_original_place_once(self):
        self.add(check("stale", status="stale", created=50.0, finished_at=time.time() - 10))
        first = check("resubmit", created=time.time())
        self.assertEqual(self.broker._take_check_place(first), [])
        self.assertEqual(first["created_at"], 50.0)
        self.assertEqual(self.broker.jobs["stale"]["requeued_as"], "resubmit")
        later = check("later", created=time.time())
        self.broker._take_check_place(later)
        self.assertGreater(later["created_at"], 50.0)

    def test_the_wait_reason_names_the_running_jobs_operation(self):
        now = time.time()
        self.add(check("run-check", task="task-a", status="running", created=now - 30, started_at=now - 20))
        waiting = check("waiting", task="task-c", created=now)
        self.add(waiting)
        blocker = self.broker._queue_block(waiting)["blocker"]
        self.assertEqual(blocker["kind"], "running_job")
        self.assertEqual(blocker["detail"], "running check for task-a")
        self.broker.jobs["run-check"].update(operation="build_deploy", user_id="someone-else")
        blocker = self.broker._queue_block(waiting)["blocker"]
        self.assertEqual(blocker["detail"], "running release build for another task")


if __name__ == "__main__":
    unittest.main()
