"""Fast releases (build-service/README.md "Fast releases"): which releases go fast, the audit before the build slot, and the
build of the app's own code without optimisation, with its images beside the tests."""
import io
import re
import shlex
import shutil
import tarfile
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import test_admin_build as fixtures
import test_audit_timing as timing
import test_broker_speed_overlap as speed

host, config, scheduler, executor = timing.host, timing.config, timing.scheduler, speed.executor
ROUTES = "v3/" + scheduler.FAST_ROUTE_TABLE


class RuleTests(unittest.TestCase):
    def test_paths_that_need_the_full_route(self):
        self.assertIsNone(scheduler.fast_lane_paths(["v3/src/app.rs", "v3/docs/a.md"], [], True))
        for path in ("v3/Cargo.lock", "v3/crates/gate/Cargo.toml", "v3/Dockerfile"):
            self.assertIn("shared build file", scheduler.fast_lane_paths(["v3/src/app.rs", path], [], True))
        self.assertIn("the broker", scheduler.fast_lane_paths(["v3/build-service/host.py"], [], True))
        self.assertIn("crates/modules/access/src/lib.rs", scheduler.fast_lane_paths(
            ["v3/src/app.rs"], ["crates/modules/access/src/lib.rs"], True))
        self.assertIsNone(scheduler.fast_lane_paths([ROUTES], [scheduler.FAST_ROUTE_TABLE], True))
        self.assertIn("high-risk", scheduler.fast_lane_paths([ROUTES], [scheduler.FAST_ROUTE_TABLE], False))

    def test_the_route_table_may_only_grow(self):
        change = lambda after: scheduler.fast_lane_change(ROUTES, b"one\ntwo\nthree\n", after)
        self.assertIsNone(change(b"zero\none\ntwo\nmiddle\nthree\nfour\n"))
        for after in (b"one\nthree\n", b"one\nTWO\nthree\n", b"two\none\nthree\n", None):
            self.assertIn("route table", change(after))

    def test_a_database_layout_change_is_found_in_the_changed_lines_only(self):
        table = b'sql("CREATE TABLE IF NOT EXISTS notes(id)");\n'
        change = lambda path, before, after: scheduler.fast_lane_change(path, before, after)
        self.assertIsNone(change("v3/src/a.rs", table, table + b"let x = 1;\n"))
        for before, after in ((b"", table), (table, b""), (None, table), (b"", b"alter table notes add column x;\n"),
                              (b"", b"CREATE UNIQUE INDEX i ON notes(id);\n"), (b"", b"PRAGMA user_version = 4;\n")):
            self.assertIn("database layout", change("v3/src/a.rs", before, after))
        self.assertIsNone(change("v3/docs/a.md", b"", table))

    def test_fast_and_full_releases_never_share_a_build(self):
        job = lambda name, **extra: {"job_id": name, "operation": "build_deploy", "isolated": True, "status": "queued",
                                     "check_evidence": {"status": "passed", "check_task": "test"}, **extra}
        full, fast, other = job("full"), job("fast", release_mode="light"), job("other", release_mode="light")
        choose = lambda head, *queued: [m["job_id"] for m in scheduler.merge_select(
            head, queued, 4, lambda j: j["job_id"], lambda j: [j["job_id"] + ".rs"])]
        self.assertEqual(["full"], choose(full, fast))
        self.assertEqual(["fast", "other"], choose(fast, full, other))


class SettingTests(unittest.TestCase):
    def test_every_setting_is_live_checked_and_off_by_default(self):
        reviewed = config.scheduler_defaults()["fast_lane"]
        self.assertEqual(("off", True, True, True, 180), tuple(reviewed[key] for key in ("mode", "audit_first", "route_additions", "full_ahead", "gate_seconds")))
        self.assertEqual("live", config.how_applied("fast_lane"))
        uids = {}
        account = lambda name: types.SimpleNamespace(pw_name=name, pw_uid=uids.setdefault(name, 2300 + len(uids)), pw_gid=2300,
                                                     pw_dir="/srv/build-home")
        def validated(**changes):
            value = config.defaults()
            value["scheduler"] = {**value["scheduler"], "fast_lane": changes}
            return config.validate(value)["scheduler"]["fast_lane"]
        with patch.object(config.pwd, "getpwnam", side_effect=account):
            self.assertEqual({**reviewed, "mode": "auto", "gate_seconds": 0}, validated(mode="auto", gate_seconds=0))
            for bad in ({"mode": "yes"}, {"audit_first": 1}, {"full_ahead": "yes"}, {"other": True}, {"gate_seconds": True}, {"gate_seconds": 3601},
                        {"always_tests": []}, {"always_tests": "access"}, {"always_tests": ["a b; rm"]}):
                with self.subTest(bad), self.assertRaisesRegex(ValueError, "fast_lane"):
                    validated(**bad)


