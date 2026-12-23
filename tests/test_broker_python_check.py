"""check=python_test runs named broker tests in a locked container and fails only on failures it introduced."""
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import test_admin_build as fixtures

host = fixtures.host
PASSED = "test_a (test_x.A.test_a) ... ok\n\nRan 1 test in 0.01s\n\nOK\n"


def failed(*names):
    error = RuntimeError("fixed command failed")
    error.log = "".join("FAIL: %s (test_x.A.%s)\n" % (n, n) for n in names) + "Ran 2 tests in 0.01s\n\nFAILED\n"
    return error


class PythonCheckTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.root = Path(self.temp.name) / "task"
        (self.root / "v3/tests").mkdir(parents=True)
        (self.root / "v3/tests/test_x.py").write_text("")
        self.job = {"job_id": str(uuid.uuid4())}
        self.argv = []

    def tearDown(self):
        self.broker.shutdown(); self.temp.cleanup()

    def check(self, outputs, published=("v3/tests/test_x.py",)):
        def command(argv, timeout=0):
            self.argv.append(argv); value = outputs.pop(0)
            if isinstance(value, Exception): raise value
            return value
        with patch.object(self.broker.runner, "command", command, create=True), \
                patch.object(host.release, "snapshot", return_value=b"tree"), \
                patch.object(host.release, "extract", lambda root, blob, validate: root.mkdir(parents=True)), \
                patch.object(host.release, "entries", return_value={p: (0o644, b"") for p in published}), \
                patch.object(self.broker, "_current_release_blob", return_value=b"live"), \
                patch.dict(host.CONFIG["scheduler"], {"ui_test_image": "sha256:" + "e" * 64}), \
                patch.object(host, "STATE", Path(self.temp.name)):
            return self.broker.python_test_check(self.job, self.root, ["test_x"], 60)

    def test_a_passing_run_is_locked_down_and_recorded(self):
        self.assertIn("ran 1; 0 new failure", self.check([PASSED]))
        argv = self.argv[0]
        for flag in ("--network", "none", "--read-only", "--cap-drop", "ALL", "--entrypoint", "python3"):
            self.assertIn(flag, argv)
        self.assertEqual(argv[-4:], ["-c", host.PYTHON_TEST_WATCHDOG, str(host.PYTHON_TEST_LIMIT), "test_x"])
        self.assertEqual(self.job["python_test_result"]["status"], "passed")

    def test_only_failures_the_published_source_lacks_fail_the_check(self):
        summary = self.check([failed("test_a"), failed("test_a")])
        self.assertIn("not caused by this task): test_x.A.test_a", summary)
        with self.assertRaises(RuntimeError) as raised:
            self.check([failed("test_a", "test_b"), failed("test_a")])
        self.assertEqual(raised.exception.failed_tests, ["test_x.A.test_b"])
        self.assertEqual(self.job["python_test_result"]["failing_on_published_too"], ["test_x.A.test_a"])

    def test_a_test_the_watchdog_stopped_is_a_new_failure(self):
        hung = RuntimeError("fixed command failed")
        hung.log = "WATCHDOG-START test_x.A.test_a\ntest_a (test_x.A.test_a) ... Timeout (0:01:00)!\n"
        with self.assertRaises(RuntimeError) as raised:
            self.check([hung, PASSED])
        self.assertEqual(raised.exception.failed_tests, ["test_x.A.test_a"])

    def test_a_new_test_file_has_no_published_baseline(self):
        with self.assertRaises(RuntimeError):
            self.check([failed("test_a")], published=())
        self.assertEqual(len(self.argv), 1)

    def test_requests_name_existing_test_files_only(self):
        for bad in (["../x.py"], ["tests/x.py"], [], ["tests/test_x.py"] * 17):
            with self.assertRaises(ValueError):
                host.python_test_target(bad[0]) if len(bad) == 1 else self.broker.cargo_request(
                    {"task_id": "task-12345", "task": "python_test", "expected_inputs_sha256": "1" * 64, "python_tests": bad},
                    {"user_id": "u", "lease_until": time.time() + 60, "access_fingerprint": "f" * 64}, "w")
        with self.assertRaisesRegex(ValueError, "do not exist"):
            with patch.object(host.release, "snapshot", return_value=b"tree"), \
                    patch.dict(host.CONFIG["scheduler"], {"ui_test_image": "sha256:" + "e" * 64}):
                self.broker.python_test_check(self.job, self.root, ["test_missing"], 60)



