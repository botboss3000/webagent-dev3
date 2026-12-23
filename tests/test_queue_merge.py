"""Merged releases (build-service/README.md "Merged releases"): grouping queued Rust releases into one build.

Every case of the design's test list: selection (disjoint paths, two per session, size, late arrivals wait),
switch off builds exactly as before, member records never carry another member's paths or log, a pinned failure
fails only its member while the others wait quietly, the dependency rule, unpinned bisect and the round limit,
cancel, success with per-member closeouts, broker restart mid-group, the quiet monitor and the settings."""
import copy
import importlib.util
import json
import os
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
scheduler = host.scheduler_module
SERVICE = Path(__file__).resolve().parents[1] / "build-service"

CRATES = {
    "v3/crates/a/Cargo.toml": '[package]\nname = "crate-a"\n',
    "v3/crates/a/src/lib.rs": "pub fn a() {}\n",
    "v3/crates/b/Cargo.toml": '[package]\nname = "crate-b"\n[dependencies]\ncrate-a = { path = "../a" }\n',
    "v3/crates/b/src/lib.rs": "pub fn b() {}\n",
    "v3/crates/c/Cargo.toml": '[package]\nname = "crate-c"\n',
    "v3/crates/c/src/lib.rs": "pub fn c() {}\n",
    "v3/crates/d/Cargo.toml": '[package]\nname = "crate-d"\n',
    "v3/crates/d/src/lib.rs": "pub fn d() {}\n",
    "v3/README.md": "baseline",
}


def merge_on(size=4):
    # Releases without a passed check stay out here; test_merge_unchecked.py covers them.
    return patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": True, "merge_max_members": size,
                                                 "merge_unchecked_max_members": 1})


class Recorder:
    """Stands in for the job pool: records what would start, runs nothing."""
    def __init__(self):
        self.calls = []

    def submit(self, fn, *args):
        self.calls.append((getattr(fn, "__name__", str(fn)), args))

    def shutdown(self, *args, **kwargs):
        pass


REAL_POOL = host.concurrent.futures.ThreadPoolExecutor


def job_pool(recorder):
    """The broker's job pool records instead of running; every other thread pool stays real."""
    return lambda *args, **kwargs: recorder if kwargs.get("thread_name_prefix") == "job-runner" else REAL_POOL(*args, **kwargs)


