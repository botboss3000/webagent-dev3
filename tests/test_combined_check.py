"""One combined check per change (build-service/README.md "Combined checks", planner-approved 12-21): one job, the
dependency step once, ONE whole-workspace test build, every test filter run against it, compile:live beside it and
compile:default from it when the build covers every target, one verdict and certificate per part. Measured case:
task root-split-p2a, 8 check jobs in 99 minutes, each test check rebuilding the test executables (316-811 s)."""
import json
import shlex
import subprocess, tempfile, time, types, unittest, uuid
from pathlib import Path
from unittest.mock import patch

import test_scheduler_executor as base
import test_scheduler_broker as broker_tests

module = base.module
FULL_BUILD = ["cargo", "test", "--locked", "--offline", "--no-run"]


class NoRoom(TimeoutError):
    """Stands for resources.AdmissionTimeout."""


def cargo_of(argv):
    """The cargo command inside a filtered test run (executor.filtered_run_argv); other commands as they are."""
    line = argv[2].split("\n")[-1] if argv[:2] == ["sh", "-c"] else ""
    return shlex.split(line)[1:] if line.startswith("exec cargo") else list(argv)


class Phases:
    """Records every phase; fail= {phase name: error} raises for the first matching call."""
    def __init__(self, fail=None):
        self.calls, self.fail = [], dict(fail or {})

    def __call__(self, job, phase, kind, source, output, argv, recipe, *args, **kwargs):
        argv = cargo_of(argv)
        self.calls.append((phase, list(argv), recipe))
        for name, error in list(self.fail.items()):
            if name == phase or (phase == "test" and name.startswith("test:") and name[5:] in argv):
                del self.fail[name]
                raise error
        if phase == "test":
            names = [a for a in argv if not a.startswith("-") and a not in ("cargo", "test")]
            return "".join("test tests::%s ... ok\n" % n for n in names[:1]) + "test result: ok. 1 passed; 0 failed; 0 ignored\n"
        return phase + " ok\n"


class CombinedCheckTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        runner = types.SimpleNamespace(execution_application_blob=lambda b: b, execution_source_digest=lambda p: "fixed")
        self.worker = module.Executor(runner, None, {"state_root": self.temp.name})
        self.recorded, self.cached = [], {}
        self.sidekick = None   # what sidekick_compile_check returns: None runs compile:live here
        self.sidekick_fn = None  # or a stand-in for sidekick_compile_check itself

    def run_parts(self, parts, phases=None, build_argv=None):
        job = {"job_id": str(uuid.uuid4()), "check_parts": parts}
        phases = phases or Phases()
        def extract(source, blob):
            source.mkdir(); (source / "v3").mkdir()
        def cached(binding):
            key = "%s|%s|%s" % (binding["task"], binding["feature_profile"], binding["test_filter"])
            return key, self.cached.get(key)
        with patch.object(self.worker, "verification_binding", side_effect=lambda job, blob, task, profile: {
                    "task": task, "feature_profile": profile, "test_filter": job.get("test_filter")}), \
                patch.object(self.worker, "cached_check_result", side_effect=cached), \
                patch.object(self.worker, "record_check_result", side_effect=lambda job, binding, key, log: self.recorded.append(key)), \
                patch.object(self.worker, "dependencies", return_value="dependencies ok\n"), \
                patch.object(self.worker, "sidekick_compile_check", side_effect=self.sidekick_fn or (lambda *a, **k: self.sidekick)), \
                patch.object(self.worker, "phase", side_effect=phases):
            try:
                log = self.worker.combined_check(job, b"snapshot", 600, extract, build_argv=build_argv)
                error = None
            except (RuntimeError, TimeoutError) as raised:
                log, error = None, raised
        return job, phases, log, error

    def rows(self, job):
        return {row["part"]: row for row in job["check_parts_result"]}

    def test_two_filters_share_one_test_build_and_the_build_covers_compile_default(self):
        job, phases, log, error = self.run_parts(
            ["dependencies", "compile:default", "compile:live", "test:storage", "test:attachment"])
        self.assertIsNone(error)
        builds = [c for c in phases.calls if c[0] == "compile_test" and c[1] == FULL_BUILD]
        self.assertEqual(1, len(builds))                                    # one test build for both filters
        self.assertEqual(2, len([c for c in phases.calls if c[0] == "test"]))
        self.assertNotIn(module.check_argv("check", "default"), [c[1] for c in phases.calls])   # covered, not rerun
        self.assertIn(module.check_argv("check", "live"), [c[1] for c in phases.calls])         # here: no sidekick
        rows = self.rows(job)
        self.assertEqual({"passed"}, {r["status"] for r in rows.values()})
        self.assertEqual(("test build", True), (rows["compile:default"]["covered_by"], rows["compile:default"]["tests_compiled"]))
        self.assertEqual("server", rows["compile:live"]["where"])
        self.assertEqual(4, len(self.recorded))                             # one certificate per part (not dependencies)
        self.assertTrue(job["combined_test_build"]["covers_default"])
        self.assertTrue(log.rstrip().endswith("Part test:attachment: passed"))

    def test_a_narrowed_test_build_leaves_compile_default_to_its_own_command(self):
        # Condition (a): tests_compiled only for what was really built.
        narrowed = FULL_BUILD + ["-p", "webagent-files-host-storage"]
        self.assertFalse(module.test_build_covers_default(narrowed))
        self.assertTrue(module.test_build_covers_default(module.check_argv("test")))
        job, phases, _, error = self.run_parts(["compile:default", "test:storage"], build_argv=narrowed)
        self.assertIsNone(error)
        self.assertIn(module.check_argv("check", "default"), [c[1] for c in phases.calls])
        row = self.rows(job)["compile:default"]
        self.assertNotIn("covered_by", row)
        self.assertEqual("--tests" in module.check_argv("check", "default"), row["tests_compiled"])
        self.assertFalse(job["combined_test_build"]["covers_default"])

    def test_a_test_target_outside_the_filters_that_does_not_compile_fails_the_check(self):
        # Condition (b), FIRST MERGE 1148968f: a #[cfg(test)] module in a file no filter selects.
        broken = RuntimeError("error[E0599]: no method named `register_agent` found\n --> src/storage/agent_encryption.rs:17:15")
        job, phases, _, error = self.run_parts(["compile:default", "compile:live", "test:attachment"],
                                               Phases({"compile_test": broken}))
        self.assertIsNotNone(error)
        build = [c for c in phases.calls if c[0] == "compile_test"][0]
        self.assertEqual(FULL_BUILD, build[1])                   # the whole workspace, not the filter's crate
        rows = self.rows(job)
        self.assertEqual("not_run", rows["test:attachment"]["status"])
        self.assertEqual(("failed", False), (rows["compile:default"]["status"], rows["compile:default"]["tests_compiled"]))
        self.assertEqual("passed", rows["compile:live"]["status"])  # independent parts still finish
        self.assertIn("test:attachment (not_run)", str(error))
        self.assertIn("compile:default (failed)", str(error))
        self.assertEqual([], self.recorded[:0] + [k for k in self.recorded if not k.startswith("check|live")])

    def test_a_failed_filter_names_itself_and_the_others_still_pass(self):
        failing = RuntimeError("test tests::storage_quota ... FAILED")
        failing.failed_tests = ["tests::storage_quota"]
        job, _, _, error = self.run_parts(["test:storage", "test:attachment"],
                                          Phases({"test:storage": failing, "test:tests::storage_quota": failing}))
        rows = self.rows(job)
        self.assertEqual(("failed", "passed"), (rows["test:storage"]["status"], rows["test:attachment"]["status"]))
        self.assertEqual(["tests::storage_quota"], rows["test:storage"]["failing_tests"])
        self.assertEqual(["tests::storage_quota"], error.failed_tests)

    def test_a_crash_or_an_unlisted_failure_is_not_cleared_by_running_the_named_tests_alone(self):
        decides = lambda text, failed=("a",): module.rerun_alone_decides(RuntimeError(text), list(failed))
        one = "running 2 tests\ntest a ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n"
        self.assertTrue(decides(one))
        self.assertTrue(decides(one + "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored\n"))
        self.assertFalse(decides(one + "running 3 tests\nerror: test failed (signal: 6, SIGABRT)\n"))
        self.assertFalse(decides(one.replace("1 failed", "2 failed")))
        self.assertFalse(decides(one, ()))

    def test_a_filters_failure_that_passes_alone_does_not_count_and_every_executable_ran(self):
        failing = RuntimeError("test tests::storage_quota ... FAILED\n")
        failing.failed_tests = ["tests::storage_quota"]
        job, phases, _, error = self.run_parts(["test:storage"], Phases({"test:storage": failing}))
        self.assertIsNone(error)
        self.assertEqual(["tests::storage_quota"], self.rows(job)["test:storage"]["rerun_passed_alone"])
        first, alone = [c[1] for c in phases.calls if c[0] == "test"]
        self.assertIn("--no-fail-fast", first)
        self.assertNotIn("--no-fail-fast", alone)

    def test_the_kept_executables_all_run_after_a_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            argv = module.Executor.warm_check_test_argv({"a": folder, "b": folder}, module.test_run_argv("name", 8))
            script = argv[2].replace("/output/artifacts/a", "false").replace("/output/artifacts/b", "echo ran-b")
            script = "\n".join(line for line in script.splitlines() if not line.startswith("export"))
            done = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
        self.assertEqual(1, done.returncode)
        self.assertIn("ran-b name --test-threads=8", done.stdout)

    def test_a_part_with_a_passed_certificate_is_skipped(self):
        self.cached["test|default|storage"] = {"job_id": "c" * 36, "log": "ok"}
        job, phases, _, error = self.run_parts(["test:storage", "test:attachment"])
        self.assertIsNone(error)
        self.assertEqual(("reused", "c" * 36), (self.rows(job)["test:storage"]["status"], self.rows(job)["test:storage"]["reused_from"]))
        self.assertEqual(1, len([c for c in phases.calls if c[0] == "test"]))
        # Every part reused: nothing compiles at all.
        self.cached["test|default|attachment"] = {"job_id": "d" * 36, "log": "ok"}
        job, phases, log, _ = self.run_parts(["test:storage", "test:attachment"])
        self.assertEqual([], phases.calls)
        self.assertIn("no compiler or tests executed", log)

    def no_room(self):
        """What resources.enter raises when a phase is never admitted (#567)."""
        self.worker.resources = types.SimpleNamespace(AdmissionTimeout=NoRoom)
        return NoRoom("Resource admission timed out: release_compile_ahead")

    def test_a_step_that_never_got_its_turn_is_not_run_and_ends_as_no_room(self):
        # e1f52811: four parts not_run, reported as a failed check though nothing had compiled.
        job, _, _, error = self.run_parts(["test:storage", "compile:default"], Phases({"compile_test": self.no_room()}))
        rows = self.rows(job)
        self.assertEqual({"not_run"}, {row["status"] for row in rows.values()})
        self.assertIn("admission timed out", rows["test:storage"]["reason"])
        self.assertIsInstance(error, NoRoom)

    def test_parts_that_passed_before_the_server_was_full_are_kept(self):
        job, _, _, error = self.run_parts(["test:storage", "test:attachment"], Phases({"test:attachment": self.no_room()}))
        rows = self.rows(job)
        self.assertEqual(("passed", "not_run"), (rows["test:storage"]["status"], rows["test:attachment"]["status"]))
        self.assertIsInstance(error, NoRoom)
        self.assertEqual(["test|default|storage"], self.recorded)

    def test_a_part_out_of_time_keeps_the_parts_that_passed_and_its_own_finished_tests(self):
        program = "demo-0123456789abcdef"
        ended = TimeoutError("fixed build task timeout after 600s")
        ended.log = "webagent-tests-of %s\ntest tests::one ... ok\ntest tests::slow ... " % program
        job, _, _, error = self.run_parts(["test:storage", "test:attachment"], Phases({"test:attachment": ended}))
        self.assertIn("1 tests that passed are kept", str(error))
        self.assertEqual(["test|default|storage"], self.recorded)
        self.assertEqual(["test|default|storage"], job["verified_parts"])
        seen = []
        def phases(job, phase, kind, source, output, argv, recipe, *args, **kwargs):
            if phase == "test":
                seen.append(argv[2])
                return "webagent-tests-of %s\n" % program  # nothing was left to run
            return "ok\n"
        job, _, log, error = self.run_parts(["test:attachment"], phases=phases)
        self.assertIsNone(error)
        self.assertEqual("passed", self.rows(job)["test:attachment"]["status"])
        self.assertIn("1 tests passed in an earlier run", log)
        self.assertIn("base64 -d", seen[0])
        self.worker.config["scheduler"] = {"check_reactions": {"reuse_passed": False}}
        self.run_parts(["test:attachment"], phases=phases)
        self.assertNotIn("base64 -d", seen[1])

    def test_a_retry_runs_only_the_tests_not_passed_by_exact_name(self):
        listed = "tests::a tests::a_b tests::c"
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder) / "demo-0123456789abcdef"
            program.write_text("#!/bin/sh\ncase \"$*\" in *--list*) for t in %s;do echo \"$t: test\";done;; *) echo \"ran $*\";; esac\n" % listed)
            def ran(kept, *args):
                script = module.filtered_run_argv(["sh", "-c", "cd / && sh one %s %s" % (program, " ".join(args))], kept)[2]
                script = script.replace("/tmp/webagent", folder + "/webagent").replace("sh one ", "sh %s/webagent-one-test.sh " % folder)
                # Started through sh: the broker's test container mounts /tmp noexec.
                script = script.replace('exec "$f"', 'exec sh "$f"').replace('$("$f"', '$(sh "$f"')
                return subprocess.run(["sh", "-c", script], capture_output=True, text=True, check=True).stdout.splitlines()[1:]
            self.assertEqual(["ran tests:: --test-threads=8"], ran({}, "tests::", "--test-threads=8"))
            self.assertEqual(["ran --exact tests::a_b tests::c --test-threads=8"], ran({program.name: ["tests::a"]}, "tests::", "--test-threads=8"))
            self.assertEqual([], ran({program.name: listed.split()}, "tests::"))
            self.assertEqual(["ran tests::"], ran({"other-0123456789abcdef": ["tests::a"]}, "tests::"))
        # A program with too many names for one command line runs in full, the others keep their names.
        import hashlib
        many = {"big-0123456789abcdef": [hashlib.sha256(b"%d" % n).hexdigest() for n in range(4000)], "small-0123456789abcdef": ["tests::a"]}
        self.assertLess(max(map(len, module.filtered_run_argv(["cargo", "test"], many))), 100000)

    def test_only_passed_tests_after_a_named_program_are_kept(self):
        log = ("test tests::cut ... ok\nwebagent-tests-of a-0123456789abcdef\ntest tests::one ... ok\ntest tests::two ... FAILED\n"
               "test tests::three ... ignored\ntest tests::four - should panic ... ok\ntext test tests::five ... ok\nwebagent-tests-of ../x\ntest tests::six ... ok\n")
        self.assertEqual({"a-0123456789abcdef": ["tests::four", "tests::one"]}, module.finished_tests(log))

    def test_a_passed_part_of_a_failed_check_is_reused_but_not_a_cancelled_or_revoked_one(self):
        binding = {"task": "test"}
        job = {"job_id": str(uuid.uuid4())}
        key, _ = self.worker.cached_check_result(binding)
        self.worker.record_parts(job, {"test:a": {"status": "passed"}}, {"test:a": (binding, key)}, {"test:a": "log"})
        receipt = Path(self.temp.name) / (job["job_id"] + ".json")
        for changes, reused in (({"status": "failed"}, True), ({"status": "completed"}, True), ({"status": "cancelled"}, False),
                                ({"status": "failed", "revoked": True}, False), ({"status": "failed", "verified_parts": []}, False)):
            with self.subTest(changes):
                receipt.write_text(json.dumps({**job, "operation": "check", **changes}))
                self.assertEqual(reused, self.worker.cached_check_result(binding)[1] is not None)

    def test_a_real_failure_beside_a_step_without_a_turn_stays_a_failure(self):
        failing = RuntimeError("test tests::storage_quota ... FAILED")
        failing.failed_tests = ["tests::storage_quota"]
        _, _, _, error = self.run_parts(["test:storage", "test:attachment"],
                                        Phases({"test:storage": failing, "test:attachment": self.no_room()}))
        self.assertIsInstance(error, RuntimeError)
        self.no_room()
        # A test build that does not compile is a failure, whatever its test parts say.
        job, _, _, error = self.run_parts(["test:storage", "compile:live"],
                                          Phases({"compile_test": RuntimeError("error[E0308]: mismatched types")}))
        self.assertIsInstance(error, RuntimeError)
        self.assertEqual("the test build failed", self.rows(job)["test:storage"]["reason"])

    def test_a_failure_whose_run_alone_got_no_turn_stays_a_failure_and_the_other_parts_finish(self):
        failing = RuntimeError("test tests::foo ... FAILED")
        failing.failed_tests = ["tests::foo"]
        no_room = self.no_room()
        class Rerun(Phases):
            def __call__(self, job, phase, kind, source, output, argv, *args, **kwargs):
                if phase == "test" and "tests::foo" in cargo_of(argv):
                    raise no_room
                return super().__call__(job, phase, kind, source, output, argv, *args, **kwargs)
        job, _, _, error = self.run_parts(["test:foo,bar", "test:attachment"], Rerun({"test": failing}))
        rows = self.rows(job)
        self.assertEqual(("failed", "passed"), (rows["test:foo,bar"]["status"], rows["test:attachment"]["status"]))
        self.assertEqual(["tests::foo"], rows["test:foo,bar"]["failing_tests"])
        self.assertIsInstance(error, RuntimeError)
        self.assertEqual(["test|default|attachment"], self.recorded)

    def test_a_filter_that_matches_nothing_fails_its_part(self):
        class Empty(Phases):
            def __call__(self, job, phase, *args, **kwargs):
                out = super().__call__(job, phase, *args, **kwargs)
                return "test result: ok. 0 passed; 0 failed; 0 ignored\n" if phase == "test" else out
        job, _, _, error = self.run_parts(["test:nothing_here"], Empty())
        self.assertEqual("the filter matched no Rust test", self.rows(job)["test:nothing_here"]["reason"])
        self.assertIsNotNone(error)

    def test_tests_decided_on_the_sidekick_are_not_run_or_built_again_here(self):
        good = {"log": "test tests::one ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored\n", "error": None, "rerun": None, "seconds": 2}
        for results, here in (({"one": good, "two": good}, 0), ({"one": good}, 1)):
            with patch.object(self.worker, "tests_for_sidekick", return_value=True), \
                    patch.object(self.worker, "sidekick_filtered", return_value={"build": "built\n", "results": results}):
                job, phases, log, error = self.run_parts(["compile:default", "test:one", "test:two"])
            self.assertIsNone(error)
            rows = self.rows(job)
            self.assertEqual({"passed"}, {row["status"] for row in rows.values()})
            self.assertEqual(("sidekick", "sidekick"), (rows["compile:default"]["where"], rows["test:one"]["where"]))
            self.assertEqual((here, here), tuple(sum(c[0] == name for c in phases.calls) for name in ("compile_test", "test")))

    def test_a_compile_error_on_the_sidekick_fails_the_check_without_a_build_here(self):
        with patch.object(self.worker, "tests_for_sidekick", return_value=True), \
                patch.object(self.worker, "sidekick_filtered", side_effect=RuntimeError("error[E0425]: no value")):
            job, phases, log, error = self.run_parts(["compile:default", "test:one"])
        self.assertIsInstance(error, RuntimeError)
        self.assertEqual(("failed", "not_run"), tuple(self.rows(job)[p]["status"] for p in ("compile:default", "test:one")))
        self.assertEqual([], phases.calls)

    def test_live_on_the_sidekick_is_recorded_there(self):
        self.sidekick = "remote live log\n"
        job, phases, _, error = self.run_parts(["compile:live", "test:storage"])
        self.assertIsNone(error)
        self.assertEqual("sidekick", self.rows(job)["compile:live"]["where"])
        self.assertNotIn(module.check_argv("check", "live"), [c[1] for c in phases.calls])

    def test_core_runs_beside_the_build_on_the_sidekick_after_live(self):
        calls = []
        def sidekick(job, application, output, argv, recipe, timeout):
            calls.append((list(argv), recipe))
            return "remote %s log\n" % recipe
        self.sidekick_fn = sidekick
        job, phases, _, error = self.run_parts(["compile:live", "compile:core", "test:storage"])
        self.assertIsNone(error)
        rows = self.rows(job)
        self.assertEqual([module.check_argv("check", "live"), module.check_argv("check", "core")], [c[0] for c in calls])
        self.assertEqual("engine:rust1.90:check:core-v1", calls[1][1])
        self.assertEqual(("passed", "sidekick", False), (rows["compile:core"]["status"], rows["compile:core"]["where"],
                                                         rows["compile:core"]["tests_compiled"]))
        self.assertNotIn(module.check_argv("check", "core"), [c[1] for c in phases.calls])  # not run again here
        self.assertIn("check|core|None", self.recorded)

    def test_core_runs_here_when_the_sidekick_hands_it_back_and_its_compile_error_fails_only_that_part(self):
        order = []
        def phases(job, phase, kind, source, output, argv, recipe, *args, **kwargs):
            order.append(recipe)
            if recipe == "engine:rust1.90:check:core-v1":
                raise RuntimeError("error[E0433]: cannot find `guest_retention`")
            return Phases()(job, phase, kind, source, output, argv, recipe)
        job, _, _, error = self.run_parts(["compile:default", "compile:live", "compile:core", "test:storage"], phases=phases)
        rows = self.rows(job)
        self.assertIn("compile:core (failed)", str(error))
        self.assertEqual(("failed", "passed", "passed", "passed"), tuple(rows[p]["status"] for p in
                         ("compile:core", "compile:live", "compile:default", "test:storage")))
        self.assertEqual(("server", "server"), (rows["compile:live"]["where"], rows["compile:core"]["where"]))
        self.assertEqual(["engine:rust1.90:compile_test", "engine:rust1.90:test", "engine:rust1.90:check:live-context-v1",
                          "engine:rust1.90:check:core-v1"], order)

    def test_a_sidekick_compile_error_in_live_still_runs_core(self):
        def sidekick(job, application, output, argv, recipe, timeout):
            if "live-context" in argv:
                raise RuntimeError("error[E0425]: live only")
            return "remote core log\n"
        self.sidekick_fn = sidekick
        job, _, _, error = self.run_parts(["compile:live", "compile:core"])
        rows = self.rows(job)
        self.assertEqual(("failed", "sidekick"), (rows["compile:live"]["status"], rows["compile:live"]["where"]))
        self.assertEqual(("passed", "sidekick"), (rows["compile:core"]["status"], rows["compile:core"]["where"]))
        self.assertIn("compile:live (failed)", str(error))

    def test_stable_is_exactly_the_stable_release_feature_set_without_its_optimization(self):
        argv = module.check_argv("check", "stable")
        release = module.Executor.live_recipe(stable=True)[2].splitlines()[-1].split()
        self.assertEqual(["cargo", "build", "--workspace", "--profile", "stable"], release[:5])
        self.assertEqual(sorted({*release[2:]} - {"--profile", "stable"}), sorted(argv[2:]))
        self.assertEqual(["cargo", "check"], argv[:2])
        self.assertIn("--workspace", argv)
        self.assertNotIn("dev-boundaries", " ".join(argv))

    def test_stable_runs_on_the_sidekick_after_core_and_here_when_handed_back(self):
        calls = []
        def sidekick(job, application, output, argv, recipe, timeout):
            calls.append(recipe)
            return None if recipe == "engine:rust1.90:check:stable-v1" else "remote log\n"
        self.sidekick_fn = sidekick
        job, phases, _, error = self.run_parts(["compile:stable", "compile:core", "compile:live"])
        self.assertIsNone(error)
        self.assertEqual(["engine:rust1.90:check:live-context-v1", "engine:rust1.90:check:core-v1",
                          "engine:rust1.90:check:stable-v1"], calls)
        self.assertEqual({"compile:live": "sidekick", "compile:core": "sidekick", "compile:stable": "server"},
                         {part: row["where"] for part, row in self.rows(job).items()})
        self.assertIn(module.check_argv("check", "stable"), [c[1] for c in phases.calls])
        self.assertIs(False, self.rows(job)["compile:stable"]["tests_compiled"])
        self.assertIn("check|stable|None", self.recorded)

    def test_a_stable_only_compile_error_fails_the_check_and_only_that_part(self):
        def sidekick(job, application, output, argv, recipe, timeout):
            if recipe == "engine:rust1.90:check:stable-v1":
                raise RuntimeError("error[E0433]: stable only")
            return "remote log\n"
        self.sidekick_fn = sidekick
        job, _, _, error = self.run_parts(["compile:live", "compile:core", "compile:stable"])
        self.assertIn("compile:stable (failed)", str(error))
        self.assertEqual(["passed", "passed", "failed"], [row["status"] for row in self.rows(job).values()])

    def test_a_core_part_with_a_passed_certificate_is_reused(self):
        self.cached["check|core|None"] = {"job_id": "core-before", "log": "ok"}
        job, _, _, error = self.run_parts(["compile:core", "test:storage"])
        self.assertIsNone(error)
        row = self.rows(job)["compile:core"]
        self.assertEqual(("reused", "core-before", False), (row["status"], row["reused_from"], row["tests_compiled"]))

    def test_parts_are_validated(self):
        self.assertEqual(["dependencies", "test:a"], module.check_parts(["dependencies", "test:a"]))
        self.assertEqual(["compile:core"], module.check_parts(["compile:core"]))
        for bad in ([], ["test:"], ["test"], ["compile:other"], ["compile:default", "compile:default"],
                    ["test:a b"], ["test:x"] * 1 + ["test:%d" % i for i in range(16)], "compile:default"):
            with self.assertRaises(ValueError):
                module.check_parts(bad)


