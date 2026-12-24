"""Opt-in test groups: the listed-group check mode, its admission, results, nightly run and timer."""
import hashlib
import importlib.util
import json
import io
import os
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import types
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
ROOT = Path(__file__).resolve().parents[1] / "build-service"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


executor = load("opt_in_executor", ROOT / "executor.py")
lifecycle = load("opt_in_lifecycle", ROOT / "lifecycle.py")
buildctl = load("opt_in_buildctl", ROOT / "buildctl.py")

PANIC = "thread 'multi_loop_tests::killed_loop' panicked at src/multi_loop_tests.rs:412:9:\nrun claimed twice"


def libtest(results, failure_text=""):
    lines = ["running %d tests" % len(results)]
    lines += ["test %s ... %s" % (name, outcome) for name, outcome in results]
    if failure_text:
        lines += ["", "failures:", "", "---- multi_loop_tests::killed_loop stdout ----", failure_text, "",
                  "failures:", "    multi_loop_tests::killed_loop", ""]
    failed = sum(outcome == "FAILED" for _, outcome in results)
    lines.append("test result: %s. %d passed; %d failed; 0 ignored" % ("FAILED" if failed else "ok", len(results) - failed, failed))
    return "\n".join(lines) + "\n"


class GroupListTests(unittest.TestCase):
    def test_only_listed_groups_are_accepted(self):
        self.assertEqual(executor.test_group_request("multi_loop"), ("multi_loop", 1, 1800))
        for group in ("unknown", "multi_loop --nocapture", "", None, 3):
            with self.assertRaises(ValueError):
                executor.test_group_request(group)

    def test_repeat_and_run_timeout_bounds(self):
        self.assertEqual(executor.test_group_request("multi_loop", 30, 60)[1:], (30, 60))
        for repeat in (0, 31, -1, "2", True, 2.0):
            with self.assertRaises(ValueError):
                executor.test_group_request("multi_loop", repeat)
        for timeout in (59, 3601, "600"):
            with self.assertRaises(ValueError):
                executor.test_group_request("multi_loop", 1, timeout)

    def test_the_group_fixes_the_whole_cargo_command(self):
        self.assertEqual(executor.test_group_argv("multi_loop"),
                         ["cargo", "test", "--locked", "--offline", "--bin", "webagent-v3", "multi_loop", "--",
                          "--test-threads=1", "--ignored"])
        self.assertEqual(executor.test_group_argv("multi_loop", compile_only=True)[-1], "--no-run")

    def test_an_app_image_group_runs_only_its_built_executable(self):
        self.assertEqual(executor.test_group_argv("browser", compile_only=True),
                         ["cargo", "test", "--locked", "--offline", "-p", "webagent-worker", "--test", "browser", "--no-run"])
        with tempfile.TemporaryDirectory() as folder:
            deps = Path(folder) / "deps"
            deps.mkdir()
            (deps / "browser-0123456789abcded.d").write_text("not a program")
            program = deps / "browser-0123456789abcded"
            # Python runs the file its argument names; the check's own /tmp allows no programs, only a link to one.
            program.symlink_to(sys.executable)
            (Path(folder) / "a_real_browser").write_text("print('ran the browser test')")
            argv = executor.test_group_argv("browser")
            argv[2] = argv[2].replace("/output/target/debug/deps", str(deps))
            self.assertEqual(subprocess.run(argv, capture_output=True, text=True, cwd=folder).stdout, "ran the browser test\n")
            program.unlink()
            self.assertNotEqual(subprocess.run(argv).returncode, 0)

    def test_group_runs_take_the_lowest_cpu_weight(self):
        worker = executor.Executor(None, None, {})
        self.assertEqual(worker.cpu_weight_args("test", {"check_task": "test_group"}), ["--cpu-shares", "2"])
        self.assertEqual(worker.cpu_weight_args("compile_test", {"check_task": "test_group"}), ["--cpu-shares", "2"])
        self.assertEqual(worker.cpu_weight_args("test", {"check_task": "test"}), [])


