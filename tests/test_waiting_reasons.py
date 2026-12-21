"""Waiting reasons (build-service/README.md "Waiting reasons"): a queued release that does not start carries
why, in plain words naming the holder, saved on its record and cleared at admission."""
import json
import os
import time
import unittest
from unittest.mock import patch

import test_admin_build as fixtures
from test_queue_merge import CRATES, Recorder

host = fixtures.host


class WaitingReasonTests(unittest.TestCase):
    def setUp(self):
        self.temp = fixtures.tempfile.TemporaryDirectory()
        self.state = fixtures.Path(self.temp.name) / "jobs"
        self.runner = fixtures.FakeRunner()
        self.base = fixtures.context(extra=CRATES)
        self.runner.blob = self.base
        for target in (patch.object(host.Broker, "_audit_config", lambda self: None),
                       patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": ""}),
                       patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": False})):
            target.start()
            self.addCleanup(target.stop)
        os.environ.pop("WEBAGENT_BUILD_CONFIG", None)
        self.broker = host.Broker(self.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.broker.pool = self.pool = Recorder()
        self.count = 0

    def tearDown(self):
        self.broker.shutdown()
        self.temp.cleanup()

    def queued(self, edits):
        job_id = fixtures.uuid.uuid4().hex[:8] + "-0000-4000-8000-" + fixtures.uuid.uuid4().hex[:12]
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "base.tar").write_bytes(self.base)
        (folder / "task.tar").write_bytes(fixtures.context(extra={**CRATES, **edits}))
        self.count += 1
        job = {"job_id": job_id, "request_key": "fixture-" + job_id, "status": "queued", "phase": "waiting",
               "operation": "build_deploy", "isolated": True, "created_at": self.count, "user_id": "fixture-user",
               "workspace": str(fixtures.uuid.uuid5(fixtures.uuid.NAMESPACE_URL, "s")), "access_fingerprint": "f" * 64,
               "lease_until": time.time() + 600, "images": {}, "log": "", "task_id": "task-%d" % self.count}
        self.broker.jobs[job_id] = job
        return job

    def start(self):
        with self.broker.lock:
            self.broker._start_next()
        return self.pool.calls

    def test_a_drain_is_named_on_the_job_and_cleared_at_admission(self):
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": "some-install"}))
        self.assertEqual([], self.start())
        self.assertIn("maintenance drain of the broker install of task some-install", job["waiting_reason"])
        self.assertIn(" since ", job["waiting_reason"])
        saved = json.loads((self.state / (job["job_id"] + ".json")).read_text())
        self.assertEqual(job["waiting_reason"], saved["waiting_reason"])
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.assertIs(job, self.start()[0][1][0])
        self.assertNotIn("waiting_reason", job)

    def test_a_scope_wait_names_the_running_holder(self):
        first = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        second = self.queued({"v3/crates/c/src/lib.rs": "c1"})
        self.start()
        first["status"] = "running"
        self.start()
        self.assertEqual(("queued", "waiting"), (second["status"], second["phase"]))
        self.assertIn(first["job_id"][:8], second["waiting_reason"])
        self.assertIn("task-1", second["waiting_reason"])


    def test_the_next_start_records_the_gap_since_the_slot_freed(self):
        # 12-21: release 7d5dfce4 started 79 s after e3e27546 freed the slot and nothing said why.
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.broker._slot_freed = {"at": time.time() - 79, "job": "e3e27546-0000-4000-8000-000000000000",
                                   "closeout_seconds": 1.2, "steps": {"finish_to_free": 2.0}}
        self.assertIs(job, self.start()[0][1][0])
        gap = job["start_gap"]
        self.assertGreaterEqual(gap["seconds"], 79)
        self.assertEqual("e3e27546-0000-4000-8000-000000000000", gap["after_job"])
        self.assertEqual(1.2, gap["closeout_seconds"])
        for step in ("finish_to_free", "housekeeping", "watchers", "lock_wait", "merge_and_precheck", "other"):
            self.assertIn(step, gap["steps"])
        self.assertAlmostEqual(gap["seconds"], sum(gap["steps"].values()), delta=0.01)
        self.assertNotIn("_slot_freed", self.broker.__dict__)

if __name__ == "__main__":
    unittest.main()
