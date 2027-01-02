"""Release priority for build slots (build-service/README.md "Release priority", #426): while a release wants a slot,
checks leave the last scheduler.release_slots of the max_phases slots to releases; with no release in sight they use
every slot, a running check is never stopped for one, and holds that wait for a person keep no slot empty."""
import json
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
import test_waiting_reasons as reasons

host = fixtures.host
KEPT = "waits: the last 2 build slots are kept for releases"


class ReleaseSlotTests(unittest.TestCase):
    queued = reasons.WaitingReasonTests.queued
    start = reasons.WaitingReasonTests.start
    tearDown = reasons.WaitingReasonTests.tearDown

    def setUp(self):
        reasons.WaitingReasonTests.setUp(self)  # enforce mode, a recording pool, no merging
        for target in (patch.dict(host.CONFIG["scheduler"], {"max_phases": 8, "release_slots": 2}),
                       patch.object(host.Broker, "_wake_queue_at", lambda self, deadline: None)):
            target.start()
            self.addCleanup(target.stop)

    def queued_check(self, task="python_test"):
        self.count += 1
        job_id = fixtures.uuid.uuid4().hex[:8] + "-0000-4000-8000-" + fixtures.uuid.uuid4().hex[:12]
        job = {"job_id": job_id, "request_key": "fixture-" + job_id, "status": "queued", "phase": "queued_check",
               "operation": "check", "check_task": task, "created_at": self.count, "user_id": "fixture-user",
               "workspace": str(fixtures.uuid.uuid5(fixtures.uuid.NAMESPACE_URL, "s")),
               "task_id": "check-%d" % self.count, "log": "", "lease_until": host.time.time() + 600}
        self.broker.jobs[job_id] = job
        self.broker.check_runs[job_id] = (job,)
        return job

    def checks(self, count, task="python_test"):
        return [self.queued_check(task) for _ in range(count)]

    def started(self):
        """The releases this queue pass started."""
        before = len(self.pool.calls)
        self.start()
        return [args[0] for name, args in self.pool.calls[before:] if name == "_run"]

    def held_by_install(self, *held):
        """These releases wait for an install's hold, which ends by itself and frees no slot."""
        return patch.object(host.Broker, "_release_held",
                            lambda broker, job, owners=None: "held by the broker install of task x" if job in held else None)

    @staticmethod
    def running(jobs):
        return sum(job["status"] == "running" for job in jobs)

    @staticmethod
    def owner_installed(seconds_ago):
        """Another task's broker install, live and uncommitted since seconds_ago (its release grace is 300 s)."""
        return patch.object(host.Broker, "_install_owner_times", lambda self: (("owner-task", time.time() - seconds_ago),))

    def end(self, job):
        job["status"] = "completed"
        self.broker.active_jobs.discard(job["job_id"])

    def test_checks_let_go_by_an_install_leave_two_slots_for_its_own_release(self):
        # #426, 12-23 06:19:41: when a broker install's hold ended, the held checks started at once and filled all
        # 8 slots while the other releases still waited for the install's own release, which then waited for a slot.
        held = [self.queued({"v3/crates/a/src/lib.rs": "a1"}), self.queued({"v3/crates/c/src/lib.rs": "c1"})]
        checks = self.checks(8)
        with self.owner_installed(10):
            self.start()
            self.assertEqual(6, self.running(checks))
            self.assertEqual([KEPT, KEPT], [job["waiting_reason"] for job in checks if job["status"] == "queued"])
            for job in held:
                self.assertEqual("queued", job["status"])
                self.assertIn("the install's release grace", job["waiting_reason"])
            own = self.queued({"v3/crates/a/src/lib.rs": "own"})
            own["task_id"] = "owner-task"
            calls = self.start()
        self.assertEqual([own], [args[0] for name, args in calls if name == "_run"])  # starts at once
        self.assertEqual(6, self.running(checks))  # and no check was stopped for it
        for job in held:
            self.assertIn("waits for the release of task owner-task", job["waiting_reason"])

    def test_with_no_release_in_sight_checks_take_every_slot(self):
        checks = self.checks(9)
        self.start()
        self.assertEqual(8, self.running(checks))

    def test_a_release_that_arrives_while_checks_fill_every_slot_gets_the_next_free_one(self):
        checks = self.checks(9)
        self.start()
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.start()
        self.assertEqual(8, self.running(checks))  # no running check is stopped for it
        self.assertFalse(any(event.is_set() for event in self.broker.job_cancellations.values()))
        self.assertEqual("waits for a free build execution slot: all 8 are in use", release["waiting_reason"])
        self.end(next(job for job in checks if job["status"] == "running"))
        calls = self.start()
        self.assertEqual([release], [args[0] for name, args in calls if name == "_run"])
        waiting, = [job for job in checks if job["status"] == "queued"]  # queued before the release, still waits
        self.assertEqual(KEPT, waiting["waiting_reason"])
        # #485: the record on disk says the same, and an unchanged text is not written again at every pass.
        saved = self.broker.state / (waiting["job_id"] + ".json")
        self.assertEqual(KEPT, json.loads(saved.read_text())["waiting_reason"])
        self.start()
        written = saved.stat().st_mtime_ns
        self.start()
        self.assertEqual(written, saved.stat().st_mtime_ns)
        self.end(release)
        self.start()
        self.assertEqual("running", waiting["status"])
        self.assertNotIn("waiting_reason", waiting)  # its wait is over, so is its text

    def test_a_release_behind_a_running_release_keeps_no_slot_empty(self):
        # Review F-RS-1: three releases of different crates need the one Rust build token, so one runs at a time. The
        # two behind it are not due: the running one frees its own slot when it ends, and the next is due then.
        checks = self.checks(8)  # older than the releases
        releases = [self.queued({"v3/crates/%s/src/lib.rs" % name: name + "1"}) for name in "acd"]
        self.assertEqual([releases[0]], self.started())  # due, so the checks left it a slot
        self.assertEqual(6, self.running(checks))
        self.start()
        self.assertEqual(7, self.running(checks))  # the two behind the build token keep no slot empty
        last, = [job for job in checks if job["status"] == "queued"]
        for turn in (1, 2):
            self.end(releases[turn - 1])
            self.assertEqual([releases[turn]], self.started())  # the freed slot goes to the next release first
            self.assertEqual(KEPT, last["waiting_reason"])
        self.end(releases[2])
        self.start()
        self.assertEqual(8, self.running(checks))  # checks had their turn all along, and take the rest after

    def test_a_release_held_by_an_install_keeps_two_slots(self):
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        checks = self.checks(8)
        with self.held_by_install(release):
            self.start()
        self.assertEqual(6, self.running(checks))
        self.assertEqual("held by the broker install of task x", release["waiting_reason"])

    def test_a_parked_release_keeps_two_slots(self):
        # Review: it waits for its audit like a queued one, and the park ends after park_after_minutes.
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        release.update(status="parked", phase="parked_for_audit", parked_at=time.time())
        checks = self.checks(8)
        with patch.object(host.Broker, "_resume_parked", lambda broker, controlled: True):
            self.start()
        self.assertEqual(6, self.running(checks))

    def test_at_most_half_the_slots_are_kept(self):
        # Review: a larger setting must never leave checks only an idle broker.
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        checks = self.checks(4)
        with patch.dict(host.CONFIG["scheduler"], {"max_phases": 4, "release_slots": 4}), self.held_by_install(release):
            self.start()
        self.assertEqual(2, self.running(checks))
        self.assertEqual("waits: the last 2 build slots are kept for releases", checks[2]["waiting_reason"])

    def test_a_release_held_by_an_uncertain_release_keeps_no_slot_empty(self):
        self.queued({"v3/crates/a/src/lib.rs": "a1"})
        checks = self.checks(8)
        with patch.object(host.Broker, "_show_queue_hold", lambda self: {"job_id": "uncertain"}):
            self.start()
        self.assertEqual(8, self.running(checks))

    def test_a_drain_keeps_no_slot_empty(self):
        # An operator's drain holds releases, not checks, until a person resumes the broker.
        self.queued({"v3/crates/a/src/lib.rs": "a1"})
        checks = self.checks(8)
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": None}))
        self.start()
        self.assertEqual(8, self.running(checks))

    def test_a_release_waiting_for_a_decision_keeps_no_slot_empty(self):
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        release.update(status="needs_decision", phase="checking_checkout")
        checks = self.checks(8)
        self.start()
        self.assertEqual(8, self.running(checks))

    def test_an_install_keeps_two_slots_only_inside_its_release_grace(self):
        checks = self.checks(8)
        with self.owner_installed(10):
            self.start()
        self.assertEqual(6, self.running(checks))
        with self.owner_installed(400):  # 300 s passed and its owner sent no release: nothing is due any more
            self.start()
        self.assertEqual(8, self.running(checks))

    def test_zero_release_slots_lets_checks_take_every_slot(self):
        release = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        checks = self.checks(8)
        with patch.dict(host.CONFIG["scheduler"], {"release_slots": 0}), self.held_by_install(release):
            self.start()
        self.assertEqual(8, self.running(checks))

    def test_a_check_left_by_an_ended_install_says_the_slots_are_full(self):
        # #411, 12-23 07:00: 33257171 kept "held by the broker install of task X" after that install ended, because
        # every slot was in use and the queue pass returned before the check loop.
        self.checks(8)
        self.start()
        check = self.queued_check()
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": "x"}))
        self.start()
        self.assertEqual("held by the broker install of task x: starts by itself once the install ends", check["waiting_reason"])
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.start()
        self.assertEqual("waits for a free build execution slot: all 8 are in use", check["waiting_reason"])

    def test_a_rust_check_the_check_pool_refuses_names_the_pool(self):
        # Review F-RS-2: a check past every wait whose Rust check pool (max_rust_checks, 2) is full says so.
        checks = self.checks(3, task="test")
        self.start()
        self.assertEqual(2, self.running(checks))
        self.assertEqual("waits for a free build slot (the Rust build token or the check pool is in use)",
                         checks[2]["waiting_reason"])

    def test_a_job_whose_task_lost_its_claims_says_so(self):
        """#673: it was shown as waiting for a slot, which never helps."""
        with patch.object(self.broker.scheduler, "assert_job", side_effect=PermissionError("epoch")):
            self.assertIn("no longer holds its source claims", self.broker._scope_reason({"job_id": "j", "ownership_id": "k"}, []))

    def test_while_every_slot_is_in_use_a_held_release_names_its_hold(self):
        self.checks(8)
        self.start()
        held = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        free = self.queued({"v3/crates/c/src/lib.rs": "c1"})
        with patch.object(host.Broker, "_release_held",
                          lambda self, job, owners=None: "waits for the release of task x" if job is held else None):
            self.start()
        self.assertEqual("waits for the release of task x", held["waiting_reason"])
        self.assertEqual("waits for a free build execution slot: all 8 are in use", free["waiting_reason"])


