"""Time limit of waiting jobs (build-service/README.md "Time limit of waiting jobs", #541): waiting in the queue never
costs a local caller's job its permission to run, and every guard still ends a job: revocation, cancellation, lost
task ownership, an app session that stopped renewing, and 48 hours in the queue."""
import time
import unittest
from unittest.mock import patch

import test_admin_build as fixtures
import test_queue_order

host = fixtures.host
HOUR = 3600


class QueueTimeLimitTests(unittest.TestCase):
    setUp = test_queue_order.QueueOrderTests.setUp
    tearDown = test_queue_order.QueueOrderTests.tearDown
    workspace = staticmethod(test_queue_order.QueueOrderTests.workspace)
    EDIT = {"v3/crates/a/src/lib.rs": "pub fn a() -> u8 { 9 }"}

    def queued(self, user="t480", left=-60, waited=5 * HOUR, edits=None, **extra):
        return test_queue_order.QueueOrderTests.queued(
            self, edits or self.EDIT, user_id=user, **({"workspace": host.LOCAL_WORKSPACE} if user == "t480" else {}), lease_until=time.time() + left, created_at=time.time() - waited, **extra)

    def left(self, job):
        return job["lease_until"] - time.time()

    def test_a_release_that_waited_past_its_limit_starts_with_the_full_running_time(self):
        job = self.queued()
        self.broker._start_next()
        self.assertIn(job["job_id"], self.broker.active_jobs, job.get("reason"))
        self.assertGreater(self.left(job), 4 * HOUR - 60)

    def test_a_waiting_job_behind_others_is_renewed_and_saved(self):
        for extra in ({}, {"operation": "check", "isolated": False}):
            job = self.queued(left=60, **extra)
            self.broker._renew_queued()
            self.assertGreater(self.left(job), 4 * HOUR - 60)
            self.assertIn(str(job["lease_until"]), (self.state / (job["job_id"] + ".json")).read_text())
            with patch.object(self.broker, "_save") as save:
                self.broker._renew_queued()
            save.assert_not_called()  # at most every ten minutes

    def test_a_test_group_keeps_time_for_every_repetition(self):
        job = self.queued(operation="check", isolated=False, check_task="test_group", test_repeat=20, test_run_timeout=900)
        self.broker._renew_queued()
        self.assertGreater(self.left(job), 9 * HOUR - 60)

    def test_revoked_and_cancelled_jobs_are_not_renewed(self):
        revoked = self.queued(revoked=True, revoke_reason="revoked: build permission changed")
        cancelled = self.queued(cancel_request={"at": 1})
        self.broker._renew_queued()
        self.assertLess(self.left(revoked), 0)
        self.assertLess(self.left(cancelled), 0)

    def test_a_revoked_job_with_time_left_does_not_start(self):
        job = self.queued(left=HOUR, revoked=True, revoke_reason="revoked: build permission changed")
        self.broker._start_next()
        self.assertEqual(job["status"], "failed")
        self.assertIn("build permission changed", job["reason"])
        self.assertLess(self.left(job), HOUR + 1)

    def test_a_job_whose_task_lost_its_owner_does_not_start(self):
        # queue_eligible refuses such a task first; the admission check behind it refuses it too.
        job = self.queued(ownership_id="a" * 64, ownership_epoch=1)
        with patch.object(self.broker.scheduler, "assert_job", side_effect=PermissionError("Task ownership changed")), \
                patch.object(self.broker.scheduler, "queue_eligible", return_value=True):
            self.broker._start_next()
        self.assertNotIn(job["job_id"], self.broker.active_jobs)
        self.assertEqual(job["status"], "failed")
        self.assertIn("Task ownership changed", job["reason"])

    def test_an_app_job_that_keeps_waiting_after_its_checks_gets_no_running_time(self):
        job = self.queued(user="fixture-user", left=170)
        with test_queue_order.merge_on(), patch.object(self.broker, "_merge_wait_reason", return_value="waits for a check"):
            self.broker._start_next()
        self.assertEqual(job["status"], "queued")
        self.assertLess(self.left(job), 171)

    def test_a_renewed_check_starts_and_narrows_to_its_run_window(self):
        job = self.queued(operation="check", isolated=False, check_task="fmt", check_timeout=600)
        self.broker._renew_queued()
        seen = []
        with patch.object(self.broker.runner, "cargo_task", lambda *a: seen.append(self.left(job)) or "ok", create=True), \
                patch.object(self.broker.resources, "enabled", False):
            self.broker._execute_check(job, None, None, b"", job.get("inputs_sha256"), "fmt", 600, host.threading.Event())
        self.assertEqual(job["status"], "completed", job.get("reason"))
        self.assertTrue(600 < seen[0] <= 720, seen)

    def test_an_app_job_whose_session_stopped_renewing_ends(self):
        job = self.queued(user="fixture-user")
        self.broker._start_next()
        self.assertEqual(job["status"], "failed")
        self.assertIn("host job authorization expired; no automatic replay", job["reason"])

    def test_a_renewed_app_job_is_left_to_the_app_and_starts_with_the_full_running_time(self):
        job = self.queued(user="fixture-user", left=170)
        self.broker._renew_queued()
        self.assertLess(self.left(job), 171)
        self.broker._start_next()
        self.assertIn(job["job_id"], self.broker.active_jobs, job.get("reason"))
        self.assertGreater(self.left(job), 4 * HOUR - 60)

    def test_a_forgotten_job_ends_after_48_hours_and_says_why(self):
        # Its task is orphaned by then: the job must end all the same and not hold up a later release.
        job = self.queued(waited=49 * HOUR, ownership_id="a" * 64, ownership_epoch=1)
        check = self.queued(waited=49 * HOUR, operation="check", isolated=False)
        self.broker.check_runs[check["job_id"]] = ()
        lasting = self.queued(waited=49 * HOUR, left=HOUR)
        with patch.object(self.broker.scheduler, "assert_job", side_effect=PermissionError("Task is orphaned")):
            self.broker._renew_queued()
        for ended in (job, check):
            self.assertEqual(ended["status"], "cancelled")
            self.assertIn("more than 48 hours", ended["reason"])
        self.assertNotIn(check["job_id"], self.broker.check_runs)
        self.assertEqual(lasting["status"], "queued")  # its last lease still holds, but is not renewed
        self.assertLess(self.left(lasting), HOUR + 1)
        self.broker._start_next()
        self.assertIn(lasting["job_id"], self.broker.active_jobs)

    def test_a_listing_with_nothing_due_does_not_wait_for_the_broker_lock(self):
        self.queued(left=4 * HOUR)
        with patch.object(self.broker, "lock", None):
            self.broker._renew_queued()

    def test_only_the_local_workspace_counts_as_local(self):
        job = self.queued()
        job["workspace"] = self.workspace("an app chat")
        self.broker._renew_queued()
        self.assertLess(self.left(job), 0)

    def test_a_job_without_authority_and_task_owner_does_not_block_later_releases(self):
        ended = [self.queued(user="fixture-user", left=HOUR, waited=9 * HOUR, revoked=True, ownership_id="a" * 64, ownership_epoch=1),
                 self.queued(user="fixture-user", waited=8 * HOUR, ownership_id="b" * 64, ownership_epoch=1)]
        # A check goes to its own runner, whose first step is the same _lease.
        check = self.queued(user="fixture-user", left=HOUR, waited=7 * HOUR, revoked=True, ownership_id="c" * 64,
                            ownership_epoch=1, operation="check", isolated=False, check_task="python_test")
        self.broker.check_runs[check["job_id"]] = (check,)
        later = self.queued(edits={"v3/crates/c/src/lib.rs": "pub fn c() -> u8 { 9 }"})
        with patch.object(self.broker, "_early_consider"):
            self.broker._start_next()
        for job in ended:
            self.assertEqual(job["status"], "failed")
        self.assertIn(check["job_id"], self.broker.active_jobs)
        self.assertIn(later["job_id"], self.broker.active_jobs, later.get("waiting_reason"))

    def test_a_bump_keeps_when_the_last_decision_was(self):
        self.assertIn("queue_renew_from", self.broker.BUMP_KEEP)

    def test_other_queued_records_of_a_local_caller_are_left_alone(self):
        job = self.queued(isolated=False)
        self.broker._renew_queued()
        self.assertLess(self.left(job), 0)

    def test_a_release_joining_an_older_one_in_a_batch_gets_the_running_time_too(self):
        self.broker.scheduler.mode = "off"
        jobs = [self.queued(user="fixture-user", left=170),
                self.queued(user="fixture-user", left=170, edits={"v3/crates/c/src/lib.rs": "pub fn c() -> u8 { 9 }"})]
        self.broker._start_next()
        self.assertEqual(jobs[0]["batch_members"], [jobs[1]["job_id"]])
        for job in jobs:
            self.assertGreater(self.left(job), 4 * HOUR - 60)

    def test_the_48_hours_count_from_the_hand_in_or_the_last_decision(self):
        decided = self.queued(waited=60 * HOUR, queue_renew_from=time.time() - HOUR)
        # A check that took an older check's queue place counts from its own hand-in.
        placed = self.queued(waited=60 * HOUR, queue_created_at=time.time() - HOUR, operation="check", isolated=False)
        self.broker._renew_queued()
        self.assertGreater(self.left(decided), 0)
        self.assertGreater(self.left(placed), 0)

    def test_only_waiting_jobs_are_renewed(self):
        for status in ("running", "needs_decision", "failed", "uncertain"):
            job = self.queued(status=status)
            self.broker._renew_queued()
            self.assertLess(self.left(job), 0, status)

    def test_renewal_comes_before_the_task_ownership_renewal(self):
        job = self.queued(ownership_id="a" * 64, ownership_epoch=1)
        with patch.object(self.broker.scheduler.store, "touch_many") as touch:
            self.broker.scheduler.housekeeping(full=False)
        self.assertEqual([row[0] for row in touch.call_args.args[0]], [job["ownership_id"]])

    def test_members_of_a_merged_build_start_with_the_full_running_time(self):
        with test_queue_order.merge_on():
            jobs = [self.queued(session="one"),
                    self.queued(session="two", edits={"v3/crates/c/src/lib.rs": "pub fn b() -> u8 { 9 }"}),
                    self.queued(user="fixture-user", session="three", left=170,
                                edits={"v3/crates/d/src/lib.rs": "pub fn c() -> u8 { 9 }"})]
            self.broker._start_next()
        group = next(job for job in self.broker.jobs.values() if job.get("merge_members"))
        self.assertEqual(set(group["merge_members"]), {job["job_id"] for job in jobs})
        for job in (*jobs, group):
            self.assertGreater(self.left(job), 4 * HOUR - 60)
        jobs[1]["revoked"] = True  # one member's lost authority still stops the merged build
        with self.assertRaises(host.scheduler_module.MergeMemberLost):
            self.broker._merge_lease(group)


if __name__ == "__main__":
    unittest.main()