class CombinedRequestTests(unittest.TestCase):
    setUp = broker_tests.SchedulerBrokerTests.setUp
    tearDown = broker_tests.SchedulerBrokerTests.tearDown
    call = broker_tests.SchedulerBrokerTests.call
    begin = broker_tests.SchedulerBrokerTests.begin

    def request(self, label, **extra):
        item = self.begin(label)
        tree = Path(item["workspace_path"]).parent
        digest = self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        return item, {"task_id": item["task_id"], "expected_inputs_sha256": digest, "request_id": "combined-" + label, **extra}

    def test_parts_need_check_combined_and_enforced_admission(self):
        item, args = self.request("combined-refusals")
        with self.assertRaisesRegex(ValueError, "parts apply only to check=combined"):
            self.call("v3_cargo_task", {**args, "task": "check", "parts": ["compile:default"]})
        with self.assertRaisesRegex(PermissionError, "Combined checks require enforced resource admission"):
            self.call("v3_cargo_task", {**args, "task": "combined", "parts": ["compile:default"]})
        with patch.object(self.broker.resources, "enabled", True):
            with self.assertRaisesRegex(ValueError, "Unknown check part"):
                self.call("v3_cargo_task", {**args, "task": "combined", "parts": ["compile:other"]})

    def test_a_combined_request_records_its_parts_and_a_budget_per_part(self):
        item, args = self.request("combined-queued")
        with patch.object(self.broker.resources, "enabled", True), patch.object(self.broker, "_start_next"):
            result = self.call("v3_cargo_task", {**args, "task": "combined", "timeout_seconds": 600,
                                                 "parts": ["dependencies", "compile:default", "test:storage", "test:attachment"]})
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual(("combined", ["dependencies", "compile:default", "test:storage", "test:attachment"]),
                         (job["check_task"], job["check_parts"]))
        self.assertEqual(3600, job["check_timeout"])                       # three compile/test parts x 1200 s, capped
        self.assertEqual(job["job_id"], item["last_check_job_id"])

    def test_a_compiling_check_gets_the_compile_limit_and_a_shorter_one_is_kept(self):
        cases = [("clippy", {}, 1200), ("test", {"test_filter": "storage"}, 1200), ("test", {"test_filter": "tests::"}, 3600), ("check", {"timeout_seconds": 90}, 90),
                 ("fmt", {}, 600), ("test", {}, 3600), ("combined", {"parts": ["compile:default"]}, 1200),
                 ("combined", {"parts": ["compile:default", "test:a"], "timeout_seconds": 300}, 600)]
        for index, (task, extra, expected) in enumerate(cases):
            _, args = self.request("compile-limit-%d" % index)
            with self.subTest(task=task, extra=extra), patch.object(self.broker.resources, "enabled", True), \
                    patch.object(self.broker, "_start_next"):
                result = self.call("v3_cargo_task", {**args, "task": task, **extra})
                self.assertEqual(expected, self.broker.jobs[result["job_id"]]["check_timeout"])

    def test_the_limits_file_is_read_live_and_a_retry_survives_its_change(self):
        host = broker_tests.fixtures.host
        with tempfile.TemporaryDirectory() as folder, patch.object(host, "SOURCE", Path(folder)):
            path = Path(folder) / "config/system/build-limits.json"
            path.parent.mkdir(parents=True)
            both = lambda: (host.build_limit_seconds("check_compile_minutes"), host.build_limit_seconds("audit_minutes"))
            self.assertEqual((1200, 900), both())                          # no file
            for text in ("not json", "[]", '{"check_compile_minutes": 9, "audit_minutes": true}'):
                path.write_text(text)
                self.assertEqual((1200, 900), both())
            path.write_text('{"check_compile_minutes": 30, "audit_minutes": 25}')
            self.assertEqual((1800, 1500), both())
            for name, good, low, high in (("audit_pause_failures", 25, 1, 101), ("audit_tries", 1, 0, 11)):
                self.assertEqual(3, host.build_limit(name))
                for value, used in ((good, good), (low, 3), (high, 3), (str(good), 3)):
                    path.write_text(json.dumps({name: value}))
                    self.assertEqual(used, host.build_limit(name))
        _, args = self.request("compile-limit-retry")
        with patch.object(self.broker.resources, "enabled", True), patch.object(self.broker, "_start_next"):
            first = self.call("v3_cargo_task", {**args, "task": "clippy"})
            with patch.object(host, "build_limit_seconds", return_value=1800):
                again = self.call("v3_cargo_task", {**args, "task": "clippy"})
        self.assertEqual(first["job_id"], again["job_id"])