class BrokerTests(unittest.TestCase):
    setUp, tearDown = timing.BrokerTests.setUp, timing.BrokerTests.tearDown
    _evidence = timing.BrokerTests._evidence
    for _name in ("call", "begin", "action", "write", "settings", "digest", "draft", "running", "finish", "local", "launches", "verdict"):
        locals()[_name] = getattr(timing.BrokerTests, _name)

    def lane(self, **changes):
        fake = patch.dict(host.CONFIG["scheduler"], {"fast_lane": changes})
        fake.start()
        self.addCleanup(fake.stop)

    def release(self, label, path="src/main.rs", text="fn main(){let _=1;}\n"):
        self.local()
        item = self.draft(label)
        self.write(item, path, text)
        return item, self.finish(item)

    @patch.dict(host.CONFIG["scheduler"], {"concurrent_ui_preparation": True})
    def test_a_full_release_may_go_live_before_its_last_tests(self):
        item, job = self.release("ahead-full")
        self.assertEqual(("dev", 180), (job["release_mode"], job["tests_ahead"]["gate_seconds"]))
        self.assertIsNone(self.broker._audit_queue_wait(job))  # its audit runs beside the build, never before it
        self.settings(mode="late")
        self.assertEqual("early", self.broker._audit_timing(job))
        self.assertIn("before its last tests", job["audit_timing"]["why"])
        job.pop("audit_timing")
        with patch.dict(job, {"build_settings": {"early_audit": True, "reason": "a slow suite"}}):
            self.broker._audit_timing(job)
            self.assertIn("a slow suite", job["audit_timing"]["why"])  # the owner's own reason stays
        _, kept = self.release("ahead-not", text='fn main(){let _="CREATE TABLE a(b)";}\n')
        self.assertNotIn("tests_ahead", kept)
        self.assertIn("database layout", kept["tests_ahead_reason"])
        for release, key in ((job, "tests_ahead"), (kept, "tests_ahead_reason")):
            self.assertIn(key, self.broker._view(release))

    def test_one_that_could_not_be_taken_back_waits_for_every_test(self):
        with patch.dict(host.CONFIG["scheduler"], {"concurrent_ui_preparation": False}):
            _, job = self.release("ahead-no-return")
        self.assertNotIn("tests_ahead", job)
        self.assertIn("taken back", job["tests_ahead_reason"])

    def test_off_changes_nothing(self):
        self.lane(full_ahead=False)
        _, job = self.release("lane-off")
        self.assertNotIn("tests_ahead", job)
        self.assertNotIn("tests_ahead_reason", job)
        self.assertEqual(("build_deploy", "dev"), (job["operation"], job["release_mode"]))
        self.assertNotIn("fast_lane", job)
        self.assertNotIn("fast_lane_reason", job)

    def test_always_builds_an_ordinary_release_fast_and_says_why_one_is_not(self):
        self.lane(mode="always")
        _, job = self.release("lane-fast")
        self.assertEqual(("light", True), (job["release_mode"], job["fast_lane"]["audit_first"]))
        _, full = self.release("lane-full", text='fn main(){let _="CREATE TABLE a(b)";}\n')
        self.assertEqual("dev", full["release_mode"])
        self.assertIn("database layout", full["fast_lane_reason"])

    def test_auto_goes_fast_only_while_the_broker_is_backed_up(self):
        self.lane(mode="auto")
        self.settings()
        self.assertEqual("dev", self.release("lane-quiet")[1]["release_mode"])
        with patch.object(host.scheduler_module, "audit_load", return_value=(9, 60)):
            self.assertEqual("light", self.release("lane-busy")[1]["release_mode"])

    def test_it_waits_for_its_audit_without_a_build_and_then_goes_on(self):
        self.lane(mode="always")
        self.settings(mode="late")  # the lane's audit never waits for a compile, whatever the general setting says
        item, job = self.release("lane-waits")
        self.broker._audit_start_proven()
        self.assertEqual(1, len(self.launches(item)))
        self.assertIn("before it builds", job["audit_timing"]["why"])
        self.assertIn("waits for the build audit", self.broker._audit_queue_wait(job))
        with self.subTest("a full release does not wait in the queue"), patch.dict(job):
            job.pop("fast_lane")
            self.assertIsNone(self.broker._audit_queue_wait(job))
        with self.subTest("nor one past its waiting limit"), patch.dict(job, {"audit_wait_until": 0}):
            self.assertIsNone(self.broker._audit_queue_wait(job))
        self.verdict(item)
        self.assertIsNone(self.broker._audit_queue_wait(job))

    def test_another_release_takes_the_slot_while_it_is_audited(self):
        self.lane(mode="always")
        _, waiting = self.release("lane-first")
        self.lane(mode="off")
        other = self.draft("lane-second")
        self.write(other, "src/other.rs", "fn other(){}\n")
        ready = self.finish(other)
        with patch.object(self.broker, "_audit_queue_wait", side_effect=lambda job:
                          "waits for the build audit: x" if job is waiting else None):
            self.broker._start_next()
        self.assertEqual("queued", waiting["status"])
        self.assertIn("waits for the build audit", waiting["waiting_reason"])
        self.assertEqual("waiting", waiting["phase"])
        self.assertEqual([ready["job_id"]], [call[1][0]["job_id"] for call in self.broker.pool.calls if call[0] == "_run"])

    def test_one_sent_back_while_it_waited_ends_before_it_builds(self):
        self.lane(mode="always")
        item, job = self.release("lane-sent-back")
        self.broker._audit_start_proven()
        self.verdict(item, "revise", timing.REVISE)
        self.broker._start_next()
        self.assertEqual("failed", job["status"])
        self.assertTrue(job["ended_by_audit"])
        self.assertEqual([], self.broker.pool.calls)

    def test_with_audit_first_off_it_builds_as_before(self):
        self.lane(mode="always", audit_first=False)
        _, job = self.release("lane-no-wait")
        self.assertEqual("light", job["release_mode"])
        self.broker._audit_start_proven()
        self.assertNotIn("audit_timing", job)
        self.assertIsNone(self.broker._audit_queue_wait(job))

    def test_a_check_starts_the_audit_of_a_likely_fast_release(self):
        self.local()
        self.settings()
        item = self.draft("lane-check")
        self.lane(mode="always")
        job = self.running(item, changed_paths=["v3/src/app.rs"])
        self.assertEqual("early", self.broker._audit_timing(job))
        risky = self.running(item, changed_paths=["v3/src/app.rs", "v3/crates/modules/access/src/lib.rs"])
        self.assertEqual("late", self.broker._audit_timing(risky))


