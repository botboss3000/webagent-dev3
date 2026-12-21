"""Merge wait (build-service/README.md "Merge wait", scheduler.merge_wait_seconds, default 0 = off; planner-approved
12-21): a merge-eligible release about to start alone waits briefly only for another task's running check that
declared release-when-passed, when that release would build with it. Its own fixed deadline, a size guard, "go
without me", and the outcome recorded on both releases."""
import json
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
scheduler = qm.scheduler
SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def wait_on(seconds=300):
    return patch.dict(host.CONFIG["scheduler"], {"merge_wait_seconds": seconds})


class MergeWaitTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of

    def setUp(self):
        qm.QueueMergeTests.setUp(self)
        self.posted = []
        board = self.broker.scheduler.board
        board.call = lambda note: self.posted.append(note)
        self.board_notes = []
        board.notes = lambda task, limit=10, archived=False: {"notes": [n for n in self.board_notes if n["to_task"] == task]}
        # The estimate: class "c" with 10 jobs, about 120 s (p50) left on the declared check.
        # The release-when-passed watcher thread stays off: these tests drive _start_next themselves.
        for target in (patch.object(host.Broker, "_then_release_ensure_watch", lambda self: None),
                       patch.object(host, "job_progress", lambda job, baselines, now: {"class": "c", "remaining_seconds": [120, 200]}),
                       patch.object(host.Broker, "_merge_wait_baselines", lambda self: {"c": {"jobs": 10}}),
                       wait_on()):
            target.start()
            self.addCleanup(target.stop)

    def head(self, check_seconds=600):
        """Release A, merge-eligible, whose own passed check took check_seconds."""
        check_id = str(uuid.uuid4())
        self.broker.jobs[check_id] = {"job_id": check_id, "operation": "check", "status": "completed", "created_at": 0,
                                      "started_at": time.time() - 2000, "finished_at": time.time() - 2000 + check_seconds}
        return self.queued({"v3/crates/a/src/lib.rs": "pub fn a() { 1; }\n"}, session="session-a",
                           check_evidence={"status": "passed", "job_id": check_id})

    def declared(self, paths=("v3/crates/c/src/lib.rs",), started=100, task="task-declared"):
        """Task B with a running check that declared release-when-passed."""
        check_id = str(uuid.uuid4())
        self.broker.jobs[check_id] = {"job_id": check_id, "operation": "check", "status": "running", "check_task": "test", "created_at": 0,
                                      "task_id": task, "started_at": time.time() - started, "changed_paths": list(paths), "lease_until": time.time() + 600,
                                      "then_release": {"session_name": "Session B"}}
        item = {"key": "k-" + task, "task_id": task, "status": "open", "then_release": {"check": check_id, "at": time.time()}}
        dict.__setitem__(self.broker.work, item["key"], item)
        return item, check_id

    def test_a_lone_release_waits_for_a_declared_check(self):
        a = self.head()
        item, check = self.declared()
        self.assertEqual([], self.start())
        self.assertEqual(("queued", item["task_id"], check), (a["status"], a["merge_wait"]["with"]["task"], a["merge_wait"]["with"]["check"]))
        self.assertIn("waits up to 3m for task-declared (session \"Session B\")", a["waiting_reason"])
        self.assertLessEqual(a["merge_wait"]["until"] - a["merge_wait"]["started_at"], 180.5)  # 1.5 x 120 s, within 300
        self.assertEqual({a["task_id"], item["task_id"]}, {n["to_task"] for n in self.posted})

    def starts_alone(self, a):
        calls = self.start()
        self.assertIs(a, calls[0][1][0])
        self.assertNotIn("merge_wait", a)

    def test_no_wait_when_off(self):
        a = self.head()
        self.declared()
        with wait_on(0):
            self.starts_alone(a)

    def test_no_wait_when_nobody_declared(self):
        self.starts_alone(self.head())

    def test_no_wait_when_the_estimate_is_over_the_limit(self):
        a = self.head()
        self.declared()
        with patch.object(host, "job_progress", lambda j, b, n: {"class": "c", "remaining_seconds": [400, 500]}):
            self.starts_alone(a)

    def test_no_wait_without_an_estimate(self):
        a = self.head()
        self.declared()
        with patch.object(host.Broker, "_merge_wait_baselines", lambda self: {"c": {"jobs": 4}}):
            self.starts_alone(a)

    def test_a_small_release_never_waits_on_a_big_one(self):
        # A's own check took 100 s; B's (400 s so far + 120 s left) exceeds it by more than 300 s.
        a = self.head(check_seconds=100)
        self.declared(started=400)
        self.starts_alone(a)

    def test_no_wait_when_the_declared_release_would_not_join(self):
        a = self.head()
        self.declared(paths=("v3/crates/a/src/lib.rs",))
        self.starts_alone(a)

    def test_never_while_a_release_runs(self):
        a = self.head()
        self.declared()
        running = self.queued({"v3/crates/d/src/lib.rs": "pub fn d() { 1; }\n"}, session="session-r", status="running")
        self.broker.active_jobs.add(running["job_id"])
        self.start()
        self.assertNotIn("merge_wait", a)

    def test_the_deadline_starts_it_alone_with_the_reason(self):
        a = self.head()
        item, _ = self.declared()
        self.start()
        a["merge_wait"]["until"] = time.time() - 1
        calls = self.start()
        self.assertIs(a, calls[0][1][0])
        self.assertTrue(a["merge_wait"]["outcome"].startswith("went alone: the wait ran out"))
        self.assertIn("not merged: waited", a["merge_note"])
        self.assertIn("seconds", a["merge_wait"])

    def test_the_declared_intent_ending_starts_it_alone(self):
        a = self.head()
        item, check = self.declared()
        self.start()
        item.pop("then_release")
        self.broker.jobs[check]["then_release_outcome"] = "not released: the check ended failed"
        calls = self.start()
        self.assertIs(a, calls[0][1][0])
        self.assertIn("its release-when-passed ended (not released: the check ended failed)", a["merge_wait"]["outcome"])

    def test_go_without_me_starts_it_now(self):
        a = self.head()
        item, _ = self.declared()
        self.start()
        self.board_notes.append({"to_task": item["task_id"], "author": "app/admin", "text": "Go without me.", "at": time.time() + 1})
        a["merge_wait"]["notes_read_at"] = 0
        calls = self.start()
        self.assertIs(a, calls[0][1][0])
        self.assertIn("go without me", a["merge_wait"]["outcome"])

    def test_the_declared_release_arriving_merges_both(self):
        a = self.head()
        item, _ = self.declared()
        self.start()
        b = self.queued({"v3/crates/c/src/lib.rs": "pub fn c() { 1; }\n"}, session="session-b", task_id=item["task_id"])
        calls = self.start()
        group = calls[0][1][0]
        self.assertEqual([a["job_id"], b["job_id"]], group["merge_members"])
        self.assertEqual("merged", a["merge_wait"]["outcome"])
        self.assertEqual(("merged", "waited for", a["job_id"]), (b["merge_wait"]["outcome"], b["merge_wait"]["role"], b["merge_wait"]["with"]["job"]))

    def test_one_wait_per_release(self):
        a = self.head()
        self.declared()
        self.start()
        a["merge_wait"]["until"] = time.time() - 1
        self.start()  # went alone
        a.update(status="queued", phase="waiting")  # back in the queue for any reason
        self.declared(task="task-declared-2")
        self.assertIs(a, self.start()[0][1][0])

    def test_setting_default_off_validated_and_live(self):
        defaults = json.loads((SERVICE / "scheduler-defaults.json").read_text())
        self.assertEqual(0, defaults["merge_wait_seconds"])
        self.assertIn("merge_wait_seconds", host._config_module.LIVE_KEYS)
        for bad in (-1, 901, "300", True):
            config = host._config_module.defaults()
            config["scheduler"] = {**config["scheduler"], "merge_wait_seconds": bad}
            with self.assertRaisesRegex(ValueError, "merge_wait_seconds"):
                host._config_module.validate(config)


if __name__ == "__main__":
    unittest.main()