class ReportTests(unittest.TestCase):
    def test_failure_output_keeps_the_panic_even_when_long(self):
        noise = "child loop log line\n" * 20000
        report = executor.test_run_report(libtest([("multi_loop_tests::a", "ok"), ("multi_loop_tests::killed_loop", "FAILED")],
                                                  noise + PANIC))
        self.assertEqual(report["tests"], {"multi_loop_tests::a": "passed", "multi_loop_tests::killed_loop": "failed"})
        self.assertIn("run claimed twice", report["failure_output"])
        self.assertIn("bytes cut", report["failure_output"])
        self.assertLessEqual(len(report["failure_output"].encode()),
                             executor.FAILURE_HEAD_BYTES + executor.FAILURE_TAIL_BYTES + 64)

    def test_a_failed_test_whose_result_line_is_broken_is_still_named(self):
        """#616, job ec6b4a9d: a child loop's output landed inside the result line and no failed test was listed."""
        output = libtest([("multi_loop_tests::a", "ok"), ("multi_loop_tests::killed_loop", "FAILED")], PANIC)
        broken = output.replace("killed_loop ... FAILED", "killed_loop ... loop 0 serves\nFAILED")
        self.assertNotIn("... FAILED", broken)
        report = executor.test_run_report(broken)
        self.assertEqual(report["tests"], {"multi_loop_tests::a": "passed", "multi_loop_tests::killed_loop": "failed"})
        self.assertFalse(report["names_missing"])
        # The list broken too: the damaged name is not shown, and the gap is said.
        damaged = broken.replace("    multi_loop_tests::killed_loop", '    multi_loop_tests::kil{"level":"info"}').replace("---- multi_loop_tests::killed_loop stdout ----", "")
        report = executor.test_run_report(damaged)
        self.assertEqual((report["tests"], report["names_missing"]), ({"multi_loop_tests::a": "passed"}, True))

    def test_a_failed_test_that_is_named_nowhere_is_said_openly(self):
        output = "test multi_loop_tests::a ... ok\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n"
        report = executor.test_run_report(output)
        self.assertTrue(report["names_missing"])
        result = {"group": "multi_loop", "passed_runs": 0, "runs": [
            {"repetition": 1, "status": "failed", "seconds": 3, "tests": report["tests"], "names_missing": True}]}
        self.assertIn("name of a failed test could not be read", executor.test_group_summary(result, "a" * 64))

    def test_a_run_without_failures_section_keeps_its_tail(self):
        report = executor.test_run_report("running 5 tests\ntest multi_loop_tests::a ... ok\n" + PANIC)
        self.assertIn("run claimed twice", report["failure_output"])


class FakeRunner:
    def __init__(self):
        self.job_context = types.SimpleNamespace(event=None)

    def execution_application_blob(self, blob):
        return blob

    def execution_source_digest(self, source):
        return "same"


