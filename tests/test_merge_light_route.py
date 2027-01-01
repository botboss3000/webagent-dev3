"""Lighter merge route (build-service/README.md "Merged releases", user-approved 12-20 13:58): a queued release with a
passed compile check on its exact inputs may join a merged build of at most scheduler.merge_light_max_members
(default 2; 1 turns the route off). Covers the missed case of 12-20 13:27 (root-split-1b and root-split-box waiting
with compile checks only), the cap, mixed routes, the off switch, route records, per-route counters, the finish
--if-checked evidence and the setting."""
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
COMPILE = {"status": "passed", "check_task": "check", "route": "compile"}


def light(size):
    return patch.dict(host.CONFIG["scheduler"], {"merge_light_max_members": size})


class LightRouteTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of
    compile_error = qm.QueueMergeTests.compile_error

    def compiled(self, path, session):
        return self.queued({path: "changed " + path}, session=session, check_evidence=dict(COMPILE))

    def stats(self):
        path = self.state / "coordination" / "merge-stats.json"
        return json.loads(path.read_text()) if path.is_file() else {}

    def test_two_releases_with_compile_checks_only_merge_when_the_slot_frees(self):
        # 12-20 13:27: root-split-1b and root-split-box waited with compile checks only and built one after the other.
        a = self.compiled("v3/crates/a/src/lib.rs", "root-split-1b")
        c = self.compiled("v3/crates/c/src/lib.rs", "root-split-box")
        self.start()
        group = self.group_of(a)
        self.assertEqual([a["job_id"], c["job_id"]], group["merge_members"])
        self.assertEqual("compile", group["merge_route"])
        self.assertEqual(("compile", "compile"), (a["merge"]["route"], c["merge"]["route"]))
        self.assertEqual({"groups": 1, "failed": 0, "extra_builds": 0}, self.stats()["compile"])

    def test_a_group_with_a_compile_route_member_is_capped(self):
        jobs = [self.compiled("v3/crates/%s/src/lib.rs" % name, "s" + name) for name in "acd"]
        self.start()
        self.assertEqual([jobs[0]["job_id"], jobs[1]["job_id"]], self.group_of(jobs[0])["merge_members"])
        self.assertEqual("queued", jobs[2]["status"])

    def test_mixed_routes_keep_the_light_cap_and_full_checks_keep_the_full_size(self):
        t1 = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="t1")
        cc = self.compiled("v3/crates/c/src/lib.rs", "cc")
        t2 = self.queued({"v3/crates/d/src/lib.rs": "d"}, session="t2")
        self.start()
        group = self.group_of(t1)
        self.assertEqual([t1["job_id"], cc["job_id"]], group["merge_members"])
        self.assertEqual(("test", "compile"), (t1["merge"]["route"], cc["merge"]["route"]))
        self.assertEqual("queued", t2["status"])
        # Full checks only: the usual size (4) applies.
        self.broker.jobs.clear()
        self.broker.active_jobs.clear()
        self.pool.calls.clear()
        tests = [self.queued({"v3/crates/%s/src/lib.rs" % n: n}, session="u" + n) for n in "acd"]
        self.start()
        self.assertEqual([j["job_id"] for j in tests], self.group_of(tests[0])["merge_members"])
        self.assertEqual("test", self.group_of(tests[0])["merge_route"])

    def test_a_full_check_group_already_past_the_light_cap_takes_no_compile_member(self):
        t1 = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="t1")
        t2 = self.queued({"v3/crates/c/src/lib.rs": "c"}, session="t2")
        cc = self.compiled("v3/crates/d/src/lib.rs", "cc")
        self.start()
        self.assertEqual([t1["job_id"], t2["job_id"]], self.group_of(t1)["merge_members"])
        self.assertEqual("queued", cc["status"])

    def test_one_turns_the_lighter_route_off(self):
        a = self.compiled("v3/crates/a/src/lib.rs", "x")
        c = self.compiled("v3/crates/c/src/lib.rs", "y")
        with light(1):
            calls = self.start()
        self.assertIs(a, calls[0][1][0])                 # the compile-route head builds alone, as before
        self.assertNotIn("merge", a)
        self.assertEqual(("queued", "waiting"), (c["status"], c["phase"]))

    def test_a_failed_light_group_is_counted_with_its_extra_builds(self):
        a = self.compiled("v3/crates/a/src/lib.rs", "x")
        c = self.compiled("v3/crates/c/src/lib.rs", "y")
        self.start()
        group = self.group_of(a)
        blob = (self.state / group["job_id"] / "candidate.tar").read_bytes()
        self.runner.build = lambda *args: (_ for _ in ()).throw(self.compile_error("crates/a/src/lib.rs", "crates/c/src/lib.rs"))
        self.broker._run(group, blob)
        self.assertEqual("failed", a["status"])
        self.assertEqual({"groups": 1, "failed": 1, "extra_builds": 1}, self.stats()["compile"])
        self.assertNotIn("test", self.stats())


