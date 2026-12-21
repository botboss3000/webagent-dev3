"""12-21 group J: a progress save takes the broker lock only for its snapshot and writes after releasing it; a later
snapshot always wins the job file, and a state save never waits on a progress save's disk sync."""
import json
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import uuid

import test_admin_build as fixtures

host = fixtures.host


class ProgressSaveTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.job = {"job_id": str(uuid.uuid4()), "status": "running", "phase": "building_api", "created_at": time.time(),
                    "lease_until": time.time() + 300}
        self.broker.jobs[self.job["job_id"]] = self.job
    def tearDown(self):self.temp.cleanup()
    def on_disk(self):
        return json.loads((self.broker.state / (self.job["job_id"] + ".json")).read_text())

    def test_progress_saves_are_coalesced_and_sync_without_the_broker_lock(self):
        held = []
        real = host.os.fsync
        def fsync(fd):
            held.append(self.broker.lock.holder_ident)
            return real(fd)
        with patch.object(host.os, "fsync", side_effect=fsync):
            for n in range(10):
                self.job["resources"] = {"n": n}
                self.broker._resource_progress(self.job)
        self.assertEqual(held, [None])  # one save; its sync with no broker lock held
        self.assertEqual(self.on_disk()["resources"], {"n": 0})
        self.broker._phase(self.job, "building_loop")  # the next save of any kind carries the skipped progress
        self.assertEqual((self.on_disk()["resources"], self.on_disk()["phase"]), ({"n": 9}, "building_loop"))

    def test_a_job_changed_by_another_thread_during_many_progress_saves_is_always_written_whole(self):
        """Review item 2: keys added and removed mid-save never raise and never leave a half-old, half-new file."""
        stop = threading.Event(); errors = []
        def change():
            n = 0
            while not stop.is_set():
                n += 1
                with self.broker.lock:  # state changes hold the broker lock, as releases do
                    self.job["a"] = n; self.job["extra_%d" % (n % 50)] = n; self.job.pop("extra_%d" % ((n + 25) % 50), None)
                    self.job["b"] = n
        def progress():
            try:
                for _ in range(200):
                    self.broker._resource_progress(self.job)
                    snapshot = self.on_disk()
                    self.assertEqual(snapshot.get("a"), snapshot.get("b"))
            except Exception as error:  # noqa: BLE001 - reported below
                errors.append(error)
        changer = threading.Thread(target=change); changer.start()
        with patch.object(host.Broker, "PROGRESS_SAVE_SECONDS", 0):
            progress()
        stop.set(); changer.join(5)
        self.assertEqual(errors, [])

    def test_a_state_save_does_not_wait_for_a_slow_progress_write_and_is_never_overwritten_by_it(self):
        """Review items 2-3: the transition holds the broker lock only for its own save; a kill at any moment leaves a
        complete file, and once the transition replied the file shows it."""
        self.broker._save(self.job)
        real = host.os.fsync
        writing, release = threading.Event(), threading.Event()
        def fsync(fd):
            if threading.current_thread().name == "progress" and not release.is_set():
                writing.set(); release.wait(5)  # the progress snapshot ("running") is mid-write
            return real(fd)
        with patch.object(host.os, "fsync", side_effect=fsync):
            progress = threading.Thread(target=self.broker._resource_progress, args=(self.job,), name="progress")
            progress.start(); self.assertTrue(writing.wait(5))
            started = time.monotonic()
            with self.broker.lock:
                self.job["status"] = "completed"; self.broker._save(self.job)
            self.assertLess(time.monotonic() - started, 2)  # did not wait for the progress write
            self.assertEqual(self.on_disk()["status"], "completed")
            release.set(); progress.join(5)
        self.assertEqual(self.on_disk()["status"], "completed")  # the older snapshot lost the rename
        self.assertEqual(sorted(p.name for p in self.broker.state.glob(self.job["job_id"] + ".tmp-*")), [])

    def test_bookkeeping_for_a_job_is_dropped_once_it_is_final(self):
        self.broker._resource_progress(self.job)
        self.assertIn(self.job["job_id"], self.broker._progress_saved)
        self.job["status"] = "completed"; self.broker._save(self.job)
        self.assertNotIn(self.job["job_id"], self.broker._progress_saved)
        self.broker._resource_progress(self.job)  # a final job saves no progress
        self.assertNotIn(self.job["job_id"], self.broker._progress_saved)


if __name__ == "__main__":
    unittest.main()