class ReleaseGateTests(unittest.TestCase):
    def test_the_gate_runs_every_test_file_that_reaches_a_changed_broker_module(self):
        with tempfile.TemporaryDirectory() as temp:
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\n")
            (tests / "test_uses.py").write_text("import test_fix as fixtures\n")
            (tests / "test_other.py").write_text("import json\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/host.py", "v3/tests/test_other.py"]),
                             ["test_fix", "test_uses"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/docs/x.md"]), [])

    def test_deleted_broker_tests_and_shared_helpers_start_the_gate(self):
        """12-23: a deleted broker test file or a changed/deleted shared test helper ran no broker gate."""
        with tempfile.TemporaryDirectory() as temp, tempfile.TemporaryDirectory() as checkout:
            Path(temp, "v3/build-service").mkdir(parents=True); Path(temp, "v3/build-service/host.py").write_text("")
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\nimport broker_support\n")
            (tests / "broker_support.py").write_text("X = 1\n")
            (tests / "app_support.py").write_text("Y = 1\n")
            (tests / "test_app.py").write_text("import app_support\n")
            old = Path(checkout, "tests"); old.mkdir()
            (old / "test_gone.py").write_text("host = load('host.py')\n")
            (old / "test_gone_app.py").write_text("import json\n")
            (old / "gone_support.py").write_text("Z = 1\n")
            files = lambda changed: host.broker_test_files(Path(temp), changed, base=checkout)
            # Deleted: judged by the checkout copy.
            self.assertEqual(files(["v3/tests/test_gone.py"]), ["test_gone"])
            self.assertEqual(files(["v3/tests/test_gone_app.py"]), [])
            # A shared helper starts the gate only when a broker test file imports it.
            self.assertEqual(files(["v3/tests/broker_support.py"]), ["broker_support"])
            self.assertEqual(files(["v3/tests/app_support.py"]), [])
            (tests / "test_fix.py").write_text("host = load('host.py')\nimport json, broker_support as bs, gone_support\n")
            self.assertEqual(files(["v3/tests/gone_support.py"]), ["gone_support"])
            # The gate then runs the broker test files that import the helper.
            with patch.object(host, "SOURCE", Path(checkout)):
                self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/broker_support.py"]), ["test_fix"])
                self.assertTrue(host.broker_change({"operation": "build_deploy", "release_root": temp,
                                                    "changed_paths": ["v3/tests/test_gone.py"]}))

    def test_every_module_of_an_import_line_is_a_reference(self):
        self.assertEqual(host.test_file_refs("import a, b as c,d.e\nfrom f import g\nx = load('h.py')\n"), {"a", "b", "d", "f", "h"})

    def test_the_boot_read_wait_is_a_scheduler_setting(self):
        with patch.dict(host.CONFIG["scheduler"], {"boot_read_seconds": 45}):
            self.assertEqual(host.boot_read_seconds(), 45)
        with patch.dict(host.CONFIG["scheduler"]):
            host.CONFIG["scheduler"].pop("boot_read_seconds", None)
            self.assertEqual(host.boot_read_seconds(), 30)

    def test_a_changed_broker_test_file_alone_starts_the_gate(self):
        """12-22: a release changing only broker tests (no build-service file) ran no broker gate."""
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "v3/build-service").mkdir(parents=True); Path(temp, "v3/build-service/host.py").write_text("")
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\n")
            (tests / "test_uses.py").write_text("import test_fix as fixtures\n")
            (tests / "test_app.py").write_text("import json\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/test_fix.py"]), ["test_fix", "test_uses"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/test_app.py"]), [])
            # A merged build whose other member changed Rust: the broker test file still starts the gate.
            merged = {"operation": "build_deploy", "release_root": temp, "merge_members": ["a", "b"],
                      "changed_paths": ["v3/src/main.rs", "v3/tests/test_fix.py"]}
            self.assertTrue(host.broker_change(merged))
            self.assertTrue(host.broker_change({**merged, "changed_paths": ["v3/src/main.rs", "v3/build-service/host.py"]}))
            self.assertFalse(host.broker_change({**merged, "changed_paths": ["v3/src/main.rs", "v3/tests/test_app.py"]}))

    def test_a_host_only_release_runs_its_gate_before_publication_starts(self):
        # A gate failure must fail the release before any publication effect, never leave it uncertain.
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = {"job_id": str(uuid.uuid4()), "operation": "host_service_deploy", "release_root": temp,
                   "changed_paths": ["v3/build-service/host.py"], "lease_until": time.time() + 120}
            broker._save = lambda item: None
            with patch.object(host, "broker_gate_tests", return_value=["test_fix"]), \
                    patch.object(broker, "python_test_check", side_effect=RuntimeError("1 new failure")), \
                    patch.object(broker.ui_publication, "enabled", return_value=True), \
                    patch.object(broker.ui_publication, "run") as publish:
                with self.assertRaises(RuntimeError):
                    broker._run_ui_hot(job, b"tree")
            publish.assert_not_called()
            self.assertFalse(job.get("effects_started"))

    def gate_release(self, broker, temp, inputs="i" * 64):
        job = {"job_id": str(uuid.uuid4()), "operation": "host_service_deploy", "release_root": temp, "task_id": "gate-task",
               "inputs_sha256": inputs, "changed_paths": ["v3/build-service/host.py"], "lease_until": time.time() + 120}
        broker._save = lambda item: None
        return job

    def passed_check(self, broker, files, inputs="i" * 64, gate=True):
        check = {"job_id": str(uuid.uuid4()), "operation": "check", "check_task": "python_test", "task_id": "gate-task",
                 "status": "completed", "inputs_sha256": inputs, "finished_at": time.time(),
                 "python_test_result": {"status": "passed"}}
        if gate:check["python_gate_files"] = files
        else:check["python_test_selection"] = files
        broker.jobs[check["job_id"]] = check
        return check

    def test_a_passed_check_covering_every_gate_file_on_identical_inputs_replaces_the_gate(self):
        """12-21 group I: the release skips its broker test gate only for full coverage on byte-identical inputs."""
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = self.gate_release(broker, temp)
            check = self.passed_check(broker, ["test_a", "test_b"])
            with patch.object(host, "broker_gate_tests", return_value=["test_a", "test_b"]), \
                    patch.object(broker, "python_test_check") as ran, \
                    patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                broker._run_ui_hot(job, b"tree")
            ran.assert_not_called()
            self.assertEqual(job["python_gate_choice"], {"source": "check", "job_id": check["job_id"], "files": 2})
            self.assertNotIn("broker_tests", [p["phase"] for p in job.get("phase_history", [])])

    def test_the_gate_runs_in_its_own_phase_when_no_check_covers_it_and_says_why(self):
        cases = [("other inputs", dict(inputs="o" * 64), "ran on other inputs"),
                 ("a gate file missing", dict(), "did not run 1 gate file(s): test_b"),
                 ("a hand-picked check that left a file out", dict(gate=False), "did not run 1 gate file(s): test_b")]
        for label, kwargs, reason in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as temp:
                broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
                job = self.gate_release(broker, temp)
                self.passed_check(broker, ["test_a"] if "inputs" not in kwargs else ["test_a", "test_b"], **kwargs)
                with patch.object(host, "broker_gate_tests", return_value=["test_a", "test_b"]), \
                        patch.object(broker, "python_test_check", return_value="Python tests: ran 9; 0 new failure(s)") as ran, \
                        patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                    broker._run_ui_hot(job, b"tree")
                ran.assert_called_once()
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
                self.assertIn(reason, job["python_gate_choice"]["reason"])
                self.assertIn("broker_tests", [p["phase"] for p in job["phase_history"]])
                self.assertEqual(host.progress_note({"phase": "broker_tests"}), "Testing...")

    def run_gate(self, operation, paths, check=False):
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = self.gate_release(broker, temp)
            job.update(operation=operation, changed_paths=paths)
            if check:
                self.passed_check(broker, ["test_a"])
            with patch.object(host, "broker_gate_tests", return_value=["test_a"]), \
                    patch.object(broker, "python_test_check", return_value="Python tests: ran 3; 0 new failure(s)") as ran, \
                    patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                broker._run_ui_hot(job, b"tree")
            return job, ran
    def test_a_ui_deploy_that_changes_broker_files_runs_the_gate(self):
        """12-22: ui_deploy 2fb78177 (commit ddd42bb8) released build-service/*.py with no broker tests."""
        for operation in ("ui_deploy", "plugin_deploy"):
            with self.subTest(operation):
                job, ran = self.run_gate(operation, ["v3/web/app.js", "v3/build-service/boot_host.py"])
                ran.assert_called_once()
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
    def test_a_ui_deploy_with_only_web_files_runs_no_gate(self):
        job, ran = self.run_gate("ui_deploy", ["v3/web/app.js"])
        ran.assert_not_called()
        self.assertNotIn("python_gate_choice", job)
    def test_a_ui_deploy_with_broker_files_still_reuses_a_counted_check(self):
        job, ran = self.run_gate("ui_deploy", ["v3/web/app.js", "v3/build-service/boot_host.py"], check=True)
        ran.assert_not_called()
        self.assertEqual(job["python_gate_choice"]["source"], "check")
    def test_an_image_release_with_broker_files_runs_the_gate_before_publication(self):
        self.assertTrue(host.broker_change({"operation": "build_deploy", "changed_paths": ["v3/src/main.rs", "v3/build-service/host.py"]}))
        self.assertFalse(host.broker_change({"operation": "build_deploy", "changed_paths": ["v3/src/main.rs"]}))
        source = Path(host.__file__).read_text()
        run = source[source.index("    def _run(self, job, blob):"):]
        self.assertLess(run.index("if broker_change(job) and \"python_gate\" not in job:"), run.index("self.ui_publication.admit(job,blob"))
    def test_a_gate_check_request_is_accepted_and_resolved_to_the_gate_file_set(self):
        broker = host.Broker(Path(tempfile.mkdtemp()) / "jobs", fixtures.FakeRunner())
        with self.assertRaisesRegex(ValueError, "gate"):  # "gate" stands alone
            broker.cargo_request({"task_id": "gate-task", "task": "python_test", "expected_inputs_sha256": "a" * 64,
                                       "python_tests": ["gate", "tests/test_x.py"]}, {"user_id": "u"}, "w")
        source = Path(host.__file__).read_text()
        self.assertIn('python_targets=["gate"]if args["python_tests"]==["gate"]', source)

    def test_a_regex_search_that_backtracks_forever_is_stopped(self):
        with tempfile.TemporaryDirectory() as temp:
            sample = Path(temp, "a.rs"); sample.write_text("a" * 40 + "!\n")
            self.assertEqual(host.regex_search("a+!", [sample], 5), ([[0, 1, "a" * 40 + "!"]], False, []))
            with self.assertRaisesRegex(ValueError, "simpler pattern"):
                host.regex_search("(a+)+$", [sample], 5, timeout=1)

    def test_a_test_that_hangs_and_ignores_signals_is_stopped_after_its_own_limit(self):
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "test_hang.py").write_text(
                "import signal, time, unittest\n"
                "class H(unittest.TestCase):\n"
                "    def test_hang(self):\n"
                "        signal.signal(signal.SIGALRM, signal.SIG_IGN)\n"
                "        time.sleep(60)\n")
            started = time.monotonic()
            run = subprocess.run([sys.executable, "-B", "-c", host.PYTHON_TEST_WATCHDOG, "1", "test_hang"],
                                 cwd=temp, capture_output=True, text=True, timeout=30)
            self.assertLess(time.monotonic() - started, 20)
            self.assertEqual(host.hung_test(run.stdout + run.stderr), "test_hang.H.test_hang")


class TestChangeAdviceTests(unittest.TestCase):
    def test_source_without_a_test_gets_advice_and_a_test_silences_it(self):
        rs = "v3/crates/modules/chat/src/lib.rs"
        before, after = {rs: (0o644, b"fn a() {}")}, {rs: (0o644, b"fn a() {} fn b() {}")}
        self.assertIn("crates/modules/chat/src/lib.rs", host.test_change_advice([rs], before, after))
        tested = {rs: (0o644, b"fn a() {} #[test] fn t() {}")}
        self.assertIsNone(host.test_change_advice([rs], before, tested))
        self.assertIsNone(host.test_change_advice([rs, "v3/web/shell/shell.browser.test.mjs"], before, after))
        self.assertIsNone(host.test_change_advice(["v3/docs/x.md", "v3/config/web/a.json"], {}, {}))

if __name__ == "__main__":
    unittest.main()