class ExecutorTests(unittest.TestCase):
    def run_group(self, outcomes, repeat):
        with tempfile.TemporaryDirectory() as folder:
            worker = executor.Executor(FakeRunner(), None, {"state_root": folder})
            calls = []
            worker.dependencies = lambda *a, **k: ""

            def phase(job, name, kind, source, output, argv, profile, timeout=3600, **_):
                calls.append((name, argv, timeout))
                if name == "compile_test":
                    return "compiled\n"
                outcome = outcomes[len([c for c in calls if c[0] == "test"]) - 1]
                if outcome == "pass":
                    return libtest([("multi_loop_tests::a", "ok"), ("multi_loop_tests::killed_loop", "ok")])
                if outcome == "timeout":
                    error = TimeoutError("fixed build task timeout")
                    error.log = "running 2 tests\ntest multi_loop_tests::a ... ok\n" + PANIC
                    raise error
                raise RuntimeError("fixed command failed: " + libtest(
                    [("multi_loop_tests::a", "ok"), ("multi_loop_tests::killed_loop", "FAILED")], PANIC))
            worker.phase = phase
            job = {"job_id": str(uuid.uuid4()), "test_group": "multi_loop", "test_repeat": repeat,
                   "test_run_timeout": 900, "inputs_sha256": "a" * 64, "check_task": "test_group"}
            try:
                log = worker.test_group(job, b"blob", lambda path, blob: (path / "v3").mkdir(parents=True))
                error = None
            except RuntimeError as raised:
                log, error = None, raised
            return job, calls, log, error

    def test_every_repetition_runs_and_failures_keep_their_output(self):
        job, calls, log, error = self.run_group(["pass", "fail", "pass", "timeout"], 4)
        self.assertEqual([c[0] for c in calls], ["compile_test", "test", "test", "test", "test"])
        self.assertTrue(all(c[2] == 900 for c in calls[1:]))
        result = job["test_group_result"]
        self.assertEqual([r["status"] for r in result["runs"]], ["passed", "failed", "passed", "timed_out"])
        self.assertEqual((result["passed_runs"], result["failed_runs"]), (2, 2))
        self.assertEqual(result["runs"][1]["tests"]["multi_loop_tests::killed_loop"], "failed")
        self.assertIn("run claimed twice", result["runs"][1]["failure_output"])
        self.assertIn("run claimed twice", result["runs"][3]["failure_output"])
        self.assertNotIn("failure_output", result["runs"][0])
        self.assertIsNotNone(error)
        self.assertIn("2 of 4 repetitions passed", str(error))
        self.assertIn("repetition 2: failed", str(error))

    def test_all_passing_completes(self):
        job, calls, log, error = self.run_group(["pass"] * 3, 3)
        self.assertIsNone(error)
        self.assertIn("3 of 3 repetitions passed", log)

    def test_a_run_that_reports_no_test_is_a_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            worker = executor.Executor(FakeRunner(), None, {"state_root": folder})
            worker.dependencies = lambda *a, **k: ""
            worker.phase = lambda job, name, *a, **k: "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored\n"
            job = {"job_id": str(uuid.uuid4()), "test_group": "multi_loop", "check_task": "test_group"}
            with self.assertRaises(RuntimeError):
                worker.test_group(job, b"blob", lambda path, blob: (path / "v3").mkdir(parents=True))