class FinishEvidenceTests(unittest.TestCase):
    """finish --if-checked accepts a passed default or live compile check and says which route applies."""
    from test_build_service import FailedReleaseLifecycleTests as _base
    setUp = _base.setUp
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin
    action = _base.action
    write = _base.write

    def checked(self, label, **check):
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        tree = Path(item["workspace_path"]).parent
        digest = self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        job_id = str(uuid.uuid4())
        self.broker.jobs[job_id] = {"job_id": job_id, "operation": "check", "status": "completed", "inputs_sha256": digest,
                                    "task_id": item["task_id"], "created_at": time.time(), **check}
        item["last_check_job_id"] = job_id
        self.broker.pool = qm.Recorder()
        return item, digest

    def test_a_compile_check_admits_on_the_lighter_route(self):
        item, digest = self.checked("light-finish", check_task="check", feature_profile="live", tests_compiled=True)
        result = self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                          "if_checked": True})
        self.assertEqual("compile", result["check_route"])
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual(("check", "compile"), (job["check_evidence"]["check_task"], job["check_evidence"]["route"]))
        self.assertIs(True, job["check_evidence"]["tests_compiled"])
        self.assertEqual("compile", scheduler.merge_route(job))

    def test_a_compile_check_without_test_targets_is_refused(self):
        # FIRST MERGE 1148968f: a compile check passed while a #[cfg(test)] module did not compile.
        item, digest = self.checked("no-tests-finish", check_task="check", feature_profile="default")
        with self.assertRaisesRegex(ValueError, "did not build test targets"):
            self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                     "if_checked": True})

    def test_a_core_or_light_profile_compile_check_is_refused(self):
        for profile in ("core", "light"):
            item, digest = self.checked(profile + "-finish", check_task="check", feature_profile=profile)
            with self.subTest(profile), self.assertRaisesRegex(ValueError, profile + "-profile compile check is not release evidence"):
                self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                         "if_checked": True})


class SettingTests(unittest.TestCase):
    def test_default_two_and_validated(self):
        defaults = json.loads((SERVICE / "scheduler-defaults.json").read_text())
        self.assertEqual(2, defaults["merge_light_max_members"])
        self.assertEqual(2, scheduler.merge_light_size(defaults))
        self.assertEqual(1, scheduler.merge_light_size({"merge_light_max_members": 9}))
        self.assertIn("merge_light_max_members", host._config_module.LIVE_KEYS)
        for bad in (0, 5, "2"):
            config = host._config_module.defaults()
            config["scheduler"] = {**config["scheduler"], "merge_light_max_members": bad}
            with self.assertRaisesRegex(ValueError, "merge_light_max_members"):
                host._config_module.validate(config)
        self.assertEqual("test", scheduler.merge_route({"check_evidence": {"check_task": "test"}}))
        self.assertEqual("compile", scheduler.merge_route({"check_evidence": {"check_task": "check"}}))


if __name__ == "__main__":
    unittest.main()
