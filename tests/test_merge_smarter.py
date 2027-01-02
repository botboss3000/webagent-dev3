"""Merged builds after 12-23 (build-service/README.md "Merged releases"): blame by failing test, survivors of a known
culprit merge with whatever waits, and the ahead-of-time check on this server that lets an unchecked set keep full size."""
import types
import unittest
from unittest.mock import patch

import test_merge_precheck as pre
import test_queue_merge as qm

host = qm.host
scheduler = qm.scheduler
TEST = "    #[test]\n    fn %s() {\n        %s\n    }\n"
LIB = "v3/crates/%s/src/lib.rs"


def settings(**values):
    return patch.dict(host.CONFIG["scheduler"], values)


class BlameTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of
    formed = qm.QueueMergeTests.formed

    def end_failed(self, group, blob, *tests):
        lines = "".join("test %s ... FAILED\n" % t for t in tests) + "\nfailures:\n" + "".join("    %s\n" % t for t in tests)
        self.runner.build = lambda *a: (_ for _ in ()).throw(RuntimeError("running 2 tests\n" + lines
                                                                         + "\ntest result: FAILED. 0 passed; 1 failed"))
        self.broker._run(group, blob)

    def test_the_member_that_adds_the_failing_test_is_blamed(self):
        # 071f244b: four members, one of them alone added the test that failed; the group was split in halves.
        jobs, group, blob = self.formed((LIB % "a", TEST % ("fresh", "assert!(false);")), (LIB % "c", TEST % ("other", "ok();")))
        self.end_failed(group, blob, "tests::fresh")
        self.assertEqual("failed", jobs[0]["status"])
        self.assertEqual(["tests::fresh"], jobs[0]["failing_tests"])
        self.assertNotIn(jobs[1]["status"], ("failed", "cancelled"))
        self.assertIsNone(jobs[1]["merge"]["cohort"])

    def test_an_old_test_or_two_owners_still_split(self):
        for failing in (("tests::unknown",), ("tests::fresh", "tests::other")):
            with self.subTest(failing=failing):
                self.broker.jobs.clear(); self.broker.active_jobs.clear(); self.pool.calls.clear()
                jobs, group, blob = self.formed((LIB % "a", TEST % ("fresh", "x();")), (LIB % "c", TEST % ("other", "y();")))
                self.end_failed(group, blob, *failing)
                self.assertFalse(any(j["status"] == "failed" for j in jobs))
                self.assertEqual({group["job_id"] + ":a", group["job_id"] + ":b"}, {j["merge"]["cohort"] for j in jobs})

    def test_only_added_or_rewritten_functions_count(self):
        base = {"v3/a.rs": (0, (TEST % ("same", "a();") + TEST % ("edited", "a();")).encode())}
        task = {"v3/a.rs": (0, (TEST % ("same", "a();") + TEST % ("edited", "b();") + TEST % ("added", "c();")).encode())}
        self.assertEqual({"edited", "added"}, scheduler.merge_changed_functions(base, task, ["v3/a.rs", "v3/gone.rs", "v3/x.md"]))

    def test_survivors_are_topped_up_with_a_waiting_release(self):
        jobs, group, blob = self.formed((LIB % "a", TEST % ("fresh", "x();")), (LIB % "c", "c1"))
        late = self.queued({LIB % "d": "d1"}, session="late")
        self.end_failed(group, blob, "tests::fresh")
        self.assertEqual([jobs[1]["job_id"], late["job_id"]], self.pool.calls[-1][1][0]["merge_members"])


class ClearedTests(unittest.TestCase):
    """12-23: steward-run-launch and stored-note-mask built alone for failures that were not theirs."""
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued

    def after(self, kind, other, round_=1, group=None, **merge):
        mine = self.queued({LIB % "a": "a1"}, session="m", merge={"round": round_, **merge})
        culprit = self.queued({LIB % "c": "c1"}, session="c")
        culprit["status"] = other
        self.broker.jobs["g"] = {"job_id": "g", "status": "failed", "failure_kind": kind, "finished_at": 5, **(group or {}),
                                 "merge_members": [mine["job_id"], culprit["job_id"]]}
        with self.broker.lock:
            self.broker._merge_clear()
        return mine["merge"]

    def test_a_known_or_withdrawn_culprit_clears_the_others(self):
        for other in ("failed", "cancelled"):
            self.assertEqual({"round": 1}, self.after("test", other, alone=True, cohort="g:b"))

    def test_live_source_that_changed_is_nobodys_fault(self):
        self.assertEqual({"round": 1}, self.after("input-drift", "queued", alone=True, cohort=None))

    def test_page_tests_that_ran_out_of_time_with_none_failing_blame_nobody(self):
        late = {"reason": "fixed build task timeout after 898s; stage frontend_tests; last test reported: x", "log": "ok\n✔ x (1ms)\n"}
        kept = {"round": 1, "alone": True}
        self.assertEqual({"round": 1}, self.after("contract", "queued", group=late, alone=True))
        # A failed page test in the log (aa2acbbc, 12-30), no log to judge by, or a time-out elsewhere: still suspect.
        for change in ({"log": "✔ x (1ms)\n✖ a street door (34147.5ms)\n"}, {"log": ""}, {"log": None},
                       {"reason": "fixed build task timeout after 898s; stage testing"}):
            self.assertEqual(kept, self.after("contract", "queued", group={**late, **change}, alone=True), change)
        self.assertEqual({"round": 3, "alone": True}, self.after("contract", "queued", 3, group=late, alone=True))

    def test_an_open_suspicion_and_the_round_limit_stay(self):
        kept = {"round": 1, "alone": True, "cohort": "g:b"}
        self.assertEqual(kept, self.after("test", "queued", alone=True, cohort="g:b"))
        self.assertEqual(kept, self.after("test", "completed", alone=True, cohort="g:b"))   # the other half passed: this one is suspect
        self.assertEqual({"round": 3, "alone": True}, self.after("test", "failed", round_=3, alone=True))