class DashboardPartsTests(unittest.TestCase):
    def test_part_rows_are_trimmed_for_the_card(self):
        view = broker_tests.fixtures.host.check_parts_view([
            {"part": "test:storage", "status": "failed", "seconds": 12.5, "failing_tests": ["t%d" % i for i in range(9)],
             "reason": "first line of the panic\nsecond line\n" + "x" * 500},
            {"part": "compile:live", "status": "passed", "seconds": 107, "where": "sidekick", "tests_compiled": True}])
        self.assertEqual(["t0", "t1", "t2", "t3", "t4"], view[0]["failing_tests"])
        self.assertEqual("first line of the panic", view[0]["reason"])
        self.assertEqual({"part": "compile:live", "status": "passed", "seconds": 107, "where": "sidekick", "tests_compiled": True}, view[1])
        self.assertEqual([], broker_tests.fixtures.host.check_parts_view(None))


class CombinedCliEntryTests(unittest.TestCase):
    """The request the CLI really sends, through the entry it really reaches (12-21: `buildctl check --part` was refused
    by the build_work check entry's own allow-list while cargo_request, which the earlier tests called, accepted it)."""
    setUp = broker_tests.SchedulerBrokerTests.setUp
    tearDown = broker_tests.SchedulerBrokerTests.tearDown
    call = broker_tests.SchedulerBrokerTests.call
    begin = broker_tests.SchedulerBrokerTests.begin

    def cli_request(self, *argv):
        import io
        from test_buildctl_wait import client
        with patch("sys.argv", ["buildctl", "check", *argv]), patch.object(client, "call", return_value={"status": "queued"}) as sent, \
                patch("sys.stdout", new=io.StringIO()):
            self.assertEqual(0, client.main())
        name, request = sent.call_args.args[:2]
        self.assertEqual("build_work", name)
        return request

    def test_buildctl_check_with_parts_reaches_the_broker_and_queues_a_combined_check(self):
        item = self.begin("combined-cli")
        tree = Path(item["workspace_path"]).parent
        digest = self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        request = self.cli_request(item["task_id"], "--expected", digest, "--request-id", "combined-cli-request",
                                   "--part", "dependencies", "--part", "compile:default", "--part", "test:storage")
        self.assertEqual(("check", "combined", ["dependencies", "compile:default", "test:storage"]),
                         (request["action"], request["check"], request["parts"]))
        with patch.object(self.broker.resources, "enabled", True), patch.object(self.broker, "_start_next"):
            result = self.call("build_work", request)
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual(("combined", ["dependencies", "compile:default", "test:storage"]), (job["check_task"], job["check_parts"]))

    def test_buildctl_check_with_compile_core_queues_a_combined_check_that_requires_it(self):
        item = self.begin("combined-cli-core")
        tree = Path(item["workspace_path"]).parent
        digest = self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        request = self.cli_request(item["task_id"], "--expected", digest, "--request-id", "combined-cli-core",
                                   "--part", "compile:default", "--part", "compile:core")
        with patch.object(self.broker.resources, "enabled", True), patch.object(self.broker, "_start_next"):
            result = self.call("build_work", request)
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual((["compile:default", "compile:core"], True), (job["check_parts"], job["core_part_required"]))

    def test_the_operator_check_entry_still_refuses_unknown_arguments(self):
        item = self.begin("combined-cli-unknown")
        with self.assertRaisesRegex(ValueError, "Unsupported check arguments: shards"):
            self.call("build_work", {"action": "check", "task_id": item["task_id"], "check": "combined",
                                     "expected_inputs_sha256": "a" * 64, "parts": ["compile:default"], "shards": 2})