class TestToolTests(unittest.TestCase):
    """#659: the test step has rg on every route, and the browser group runs where Chromium is."""

    def worker(self, folder, command):
        runner = types.SimpleNamespace(command=command, job_context=types.SimpleNamespace(event=None),
                                       plugin_build_lock=lambda name: threading.Lock(),
                                       execution_application_blob=lambda blob: blob, execution_source_digest=lambda source: "same")
        return executor.Executor(runner, None, {"state_root": folder, "api_container": "app"})

    def curl(self, body, calls):
        def run(argv, **kwargs):
            calls.append(argv)
            if body is None:
                raise subprocess.CalledProcessError(6, argv)
            with tarfile.open(argv[argv.index("--output") + 1], "w:gz") as tar:
                member = tarfile.TarInfo(executor.TEST_RG_MEMBER)
                member.size = len(body)
                tar.addfile(member, io.BytesIO(body))
        return patch.object(executor.subprocess, "run", run)

    def fetched(self):
        for thread in threading.enumerate():
            if thread.name == "fetch-test-rg":
                thread.join(10)

    def test_ripgrep_is_fetched_in_the_background_once_and_repaired_when_changed(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(
                executor, "TEST_RG_SHA256", hashlib.sha256(b"program").hexdigest()):
            calls = []
            worker = self.worker(folder, None)
            with self.curl(b"program", calls):
                self.assertIsNone(worker.test_rg())
                self.fetched()
                path = worker.test_rg()
                self.assertEqual((path.read_bytes(), path.stat().st_mode & 0o777), (b"program", 0o555))
                self.assertEqual(len(calls), 1)
                path.chmod(0o755)
                path.write_bytes(b"changed")
                self.assertIsNone(worker.test_rg())
                self.fetched()
                self.assertEqual(worker.test_rg().read_bytes(), b"program")
                self.assertEqual([p.name for p in path.parent.iterdir()], [path.name])

    def test_a_failed_or_wrong_download_is_never_used_and_tried_again(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(executor.sys, "stderr", io.StringIO()) as said:
            worker, calls = self.worker(folder, None), []
            for body in (None, b"other"):
                with self.curl(body, calls):
                    self.assertIsNone(worker.test_rg())
                    self.fetched()
            self.assertEqual(len(calls), 2)
            self.assertEqual(list((Path(folder) / "test-tools").iterdir()), [])
            self.assertIn("pinned checksum", said.getvalue())

    def test_the_sidekick_gets_ripgrep_only_when_it_lacks_it(self):
        with tempfile.TemporaryDirectory() as folder:
            worker = self.worker(folder, None)
            (Path(folder) / "rg").write_bytes(b"program")
            worker.test_rg = lambda: Path(folder) / "rg"
            sent = []
            worker.sidekick_call = lambda settings, *words, stdin=None, timeout=0: sent.append((words, stdin))
            for missing in ([], [executor.TEST_RG_SHA256]):
                worker.sidekick_json = lambda settings, *words, stdin=None: missing
                self.assertEqual(worker.sidekick_send_rg({"job_id": "j"}, {}), {"rg": executor.TEST_RG_SHA256})
            self.assertEqual([words for words, _ in sent], [("put-binaries", "j")])
            with tarfile.open(fileobj=io.BytesIO(sent[0][1])) as tar:
                self.assertEqual(tar.extractfile(executor.TEST_RG_SHA256).read(), b"program")
            worker.test_rg = lambda: None
            self.assertEqual(worker.sidekick_send_rg({"job_id": "j"}, {}), {})

    def test_a_run_without_ripgrep_is_never_kept_as_a_full_pass(self):
        with tempfile.TemporaryDirectory() as folder:
            worker = self.worker(folder, None)
            worker.verification_source = lambda blob: "source"
            worker.compiler_recipe = lambda: {}
            worker.ahead_program_sha256 = lambda: "program"
            ledger = Path(folder) / "test-pass-ledger"
            ledger.mkdir()
            selection = {"run": [{"key": "k", "file": "worker"}]}
            for missing in (True, False):
                job = {"job_id": "j", **({"test_rg_missing": True} if missing else {})}
                worker.record_test_passes(job, selection)
                worker.record_check_result(job, {}, "c", "log")
                self.assertEqual((ledger / "k.json").exists(), not missing)
                self.assertEqual((Path(folder) / "verification-certificates/c.json").exists(), not missing)
                self.assertEqual(worker.test_proof(b"", job) == worker.test_proof(b""), not missing)

    def run_browser(self, outcome):
        with tempfile.TemporaryDirectory() as folder:
            worker = self.worker(folder, lambda argv, **kwargs: "sha256:" + "c" * 64 + "\n")
            worker.dependencies = lambda *a, **k: ""
            worker.phase = lambda job, name, *a, **k: "" if name == "compile_test" else "test a_real_browser ... " + outcome + "\n"
            job = {"job_id": str(uuid.uuid4()), "test_group": "browser", "check_task": "test_group"}
            try:
                worker.test_group(job, b"blob", lambda path, blob: (path / "v3").mkdir(parents=True))
            except RuntimeError:
                pass
            return job

    def test_the_browser_group_uses_the_running_apps_image_and_a_skip_is_a_failure(self):
        job = self.run_browser("ok")
        self.assertEqual(job["test_app_image"], "sha256:" + "c" * 64)
        self.assertEqual(job["test_group_result"]["passed_runs"], 1)
        self.assertEqual(self.run_browser("ignored, /usr/bin/chromedriver is absent")["test_group_result"]["failed_runs"], 1)


class BrokerTests(unittest.TestCase):
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.local = dict(self.trusted, local_caller=True)

    def test_only_the_local_operator_may_request_and_only_listed_groups(self):
        with self.assertRaises(PermissionError):
            self.call("build_work", {"action": "test_group", "group": "multi_loop", "request_id": "fixture-tg-1"})
        self.broker.resources.enabled = True
        for args in ({"group": "anything"}, {"group": "multi_loop", "repeat": 31}, {"group": "multi_loop", "repeat": 0},
                     {"group": "multi_loop", "run_timeout_seconds": 5}):
            with self.assertRaises(ValueError):
                self.call("build_work", {"action": "test_group", "request_id": "fixture-tg-1", **args}, trusted=self.local)
        with self.assertRaises(ValueError):
            self.call("build_work", {"action": "test_group", "group": "multi_loop", "request_id": "fixture-tg-1",
                                     "cargo_args": ["--", "--nocapture"]}, trusted=self.local)

    def queued_group(self):
        job_id = str(uuid.uuid4())
        job = {"job_id": job_id, "operation": "check", "check_task": "test_group", "status": "queued", "created_at": time.time(),
               "user_id": "fixture-user", "workspace": self.workspace, "task_id": None, "phase_history": []}
        self.broker.jobs[job_id] = job
        self.broker.check_runs[job_id] = (job, None, None, b"", "a" * 64, "test_group", 900, threading.Event())
        return job

    def test_a_running_release_build_defers_the_group(self):
        build = {"job_id": str(uuid.uuid4()), "operation": "build_deploy", "status": "running", "created_at": time.time() - 60}
        self.broker.jobs[build["job_id"]] = build
        job = self.queued_group()
        started = []
        with patch.object(self.broker, "_has_unresolved_release", return_value=False), \
                patch.object(self.broker.pool, "submit", side_effect=lambda *a: started.append(a)):
            self.broker._start_next()
            self.assertEqual(started, [])
            self.assertEqual(job["status"], "queued")
            self.assertEqual(job["waiting_reason"], "waits until no release build runs")
            build["status"] = "completed"
            self.broker._start_next()
        self.assertEqual(len(started), 1)
        self.assertEqual(job["status"], "running")

    def test_an_ended_install_hold_leaves_no_text_on_a_check_that_still_waits(self):
        # 12-23: checks said "held by the broker install" long after it ended, and the Steward reported that wait.
        job = self.queued_group()
        job.update(check_task="test", lease_until=time.time() + 7200)
        held = ["held by the broker install of task fix-a: starts by itself once the install ends", None]
        with patch.object(self.broker, "_has_unresolved_release", return_value=False), \
                patch.object(self.broker, "_check_held", side_effect=held), \
                patch.object(self.broker.scheduler, "mode", "enforce"), \
                patch.object(self.broker.scheduler, "queue_eligible", return_value=False):
            self.broker._start_next()
            self.assertIn("task fix-a", job["waiting_reason"])
            self.broker._start_next()
        self.assertEqual(job["status"], "queued")
        # The ended hold's text is gone; a check that still waits names its real wait instead (#411).
        self.assertNotIn("install", job.get("waiting_reason", ""))
        self.assertEqual("waits for a free build slot (the Rust build token or the check pool is in use)", job.get("waiting_reason"))

    def test_a_put_back_published_group_runs_again_on_the_current_release(self):
        # 12-22: group 61f37ca6 was pre-empted by a release and then cancelled as "task no longer open".
        # A pre-emption and a broker restart both leave it queued and out of check_runs.
        job = self.queued_group()
        lease = time.time() + 7200
        job.update(inputs_sha256="a" * 64, test_run_timeout=900, lease_until=lease, source="published")
        self.broker.check_runs.clear()
        with patch.object(self.broker, "_current_release_blob", return_value=b"current"), \
                patch.object(host, "context_digest", side_effect=lambda blob: ("d" * 64, {})):
            self.assertTrue(self.broker._restore_queued_check(job))
        call = self.broker.check_runs[job["job_id"]]
        self.assertEqual((job["status"], job["inputs_sha256"]), ("queued", "d" * 64))
        self.assertEqual((call[1], call[2], call[3], call[5], call[6]), (None, None, b"current", "test_group", 900))
        self.assertGreaterEqual(job["lease_until"], lease)
        self.broker.check_runs.clear()
        cancelled = dict(job, cancel_request=True)
        self.assertFalse(self.broker._restore_queued_check(cancelled))
        self.assertEqual(cancelled["status"], "cancelled")
        self.assertNotIn(job["job_id"], self.broker.check_runs)

    def test_published_group_takes_a_rust_check_slot_and_no_token(self):
        group = {"operation": "check", "check_task": "test_group"}
        self.assertEqual(self.broker.scheduler.job_scopes(group), set())
        self.assertTrue(host.scheduler_module.rust_check(group))


class SummaryReadTests(unittest.TestCase):
    def write(self, folder, value):
        (Path(folder) / "latest.json").write_text(json.dumps(value))
        return host.opt_in_tests_summary(Path(folder), os.getuid())

    def test_projection_and_refusals(self):
        good = {"status": "failed", "checked_at": 1795500000.5, "groups": [
            {"group": "multi_loop", "status": "failed", "job_id": str(uuid.uuid4()), "inputs_sha256": "b" * 64,
             "tests": 5, "failed_tests": ["multi_loop_tests::killed_loop"]}]}
        with tempfile.TemporaryDirectory() as folder:
            view = self.write(folder, good)
            self.assertTrue(view["available"])
            self.assertEqual(view["groups"][0]["failed_tests"], ["multi_loop_tests::killed_loop"])
            for bad in (dict(good, status="exploded"), dict(good, extra=1),
                        dict(good, groups=[dict(good["groups"][0], failed_tests=["rm -rf /"])]),
                        dict(good, groups=[dict(good["groups"][0], output="panic text")])):
                self.assertEqual(self.write(folder, bad), {"available": False, "reason": "malformed"})
            self.assertEqual(host.opt_in_tests_summary(Path(folder), os.getuid() + 1)["reason"], "refused")
            os.unlink(Path(folder) / "latest.json")
            self.assertEqual(host.opt_in_tests_summary(Path(folder), os.getuid())["reason"], "missing")


class NightlyTests(unittest.TestCase):
    def run_nightly(self, job, queue_limit=3 * 3600, refusals=0, run_limit=8 * 3600):
        calls = []
        clock = [1795500000.0]
        refused = [refusals]

        def request(name, args):
            calls.append((name, args))
            if name == "build_work":
                return {"job_id": "11111111-2222-3333-4444-555555555555", "inputs_sha256": "c" * 64}
            if name == "v3_worker_job":
                if refused[0]:
                    # A broker install restarts the broker: the socket refuses for a while.
                    refused[0] -= 1
                    raise ConnectionRefusedError(111, "Connection refused")
                # The broker answers with the job view itself (host.py v3_worker_job).
                return dict(job, job_id="11111111-2222-3333-4444-555555555555")
            return {"job": {}}

        def sleep(seconds):
            clock[0] += seconds
        with tempfile.TemporaryDirectory() as folder:
            summary = buildctl.nightly_tests(request, now=lambda: clock[0], sleep=sleep, root=folder, groups=["multi_loop"],
                                             queue_limit=queue_limit, run_limit=run_limit)
            written = json.loads((Path(folder) / "latest.json").read_text())
            self.assertTrue(host.opt_in_tests_summary(Path(folder), os.getuid())["available"])
        self.assertEqual(summary, written)
        return summary, calls

    def test_a_failed_run_names_its_failed_tests(self):
        job = {"status": "failed", "test_group_result": {"runs": [
            {"status": "failed", "tests": {"multi_loop_tests::a": "passed", "multi_loop_tests::killed_loop": "failed"}}]}}
        summary, calls = self.run_nightly(job)
        self.assertEqual(summary["status"], "failed")
        self.assertEqual(summary["groups"][0]["failed_tests"], ["multi_loop_tests::killed_loop"])
        self.assertEqual(calls[0][1]["action"], "test_group")
        self.assertNotIn("task_id", calls[0][1])

    def test_a_passing_run(self):
        job = {"status": "completed", "test_group_result": {"runs": [{"status": "passed", "tests": {"multi_loop_tests::a": "passed"}}]}}
        summary, _ = self.run_nightly(job)
        self.assertEqual((summary["status"], summary["groups"][0]["tests"]), ("passed", 1))

    def test_a_run_the_broker_cancelled_before_it_ran_is_skipped(self):
        """12-22 job 61f37ca6: a broker restart cancelled the check before any test ran; the timer reported failed."""
        job = {"status": "cancelled", "reason": "broker restarted before the check started and its task is no longer open; nothing ran"}
        summary, _ = self.run_nightly(job)
        self.assertEqual((summary["status"], summary["groups"][0]["status"]), ("skipped", "skipped"))
        failed = {"status": "cancelled", "test_group_result": {"runs": [{"status": "failed", "tests": {"multi_loop_tests::a": "failed"}}]}}
        self.assertEqual(self.run_nightly(failed)[0]["status"], "failed")

    def test_a_broker_restart_while_polling_is_retried_not_a_failure(self):
        job = {"status": "completed", "test_group_result": {"runs": [{"status": "passed", "tests": {"multi_loop_tests::a": "passed"}}]}}
        summary, calls = self.run_nightly(job, refusals=3)
        self.assertEqual(summary["status"], "passed")
        self.assertEqual([name for name, _ in calls].count("v3_worker_job"), 4)

    def test_a_broker_that_stays_unreachable_gives_skipped(self):
        summary, _ = self.run_nightly({"status": "completed"}, refusals=10_000, run_limit=600)
        self.assertEqual((summary["status"], summary["groups"][0]["status"]), ("skipped", "skipped"))

    def test_a_run_still_queued_behind_builds_is_cancelled_and_skipped(self):
        summary, calls = self.run_nightly({"status": "queued"}, queue_limit=120)
        self.assertEqual(summary["status"], "skipped")
        self.assertIn("v3_build_cancel", [name for name, _ in calls])


class TimerUnitTests(unittest.TestCase):
    def test_timer_runs_nightly_tests_as_the_owner_at_low_priority(self):
        with tempfile.TemporaryDirectory() as folder:
            calls = []
            run = lambda argv, **_: calls.append(argv)
            first = lifecycle.install_nightly_tests({"instance": "development"}, "/srv/release", "ar", unit_root=folder, run=run)
            service = (Path(folder) / "webagent-dev-opt-in-tests.service").read_text()
            timer = (Path(folder) / "webagent-dev-opt-in-tests.timer").read_text()
            self.assertIn("User=ar", service)
            self.assertIn("/srv/release/buildctl.py nightly-tests", service)
            self.assertIn("Nice=19", service)
            self.assertIn("OnCalendar=", timer)
            self.assertTrue(first["changed"])
            self.assertIn(["systemctl", "enable", "--now", "webagent-dev-opt-in-tests.timer"], calls)
            again = lifecycle.install_nightly_tests({"instance": "development"}, "/srv/release", "ar", unit_root=folder, run=run)
            self.assertFalse(again["changed"])


if __name__ == "__main__":
    unittest.main()
