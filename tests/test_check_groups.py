"""Checks of several sessions together (build-service/README.md, scheduler.check_merge_max_members): real tasks, drafts,
queue passes and merges; only the compiler is a stand-in that reads the merged source it is given."""
import json
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
import test_scheduler_broker as brokers
from test_queue_merge import CRATES, Recorder

host = fixtures.host


class CheckGroupTests(unittest.TestCase):
    _base = brokers.SchedulerBrokerTests
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin

    def setUp(self):
        self._base.setUp(self)
        self.runner.blob = fixtures.context(extra={**CRATES, "v3/crates/a/src/x.rs": "1\n2\n3\n4\n5\n6\n",
                                                  "v3/src/named_tests.rs": "".join("fn %s_works() {}\n" % c for c in "abcdx")})
        for target in (patch.object(host.Broker, "_audit_config", lambda self: None),
                       patch.object(host.Broker, "_checkout_live", lambda self: None),
                       patch.object(host.Broker, "_remove_job_containers", lambda self, job_id: True),
                       patch.dict(host.CONFIG["scheduler"], {"max_rust_checks": 1, "max_phases": 8, "check_merge_max_members": 3})):
            target.start(); self.addCleanup(target.stop)
        self.broker.resources.enabled = True
        self.broker.pool = self.pool = Recorder()
        self.runs, self.verdict = [], None
        self.runner.executor.check = self.compiler
        self.items = {}

    # --- stand-in compiler: one call per job, told by self.verdict(job, files) -> {part: status} or an exception
    def compiler(self, job, blob, task, timeout, extract):
        files = {name: body.decode() for name, (_, body) in host.release.entries(blob, host.context_digest).items()}
        self.runs.append((job, task, files))
        found = self.verdict(job, files) if self.verdict else None
        if isinstance(found, Exception): raise found
        if task != "combined": return "test tests::x ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored\n"
        rows = job["check_parts_result"] = [{"part": p, "status": (found or {}).get(p, "passed"), "seconds": 1,
                                             **({"tests_compiled": True} if p.startswith("compile:") else {})} for p in job["check_parts"]]
        bad = [row for row in rows if row["status"] not in ("passed", "reused")]
        if bad:
            error = RuntimeError((found or {}).get("text", "test tests::x ... FAILED") + "\nFailed parts: " + ", ".join(r["part"] for r in bad))
            error.parts_decided = True; raise error
        return "ok\n"

    def draft(self, name, edits):
        item = self.items[name] = self.begin(name); tree = Path(item["workspace_path"]).parent
        for path, text in edits.items(): (tree / path).write_text(text)
        return item

    def check(self, name, kind="test", **extra):
        item = self.items[name]; tree = Path(item["workspace_path"]).parent
        digest = self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        self.count = getattr(self, "count", 0) + 1
        reply = self.call("build_work", {"action": "check", "task_id": item["task_id"], "check": kind, "expected_inputs_sha256": digest,
                                         "timeout_seconds": 600, "request_id": "group-check-%04d" % self.count, **extra})
        return self.broker.jobs[reply["job_id"]]

    def wait_behind(self):
        """Another task's running check fills the only place."""
        self.draft("blocker-task", {"v3/crates/d/src/lib.rs": "pub fn d() { 9; }\n"})
        return self.check("blocker-task", test_filter="d_works")

    def three(self):
        """Blocker running; a and c wait. Returns (blocker, a, c)."""
        blocker = self.wait_behind()
        self.draft("task-aaaa", {"v3/crates/a/src/lib.rs": "pub fn a() { 1; }\n"})
        self.draft("task-cccc", {"v3/crates/c/src/lib.rs": "pub fn c() { 1; }\n"})
        return blocker, self.check("task-aaaa", test_filter="a_works"), self.check("task-cccc", "check")

    def drain(self, limit=20):
        """Run what the pool was given, in order, as its threads would."""
        while self.pool.calls and limit:
            limit -= 1
            name, args = self.pool.calls.pop(0)
            getattr(self.broker, name)(*args)

    def end(self, job):
        """Only this running check ends."""
        name, args = self.pool.calls.pop(0); self.assertIs(job, args[0]); self.broker._execute_check(*args)

    def group(self):
        return next(j for j in self.broker.jobs.values() if j.get("check_task") == "check_group")

    def test_waiting_checks_build_once_and_each_gets_its_own_verdict(self):
        blocker, a, c = self.three()
        self.end(blocker)
        group = self.group()
        self.assertEqual(("queued", "queued"), (a["status"], c["status"]))
        self.assertIn("together with task-cccc", a["waiting_reason"])
        self.assertEqual({group["job_id"]}, self.broker.active_jobs)
        self.assertEqual(0, host.scheduler_module.audit_load([a, c], self.broker.active_jobs, time.time())[0])
        self.drain()
        self.assertEqual(2, len(self.runs))                                    # the blocker, then one build for both
        job, task, files = self.runs[1]
        self.assertEqual(("combined", ["test:a_works", "compile:default"]), (task, job["check_parts"]))
        self.assertEqual(("pub fn a() { 1; }\n", "pub fn c() { 1; }\n"), (files["v3/crates/a/src/lib.rs"], files["v3/crates/c/src/lib.rs"]))
        self.assertEqual("completed", group["status"])
        for mine, other in ((a, "task-cccc"), (c, "task-aaaa")):
            self.assertEqual("completed", mine["status"], mine.get("reason"))
            self.assertIn("passed together with " + other, mine["reason"])
            self.assertEqual({"job_id": group["job_id"], "with": [other]}, mine["check_result"]["checked_together"])
            self.assertEqual(group["started_at"], mine["started_at"])          # its time is the shared run's, not 0 s
            self.assertNotIn("verification_cache", mine)                        # no certificate for its own inputs
            self.assertEqual("passed", self.broker._view(mine)["check_group"]["outcome"])
        self.assertTrue(c["tests_compiled"]); self.assertEqual(set(), self.broker.active_jobs)

    def test_a_pass_is_check_evidence_for_finish_and_says_with_whom(self):
        blocker, a, c = self.three(); self.end(blocker); self.drain()
        reply = self.call("build_work", {"action": "finish", "task_id": self.items["task-cccc"]["task_id"], "if_checked": True,
                                         "expected_inputs_sha256": c["inputs_sha256"]})
        evidence = self.broker.jobs[reply["job_id"]]["check_evidence"]
        self.assertEqual((c["job_id"], "compile", ["task-aaaa"]), (evidence["job_id"], evidence["route"], evidence["passed_together_with"]))

    def test_a_check_that_starts_at_once_or_leaves_a_place_free_runs_alone(self):
        self.draft("task-aaaa", {"v3/crates/a/src/lib.rs": "pub fn a() { 1; }\n"})
        first = self.check("task-aaaa", test_filter="a_works")
        self.assertEqual("running", first["status"])
        with patch.dict(host.CONFIG["scheduler"], {"max_rust_checks": 3}):
            for name in ("task-bbbb", "task-cccc"):
                self.draft(name, {}); self.check(name, test_filter="x_works")
        self.assertFalse([j for j in self.broker.jobs.values() if j.get("check_task") == "check_group"])

    def test_suites_lints_held_checks_and_the_setting_keep_checks_apart(self):
        parts = self.broker._check_group_parts
        base = {"operation": "check", "check_task": "test"}
        for job in (base, {**base, "test_filter": "tests::"}, {**base, "check_task": "clippy"}, {**base, "check_task": "crate"},
                    {**base, "check_task": "ui_test"}, {**base, "check_task": "check", "check_source": "published"},
                    {**base, "check_task": "check", "feature_profile": "light"}):
            self.assertIsNone(parts(job), job)
        blocker, a, c = self.three()
        held = lambda broker, job: "paused" if job is c else None
        with patch.object(host.Broker, "_check_held", held): self.end(blocker)
        self.assertEqual(("running", "queued"), (a["status"], c["status"])); self.assertNotIn("check_group", c)
        self.assertEqual("paused", c["waiting_reason"])

    def test_a_light_build_runs_alone_and_the_others_still_share_one(self):
        blocker, a, c = self.three()
        self.draft("task-light", {"v3/crates/b/src/lib.rs": "pub fn b() { 1; }\n"})
        light = self.check("task-light", "check", feature_profile="light")
        self.end(blocker)
        self.assertNotIn("together", light.get("waiting_reason") or "")
        self.drain()
        self.assertEqual(["task-cccc"], a["check_result"]["checked_together"]["with"])
        self.assertEqual(["completed"] * 3, [job["status"] for job in (a, c, light)], light.get("reason"))
        self.assertNotIn("checked_together", light["check_result"])
        self.assertFalse([job for job in (a, c, light) if job.get("check_alone")])

    def test_one_is_off(self):
        blocker, a, c = self.three()
        with patch.dict(host.CONFIG["scheduler"], {"check_merge_max_members": 1}): self.end(blocker)
        self.assertEqual(("running", "queued"), (a["status"], c["status"]))

    def test_a_free_sidekick_takes_a_filtered_check_alone(self):
        blocker, a, c = self.three()
        self.runner.executor.tests_for_sidekick = lambda job: True
        self.addCleanup(delattr, self.runner.executor, "tests_for_sidekick")
        blocker["sidekick"] = {"decision": "started"}
        self.assertFalse(self.broker._sidekick_takes(a))                        # in use: it would not start there
        self.end(blocker)
        self.assertEqual("running", a["status"])

    def test_conflicting_drafts_are_never_combined_and_keep_their_own_turn(self):
        blocker = self.wait_behind()
        for name, text in (("task-aaaa", "one\n2\n3\n4\n5\n6\n"), ("task-bbbb", "uno\n2\n3\n4\n5\n6\n"), ("task-cccc", "1\n2\n3\n4\n5\nsix\n")):
            self.draft(name, {"v3/crates/a/src/x.rs": text})
        a, b, c = (self.check(n, test_filter="a_works") for n in ("task-aaaa", "task-bbbb", "task-cccc"))
        self.end(blocker); self.drain()
        self.assertEqual("one\n2\n3\n4\n5\nsix\n", self.runs[1][2]["v3/crates/a/src/x.rs"])   # both edits of one file
        self.assertEqual(["completed"] * 3, [j["status"] for j in (a, b, c)])
        self.assertEqual(["task-cccc"], a["check_group"]["with"])
        self.assertNotIn("check_group", b); self.assertIn("does not fit", b["check_group_history"][0]["ended"])
        self.assertEqual("uno\n2\n3\n4\n5\n6\n", self.runs[2][2]["v3/crates/a/src/x.rs"])      # its own draft, alone

    def test_a_failed_test_blames_nobody_the_asker_runs_alone_and_the_other_passes(self):
        blocker, a, c = self.three()
        place = a["created_at"]
        self.verdict = lambda job, files: {"test:a_works": "failed"} if job.get("check_group_members") else None
        self.end(blocker); self.drain()
        self.assertEqual(("completed", "completed"), (a["status"], c["status"]))
        self.assertIn("together", c["reason"]); self.assertNotIn("together", a["reason"])
        self.assertTrue(a["check_alone"]); self.assertEqual(place, a["created_at"])
        self.assertEqual(3, len(self.runs)); self.assertIs(a, self.runs[2][0])
        self.assertEqual("failed", self.group()["status"]); self.assertNotIn("failure_kind", a)

    COMPILE = ("error[E0308]: mismatched types\n --> crates/%s/src/lib.rs:1:1\n  |\n1 | broken\n  |\n"
               "error: could not compile `crate-%s` (lib) due to 1 previous error")

    def broken(self, crate, text=None):
        found = {"test:a_works": "not_run", "compile:default": "failed", "text": text or self.COMPILE % (crate, crate)}
        return lambda job, files: found if job.get("check_group_members") else None

    def test_a_compile_error_built_only_from_one_draft_ends_that_check_with_its_own_output(self):
        blocker, a, c = self.three(); self.verdict = self.broken("c")
        self.end(blocker); self.drain()
        self.assertEqual("failed", c["status"]); self.assertEqual("compile", c["failure_kind"])
        self.assertIn("mismatched types", c["log"]); self.assertNotIn("crates/a", c["log"])
        self.assertEqual("completed", a["status"]); self.assertIs(a, self.runs[-1][0]); self.assertTrue(a["check_alone"])

    def test_a_compile_error_the_combination_could_cause_blames_nobody(self):
        blocker = self.wait_behind()
        self.draft("task-aaaa", {"v3/crates/a/src/lib.rs": "pub fn renamed() {}\n"})
        self.draft("task-bbbb", {"v3/crates/b/src/lib.rs": "pub fn b() { crate_a::a(); }\n"})    # b depends on a
        a, b = self.check("task-aaaa", test_filter="a_works"), self.check("task-bbbb", "check")
        self.verdict = self.broken("b")
        self.end(blocker); self.drain()
        self.assertEqual(("completed", "completed"), (a["status"], b["status"]))                  # each alone
        self.assertEqual(4, len(self.runs)); self.assertTrue(a["check_alone"] and b["check_alone"])

    def test_a_result_without_part_verdicts_counts_for_nobody(self):
        blocker, a, c = self.three()
        self.verdict = lambda job, files: ValueError("Check changed its captured application inputs") if job.get("check_group_members") else None
        self.end(blocker); self.drain()
        self.assertEqual(["completed"] * 2, [a["status"], c["status"]]); self.assertEqual(4, len(self.runs))

    def cancel(self, job):
        return self.call("v3_build_cancel", {"job_id": job["job_id"], "request_id": "cancel-" + job["job_id"][:8], "expected_job_ids": [job["job_id"]]})

    def test_cancelling_one_leaves_the_others_and_cancelling_all_stops_the_run(self):
        blocker, a, c = self.three(); self.end(blocker)
        event = self.broker.job_cancellations[self.group()["job_id"]]
        self.cancel(a)
        self.assertEqual("cancelled", a["status"]); self.assertFalse(event.is_set())
        self.drain()
        self.assertEqual(("cancelled", "completed"), (a["status"], c["status"])); self.assertEqual(2, len(self.runs))

    def test_the_run_stops_when_nobody_waits_for_it(self):
        blocker, a, c = self.three(); self.end(blocker)
        event = self.broker.job_cancellations[self.group()["job_id"]]
        self.cancel(a); self.cancel(c)
        self.assertTrue(event.is_set()); self.drain()
        self.assertEqual("cancelled", self.group()["status"]); self.assertEqual(1, len(self.runs))
        self.assertEqual(set(), self.broker.active_jobs)

    def test_an_edit_during_the_run_makes_only_that_check_stale(self):
        blocker, a, c = self.three(); self.end(blocker)
        def edit(job, files):
            (Path(self.items["task-aaaa"]["workspace_path"]).parent / "v3/crates/a/src/lib.rs").write_text("later\n")
        self.verdict = edit; self.drain()
        self.assertEqual(("stale", "completed"), (a["status"], c["status"]))

    def test_a_stop_for_a_release_gives_everyone_their_place_back(self):
        blocker, a, c = self.three(); self.end(blocker); places = (a["created_at"], c["created_at"])
        group = self.group()
        self.broker._preempt_checks([group["job_id"]], {"job_id": "r" * 36, "task_id": "rel"})
        name, args = self.pool.calls.pop(0); getattr(self.broker, name)(*args)
        self.assertEqual("cancelled", group["status"])
        self.assertEqual(places, (a["created_at"], c["created_at"]))
        self.assertNotIn("check_alone", a)                                      # nothing failed: they may share again
        self.drain(); self.assertEqual(["completed"] * 2, [a["status"], c["status"]])

    def test_checks_stopped_together_wait_until_that_release_switches(self):
        """#422 for a combined run: started again at once, the same release would stop them at its next big phase."""
        blocker, a, c = self.three(); self.end(blocker); group = self.group()
        release = self.broker.jobs["r" * 36] = {"job_id": "r" * 36, "task_id": "rel", "operation": "build_deploy", "status": "running", "created_at": 1.}
        self.broker._preempt_checks([group["job_id"]], release)
        name, args = self.pool.calls.pop(0); getattr(self.broker, name)(*args)
        self.assertEqual([], self.pool.calls)                                   # nothing started again beside that release
        for job in (a, c):
            self.assertEqual(("queued", release["job_id"]), (job["status"], job["preemptions"][-1]["by"]))
            self.assertIn("phase", job["preemptions"][-1])
            self.assertIn("stopped for release rrrrrrrr (task rel)", job["waiting_reason"])
        self.assertEqual({a["job_id"], c["job_id"]}, self.broker.resources.stopped_checks(release["job_id"]))
        release["effects_started"] = True
        with self.broker.lock: self.broker._start_next()
        self.drain(); self.assertEqual(["completed"] * 2, [a["status"], c["status"]])

    def test_a_long_shared_run_does_not_cost_a_check_its_release(self):
        blocker = self.wait_behind()
        self.draft("task-aaaa", {"v3/crates/a/src/lib.rs": "pub fn a() { 1; }\n"}); a = self.check("task-aaaa", test_filter="a_works")
        item = self.draft("task-cccc", {"v3/crates/c/src/lib.rs": "pub fn c() { 1; }\n"}); c = self.check("task-cccc", "check", then_release=True)
        def long(job, files):
            if job.get("check_task") == "check_group": job["started_at"] -= 5000  # far past the member's own 600 s + 300 s
        self.verdict = long; seen = []
        result = self.broker._check_group_result
        def looked(job, together):
            log = result(job, together)
            if job is c: seen.append((c["status"], self.broker._then_release_due(time.time())))
            return log
        with patch.object(self.broker, "_then_release_pass", lambda: None), patch.object(self.broker, "_check_group_result", looked):
            self.end(blocker)
            execute = self.broker._execute_check
            def before(*call, **more):
                if call[0] is c: seen.append((c["status"], self.broker._then_release_due(time.time())))
                return execute(*call, **more)
            with patch.object(self.broker, "_execute_check", before): self.drain()
        self.assertEqual([("running", ([], []))] * 2, seen)                     # looked at before and while its result is recorded
        self.assertEqual("completed", c["status"]); self.assertEqual(self.group()["started_at"], c["started_at"])
        submits, notes = self.broker._then_release_due(time.time())
        self.assertEqual(([c["job_id"]], []), ([job["job_id"] for _item, job in submits], notes)); self.assertEqual("open", item["status"])

    def test_a_restart_in_the_middle_ends_the_group_and_runs_the_checks_again(self):
        blocker, a, c = self.three(); self.end(blocker); group = self.group()
        records = {j["job_id"]: json.loads((self.broker.state / (j["job_id"] + ".json")).read_text()) for j in (a, c, group)}
        self.assertEqual(("queued", "running"), (records[a["job_id"]]["status"], records[group["job_id"]]["status"]))
        self.broker.shutdown()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", lambda **k: Recorder()):
            fresh = self.broker = host.Broker(self.broker.state, self.runner)   # tearDown stops it
        fresh.scheduler.mode = "enforce"; fresh.resources.enabled = True
        self.assertEqual("cancelled", fresh.jobs[group["job_id"]]["status"])
        again = [fresh.jobs[j["job_id"]] for j in (a, c)]
        with fresh.lock: fresh._start_next()
        self.assertEqual([a["created_at"], c["created_at"]], [j["created_at"] for j in again])
        self.assertTrue(all(j["status"] in ("queued", "running") for j in again), [j.get("reason") for j in again])
        self.assertEqual(group["job_id"], again[0]["check_group_history"][0]["job_id"])

    def test_the_setting_is_live_bounded_and_on_by_default(self):
        config = host._config_module
        self.assertEqual(3, config.scheduler_defaults()["check_merge_max_members"])
        self.assertIn("check_merge_max_members", config.LIVE_KEYS)
        source = Path(config.__file__).read_text()
        self.assertIn('not 1<=policy.get("check_merge_max_members",3)<=6', source)


if __name__ == "__main__":
    unittest.main()