class PretestHereTests(unittest.TestCase):
    for _name in ("setUp", "tearDown", "queued", "start", "group_of", "building", "land", "tick", "checks"):
        locals()[_name] = getattr(pre.PrecheckTests, _name)
    del _name

    def here(self, outcome=None):
        calls = []

        def run(job, blob, extract):
            calls.append(host.release.entries(blob, host.context_digest))
            if outcome is not None:
                raise outcome
            return "passed here"
        self.runner.executor = types.SimpleNamespace(sidekick=lambda job: None, merge_precheck_here=run)
        return calls

    def four(self):
        return [self.queued({LIB % n: n + "1"}, session="s" + n, check_evidence=None) for n in "acd"] + [
            self.queued({"v3/crates/a/src/more.rs": "m"}, session="sm", check_evidence=None)]

    def begin(self):
        with pre.precheck_on(), patch.object(host.Broker, "_precheck_run", lambda *args: None):
            return self.start()

    def test_an_unchecked_set_that_passed_here_starts_at_full_size(self):
        calls, build = self.here(), self.building(claim="switched_off")
        with settings(merge_unchecked_max_members=2):
            jobs = self.four()
            self.tick()
            self.assertEqual(1, len(calls))
            self.assertEqual("server", self.checks()[0]["precheck_where"])
            self.land(build)
            self.begin()
        group = self.group_of(jobs[0])
        self.assertEqual([j["job_id"] for j in jobs], group["merge_members"])
        self.assertEqual(self.checks()[0]["job_id"], group["merge_precheck"])

    def test_without_a_pass_an_unchecked_group_keeps_the_small_size(self):
        self.here(host.executor_module.PrecheckInconclusive("stopped"))
        build = self.building(claim="switched_off")
        with settings(merge_unchecked_max_members=2):
            jobs = self.four()
            self.tick()
            self.land(build)
            self.begin()
        self.assertEqual([j["job_id"] for j in jobs[:2]], self.group_of(jobs[0])["merge_members"])

    def test_a_failure_here_fails_its_owner_before_the_build_starts(self):
        self.here(RuntimeError("running 1 test\ntest tests::fresh ... FAILED\n\nfailures:\n    tests::fresh\n\n"
                               "test result: FAILED. 0 passed; 1 failed"))
        build = self.building(claim="switched_off")
        with settings(merge_unchecked_max_members=2):
            good = self.queued({LIB % "a": "a1"}, session="g", check_evidence=None)
            bad = self.queued({LIB % "c": TEST % ("fresh", "x();")}, session="b", check_evidence=None)
            self.tick()
            self.assertEqual("queued", bad["status"])            # its base is not live yet
            self.land(build)
            self.begin()
        self.assertEqual("failed", bad["status"])
        self.assertNotEqual("failed", good["status"])

    def test_a_waiting_broker_install_comes_first(self):
        calls = self.here()
        self.building(claim="switched_off")
        event = host.threading.Event()
        self.broker._precheck_running = {"key": "k", "job": None, "event": event}
        with settings(merge_unchecked_max_members=2), patch.object(host.Broker, "_install_hold", lambda broker: "some-task"):
            self.four()
            self.tick()
        self.assertTrue(event.is_set())
        self.assertEqual([], calls)

    def test_the_switch_turns_it_off(self):
        calls = self.here()
        self.building(claim="switched_off")
        with settings(merge_unchecked_max_members=2, merge_precheck_here=False):
            self.four()
            self.tick()
        self.assertEqual(([], []), (calls, self.checks()))


class ExecutorHereTests(unittest.TestCase):
    def run_here(self, error, **job):
        ex = host.executor_module
        stub = types.SimpleNamespace(check=lambda *a: (_ for _ in ()).throw(error), sidekick_reason=str)
        return ex.Executor.merge_precheck_here(stub, job, b"", None)

    def test_only_confirmed_failures_count(self):
        inconclusive = host.executor_module.PrecheckInconclusive
        for error, job, expected in ((RuntimeError("could not compile `x`"), {}, RuntimeError),
                                     (RuntimeError("test result: FAILED"), {"test_rerun": {"recheck": "failed"}}, RuntimeError),
                                     (RuntimeError("test result: FAILED"), {}, inconclusive), (OSError("reset"), {}, inconclusive),
                                     (PermissionError("stopped"), {}, PermissionError)):
            with self.subTest(error=error, job=job), self.assertRaises(expected) as caught:
                self.run_here(error, **job)
            self.assertIs(expected, type(caught.exception))


if __name__ == "__main__":
    unittest.main()