class QueueMergeTests(unittest.TestCase):
    def setUp(self):
        self.temp = fixtures.tempfile.TemporaryDirectory()
        self.state = Path(self.temp.name) / "jobs"
        self.runner = fixtures.FakeRunner()
        self.base = fixtures.context(extra=CRATES)
        self.runner.blob = self.base
        for target in (patch.object(host.Broker, "_audit_config", lambda self: None),
                       patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": ""}), merge_on()):
            target.start()
            self.addCleanup(target.stop)
        os.environ.pop("WEBAGENT_BUILD_CONFIG", None)
        self.broker = host.Broker(self.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.pool = Recorder()
        self.broker.pool = self.pool
        self.count = 0

    def tearDown(self):
        self.broker.shutdown()
        self.temp.cleanup()

    def queued(self, edits, session="session-one", **extra):
        job_id = str(uuid.uuid4())
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "base.tar").write_bytes(self.base)
        (folder / "task.tar").write_bytes(fixtures.context(extra={**CRATES, **edits}))
        self.count += 1
        job = {"job_id": job_id, "request_key": "fixture-" + job_id, "status": "queued", "phase": "waiting",
               "operation": "build_deploy", "isolated": True, "created_at": self.count, "user_id": "fixture-user",
               "workspace": str(uuid.uuid5(uuid.NAMESPACE_URL, session)), "access_fingerprint": "f" * 64, "lease_until": time.time() + 600,
               "check_evidence": {"status": "passed"}, "images": {}, "log": "", "task_id": "task-" + str(self.count),
               **extra}
        self.broker.jobs[job_id] = job
        return job

    def start(self):
        with self.broker.lock:
            self.broker._start_next()
        return self.pool.calls

    def group_of(self, job):
        return self.broker.jobs[job["merge"]["group"]]

    def formed(self, *edits):
        jobs = [self.queued({path: body}, session="session-%d" % index) for index, (path, body) in enumerate(edits)]
        with merge_on():
            self.start()
        group = self.group_of(jobs[0])
        blob = (self.state / group["job_id"] / "candidate.tar").read_bytes()
        return jobs, group, blob

    # Selection

    def test_group_takes_disjoint_checked_releases_two_per_session_up_to_size(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "pub fn a() { 1; }\n"}, session="one")
        b = self.queued({"v3/crates/b/src/lib.rs": "pub fn b() { 1; }\n"}, session="one")
        c = self.queued({"v3/crates/c/src/lib.rs": "pub fn c() { 1; }\n"}, session="one")    # third of its session
        d = self.queued({"v3/crates/a/src/lib.rs": "pub fn a() { 2; }\n"}, session="two")    # overlaps a
        e = self.queued({"v3/crates/d/Cargo.toml": '[package]\nname = "crate-d"\nversion = "2"\n'},
                        session="three", check_evidence=None)                               # never checked
        f = self.queued({"v3/crates/d/src/lib.rs": "pub fn d() { 1; }\n"}, session="four")
        g = self.queued({"v3/README.md": "late"}, session="five")                           # past the size
        with merge_on(size=3):
            calls = self.start()
        self.assertEqual(1, len(calls))
        group = calls[0][1][0]
        self.assertEqual([a["job_id"], b["job_id"], f["job_id"]], group["merge_members"])
        self.assertEqual(scheduler.MERGE_GROUP_OWNER, group["user_id"])
        self.assertIsNone(group["task_id"])
        for member in (a, b, f):
            self.assertEqual(("running", "batched_waiting"), (member["status"], member["phase"]))
            self.assertEqual({"group": group["job_id"], "size": 3, "route": "test"}, member["merge"])
        for other in (c, d, e, g):
            self.assertEqual(("queued", "waiting"), (other["status"], other["phase"]))
            self.assertNotIn("merge", other)
        released = host.release.entries(calls[0][1][1], host.context_digest)
        self.assertEqual(b"pub fn a() { 1; }\n", released["v3/crates/a/src/lib.rs"][1])
        self.assertEqual(b"pub fn d() { 1; }\n", released["v3/crates/d/src/lib.rs"][1])
        # A release queued after the group formed never joins it; the build slot stays with the group.
        late = self.queued({"v3/crates/c/src/lib.rs": "late"}, session="six")
        with merge_on(size=6):
            self.start()
        self.assertEqual([a["job_id"], b["job_id"], f["job_id"]], group["merge_members"])
        self.assertEqual(("queued", "waiting"), (late["status"], late["phase"]))
        self.assertEqual(1, len(self.pool.calls))

    def test_switch_off_builds_the_head_alone_as_before(self):
        for settings in (None, {"merge_queued_releases": False}, {"merge_queued_releases": True, "merge_max_members": 1}):
            self.pool.calls.clear()
            self.broker.jobs.clear()
            self.broker.active_jobs.clear()
            a = self.queued({"v3/crates/a/src/lib.rs": "a1"})
            b = self.queued({"v3/crates/b/src/lib.rs": "b1"}, session="other")
            with patch.dict(host.CONFIG["scheduler"], settings or {}):
                if settings is None:  # the installed settings without the keys: the reviewed default, off
                    host.CONFIG["scheduler"].pop("merge_queued_releases")
                    host.CONFIG["scheduler"].pop("merge_max_members")
                calls = self.start()
            self.assertEqual(1, len(calls))
            self.assertIs(a, calls[0][1][0])
            self.assertNotIn("merge", a)
            self.assertNotIn("merge", b)
            self.assertEqual(("queued", "waiting"), (b["status"], b["phase"]))
            self.assertFalse([j for j in self.broker.jobs.values() if j.get("merge_members")])

    def test_setting_is_read_at_each_decision(self):
        live = {"scheduler": {"merge_queued_releases": False, "merge_max_members": 4}}
        os.environ["WEBAGENT_BUILD_CONFIG"] = "/etc/webagent/development/build-service.json"
        with patch.object(host._config_module, "load", lambda: copy.deepcopy(live)):
            self.assertEqual((False, 4), self.broker._merge_policy())
            live["scheduler"]["merge_queued_releases"] = True
            self.assertEqual((True, 4), self.broker._merge_policy())
        with patch.object(host._config_module, "load", side_effect=ValueError("Configuration raced an edit")):
            self.assertEqual((False, 1), self.broker._merge_policy())

    # Records

    def test_member_records_name_no_other_member_path_or_log(self):
        jobs, group, _ = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/b/src/lib.rs", "b1"),
                                     ("v3/crates/c/src/lib.rs", "c1"))
        group["log"] = "SHARED-GROUP-LOG"
        for member in jobs:
            text = json.dumps(member)
            self.assertEqual([p for p in member["changed_paths"]], member["changed_paths"])
            self.assertEqual(1, len(member["changed_paths"]))
            for other in jobs:
                if other is not member:
                    self.assertNotIn(other["job_id"], text)
                    self.assertNotIn(other["changed_paths"][0].removeprefix("v3/"), text)
            self.assertNotIn("SHARED-GROUP-LOG", text)
            self.assertNotIn("batch_parent", member)

    # Failures

    def compile_error(self, crate_path, other_path):
        return RuntimeError("warning: unused variable\n --> %s:1:1\n\nerror[E0308]: mismatched types\n --> %s:1:5\n  |\n"
                            "1 | broken\n\nerror: could not compile `crate-a` (lib) due to 1 previous error"
                            % (other_path, crate_path))

    def test_pinned_compile_failure_fails_only_its_member_and_others_rebuild_quietly(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        a, c = jobs
        error = self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs")
        self.runner.build = lambda *args: (_ for _ in ()).throw(error)
        self.broker._run(group, blob)
        self.assertEqual("failed", group["status"])
        self.assertEqual("failed", a["status"])
        self.assertIn("crate-a", a["reason"])
        self.assertIn("crates/a/src/lib.rs", a["log"])
        self.assertNotIn("crates/c", json.dumps(a))
        # The other member never reached a terminal status and heard nothing of a's failure.
        self.assertEqual(group["job_id"] + ":rest", c["merge"]["cohort"])
        self.assertEqual(1, c["merge"]["round"])
        self.assertNotIn("crate-a", json.dumps(c))
        self.assertNotIn("reason", c)
        # It rebuilt at once (alone: nobody else shares its cohort), as an ordinary release.
        self.assertIs(c, self.pool.calls[-1][1][0])

    def test_same_crate_compile_error_pins_the_member_that_changed_the_error_file(self):
        # FIRST MERGE 1148968f: both members changed the root crate; the error was in a file only one of them changed.
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/a/src/extra.rs", "a2"))
        a, b = jobs
        error = RuntimeError("warning: unused import\n --> crates/a/src/extra.rs:1:1\n\n"
                             "error[E0599]: no method named `register_agent` found\n --> crates/a/src/lib.rs:17:15\n  |\n"
                             "help: a similar method\n --> crates/a/src/extra.rs:3:5\n\n"
                             "error: could not compile `crate-a` (lib test) due to 1 previous error")
        self.runner.build = lambda *args: (_ for _ in ()).throw(error)
        self.broker._run(group, blob)
        self.assertEqual("failed", a["status"])
        self.assertIn("crates/a/src/lib.rs", a["log"])
        self.assertNotIn("extra.rs", json.dumps(a))                 # never the other member's file
        self.assertEqual(group["job_id"] + ":rest", b["merge"]["cohort"])
        self.assertNotIn("reason", b)
        self.assertIs(b, self.pool.calls[-1][1][0])                  # rebuilds once without a, at once

    def test_same_crate_error_in_a_file_nobody_changed_still_splits(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/a/src/extra.rs", "a2"))
        error = RuntimeError("error[E0425]: cannot find value\n --> crates/a/src/other.rs:2:1\n\n"
                             "error: could not compile `crate-a` (lib) due to 1 previous error")
        self.runner.build = lambda *args: (_ for _ in ()).throw(error)
        self.broker._run(group, blob)
        self.assertEqual({group["job_id"] + ":a", group["job_id"] + ":b"}, {j["merge"]["cohort"] for j in jobs})
        self.assertFalse(any(j["status"] == "failed" for j in jobs))

    def test_file_attribution_needs_one_owner_for_every_error_file(self):
        own = {"x": ["v3/src/a.rs"], "y": ["v3/src/b.rs"]}
        self.assertEqual("x", scheduler.merge_attribute_files({"v3/src/a.rs"}, own))
        self.assertIsNone(scheduler.merge_attribute_files({"v3/src/a.rs", "v3/src/b.rs"}, own))   # two owners
        self.assertIsNone(scheduler.merge_attribute_files({"v3/src/a.rs", "v3/src/c.rs"}, own))   # one unowned
        self.assertIsNone(scheduler.merge_attribute_files(set(), own))
        self.assertEqual({"v3/crates/x/src/s.rs"},
                         scheduler.merge_error_files("error[E1]: e\n --> src/../crates/x/src/s.rs:1:1\n"
                                                     "warning: w\n --> src/w.rs:1:1"))

    def test_failing_test_in_unchanged_crate_pins_the_member_it_depends_on(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"),
                                        ("v3/crates/d/src/lib.rs", "d1"))
        a, c, d = jobs

        def failing_suite(*args):
            self.runner.job_context.job["test_rerun"] = {"failed_step": "tests/crate_b-0123456789abcdef"}
            raise RuntimeError("running 1 test\ntest tests::x ... FAILED\n\nfailures:\n    tests::x\n\n"
                               "test result: FAILED. 0 passed; 1 failed")
        self.runner.job_context = fixtures.SimpleNamespace(job=group, event=None)
        self.runner.build = failing_suite
        self.broker._run(group, blob)
        self.assertEqual("test", group["failure_kind"])
        self.assertEqual("failed", a["status"])
        self.assertEqual(["tests::x"], a["failing_tests"])
        self.assertIn("test result: FAILED", a["log"])
        self.assertEqual({"queued", "running"} >= {c["status"], d["status"]}, True)
        self.assertEqual(group["job_id"] + ":rest", d["merge"]["cohort"])
        # c and d rebuild together, without a.
        self.assertEqual([c["job_id"], d["job_id"]], self.pool.calls[-1][1][0]["merge_members"])

    def test_unpinned_failure_bisects_and_rounds_end_in_single_builds(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/b/src/lib.rs", "b1"),
                                        ("v3/crates/c/src/lib.rs", "c1"), ("v3/crates/d/src/lib.rs", "d1"))
        self.runner.build = lambda *args: (_ for _ in ()).throw(RuntimeError("error[E0463]: can't find crate"))
        self.broker._run(group, blob)
        self.assertEqual(["queued", "queued", "queued", "queued"][:2], [j["status"] for j in jobs[2:]])
        self.assertEqual({group["job_id"] + ":a"}, {j["merge"]["cohort"] for j in jobs[:2]})
        self.assertEqual({group["job_id"] + ":b"}, {j["merge"]["cohort"] for j in jobs[2:]})
        self.assertFalse(any(j["status"] in ("failed", "cancelled") for j in jobs))
        # The first half builds next, on its own; the second half waits for it.
        second = self.pool.calls[-1][1][0]
        self.assertEqual([jobs[0]["job_id"], jobs[1]["job_id"]], second["merge_members"])
        # At the round limit the remaining members fall back to single builds.
        second["merge_round"] = scheduler.MERGE_MAX_ROUNDS - 1
        with self.broker.lock:
            second.update(status="failed", failure_kind="compile")
            self.broker._merge_failed(second, RuntimeError("error[E0463]: can't find crate"))
        self.assertTrue(all(j["merge"].get("alone") for j in jobs[:2]))
        self.assertFalse(scheduler.merge_eligible(jobs[0]))

    def test_a_failure_that_is_not_compile_or_test_retries_each_member_alone(self):
        """12-22: a packaging or candidate failure used to retry the same group, so one bad change failed it again."""
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/b/src/lib.rs", "b1"))
        with self.broker.lock:
            group.update(status="failed", failure_kind="packaging")
            for job in jobs:
                job["status"] = "running"
            self.broker._merge_failed(group, RuntimeError("image packaging failed"))
        self.assertEqual(["queued", "queued"], [j["status"] for j in jobs])
        self.assertTrue(all(j["merge"].get("alone") for j in jobs))
        self.assertFalse(any(scheduler.merge_eligible(j) for j in jobs))
    def test_member_cancel_stops_the_group_before_effects_and_the_rest_rebuild(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        a, c = jobs
        trusted = {"user_id": "fixture-user", "session_id": a["workspace"], "lease_until": time.time() + 60,
                   "access_fingerprint": "f" * 64}
        self.broker.handle({"id": "cancel", "name": "v3_build_cancel", "trusted": trusted, "workspace": a["workspace"],
                            "arguments": {"job_id": a["job_id"], "request_id": "cancel-a", "expected_job_ids": [a["job_id"]]}})
        self.assertTrue(self.broker.job_cancellations[group["job_id"]].is_set())
        self.broker._run(group, blob)
        self.assertEqual("cancelled", a["status"])
        self.assertEqual("cancelled", group["status"])
        self.assertNotEqual("cancelled", c["status"])
        self.assertEqual(0, c["merge"].get("round", 0))
        self.assertNotIn("alone", c["merge"])
        # After deployment effects began a member's cancel is refused, as for any release past that point.
        self.broker.active_jobs.clear()
        c.update(status="completed")
        jobs, group, blob = self.formed(("v3/crates/b/src/lib.rs", "b1"), ("v3/crates/d/src/lib.rs", "d1"))
        group.update(status="running", effects_started=True)
        trusted["session_id"] = jobs[0]["workspace"]
        with self.assertRaisesRegex(ValueError, "Cancel refused"):
            self.broker.handle({"id": "cancel", "name": "v3_build_cancel", "trusted": trusted, "workspace": jobs[0]["workspace"],
                                "arguments": {"job_id": jobs[0]["job_id"], "request_id": "cancel-b",
                                              "expected_job_ids": [jobs[0]["job_id"]]}})

    # Success

    def test_success_deploys_once_and_closes_each_member_in_queue_order(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.runner.build_engine_artifacts = self.runner.build_ability_artifacts = lambda job_id, source_root=None: []
        self.broker.scheduler.assert_job = lambda job: None
        closed = []
        with patch.object(host.Broker, "_rebuild_closeout", lambda broker, job: closed.append(job["job_id"])):
            self.broker._run(group, blob)
        self.assertEqual("completed", group["status"], group.get("reason"))
        self.assertEqual(2, len([c for c in self.runner.calls if c[0] == "build"]))   # api + loop, once
        self.assertEqual(1, len([c for c in self.runner.calls if c == ("stop", host.TARGETS[0])]))
        self.assertEqual([j["job_id"] for j in jobs], closed)
        for member in jobs:
            self.assertEqual("completed", member["status"])
            self.assertEqual(group["rollback"], member["rollback"])
            self.assertEqual(group["inputs_sha256"], member["inputs_sha256"])
            self.assertEqual(1, len(member["changed_paths"]))
            self.assertEqual(blob, (self.state / member["job_id"] / "candidate.tar").read_bytes())
            self.assertNotIn("log", member["reason"])
        self.assertFalse([c for c in self.runner.calls if c[0] == "commit_release"])

    def test_member_settle_failure_never_makes_a_deployed_group_uncertain(self):
        # F3: an error while settling members is logged and retried by the sweep; the group stays completed.
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.runner.build_engine_artifacts = self.runner.build_ability_artifacts = lambda job_id, source_root=None: []
        self.broker.scheduler.assert_job = lambda job: None
        with patch.object(host.Broker, "_merge_settle", side_effect=OSError("candidate unreadable")):
            self.broker._run(group, blob)
        self.assertEqual("completed", group["status"])
        self.assertFalse(group.get("merge_settled"))
        self.assertEqual(["running", "running"], [j["status"] for j in jobs])
        with patch.object(host.Broker, "_rebuild_closeout", lambda broker, job: None):
            with self.broker.lock:
                self.broker._merge_sweep()
        self.assertEqual(["completed", "completed"], [j["status"] for j in jobs])
        self.assertTrue(group["merge_settled"])

    # Restart

    def test_broker_restart_mid_group_loses_nothing(self):
        jobs, group, _ = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        with self.broker.lock:
            for job in (*jobs, group):
                self.broker._save(job)
        recorder = Recorder()
        self.broker.shutdown()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", job_pool(recorder)):
            restarted = self.broker = host.Broker(self.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.broker.pool = self.pool = Recorder()
        moved = [restarted.jobs[j["job_id"]] for j in jobs]
        self.assertEqual("interrupted", restarted.jobs[group["job_id"]]["status"])
        for member in moved:
            self.assertIn(member["status"], ("queued", "running"))
            self.assertTrue((self.state / member["job_id"] / "task.tar").is_file())
            # Back in the queue its record no longer names the interrupted group (F1).
            self.assertNotIn("group", member["merge"]) if member["phase"] == "rebuilding_after_merge" else None
        self.assertTrue(recorder.calls, "the members were admitted again")
        # A group that had started its effects holds every member until it is reconciled once.
        self.broker.active_jobs.clear()
        for member in moved:
            member.update(status="completed")
        jobs, group, _ = self.formed(("v3/crates/b/src/lib.rs", "b1"), ("v3/crates/d/src/lib.rs", "d1"))
        group.update(status="running", effects_started=True)
        with self.broker.lock:
            for job in (*jobs, group):
                self.broker._save(job)
        self.broker.shutdown()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", job_pool(Recorder())), \
                patch.object(host.Broker, "_reconcile", lambda broker, job: False):
            restarted = self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("uncertain", restarted.jobs[group["job_id"]]["status"])
        for job in jobs:
            member = restarted.jobs[job["job_id"]]
            self.assertEqual("uncertain", member["status"])
            self.assertNotIn("effects_started", member)
            with self.assertRaisesRegex(ValueError, "reconcile that merged build once"):
                restarted.handle({"id": "r", "name": "build_work", "workspace": member["workspace"],
                                  "trusted": {"user_id": "codex-local", "session_id": member["workspace"], "local_caller": True,
                                              "lease_until": time.time() + 60, "access_fingerprint": "f" * 64},
                                  "arguments": {"action": "reconcile", "job_id": member["job_id"]}})
        self.assertEqual([group["job_id"]], [j["job_id"] for j in restarted._unresolved_releases()])

    def test_member_building_alone_after_a_group_is_a_single_release_across_restart(self):
        # F1: a member sent back from a failed group, then building alone, must not be mistaken for a waiting member.
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        a, c = jobs
        self.runner.build = lambda *args: (_ for _ in ()).throw(self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs"))
        self.broker._run(group, blob)
        self.assertEqual({"cohort", "round", "route"}, set(c["merge"]))
        self.assertIs(c, self.pool.calls[-1][1][0])
        c.update(status="running", phase="building_api", started_at=time.time(),
                 phase_history=[{"phase": "building_api", "at": time.time()}])
        with self.broker.lock:
            self.broker._save(c)
        self.broker.shutdown()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", job_pool(Recorder())):
            self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("interrupted", self.broker.jobs[c["job_id"]]["status"])
        self.assertFalse(scheduler.merge_quiet(self.broker.jobs[c["job_id"]]))

    def test_shutdown_sends_waiting_members_back_to_the_queue(self):
        jobs, group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        group.update(status="running", phase="building_api")   # its build had started
        self.broker.request_shutdown()
        self.assertTrue(group["revoked"])
        self.assertFalse(any(job.get("revoked") for job in jobs))
        self.broker._run(group, blob)
        for job in jobs:
            self.assertEqual(("queued", "rebuilding_after_merge"), (job["status"], job["phase"]))
            self.assertNotIn("alone", job["merge"])

    # Quiet waiting

    def test_waiting_members_are_quiet_in_progress_and_notes(self):
        jobs, group, _ = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.assertEqual(0, host.idle_seconds(dict(jobs[0], status_updated_at=0), time.time() + 99999))
        self.assertIn("merged build of 2", host.progress_note(jobs[0]))
        jobs[1].update(status="queued", phase="rebuilding_after_merge")
        self.assertIn("Rebuilding after another change", host.progress_note(jobs[1]))
        self.assertTrue(scheduler.merge_quiet(jobs[1]))


class MonitorTests(unittest.TestCase):
    def test_monitor_stays_silent_while_a_member_waits_then_reports_its_own_outcome(self):
        spec = importlib.util.spec_from_file_location("buildctl_merge", SERVICE / "buildctl.py")
        buildctl = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(buildctl)
        reads = iter([{"status": "running", "merge_quiet": True, "idle_seconds": 0},
                      {"status": "queued", "merge_quiet": True, "queued_behind": [{"job_id": "x", "phase": "building_api"}],
                       "job_seconds": 5000},
                      {"status": "running", "merge_quiet": True, "running_stages": [], "idle_seconds": 99999},
                      {"status": "completed"}])

        def request(name, args):
            if name == "v3_build_progress":
                return next(reads)
            if name == "v3_worker_job":
                return {"job_id": "job", "status": "completed"}
            return {"containers": {"api": {"health": "healthy"}, "loop": {"health": "healthy"}}}
        with fixtures.tempfile.TemporaryDirectory() as root, patch("builtins.print"):
            self.assertEqual(0, buildctl.monitor(job_id="job", request=request, pause=lambda s: None,
                                                 clock=time.time, state_root=root))


class RuleTests(unittest.TestCase):
    def test_settings_validate_and_default_off(self):
        defaults = json.loads((SERVICE / "scheduler-defaults.json").read_text())
        self.assertIs(False, defaults["merge_queued_releases"])
        self.assertEqual(4, defaults["merge_max_members"])
        self.assertEqual((False, 4), scheduler.merge_policy(defaults))
        for bad in ({"merge_max_members": 7}, {"merge_max_members": 0}, {"merge_queued_releases": "yes"}):
            self.assertEqual(False, scheduler.merge_policy({"merge_queued_releases": True, **bad})[0]
                             if "merge_max_members" in bad else scheduler.merge_policy(bad)[0])
            config = host._config_module.defaults()
            config["scheduler"] = {**config["scheduler"], **bad}
            with self.assertRaisesRegex(ValueError, "merge_"):
                host._config_module.validate(config)

    def test_attribution_needs_exactly_one_member(self):
        entries = host.release.entries(fixtures.context(extra=CRATES), host.context_digest)
        crates = scheduler.merge_crates(entries)
        self.assertEqual({"crate-a"}, crates["crate-b"]["deps"])
        own = {"a": ["v3/crates/a/src/lib.rs"], "c": ["v3/crates/c/src/lib.rs"], "docs": ["v3/README.md"]}
        self.assertEqual("a", scheduler.merge_attribute({"crate-a"}, own, crates))
        self.assertEqual("a", scheduler.merge_attribute({"crate-b"}, own, crates))       # through its dependency
        self.assertIsNone(scheduler.merge_attribute({"crate-d"}, own, crates))           # nobody changed or feeds it
        self.assertIsNone(scheduler.merge_attribute({"crate-a"}, {**own, "a2": ["v3/crates/a/Cargo.toml"]}, crates))
        self.assertIsNone(scheduler.merge_attribute(set(), own, crates))
        self.assertEqual({"crate-b"}, scheduler.merge_failed_packages("", "tests/crate_b-0123456789abcdef", crates))
        text = "warning: x\n --> crates/c/src/lib.rs:1:1\nerror[E1]: y\n --> crates/a/src/lib.rs:2:2\n"
        self.assertEqual({"crate-a"}, scheduler.merge_failed_packages(text, None, crates))
        self.assertEqual((["1", "2"], ["3"]), scheduler.merge_split(["1", "2", "3"]))

    def test_failing_test_executable_is_recorded_for_attribution(self):
        spec = importlib.util.spec_from_file_location("executor_merge", SERVICE / "executor.py")
        executor = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(executor)
        script = ["set -e", "cargo test --workspace --locked --offline --doc -- --test-threads=8",
                  "cd /build/crates/b && /output/artifacts/tests/crate_b-0123456789abcdef --test-threads=8"]
        job = {"sidekick": {"failing_tests": []}}
        worker = executor.Executor(None, None, {"scheduler": {}, "state_root": fixtures.tempfile.mkdtemp()})
        self.assertFalse(worker.sidekick_recheck(job, None, None, {"script": script, "done": ["doctests"]}))
        self.assertEqual("tests/crate_b-0123456789abcdef", job["sidekick"]["failed_step"])


if __name__ == "__main__":
    unittest.main()
