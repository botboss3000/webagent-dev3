"""Broker fixes of 12-22 (issue triage brief 10): whole-draft search bound, early stop of stale checks (#374),
fmt_write (#180) and a queued check that answered an error (check 0eae7c8b)."""
from pathlib import Path
import sqlite3
import unittest

from test_admin_build import host
import test_scheduler_broker


class BrokerFixTenTests(unittest.TestCase):
    tearDown = test_scheduler_broker.SchedulerBrokerTests.tearDown
    call = test_scheduler_broker.SchedulerBrokerTests.call
    begin = test_scheduler_broker.SchedulerBrokerTests.begin
    write = test_scheduler_broker.SchedulerBrokerTests.write

    def setUp(self):
        test_scheduler_broker.SchedulerBrokerTests.setUp(self)

    def digest(self, label):
        return self.call("file_read", {"task_id": label, "path": "README.md"})["workspace_inputs_sha256"]

    def running(self, item, job_id, inputs, operation="check"):
        job = {"job_id": job_id, "task_id": item["task_id"], "operation": operation, "status": "running", "inputs_sha256": inputs,
               "ownership_id": item["key"],
               "ownership_epoch": (self.broker.scheduler.store.get(item["key"]) or {}).get("epoch", 0), "user_id": self.trusted["user_id"], "workspace": item.get("workspace"),
               "created_at": host.time.time(), "log": "", "lease_until": host.time.time() + 600}
        self.broker.jobs[job_id] = job
        return job

    def test_the_search_bound_is_far_above_the_tree_and_named_when_hit(self):
        self.assertGreaterEqual(host.TASK_SEARCH_FILE_BOUND, 10000)
        self.begin("search-bound-task")
        old = host.TASK_SEARCH_FILE_BOUND
        host.TASK_SEARCH_FILE_BOUND = 0
        try:
            with self.assertRaisesRegex(ValueError, "exceeds the 0-file bound; narrow path or file_glob"):
                self.call("file_search", {"task_id": "search-bound-task", "query": "anything"})
        finally:
            host.TASK_SEARCH_FILE_BOUND = old

    def test_an_edit_stops_the_running_check_it_makes_stale_and_names_itself(self):
        item = self.begin("early-stop-task")
        self.write(item, "README.md", "one\n")
        one = self.digest("early-stop-task")
        self.write(item, "README.md", "two\n")
        two = self.digest("early-stop-task")
        stale = self.running(item, "e0000000-0000-4000-8000-000000000001", two)
        same = self.running(item, "e0000000-0000-4000-8000-000000000002", one)
        build = self.running(item, "e0000000-0000-4000-8000-000000000003", two, operation="build_deploy")
        # Back to "one": the check on "one" now checks exactly the draft, so it runs on.
        result = self.write(item, "README.md", "one\n")
        self.assertEqual(result["stopped_checks"], [stale["job_id"]])
        self.assertTrue(self.broker.job_cancellations[stale["job_id"]].is_set())
        self.assertEqual(stale["stale_edit"]["paths"], ["README.md"])
        self.assertNotIn("stale_edit", same)
        self.assertNotIn(same["job_id"], self.broker.job_cancellations)
        self.assertNotIn("stale_edit", build)
        self.assertNotIn(build["job_id"], self.broker.job_cancellations)
        self.assertEqual(self.digest("early-stop-task"), one)

    def test_a_stopped_check_ends_stale_naming_the_edit(self):
        item = self.begin("stopped-reason-task")
        digest = self.digest("stopped-reason-task")
        root = Path(item["workspace_path"]).parent
        blob = host.release.snapshot(root, host.TASK_CONTEXT, host.context_digest)
        self.write(item, "README.md", "edited while the check ran\n")
        job = self.running(item, "e0000000-0000-4000-8000-000000000004", digest)
        job.update(status="queued", stale_edit={"request_id": "edit-req-01", "paths": ["README.md"]})
        self.broker._execute_check(job, item, root, blob, digest, "check", 60, host.threading.Event())
        self.assertEqual(job["status"], "stale")
        self.assertTrue(job["reason"].startswith("Stopped early by edit edit-req-01 (README.md). Task changed during check: README.md"))

    def test_a_passed_check_with_a_leftover_phase_row_is_cleared(self):
        # Night R, 12-23: a completed check whose container removal failed left a recovery_required row (issue 325).
        item = self.begin("passed-row-task")
        self.write(item, "README.md", "claimed\n")
        digest = self.digest("passed-row-task")
        root = Path(item["workspace_path"]).parent
        blob = host.release.snapshot(root, host.TASK_CONTEXT, host.context_digest)
        job = self.running(item, "e0000000-0000-4000-8000-000000000005", digest)
        job.update(status="queued")
        resources, removed, name = self.broker.resources, [], "check-pass-row"
        self.broker.runner.cleanup_phase = removed.append

        def cargo(*args, **kwargs):
            with resources.condition:
                resources.rows[name] = {"job_id": job["job_id"], "task_id": item["task_id"], "phase": "compile_test",
                                        "kind": "engine", "component": "engine", "estimate": 1, "state": "recovery_required",
                                        "reason": "Container cleanup needs explicit reconciliation", "revision": 0,
                                        "container_id": None, "paused_at": None}
            return "ok\n"
        self.broker.runner.cargo_task = cargo
        self.broker._execute_check(job, item, root, blob, digest, "check", 60, host.threading.Event())
        self.assertEqual("completed", job["status"])
        self.assertEqual(host.code_digest(blob), job["code_sha256"])  # #1018: what finish compares after a docs edit
        self.assertEqual(([name], "failed"), (removed, resources.rows[name]["state"]))
        self.assertTrue(resources.can_admit(1))

    def test_fmt_write_writes_only_the_tasks_changed_rust_files(self):
        item = self.begin("fmt-write-task")
        self.write(item, "src/a.rs", "fn a(){}\n")
        root = Path(item["workspace_path"]).parent
        with self.assertRaisesRegex(ValueError, "fmt_write applies only to check=fmt"):
            self.call("build_work", {"action": "check", "task_id": "fmt-write-task", "check": "check", "fmt_write": True,
                                     "expected_inputs_sha256": self.digest("fmt-write-task")})
        job = {"lint_paths": ["src/a.rs"], "fmt_written": {"src/a.rs": "fn a() {}\n"}}
        self.broker._write_formatted(job, root, None)
        self.assertEqual((root / "v3/src/a.rs").read_text(), "fn a() {}\n")
        self.assertEqual(job["fmt_applied"], ["src/a.rs"])
        for path in ("README.md", "../escape.rs"):
            with self.assertRaisesRegex(ValueError, "outside this task's changed Rust files"):
                self.broker._write_formatted({"lint_paths": ["src/a.rs"], "fmt_written": {path: "x"}}, root, None)
        self.assertNotEqual((root / "v3/README.md").read_text(), "x")

    def test_a_queued_check_answers_queued_when_starting_the_next_job_fails(self):
        item = self.begin("queue-error-task")
        self.write(item, "README.md", "checked\n")
        def failing():
            raise sqlite3.OperationalError("unable to open database file")
        self.broker._start_next = failing
        request = {"action": "check", "task_id": "queue-error-task", "check": "check", "request_id": "queue-error-req-01",
                   "expected_inputs_sha256": self.digest("queue-error-task")}
        first = self.call("build_work", dict(request))
        self.assertEqual(first["status"], "queued")
        again = self.call("build_work", dict(request))
        self.assertEqual(again["job_id"], first["job_id"])
        self.assertEqual([j["job_id"] for j in self.broker.jobs.values() if j.get("task_id") == "queue-error-task"], [first["job_id"]])


if __name__ == "__main__":
    unittest.main()