class CombinedFinishTests(unittest.TestCase):
    from test_merge_light_route import FinishEvidenceTests as _evidence
    setUp = _evidence.setUp
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write
    checked = _evidence.checked

    def finish(self, item, digest):
        return self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                        "if_checked": True})

    def test_a_compile_part_that_built_test_code_gives_the_compile_route(self):
        item, digest = self.checked("combined-finish", check_task="combined", check_parts_result=[
            {"part": "compile:default", "status": "passed", "tests_compiled": True, "covered_by": "test build"},
            {"part": "test:storage", "status": "passed"}])
        result = self.finish(item, digest)
        self.assertEqual("compile", result["check_route"])

    def test_a_new_combined_check_without_core_is_refused_and_says_what_to_add(self):
        item, digest = self.checked("combined-no-core", check_task="combined", core_part_required=True, check_parts_result=[
            {"part": "compile:default", "status": "passed", "tests_compiled": True, "covered_by": "test build"},
            {"part": "compile:live", "status": "passed", "tests_compiled": True}])
        with self.assertRaisesRegex(ValueError, "no passed compile:core part.*Add --part compile:core"):
            self.finish(item, digest)

    def test_a_new_combined_check_with_core_passed_or_reused_gives_the_compile_route(self):
        for status in ("passed", "reused"):
            item, digest = self.checked("combined-core-" + status, check_task="combined", core_part_required=True,
                                        check_parts_result=[
                {"part": "compile:default", "status": "passed", "tests_compiled": True, "covered_by": "test build"},
                {"part": "compile:core", "status": status, "tests_compiled": False}])
            self.assertEqual("compile", self.finish(item, digest)["check_route"])

    def test_stable_is_not_required_as_release_evidence_and_alone_is_not_enough(self):
        # No development release compiles the stable feature set; the core tests above pass without the part.
        item, digest = self.checked("combined-stable-only", check_task="combined", core_part_required=True, check_parts_result=[
            {"part": "compile:core", "status": "passed", "tests_compiled": False},
            {"part": "compile:stable", "status": "passed", "tests_compiled": False}])
        with self.assertRaisesRegex(ValueError, "no passed compile part that built test code"):
            self.finish(item, digest)

    def test_a_combined_check_from_before_the_rule_stays_valid_without_core(self):
        # No core_part_required: created by a broker without compile:core (12-21 evidence such as 7a3f47a4).
        item, digest = self.checked("combined-old", check_task="combined", check_parts_result=[
            {"part": "compile:default", "status": "passed", "tests_compiled": True, "covered_by": "test build"}])
        self.assertEqual("compile", self.finish(item, digest)["check_route"])

    def test_filtered_test_parts_alone_are_not_release_evidence(self):
        item, digest = self.checked("combined-tests-only", check_task="combined", check_parts_result=[
            {"part": "test:storage", "status": "passed"},
            {"part": "compile:live", "status": "passed", "tests_compiled": False}])
        with self.assertRaisesRegex(ValueError, "no passed compile part that built test code"):
            self.finish(item, digest)


if __name__ == "__main__":
    unittest.main()