class BuildTests(unittest.TestCase):
    engine = speed.EarlyPackagingTests.engine

    def late_half(self, worker, seen, returned):
        """The sidekick's half, whose test programs and linked proof arrive only after the images could start."""
        def half(job, blob, application, output, settings, state):
            worker.wait_target(job, state)
            seen["images_started_without_proof"] = returned.wait(5)
            (output / "artifacts/tests").mkdir(parents=True, exist_ok=True)
            (output / "artifacts/tests/late-0123456789abcdef").write_bytes(b"test")
            (output / "stable").mkdir(exist_ok=True)
            state.update(manifest=speed.ROOT_MANIFEST, linked=worker.linked_test_binary(speed.ROOT_MANIFEST), proof={"mode": "linked"},
                         selection={"argv": ["sh", "-c", "set -e"], "skipped": [], "run": []}, logs="half\n")
            try:
                return worker.phase(job, "test", "test", application, output, ["sh"], "engine:rust1.90:test")
            finally:
                state["core"] = ("", None)
        return half

    def light(self, **options):
        returned = threading.Event()
        def prepare(worker, job, seen):
            worker.sidekick_test_half = self.late_half(worker, seen, returned)
            inner = worker.artifact_hashes
            def hashes(folder, tests=True):
                value = inner(folder, tests)
                if not tests:
                    returned.set()
                return value
            worker.artifact_hashes = hashes
        return self.engine(sidekick=True, extra={"release_mode": "light"}, prepare=prepare, **options)

    def test_images_start_before_the_linked_proof_and_every_proof_is_still_there_at_the_end(self):
        seen = self.light()
        self.assertNotIn("error", seen)
        self.assertTrue(seen["images_started_without_proof"])
        self.assertTrue(seen["returned_before_tests"])
        self.assertFalse(seen["verified_before_tests"])
        self.assertEqual("passed", seen["job"]["optimized_mode_equivalence"]["status"])
        self.assertEqual(["linked", "live"], sorted(seen["job"]["linker_proof"]["comments"]))
        self.assertTrue((seen["artifacts"] / "stable/linker-proof.json").is_file())
        self.assertTrue(seen["verified"])

    def test_its_images_have_every_file_they_copy_before_the_linked_proof(self):
        packed = {}
        def package(worker, returned):
            # What _package_roles does with the folder the engine step returned, while the tests still run.
            folder = tempfile.TemporaryDirectory()
            self.addCleanup(folder.cleanup)
            artifacts = Path(shutil.copytree(returned, Path(folder.name) / "artifacts"))
            dockerfile = (Path(speed.ROOT) / "Dockerfile").read_bytes()
            names = set(re.findall(r"from=tested_builder /out/(\S+)", dockerfile.decode())) - {"optimization-cargo", "modules"}
            for name in names:
                if not name.startswith(("compiler/", "core-inputs")):  # the programs: the fixture makes only one
                    (artifacts / name).write_bytes(b"program")
            (artifacts / "modules").mkdir(exist_ok=True)
            (artifacts / "modules/m").write_bytes(b"module")
            blob = fixtures.context(extra={"v3/Dockerfile": dockerfile.decode()})
            for role in ("api", "loop"):
                body = worker.package(blob, artifacts, fixtures.host.Runner.execution_entries, role=role)
                with tarfile.open(fileobj=io.BytesIO(body)) as archive:
                    packed[role] = set(archive.getnames())
        seen = self.light(package=package)
        self.assertNotIn("package_error", seen)
        self.assertNotIn("error", seen)
        self.assertTrue(seen["images_started_without_proof"])
        self.assertLessEqual({"scheduler-out/compiler/" + name for name in ("mold", "copyright", "LICENSE.gz")}, packed["api"])
        self.assertIn("scheduler-out/webagent-v3", packed["loop"])

    def test_another_packaged_linker_stops_it_before_any_image(self):
        seen = self.engine(extra={"release_mode": "light"}, mold_body=b"other")
        self.assertEqual("failed", seen["job"]["early_packaging"]["decision"])
        self.assertEqual("Packaged Mold executable differs from compiler", seen["error"])
        self.assertFalse(seen["verified"])

    def test_a_changed_program_or_a_failed_suite_still_stops_it(self):
        seen = self.light(tamper=True)
        self.assertEqual("Compiled artifacts changed while the tests ran", seen["error"])
        self.assertFalse(seen["verified"])
        seen = self.light(suite_error=speed.FAILED)
        self.assertEqual(speed.FAILED, seen["error"])
        self.assertFalse(seen["verified"])

    def test_different_results_of_the_two_programs_stop_it(self):
        def differ(worker, job, seen):
            worker.live_smoke = Mock(side_effect=ValueError("Optimized linked/live results differ"))
        seen = self.engine(extra={"release_mode": "light"}, prepare=differ)
        self.assertEqual("Optimized linked/live results differ", seen["error"])
        self.assertFalse(seen["verified"])

    def test_its_own_profile_folder_and_no_debug_checks(self):
        recipe = executor.Executor.live_recipe(False, True, boundaries=True, light=True)[2]
        words = shlex.split(recipe.splitlines()[-1])
        self.assertEqual("light", words[words.index("--profile") + 1])
        for value in ('profile.light.inherits="dev"', "profile.light.debug-assertions=false", "profile.light.overflow-checks=false"):
            self.assertIn(value, words)
        self.assertEqual(("release", "stable", "light"), tuple(executor.live_profile(mode) for mode in ("dev", "stable", "light")))
        self.assertIn("/output/target/light/webagent-v3", executor.Executor.smoke_recipe("live", profile="light")[2])
        self.assertIn("light", executor.PROFILE_FOLDERS)

    def test_its_images_get_deep_thread_stacks(self):
        text = (Path(speed.ROOT) / "Dockerfile").read_text()
        changed = executor.Executor.light_stacks(text)
        self.assertEqual(text, changed.replace(executor.LIGHT_STACK_ENV + "\n", ""))
        self.assertEqual(text.count("\nENTRYPOINT "), changed.count(executor.LIGHT_STACK_ENV + "\nENTRYPOINT "))
        with self.assertRaises(ValueError):
            executor.Executor.light_stacks("FROM scratch\n")

    def test_the_stack_setting_reaches_every_container_and_leaves_with_the_next_full_image(self):
        plain, deep = {"Env": ["A=1"]}, {"Env": ["A=1", "RUST_MIN_STACK=33554432"]}
        self.assertIn("RUST_MIN_STACK=33554432", host.replacement_config(plain, plain, deep)["Env"])
        self.assertEqual(["A=1"], host.replacement_config(deep, deep, plain)["Env"])
        def worker(env):
            api = {"Mounts": [{"Destination": "/workspaces", "Source": "/w"}, {"Destination": "/runtime", "Source": "/nowhere"}],
                   "Config": {"Env": env}}
            with patch.object(host, "capacity_limits", return_value={}), patch.object(host, "capacity_host", return_value={}):
                return host.worker_container_body(api, "sha256:x")["Env"]
        self.assertIn("RUST_MIN_STACK=33554432", worker(deep["Env"]))
        self.assertFalse([value for value in worker(plain["Env"]) if value.startswith("RUST_MIN_STACK")])


if __name__ == "__main__":
    unittest.main()
