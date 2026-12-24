"""#563 (12-24): a merged build was worked out under the broker lock (19.1 s for 2 releases). It is prepared before the
lock now; under it the members are chosen as always, and only a group built from exactly those is taken."""
import os
import threading
import time
import unittest
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
A, B, C = ("v3/crates/%s/src/lib.rs" % name for name in "abc")


class PreparedMergeTests(unittest.TestCase):
    setUp0, queued = qm.QueueMergeTests.setUp, qm.QueueMergeTests.queued
    group_of = qm.QueueMergeTests.group_of

    def setUp(self):
        self.setUp0()
        self.broker.prepare_starts = True
        self.worked = []  # whether each merged candidate, archive and unpacking ran under the lock
        for owner, name in ((host.Broker, "_merge_candidate"), (host.release, "extract"), (host.release, "candidate")):
            real = getattr(owner, name)
            def record(*args, real=real, name=name, **kwargs):
                self.worked.append((name, self.broker.lock.held_here()))
                return real(*args, **kwargs)
            each = patch.object(owner, name, record);each.start();self.addCleanup(each.stop)

    def tearDown(self):
        self.settle()
        qm.QueueMergeTests.tearDown(self)

    def settle(self):
        for thread in threading.enumerate():
            if thread.name == "start-prepare": thread.join(20)

    def start(self, passes=1):
        for _ in range(passes):
            with self.broker.lock: self.broker._start_next()
            self.settle()
        return self.pool.calls

    def under_lock(self):
        return sorted({name for name, held in self.worked if held})

    def when_prepared(self, change):
        """Run change once, after the next preparation's work and before the pass that uses it."""
        real, done = host.Broker._prepare_group, []
        def prepare(broker, *args):
            memo = real(broker, *args)
            if not done:
                done.append(1);change()
            return memo
        each = patch.object(host.Broker, "_prepare_group", prepare);each.start();self.addCleanup(each.stop)

    def source(self, group, path):
        folder = self.state / group["job_id"]
        blob = (folder / "candidate.tar").read_bytes()
        self.assertEqual(host.context_digest(blob)[0], host.context_digest(host.release.snapshot(folder / "release", host.CONTEXT, host.context_digest))[0])
        return host.release.entries(blob, host.context_digest)[path][1].decode()

    def pair(self):
        return self.queued({A: "pub fn a() { 1; }\n"}, session="one"), self.queued({B: "pub fn b() { 1; }\n"}, session="two")

    def left(self):
        return [p.name for folder in self.state.iterdir() if folder.is_dir() for p in folder.glob("prepared-*")]

    def test_a_merged_build_is_worked_out_before_the_lock_and_is_the_same(self):
        a, b = self.pair()
        self.assertEqual(1, len(self.start()))
        self.assertEqual([], self.under_lock())
        group = self.group_of(a)
        self.assertEqual([a["job_id"], b["job_id"]], group["merge_members"])
        # The direct path, from the same releases.
        self.broker.prepare_starts = False
        for job in (a, b, group): job.update(status="cancelled")
        self.broker.active_jobs.clear()
        c, d = self.pair();self.start()
        again = self.group_of(c)
        for key in ("inputs_sha256", "base_inputs_sha256", "changed_paths"): self.assertEqual(group[key], again[key])
        for name in ("base.tar", "task.tar", "candidate.tar", "admitted_base.tar"):
            self.assertEqual((self.state / group["job_id"] / name).read_bytes(), (self.state / again["job_id"] / name).read_bytes(), name)
        self.assertEqual([], self.left())

    def test_two_members_changing_different_lines_of_one_file_keep_both_changes(self):
        lines = ["pub fn l%d() {}\n" % n for n in range(12)]
        self.base = qm.fixtures.context(extra={**qm.CRATES, A: "".join(lines)});self.runner.blob = self.base
        one, two = list(lines), list(lines);one[0], two[11] = "pub fn first() {}\n", "pub fn last() {}\n"
        a = self.queued({A: "".join(one)}, session="one");self.queued({A: "".join(two)}, session="two")
        self.start()
        self.assertEqual([], self.under_lock())
        text = self.source(self.group_of(a), A)
        self.assertIn("first()", text);self.assertIn("last()", text)

    def test_a_member_cancelled_meanwhile_is_not_built(self):
        a, b = self.pair();c = self.queued({C: "pub fn c() { 1; }\n"}, session="three")
        self.when_prepared(lambda: b.update(status="cancelled"))
        self.start()
        self.assertEqual([], self.pool.calls)
        self.assertEqual("is being prepared to start", a["waiting_reason"])
        self.start()
        group = self.group_of(a)
        self.assertEqual([a["job_id"], c["job_id"]], group["merge_members"])
        self.assertNotIn("1", self.source(group, B))
        self.assertEqual([], self.under_lock())

    def test_a_member_whose_files_change_meanwhile_is_built_from_the_new_ones(self):
        a, b = self.pair()
        def change():
            path = self.state / b["job_id"] / "task.tar"
            path.write_bytes(qm.fixtures.context(extra={**qm.CRATES, B: "pub fn b() { 2; }\n"}))
        self.when_prepared(change)
        self.start(2)
        self.assertEqual([], self.under_lock())
        self.assertIn("2", self.source(self.group_of(a), B))
        self.assertEqual(1, len(self.pool.calls))

    def test_live_source_that_moves_meanwhile_is_built_onto(self):
        a, b = self.pair()
        def change():
            self.runner.blob = qm.fixtures.context(extra={**qm.CRATES, C: "pub fn c() { 9; }\n"})
        self.when_prepared(change)
        self.start()
        self.assertEqual([], self.pool.calls)
        self.start()
        self.assertIn("9", self.source(self.group_of(a), C))
        self.assertEqual([], self.under_lock())

    def test_a_release_queued_meanwhile_does_not_join_or_delay(self):
        a, b = self.pair();late = []
        self.when_prepared(lambda: late.append(self.queued({C: "pub fn c() { 1; }\n"}, session="three")))
        self.start()
        self.assertEqual([a["job_id"], b["job_id"]], self.group_of(a)["merge_members"])
        self.assertEqual("queued", late[0]["status"])

    def test_a_group_that_keeps_changing_lets_the_head_build_alone(self):
        a, b = self.pair()
        real = host.Broker._prepare_group
        def prepare(broker, *args):
            memo = real(broker, *args);memo["group"]["key"] = ["other"]
            return memo
        with patch.object(host.Broker, "_prepare_group", prepare):
            self.start(2);self.assertEqual([], self.pool.calls)
            self.start()
        self.assertEqual(1, len(self.pool.calls))
        self.assertNotIn("merge", a)
        self.assertNotIn("_merge_candidate", self.under_lock())
        self.assertEqual([], self.left())

    def test_a_release_whose_claims_are_taken_leaves_its_place_to_the_next(self):
        """Prepared with the claims the pass goes by: otherwise the full group left the free release out."""
        a, b = self.pair();c = self.queued({C: "pub fn c() { 1; }\n"}, session="three")
        real, groups = host.Broker._prepare_group, []
        def prepare(broker, *args):
            groups.append(real(broker, *args));return groups[-1]
        eligible = self.broker.scheduler.queue_eligible
        with patch.object(host.Broker, "_merge_policy", lambda broker: (True, 2)), \
                patch.object(host.Broker, "_prepare_group", prepare), \
                patch.object(self.broker.scheduler, "queue_eligible", lambda job, *args: job is not b and eligible(job, *args)):
            self.start()
        self.assertEqual([a["job_id"], c["job_id"]], self.group_of(a)["merge_members"])
        self.assertEqual(1, len(groups))
        self.assertEqual("queued", b["status"])
        self.assertEqual([], self.under_lock())

    def test_a_failed_group_preparation_builds_the_head_alone(self):
        a, b = self.pair()
        with patch.object(host.Broker, "_merge_candidate", side_effect=ValueError("lost file")):
            self.start()
        self.assertEqual(1, len(self.pool.calls));self.assertNotIn("merge", a);self.assertEqual("queued", b["status"])


if __name__ == "__main__":
    unittest.main()