if __name__ == "__main__":
    unittest.main()


class RequeuedCheckPlaceTests(unittest.TestCase):
    """#446: a check stopped for a release (README "Release priority") gives its build slot and Rust check place back the
    moment it is queued again. Kept, it counted as running while it waited, and for good when it then ended unrun."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp = _base.setUp
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin

    def requeued(self, label, next_pass=lambda: None):
        """A Rust check of task `label`, started, then stopped for a release through the real re-queue path;
        next_pass stands in for the _start_next that path calls."""
        item = self.begin(label)
        tree = Path(item["workspace_path"]).parent
        args = {"action": "check", "task_id": item["task_id"], "check": "check", "timeout_seconds": 30,
                "expected_inputs_sha256": self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),
                "request_id": label + "-check"}
        self.broker.resources.enabled = True
        with patch.object(self.broker, "_start_next"):
            job = self.broker.jobs[self.call("build_work", args)["job_id"]]
        call = self.broker.check_runs.pop(job["job_id"])
        self.broker.active_jobs.add(job["job_id"])  # started as _start_next starts it: it holds a place while it runs
        release = {"job_id": "r" * 8 + "-0000-4000-8000-" + "0" * 12, "task_id": "urgent-release"}

        def stopped(*_args, **_kwargs):
            self.broker._preempt_checks([job["job_id"]], release, {"rule": "fixture"})
            raise PermissionError("host job stop requested; reconcile any interrupted effects")
        with patch.object(self.runner.executor, "check", side_effect=stopped), \
                patch.object(self.broker, "_remove_job_containers", return_value=True), \
                patch.object(self.broker.scheduler.board, "call"), patch.object(self.broker, "_start_next", next_pass):
            self.broker._execute_check(*call)
        return item, args, job

    def rust_checks_counted(self):
        return sum(map(host.scheduler_module.rust_check, (self.broker.jobs[key] for key in self.broker.active_jobs)))

    def test_a_stopped_check_gives_its_place_back_before_the_next_pass(self):
        passes = []
        _, _, job = self.requeued("place-back", lambda: passes.append(set(self.broker.active_jobs)))
        self.assertEqual(("queued", "queued_check"), (job["status"], job["phase"]))
        self.assertEqual([set()], passes)  # the pass it calls already sees the place free
        self.assertEqual(0, self.rust_checks_counted())
        # 07:07 12-23: three such checks and one running filled max_rust_checks 4, and every Rust check waited.
        other = {"job_id": "o" * 8 + "-0000-4000-8000-" + "0" * 12, "operation": "check", "check_task": "test"}
        with patch.dict(self.broker.scheduler.config.setdefault("scheduler", {}), {"max_rust_checks": 1}):
            self.assertTrue(self.broker.scheduler.execution_eligible(other, [self.broker.jobs[k] for k in self.broker.active_jobs]))

    def test_a_format_check_compiles_nothing_and_takes_no_rust_place(self):
        # 12-30: eight format checks of 0.4 min waited a median of 50 min for a Rust check place.
        check = lambda task: {"job_id": task, "operation": "check", "check_task": task}
        with patch.dict(self.broker.scheduler.config.setdefault("scheduler", {}), {"max_rust_checks": 1}):
            eligible = lambda job, *active: self.broker.scheduler.execution_eligible(job, list(active))
            self.assertTrue(eligible(check("fmt"), check("test")))
            self.assertTrue(eligible(check("test"), check("fmt")))
            for task in ("clippy", "crate", "combined"):
                self.assertFalse(eligible(check(task), check("test")), task)

    def test_a_stopped_check_superseded_while_queued_leaves_no_place_behind(self):
        _, args, job = self.requeued("superseded")
        with patch.object(self.broker, "_start_next"):
            newer = self.call("build_work", {**args, "request_id": "superseded-again"})
        self.assertEqual(("cancelled", "superseded", newer["job_id"]), (job["status"], job["phase"], job.get("superseded_by")))
        self.assertNotIn(job["job_id"], self.broker.active_jobs)
        self.assertEqual(0, self.rust_checks_counted())

    def test_a_stopped_check_cancelled_while_queued_ends_at_once_and_leaves_no_place_behind(self):
        # Before #446 the cancel found it among the running jobs and waited for a runner that was gone (1eb400ac).
        _, _, job = self.requeued("cancelled")
        with patch.object(self.broker, "_start_next"):
            self.call("v3_build_cancel", {"job_id": job["job_id"], "request_id": "cancel-stopped", "expected_job_ids": [job["job_id"]]})
        self.assertEqual(("cancelled", "queued job cancelled before execution"), (job["status"], job["reason"]))
        self.assertNotIn(job["job_id"], self.broker.active_jobs)

    def test_a_stopped_check_whose_task_changed_ends_unrun_and_leaves_no_place_behind(self):
        item, _, job = self.requeued("restored")
        (Path(item["workspace_path"]) / "README.md").write_text("changed while the check waited\n")
        item["then_release"] = {"check": job["job_id"]}  # a check that carries a release keeps to the bytes it was ordered with
        self.assertFalse(self.broker._restore_queued_check(job))
        self.assertEqual("cancelled", job["status"])
        self.assertIn("the task changed since", job["reason"])
        self.assertNotIn(job["job_id"], self.broker.active_jobs)

    def test_the_place_is_given_back_once_when_the_next_pass_starts_the_check_again(self):
        started = []

        def next_pass():
            # The pass the re-queue calls has room and starts the check again: it holds its place again.
            job = next(j for j in self.broker.jobs.values() if j.get("operation") == "check")
            self.broker.active_jobs.add(job["job_id"]); job.update(status="running", phase="checking_source")
            started.append(job["job_id"])
        _, _, job = self.requeued("started-again", next_pass)
        self.assertEqual([job["job_id"]], started)
        # The stopped run gave the place back before that pass, not after it: the new run keeps it.
        self.assertIn(job["job_id"], self.broker.active_jobs)
        self.assertEqual(1, self.rust_checks_counted())
