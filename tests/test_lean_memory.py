"""Finished jobs keep their bulk on disk, not in memory (build-service/README.md "Finished jobs in memory", #568)."""
import copy
import json
import time
import unittest

import test_queue_merge as qm

host = qm.host
store = host.scheduler_module.ownership
BULK = {"log": "a long log", "linked_stable": {"compiled_inputs": {"v3/a.rs": "1"}}, "ui_test_evidence": {"tests": [1, 2]}}


class LeanMemoryTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued

    def finished(self, status="completed", age=7200, **extra):
        job = self.queued({"v3/crates/a/src/lib.rs": "a"}, **{**copy.deepcopy(BULK), **extra})
        job.update(status=status, finished_at=time.time() - age)
        self.broker._save(job)
        return job["job_id"]

    def receipt(self, job_id):
        return json.loads((self.state / (job_id + ".json")).read_text())

    def tick(self):
        self.broker.lean_memory_tick()

    def in_memory(self, job_id):
        return {name for name in store.BULK if dict.__contains__(self.broker.jobs[job_id], name)}

    def test_an_old_finished_job_leaves_memory_and_reads_the_same(self):
        job_id = self.finished()
        before = self.receipt(job_id)
        self.tick()
        job = self.broker.jobs[job_id]
        self.assertEqual(set(), self.in_memory(job_id))
        self.assertEqual("a long log", job["log"])
        self.assertEqual({"tests": [1, 2]}, job.get("ui_test_evidence"))
        self.assertIn("linked_stable", job)
        self.assertIsNone(job.get("compiler_runtime"))
        self.assertEqual(before, {**job})
        self.assertEqual(before, dict(job))
        self.assertEqual(before, json.loads(host.canonical(job)))
        self.assertEqual(before, copy.deepcopy(job))
        self.assertEqual(before, job.copy())
        self.assertTrue(job == before)
        self.assertEqual(len(before), len(job))
        self.assertEqual(set(), self.in_memory(job_id))                       # reading keeps nothing

    def test_a_save_never_loses_what_is_only_on_disk(self):
        job_id = self.finished()
        self.tick()
        job = self.broker.jobs[job_id]
        job["reason"] = "changed later"
        self.broker._save(job)
        after = self.receipt(job_id)
        self.assertEqual("changed later", after["reason"])
        self.assertEqual(BULK, {name: after[name] for name in BULK})
        self.tick()
        self.assertEqual(set(), self.in_memory(job_id))
        self.assertEqual("a long log", self.broker.jobs[job_id]["log"])

    def test_a_save_with_an_unreadable_receipt_fails_and_writes_nothing(self):
        job_id = self.finished()
        self.tick()
        path = self.state / (job_id + ".json")
        path.write_text("{broken")
        store.forget()
        with self.assertRaises(ValueError):
            self.broker._save(self.broker.jobs[job_id])
        self.assertEqual("{broken", path.read_text())

    def test_changing_a_bulk_field_brings_the_record_back_whole(self):
        for change in (lambda j: j.update(log="new"), lambda j: j.__setitem__("log", "new")):
            job_id = self.finished()
            self.tick()
            job = self.broker.jobs[job_id]
            change(job)
            self.assertEqual("new", job["log"])
            self.assertEqual({"tests": [1, 2]}, dict.get(job, "ui_test_evidence"))
        job_id = self.finished()
        self.tick()
        job = self.broker.jobs[job_id]
        self.assertEqual("a long log", job.pop("log"))
        self.assertNotIn("log", job)
        job.setdefault("ui_test_evidence", {})["tests"].append(3)
        self.assertEqual([1, 2, 3], job["ui_test_evidence"]["tests"])

    def test_active_paused_unresolved_and_recent_jobs_stay_whole(self):
        kept = [self.finished(status=status) for status in ("queued", "running", "uncertain", "interrupted", "needs_decision")]
        kept.append(self.finished(age=60))
        active = self.finished()
        self.broker.active_jobs.add(active)
        self.tick()
        for job_id in [*kept, active]:
            self.assertEqual(set(BULK), self.in_memory(job_id))

    def test_a_record_someone_still_holds_or_that_differs_from_its_receipt_stays(self):
        held = self.broker.jobs[self.finished()]
        self.tick()
        self.assertIs(held, self.broker.jobs[held["job_id"]])
        differs = self.finished()
        self.broker.jobs[differs]["log"] = "not saved yet"
        self.tick()
        self.assertEqual("not saved yet", dict.get(self.broker.jobs[differs], "log"))

    def test_a_restart_loads_finished_jobs_without_their_bulk(self):
        old, recent = self.finished(), self.finished(age=60)
        self.broker.shutdown()                                               # one broker at a time holds the state
        other = host.Broker(self.state, self.runner)
        try:
            self.assertEqual(set(), {n for n in store.BULK if dict.__contains__(other.jobs[old], n)})
            self.assertEqual("a long log", other.jobs[old]["log"])
            self.assertEqual("a long log", dict.get(other.jobs[recent], "log"))
        finally:
            other.shutdown()

    def test_rows_and_scans_read_no_file(self):
        job_id = self.finished()
        self.tick()
        store.forget()
        (self.state / (job_id + ".json")).unlink()
        job = self.broker.jobs[job_id]
        self.assertEqual("completed", store.light(job)["status"])
        self.assertNotIn("log", store.light(job))
        self.assertEqual([job_id], [j["job_id"] for j in self.broker.jobs.values() if j.get("status") == "completed"])


if __name__ == "__main__":
    unittest.main()
