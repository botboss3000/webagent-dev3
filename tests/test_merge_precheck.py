"""Ahead-of-time check of the next merged source (build-service/README.md "Merged releases", merge_precheck).

One test or more per rule: setting off does nothing; only while a build holds the slot; the set mirrors the merge
selection and may be one release; a changed set or live source makes a verdict stale and replaces a running check;
a pass is recorded on the group that starts; a pinned failure fails only that member with only its own output; an
unattributed failure checks the first half and a passing half starts alone; inconclusive changes nobody; a start
never waits and cancels a running check; a restart cancels it; the executor half runs on the sidekick only."""
import importlib.util
import json
import time
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
scheduler = qm.scheduler
SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def precheck_on():
    return patch.dict(host.CONFIG["scheduler"], {"merge_precheck": True})


class SidekickStub:
    """The broker's executor as the precheck sees it: claim, release and the check itself."""
    def __init__(self):
        self.busy, self.claims, self.released, self.checks, self.outcome = False, [], [], [], None

    def sidekick(self, job):
        return {"host": "nuc"}

    def sidekick_claim(self, job, settings, state):
        if self.busy:
            raise host.executor_module.SidekickDeclined("sidekick busy: another job holds it")
        self.claims.append(job["job_id"])
        state["held"] = True

    def sidekick_release(self, settings, job, result):
        self.released.append(result)

    def merge_precheck(self, job, blob, extract, settings, state):
        self.checks.append((job, host.release.entries(blob, host.context_digest)))
        if self.outcome is not None:
            raise self.outcome
        return "passed on the sidekick\n"


class PrecheckTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of
    compile_error = qm.QueueMergeTests.compile_error

    def stub(self):
        self.runner.executor = SidekickStub()
        return self.runner.executor

    def building(self, claim="passed"):
        """A Rust build holds the slot; its candidate (the next live source) also changes crate b."""
        job_id = qm.uuid.uuid4().hex[:8] + "-0000-4000-8000-" + "0" * 12
        candidate = qm.fixtures.context(extra={**qm.CRATES, "v3/crates/b/src/lib.rs": "pub fn b() { 2; }\n"})
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "candidate.tar").write_bytes(candidate)
        job = {"job_id": job_id, "operation": "build_deploy", "status": "running", "created_at": 0, "isolated": True,
               "inputs_sha256": host.context_digest(candidate)[0], **({"sidekick": {"decision": claim}} if claim else {})}
        self.broker.jobs[job_id] = job
        self.broker.active_jobs.add(job_id)
        return job

    def land(self, build):
        """The running build completes: its candidate becomes live source."""
        self.broker.active_jobs.discard(build["job_id"])
        build.update(status="completed", finished_at=time.time())

    def tick(self):
        """One tick; the check's own thread is run here, synchronously, when it starts one."""
        runs = []
        with precheck_on(), patch.object(host.Broker, "_precheck_run", lambda broker, *args: runs.append(args)):
            key = self.broker._precheck_tick()
        for args in runs:
            self.broker._precheck_run(*args)
        return key

    def checks(self):
        return [j for j in self.broker.jobs.values() if j.get("check_task") == "merge_precheck"]

    def releases(self, *paths):
        return [self.queued({path: "changed " + path}, session="s%d" % index) for index, path in enumerate(paths)]

    def test_setting_off_free_slot_or_unclaimed_build_does_nothing(self):
        sidekick = self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building(claim=None)
        self.assertIsNone(self.broker._precheck_tick())               # merge_precheck absent: off
        self.assertIsNone(self.tick())                                  # the build has not claimed the sidekick yet
        build["sidekick"] = {"decision": "started"}
        self.assertIsNone(self.tick())                                  # the build's test half holds it
        with patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": False}):
            self.assertIsNone(self.tick())                              # merging itself off
        self.land(build)
        self.assertIsNone(self.tick())                                  # no build holds the slot
        self.assertEqual(([], []), (sidekick.claims, self.checks()))

    def test_checks_the_set_on_top_of_the_running_build_without_the_build_token(self):
        sidekick = self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building()
        self.tick()
        (job,) = self.checks()
        self.assertEqual([a["job_id"], c["job_id"]], job["merge_precheck"]["members"])
        self.assertEqual((self.broker._build_base(build["job_id"]), build["job_id"]),
                         (job["merge_precheck"]["base_sha256"], job["merge_precheck"]["base_job"]))
        self.assertEqual(set(), self.broker.scheduler.job_scopes(job))     # never execution:rust-build
        self.assertEqual(bool(self.broker.resources.enabled), job["dependency_fetch_allowed"])
        self.assertEqual(2, job["sidekick_priority"])               # ranks below releases and ordinary checks
        self.assertRegex(job["merge_precheck"]["inputs_sha256"], "^[0-9a-f]{64}$")   # the tested candidate's digest
        self.assertNotIn(job["job_id"], self.broker.active_jobs)
        self.assertEqual([job["job_id"]], sidekick.claims)                  # claimed under its own id first
        checked = sidekick.checks[0][1]
        self.assertEqual(b"pub fn b() { 2; }\n", checked["v3/crates/b/src/lib.rs"][1])   # the running build's change
        self.assertEqual(b"changed v3/crates/a/src/lib.rs", checked["v3/crates/a/src/lib.rs"][1])
        self.assertEqual("completed", job["status"])
        self.assertEqual(("queued", "waiting"), (a["status"], a["phase"]))

    def test_a_busy_sidekick_means_no_record_and_no_work_here(self):
        sidekick = self.stub()
        sidekick.busy = True
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        self.tick()
        self.assertEqual(([], [], []), (self.checks(), sidekick.checks, sidekick.released))
        self.assertIsNone(self.broker.__dict__.get("_precheck_running"))
        sidekick.busy = False
        self.tick()                                                     # the next tick tries again
        self.assertEqual(1, len(self.checks()))

    def test_an_unchanged_queue_costs_one_comparison_and_a_release_alone_is_checked(self):
        sidekick = self.stub()
        sidekick.busy = True
        (a,) = self.releases("v3/crates/a/src/lib.rs")
        self.building()
        with patch.object(host.Broker, "_merge_selection", wraps=self.broker._merge_selection) as selection:
            self.tick()
            self.tick()
            self.assertEqual(1, selection.call_count)
        sidekick.busy = False
        self.tick()
        self.assertEqual([a["job_id"]], self.checks()[0]["merge_precheck"]["members"])

    def test_a_changed_set_cancels_the_running_check_and_a_stale_verdict_is_never_applied(self):
        self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building()
        runs = []
        with precheck_on(), patch.object(host.Broker, "_precheck_run", lambda broker, *args: runs.append(args)):
            first = self.broker._precheck_tick()
            d = self.queued({"v3/crates/d/src/lib.rs": "d"}, session="s9")
            second = self.broker._precheck_tick()
        self.assertNotEqual(first, second)
        # The first check's thread, run after the set changed: claims, sees its cancel, releases, records nothing.
        self.broker._precheck_run(*runs[0])
        self.assertEqual(([], ["cancelled"]), (self.checks(), self.runner.executor.released))
        self.broker._precheck_run(*runs[1])
        live = self.broker._current_release_blob()
        self.assertEqual(([a, c, d], None), self.broker._precheck_choose([a, c, d], live))   # base not live yet
        self.land(build)
        live = self.broker._current_release_blob()
        self.assertEqual([a, c, d], self.broker._precheck_choose([a, c, d], live)[0])
        self.assertIsNotNone(self.broker._precheck_choose([a, c, d], live)[1])
        # Live source moving past that base makes the verdict inapplicable.
        later = {"job_id": qm.uuid.uuid4().hex[:8] + "-1111-4000-8000-" + "0" * 12, "status": "completed",
                 "isolated": True, "operation": "ui_deploy", "created_at": 1, "finished_at": time.time() + 5}
        moved = qm.fixtures.context(extra={**qm.CRATES, "v3/README.md": "moved"})
        (self.state / later["job_id"]).mkdir()
        (self.state / later["job_id"] / "candidate.tar").write_bytes(moved)
        later["inputs_sha256"] = host.context_digest(moved)[0]
        self.broker.jobs[later["job_id"]] = later
        self.assertEqual(([a, c, d], None), self.broker._precheck_choose([a, c, d], self.broker._current_release_blob()))

    def test_a_pass_is_recorded_on_the_group_that_starts_once_its_base_is_live(self):
        self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building()
        self.tick()
        (job,) = self.checks()
        self.land(build)
        self.start()
        self.assertEqual(job["job_id"], self.group_of(a)["merge_precheck"])

    def test_a_pinned_failure_waits_for_its_base_then_fails_only_that_member(self):
        sidekick = self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building()
        sidekick.outcome = self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs")
        self.tick()
        self.assertEqual("queued", a["status"])                         # the build it was checked on has not landed
        self.land(build)
        with self.broker.lock:
            self.broker._start_next()
        self.assertEqual("failed", a["status"])
        self.assertIn("ahead-of-time check", a["reason"])
        self.assertIn(build["job_id"][:8], a["reason"])
        self.assertIn("crates/a/src/lib.rs", a["log"])
        self.assertNotIn("crates/c", json.dumps(a))
        self.assertNotIn("reason", c)
        self.assertNotIn("merge_precheck", c)

    def test_a_pinned_failure_on_a_base_that_never_lands_is_dropped(self):
        sidekick = self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        build = self.building()
        sidekick.outcome = self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs")
        self.tick()
        self.broker.active_jobs.discard(build["job_id"])
        build["status"] = "failed"
        with self.broker.lock:
            self.broker._start_next()
        self.assertNotEqual("failed", a["status"])                     # it starts as without the check
        self.assertFalse(self.broker._precheck_verdicts)

    def test_an_unattributed_failure_checks_the_older_half_and_a_passing_half_starts_alone(self):
        sidekick = self.stub()
        # (Crate b's lib.rs is the running build's own change, so a release changing it would not fit on top.)
        jobs = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs", "v3/crates/d/src/lib.rs",
                             "v3/crates/c/Cargo.toml")
        build = self.building()
        sidekick.outcome = RuntimeError("error[E0463]: can't find crate")
        self.tick()
        self.assertEqual("split", self.checks()[0]["precheck_verdict"]["status"])
        self.assertTrue(all(j["status"] == "queued" for j in jobs))
        sidekick.outcome = None
        self.tick()
        half = self.checks()[1]
        self.assertEqual([jobs[0]["job_id"], jobs[1]["job_id"]], half["merge_precheck"]["members"])
        self.land(build)
        self.start()
        group = self.group_of(jobs[0])
        self.assertEqual([jobs[0]["job_id"], jobs[1]["job_id"]], group["merge_members"])
        self.assertEqual(half["job_id"], group["merge_precheck"])
        self.assertEqual(["queued", "queued"], [j["status"] for j in jobs[2:]])

    def test_inconclusive_outcomes_change_nobody(self):
        sidekick = self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        sidekick.outcome = host.executor_module.PrecheckInconclusive("failing tests passed when re-run alone")
        self.tick()
        self.assertEqual(("queued", "queued"), (a["status"], c["status"]))
        self.assertNotIn("reason", a)
        self.assertEqual("inconclusive", self.checks()[0]["precheck_verdict"]["status"])
        self.tick()                                                     # final for this set: no retry loop
        self.assertEqual(1, len(self.checks()))

    def test_every_ended_check_releases_its_phase_records(self):
        # 12-23: cancelled precheck 6db67642 left a recovery_required test row that held every admission.
        sidekick = self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        seen = []
        with patch.object(self.broker.resources, "reconcile_stopped", lambda job: seen.append(job["status"]) or []):
            sidekick.outcome = PermissionError("host job stop requested")
            self.tick()
            self.assertEqual(["cancelled"], seen)
            self.broker.__dict__.pop("_precheck_verdicts", None)
            sidekick.outcome = None
            self.tick()
            self.assertEqual(["cancelled", "completed"], seen)        # a pass is cleaned up too (a failed removal)

    def test_a_stopped_check_with_a_real_resources_row_frees_admission(self):
        # The same stop through the real Resources: an unconfirmed row (no container identity) becomes failed once the
        # runner's cleanup confirms the container gone, and admission opens again.
        sidekick = self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        resources, removed, name = self.broker.resources, [], "precheck-test-row"
        self.runner.cleanup_phase = removed.append

        def stopped(job, blob, extract, settings, state):
            with resources.condition:
                resources.rows[name] = {"job_id": job["job_id"], "task_id": None, "phase": "test", "kind": "test",
                                        "component": "engine", "estimate": 1, "state": "recovery_required",
                                        "reason": "Container creation outcome requires exact identity reconciliation",
                                        "revision": 0, "container_id": None, "paused_at": None}
            self.assertFalse(resources.can_admit(1))
            raise PermissionError("host job stop requested")
        sidekick.merge_precheck = stopped
        self.tick()
        self.assertEqual(([name], "failed"), (removed, resources.rows[name]["state"]))
        self.assertTrue(resources.can_admit(1))

    def test_a_passed_check_with_a_leftover_row_is_cleared_too(self):
        # Night R: a pass whose container removal failed (executor.py finish_phase) left its row recovery_required.
        sidekick = self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        resources, removed, name = self.broker.resources, [], "precheck-pass-row"
        self.runner.cleanup_phase = removed.append

        def passed(job, blob, extract, settings, state):
            with resources.condition:
                resources.rows[name] = {"job_id": job["job_id"], "task_id": None, "phase": "test", "kind": "test",
                                        "component": "engine", "estimate": 1, "state": "recovery_required",
                                        "reason": "Container cleanup needs explicit reconciliation",
                                        "revision": 0, "container_id": None, "paused_at": None}
            return "passed\n"
        sidekick.merge_precheck = passed
        self.tick()
        self.assertEqual("completed", self.checks()[0]["status"])
        self.assertEqual(([name], "failed"), (removed, resources.rows[name]["state"]))
        self.assertTrue(resources.can_admit(1))

    def test_a_failing_verdict_step_still_ends_the_check_and_cleans_up(self):
        # #425: _precheck_finish raising left the precheck running forever.
        self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        seen, held = [], []
        with patch.object(host.Broker, "_precheck_finish",
                          side_effect=lambda *args: held.append(self.broker.lock._lock._is_owned()) or (_ for _ in ()).throw(RuntimeError("verdict store broken"))), \
             patch.object(self.broker.resources, "reconcile_stopped", lambda job: seen.append(job["status"]) or []):
            self.tick()
        (job,) = self.checks()
        self.assertEqual(("failed", "finished"), (job["status"], job["phase"]))
        self.assertIn("RuntimeError", job["reason"])
        self.assertEqual(["failed"], seen)
        self.assertNotIn(job["job_id"], self.broker.job_cancellations)
        self.assertEqual([True], held)                                  # the failure branch runs under the broker lock
        # Nobody waits on a precheck (README: a start never waits for it); with no verdict the set starts unchecked.
        self.assertEqual(("queued", "queued"), (a["status"], c["status"]))
        self.assertEqual(([a["job_id"], c["job_id"]], None),
                         ([m["job_id"] for m in self.broker._precheck_choose([a, c], self.broker._current_release_blob())[0]],
                          self.broker._precheck_choose([a, c], self.broker._current_release_blob())[1]))

    def test_a_never_recorded_check_touches_no_phase_records(self):
        # PES-6: the finally also runs on the early return; for a job never recorded it does nothing.
        sidekick = self.stub()
        sidekick.busy = True
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        seen = []
        with patch.object(self.broker.resources, "reconcile_stopped", lambda job: seen.append(job) or []):
            self.tick()
        self.assertEqual(([], []), (seen, self.checks()))

    def test_a_start_never_waits_and_cancels_the_running_check(self):
        self.stub()
        jobs, group, blob = qm.QueueMergeTests.formed(self, ("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        group["sidekick"] = {"decision": "passed"}
        self.queued({"v3/crates/d/src/lib.rs": "d"}, session="s9")
        with precheck_on(), patch.object(host.Broker, "_precheck_run", lambda broker, *args: None):
            self.assertIsNotNone(self.broker._precheck_tick())
        running = self.broker._precheck_running
        self.runner.build = lambda *args: (_ for _ in ()).throw(RuntimeError("error[E0463]: can't find crate"))
        self.broker._run(group, blob)
        self.assertTrue(running["event"].is_set())

    def test_a_precheck_claims_at_the_lowest_rank_and_never_pre_empts_a_check(self):
        # 12-20 22:2x: the claim record had no operation, ranked as a release (0) and pre-empted an ordinary check.
        seen = []
        executor = self.broker.runner.executor
        def claim(job, settings, state):
            seen.append(executor_rank(job))
            raise host.executor_module.SidekickDeclined("sidekick busy: a check")
        executor_rank = host.executor_module.Executor.sidekick_rank
        with patch.object(executor, "sidekick", lambda job: {"host": "side"}), patch.object(executor, "sidekick_claim", claim):
            self.broker._precheck_run(["m1"], "k", "b" * 64, "build-1", host.threading.Event())
        self.assertEqual([2], seen)
        self.assertGreater(seen[0], executor_rank({"operation": "check", "check_task": "check"}))

    def test_a_start_ends_the_running_sidekick_step_at_once(self):
        # A LIVE #2: the cancel waited 36 s for the live check to end on the sidekick.
        sidekick = self.stub()
        calls = []
        sidekick.sidekick_call = lambda settings, *words, **kwargs: calls.append(words)
        job = {"job_id": "precheck-kill-1", "check_task": "merge_precheck"}
        self.broker._precheck_running = {"key": "k", "job": job, "event": host.threading.Event()}
        self.broker._precheck_cancel("a build started")
        self.broker._precheck_running["kill"].join(5)
        self.assertEqual([("cancel", "precheck-kill-1")], calls)
        self.assertTrue(self.broker._precheck_running["event"].is_set())
        # Not yet recorded (still claiming): only the event, the claim path releases the sidekick itself.
        self.broker._precheck_running = {"key": "k2", "job": None, "event": host.threading.Event()}
        self.broker._precheck_cancel("set changed")
        self.assertNotIn("kill", self.broker._precheck_running)

    def test_a_restart_cancels_a_recorded_check(self):
        self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        job = {"job_id": qm.uuid.uuid4().hex[:8] + "-2222-4000-8000-" + "0" * 12, "request_key": "merge-precheck-x",
               "operation": "check", "check_task": "merge_precheck", "status": "running", "phase": "merge_precheck",
               "created_at": time.time()}
        self.broker.jobs[job["job_id"]] = job
        with self.broker.lock:
            self.broker._save(job)
        self.broker.shutdown()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", qm.job_pool(qm.Recorder())):
            self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("cancelled", self.broker.jobs[job["job_id"]]["status"])
        self.assertIn("never replayed", self.broker.jobs[job["job_id"]]["reason"])

    def test_a_running_check_is_never_shown_ahead_of_a_queued_release(self):
        self.stub()
        self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()
        with precheck_on(), patch.object(host.Broker, "_precheck_run", lambda broker, *args: None):
            self.broker._precheck_tick()
        check = {"job_id": qm.uuid.uuid4().hex[:8] + "-3333-4000-8000-" + "0" * 12, "operation": "check",
                 "check_task": "merge_precheck", "status": "running", "phase": "merge_precheck", "created_at": 1,
                 "started_at": time.time()}
        self.broker.jobs[check["job_id"]] = check
        late = self.queued({"v3/crates/d/src/lib.rs": "d"}, session="s9")
        late["created_at"] = 10 ** 9
        block = self.broker._queue_block(late)
        self.assertNotIn(check["job_id"][:8], [row["job_id"] for row in block["jobs_ahead"]])
        self.assertNotIn(check["job_id"][:8], json.dumps(block.get("blocker")))

    def test_no_watcher_thread_while_off_and_it_never_uses_the_module_clock(self):
        # Release 3511c355 failed its broker gate: an always-on watcher called host.time.sleep, which a test patched.
        with self.broker.lock:
            self.broker._start_next()
        self.assertIsNone(self.broker.__dict__.get("_precheck_thread"))
        ticks = []

        def tick():
            ticks.append(1)
            self.broker._precheck_watching = False
        self.broker._precheck_watching = True
        with patch.object(host.time, "sleep", side_effect=AssertionError("module clock used")), \
                patch.object(self.broker, "_precheck_tick", tick):
            self.broker._precheck_watch()
        self.assertEqual([1], ticks)
        with precheck_on(), patch.object(host.Broker, "_precheck_watch", lambda broker: None):
            self.broker._precheck_checked_at = -10 ** 9
            self.broker._precheck_ensure_watch()
            self.assertIsNotNone(self.broker._precheck_thread)

    def test_a_member_that_left_makes_the_verdict_stale(self):
        sidekick = self.stub()
        a, c = self.releases("v3/crates/a/src/lib.rs", "v3/crates/c/src/lib.rs")
        self.building()

        def leave(job, blob, extract, settings, state):
            del self.broker.jobs[c["job_id"]]
            raise self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs")
        sidekick.merge_precheck = leave
        self.tick()
        self.assertEqual("queued", a["status"])
        self.assertIn("stale", self.checks()[0]["reason"])


class ReopenAfterPrecheckTests(unittest.TestCase):
    """P4: a release failed by the ahead-of-time check is an ordinary failed release for its task."""
    from test_build_service import FailedReleaseLifecycleTests as _base
    setUp = _base.setUp
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin
    action = _base.action
    write = _base.write

    def test_owner_reopens_fixes_and_requeues(self):
        item = self.begin("precheck-failed")
        self.write(item, "README.md", "broken\n")
        job_id = str(qm.uuid.uuid4())
        self.broker.jobs[job_id] = {"job_id": job_id, "ownership_id": item["key"], "task_id": item["task_id"],
                                    "user_id": item["user_id"], "workspace": item["workspace"], "status": "queued",
                                    "phase": "waiting", "operation": "build_deploy", "isolated": True,
                                    "created_at": time.time(), "inputs_sha256": "i" * 64}
        item.update(status="closed", job_id=job_id)
        self.broker._save_work()
        member = self.broker.jobs[job_id]
        verdict = {"status": "failed", "pending": True, "pinned": job_id, "inputs": "i" * 64, "job_id": "p",
                   "base": self.broker._precheck_base(self.broker._current_release_blob()), "base_job": "b",
                   "fields": {"failure_kind": "test", "failure_line": "assertion failed", "failing_tests": ["t"]},
                   "excerpt": "failures:\n    t", "reason": "Failed the ahead-of-time check (on top of build b): t"}
        self.broker._precheck_verdicts = {"k": verdict}
        with self.broker.lock:
            self.broker._precheck_apply()
        self.assertEqual(("failed", ["t"]), (member["status"], member["failing_tests"]))
        self.assertTrue(self.broker.scheduler.failed_release(item))
        result, _ = self.action(item["task_id"], "reopen")
        self.assertEqual(("open", job_id), (result["status"], result["failed_job_id"]))
        self.write(item, "README.md", "fixed\n")
        self.assertEqual("owned", self.broker.scheduler.store.get(item["key"])["state"])


class ExecutorTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("executor_precheck", SERVICE / "executor.py")
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)
        self.temp = qm.fixtures.tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        runner = types.SimpleNamespace(execution_application_blob=lambda blob: blob)
        self.worker = self.module.Executor(runner, None, {"scheduler": {}, "state_root": self.temp.name})
        self.calls = []
        w = self.worker
        w.dependencies = lambda *a, **k: "deps\n"
        w.sidekick_release = lambda settings, job, result: self.calls.append(("release", result))
        w.sidekick_outcome = lambda settings, error=None: self.calls.append(("outcome",))
        w.record_test_passes = lambda job, selection: self.calls.append(("ledger", selection))
        w.phase = lambda job, *a, **k: self.calls.append(("phase", a[4][:2], k.get("sidekick") is not None)) or "live ok\n"

        def half(job, blob, application, output, settings, state):
            state.update(selection={"run": ["x"]}, core=("core ok\n", None))
            job["sidekick"] = {"image": "sha256:" + "7" * 64, "cargo_key": "k"}
            return "suite ok\n"
        w.sidekick_test_half = half

    def run_check(self):
        return self.worker.merge_precheck({"job_id": "p1"}, b"blob", lambda path, blob: None, {"host": "nuc"}, {"held": True})

    def test_a_pass_runs_on_the_sidekick_and_feeds_the_ledger(self):
        log = self.run_check()
        self.assertIn("suite ok", log)
        self.assertIn(("phase", ["cargo", "check"], True), self.calls)     # live-profile check on the sidekick
        self.assertIn(("ledger", {"run": ["x"]}), self.calls)
        self.assertEqual(("release", "passed"), self.calls[-1])

    def test_an_early_error_still_releases_the_sidekick(self):
        def broken(*args, **kwargs):
            raise OSError("disk full")
        self.worker.dependencies = broken
        with self.assertRaises(OSError):
            self.run_check()
        self.assertEqual(("release", "cancelled"), self.calls[-1])

    def test_a_dependency_cache_miss_fetches_and_continues(self):
        seen = []
        self.worker.dependencies = lambda job, application, output, prepare=False, timeout=600: seen.append(prepare) or "fetched\n"
        log = self.worker.merge_precheck({"job_id": "p2", "dependency_fetch_allowed": True}, b"blob", lambda path, blob: None,
                                         {"host": "nuc"}, {"held": True})
        self.assertEqual([True], seen)
        self.assertIn("suite ok", log)
        self.assertEqual(("release", "passed"), self.calls[-1])
        # Without the permission it stops at the miss, as before.
        seen.clear()
        self.run_check()
        self.assertEqual([False], seen)

    def test_a_release_pre_empting_the_fetch_frees_the_sidekick(self):
        def pre_empted(*args, **kwargs):
            raise PermissionError("a build started")
        self.worker.dependencies = pre_empted
        with self.assertRaises(PermissionError):
            self.worker.merge_precheck({"job_id": "p3", "dependency_fetch_allowed": True}, b"blob", lambda path, blob: None,
                                       {"host": "nuc"}, {"held": True})
        self.assertEqual(("release", "cancelled"), self.calls[-1])

    def test_another_job_taking_the_sidekick_is_no_fault_of_it(self):
        def taken(*args):
            self.worker.preempted["p1"] = "other"
            raise ValueError("job does not hold the sidekick")
        self.worker.sidekick_test_half = taken
        with self.assertRaisesRegex(PermissionError, "pre-empted by job other"):
            self.run_check()
        self.assertEqual([("release", "cancelled")], self.calls)  # nothing counted against the sidekick
        self.assertEqual({}, self.worker.preempted)

    def test_only_confirmed_failures_count(self):
        w = self.worker
        w.sidekick_note = lambda job, settings, error, state, step, **extra: step == "suite"
        failing = {"error": None}

        def half(job, blob, application, output, settings, state):
            if "suite" in str(failing["error"]):
                state["selection"] = {"run": []}
            raise failing["error"]
        w.sidekick_test_half = half
        # A suite failure that passes when re-run alone is a false alarm.
        w.sidekick_recheck = lambda *a: True
        failing["error"] = RuntimeError("suite: test t ... FAILED")
        with self.assertRaises(self.module.PrecheckInconclusive):
            self.run_check()
        # One that fails again is a real failure.
        w.sidekick_recheck = lambda *a: False
        with self.assertRaisesRegex(RuntimeError, "FAILED"):
            self.run_check()
        # A compile error with compiler markers is real; a disconnect is not.
        failing["error"] = RuntimeError("error[E0308]: mismatched types")
        with self.assertRaisesRegex(RuntimeError, "E0308"):
            self.run_check()
        failing["error"] = RuntimeError("ssh: connection reset")
        with self.assertRaises(self.module.PrecheckInconclusive):
            self.run_check()
        self.assertNotIn(("ledger", {"run": []}), self.calls)


class SettingTests(unittest.TestCase):
    def test_default_off_and_validated(self):
        defaults = json.loads((SERVICE / "scheduler-defaults.json").read_text())
        self.assertIs(False, defaults["merge_precheck"])
        config = host._config_module.defaults()
        config["scheduler"] = {**config["scheduler"], "merge_precheck": "yes"}
        with self.assertRaisesRegex(ValueError, "merge_precheck"):
            host._config_module.validate(config)
        self.assertIn("merge_precheck", host._config_module.LIVE_KEYS)


if __name__ == "__main__":
    unittest.main()
