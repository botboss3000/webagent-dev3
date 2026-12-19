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

    def test_a_host_only_release_runs_its_gate_before_publication_starts(self):
        # A gate failure must fail the release before any publication effect, never leave it uncertain.
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = {"job_id": str(uuid.uuid4()), "operation": "host_service_deploy", "release_root": temp,
                   "changed_paths": ["v3/build-service/host.py"]}
            broker._save = lambda item: None
            with patch.object(host, "broker_gate_tests", return_value=["test_fix"]), \
                    patch.object(broker, "python_test_check", side_effect=RuntimeError("1 new failure")), \
                    patch.object(broker.ui_publication, "enabled", return_value=True), \
                    patch.object(broker.ui_publication, "run") as publish:
                with self.assertRaises(RuntimeError):
                    broker._run_ui_hot(job, b"tree")
            publish.assert_not_called()
            self.assertFalse(job.get("effects_started"))

    def test_a_regex_search_that_backtracks_forever_is_stopped(self):
        with tempfile.TemporaryDirectory() as temp:
            sample = Path(temp, "a.rs"); sample.write_text("a" * 40 + "!\n")
            self.assertEqual(host.regex_search("a+!", [sample], 5), ([[0, 1, "a" * 40 + "!"]], False))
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
