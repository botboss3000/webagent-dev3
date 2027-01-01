"""Releases that go live before their last tests (build-service/README.md "Live before the last tests"): what the gate
waits for, and that a later failure or a cut-off brings the version before back without its source ever being promoted."""
import contextlib
import re
import subprocess
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import test_broker_speed_overlap as speed
import test_build_ui_publication as publication
import test_fast_lane as lane
import test_release_critical_path as critical

host, executor, config = lane.host, speed.executor, lane.config
E = executor.Executor
AHEAD = {"gate_seconds": 0.01, "always_tests": ["access", "csrf"]}
RUN = speed.SuiteLaneTests.RUN
SIDE = {"tests/a-fedcba9876543210", "tests/b-1111111111111111"}


class WatchTests(unittest.TestCase):
    def watch(self, *lines, core=True):
        watch = executor.SuiteWatch()
        watch.needed, watch.core = set(SIDE), core
        text = "".join(line + "\n" for line in lines).encode()
        for at in range(0, len(text), 7):  # output arrives in pieces
            watch.feed(text[at:at + 7])
        return watch

    PASSED = [executor.SUITE_MARK + step for step in sorted(SIDE)]
    IMPORTANT = executor.LANE_MARK + "result: ok. 12 passed; 0 failed"

    def test_it_is_ready_only_when_everything_it_waits_for_was_seen(self):
        self.assertTrue(self.watch(self.IMPORTANT, *self.PASSED).ready(0))
        alone = self.watch(self.IMPORTANT)
        alone.needed = set()  # the other programs' earlier passes still hold: nothing else runs
        self.assertTrue(alone.ready(0))
        for name, watch in (("time", None), ("core", self.watch(self.IMPORTANT, *self.PASSED, core=False)),
                            ("important", self.watch(*self.PASSED)), ("a program", self.watch(self.IMPORTANT, *self.PASSED[1:])),
                            ("no test ran", self.watch(executor.LANE_MARK + "result: ok. 0 passed; 0 failed", *self.PASSED)),
                            ("nothing", executor.SuiteWatch())):
            with self.subTest(name):
                self.assertFalse((watch or self.watch(self.IMPORTANT, *self.PASSED)).ready(60 if watch is None else 0))

    def test_any_failure_ends_the_wait(self):
        for line in (executor.LANE_MARK + "failed api::x", "test api::x ... FAILED", "test api::x - should panic ... FAILED",
                     "test src/lib.rs - f (line 3) ... FAILED"):
            watch = self.watch(self.IMPORTANT, *self.PASSED, line)
            self.assertFalse(watch.possible(), line)
            self.assertFalse(watch.ready(0), line)
        self.assertTrue(self.watch("test api::x ... ok", "test a::FAILED ... ok").possible())

    def test_a_suite_that_broke_off_is_never_ahead(self):
        worker, watch = E(types.SimpleNamespace(job_context=threading.local()), None, {}), self.watch(self.IMPORTANT, *self.PASSED)
        with self.assertRaises(OSError):
            worker.watched(watch, Mock(side_effect=OSError("connection lost")))
        self.assertFalse(watch.ready(0))
        self.assertIsNone(worker.runner.job_context.output_watch)


class ScriptTests(unittest.TestCase):
    def script(self, first="exit 0", rest="exit 0"):
        """The suite as sh runs it, with stand-ins: (exit status, output, seconds at which each reported line came)."""
        selection = {"argv": E.suite_script(RUN, [], "--test-threads=8", (), AHEAD["always_tests"])}
        argv, steps = E.sidekick_suite_argv(selection, 3)
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for entry in RUN:
                name = entry["file"].removeprefix("tests/")
                body = 'echo "test result: ok. 1 passed; 0 failed; 0 ignored"\n'
                if name.startswith("webagent_v3"):
                    body = ('if [ "$1" = access ]; then echo "test access::a ... ok"; echo "test result: ok. 2 passed; 0 failed; 0 ignored"; ' + first
                            + '; fi\necho "args $*"; sleep 2; ' + rest + "\n")
                (root / name).write_text(body)
            text = argv[2].replace("/output/artifacts/tests/", "sh " + folder + "/").replace("/tmp/suite-lane-0.log", folder + "/lane.log")
            text = re.sub(r"cd /build\S*", "cd " + folder, text)
            text = re.sub(r"cargo test \S+.*", "echo doctests", text)
            text = re.sub(r'export LD_LIBRARY_PATH="[^"]*"', "export LD_LIBRARY_PATH=x", text)
            started, seen, lines = time.monotonic(), {}, []
            with subprocess.Popen(["sh", "-c", text], stdout=subprocess.PIPE, text=True) as running:
                for line in running.stdout:
                    lines.append(line)
                    seen.setdefault(line.strip(), time.monotonic() - started)
            return running.returncode, "".join(lines), seen, steps

    def test_the_important_tests_run_first_and_are_reported_while_the_rest_runs(self):
        code, text, seen, steps = self.script(rest='echo "test result: ok. 7 passed; 0 failed; 0 ignored"')
        self.assertEqual(0, code, text)
        self.assertLess(seen[executor.LANE_MARK + "result: ok. 2 passed; 0 failed; 0 ignored"], 1.9)
        self.assertIn("args --skip access --skip csrf --test-threads=8", text)
        # Nothing is counted twice, and the step keeps its one marker at the end.
        self.assertEqual([2 + 7 + 2, 0, 0], E.suite_totals(text))
        self.assertEqual(steps, E.sidekick_partial(text, steps)[1])

    def test_a_failure_is_reported_while_the_rest_runs_and_fails_the_step(self):
        code, text, seen, steps = self.script(first='echo "test access::b ... FAILED"; echo "test result: FAILED. 2 passed; 1 failed; 0 ignored"; sleep 2; exit 101')
        self.assertEqual(101, code)
        self.assertLess(seen[executor.LANE_MARK + "failed access::b"], 1.9)
        self.assertNotIn("args ", text)  # the second part never starts
        self.assertEqual([6, 1], E.suite_totals(text)[:2])  # each printed result once
        self.assertNotIn(speed.ROOT_TEST, E.sidekick_partial(text, steps)[1])
        code, text, _, _ = self.script(rest='echo "test z ... FAILED"; exit 101')
        self.assertEqual(101, code)

    def test_every_other_release_keeps_its_script(self):
        plain = E.suite_script(RUN, [], "--test-threads=8")
        self.assertEqual(plain, E.suite_script(RUN, [], "--test-threads=8", (), executor.always_tests({"fast_lane": {"why": "x"}})))
        self.assertEqual([], executor.always_tests({}))
        self.assertNotIn(executor.LANE_MARK, E.sidekick_suite_argv({"argv": plain}, 3)[0][2])

    def test_a_failing_test_is_still_run_again_in_its_program(self):
        script = E.suite_script(RUN, [], "--test-threads=8", (), AHEAD["always_tests"])[2].split("\n")
        self.assertEqual("cd /build && /output/artifacts/" + speed.ROOT_TEST, E.failed_step_command(script, ["doctests", *SIDE]))

    def test_the_doctests_come_after_the_other_programs_and_nothing_waits_for_them(self):
        for retried in ((), ("api::x",)):
            selection = {"argv": E.suite_script(RUN, [], "--test-threads=8", retried, AHEAD["always_tests"])}
            steps = E.sidekick_suite_argv(selection, 3)[1]
            self.assertEqual([*sorted(SIDE), "doctests", speed.ROOT_TEST], steps)
            self.assertEqual(SIDE, E.gate_steps(steps))
            # Without the top-level program they still run, last.
            rest = E.suite_script([entry for entry in RUN if entry["file"] != speed.ROOT_TEST], [], "--test-threads=8", retried, AHEAD["always_tests"])
            self.assertEqual([*sorted(SIDE), "doctests"], [step for step in map(E.suite_step, rest[2].split("\n")) if step])
            full = E.suite_script(RUN, [], "--test-threads=8", retried)[2].split("\n")
            self.assertEqual("doctests", next(step for step in map(E.suite_step, full) if step))


class EngineTests(unittest.TestCase):
    engine, late_half = speed.EarlyPackagingTests.engine, lane.BuildTests.late_half

    def ahead(self, package, mode="light", **options):
        returned = threading.Event()
        def prepare(worker, job, seen):
            if mode == "light":  # a full release's images wait for the linked program, so its test half is the usual one
                worker.sidekick_test_half = self.late_half(worker, seen, returned)
            inner = worker.engine
            def engine(*args, **kwargs):
                seen["handle"] = inner(*args, **kwargs)
                returned.set()
                return seen["handle"]
            worker.engine = engine
            seen["worker"], self.seen = worker, seen
        return self.engine(sidekick=True, extra={"release_mode": mode, "tests_ahead": AHEAD}, prepare=prepare, package=package, **options)

    def test_everything_but_the_tests_is_proven_before_it_goes_ahead(self):
        def ahead(worker, artifacts):
            handle = self.seen["handle"][1]
            self.assertFalse(handle.done())
            self.assertTrue(handle.prove())
            self.assertTrue(handle.prove())  # once is enough
            self.assertTrue((artifacts / "stable/linker-proof.json").is_file())
            self.assertFalse((self.seen["handle"][0].parent.parent / "verified.json").exists())
        for mode in ("light", "dev"):
            with self.subTest(mode):
                seen = self.ahead(ahead, mode)
                self.assertNotIn("package_error", seen)
                self.assertNotIn("error", seen)
                self.assertEqual("passed", seen["job"]["optimized_mode_equivalence"]["status"])
                self.assertIn("v3/src/main.rs", seen["job"]["linked_stable"]["compiled_inputs"])
                self.assertEqual(1, [step[0] for step in seen["phases"]].count("compile_release"))
                self.assertTrue(seen["verified"])

    def test_a_program_changed_since_stops_it(self):
        def ahead(worker, artifacts):
            (artifacts / "webagent-v3").write_bytes(b"other")
            self.seen["handle"][1].prove()
        for mode in ("light", "dev"):
            self.assertIn("Compiled artifacts changed", self.ahead(ahead, mode)["package_error"], mode)


class ImageTests(unittest.TestCase):
    def build(self, prove=True, error=None):
        runner, job, go = critical.BrowserImageBesideTests.runner(self)
        go.set()
        ended = threading.Event()
        def result():
            ended.wait(5)
            if error:
                raise error
            return "tests passed\n"
        tests = types.SimpleNamespace(result=result, done=ended.is_set, watch=executor.SuiteWatch(),
                                      prove=Mock(**({"side_effect": prove} if isinstance(prove, Exception) else {"return_value": prove})))
        runner.executor.engine = lambda *a, **k: (Path("/artifacts"), tests)
        runner.tests_pending = host.Runner.tests_pending.__get__(runner)
        for name, value in (("recipe_receipt", {}), ("digest", "d"), ("source_receipt", "r"), ("record", {"source_sha256": "d"})):
            fake = patch.object(host.image_reuse_module, name, return_value=value)
            fake.start()
            self.addCleanup(fake.stop)
        return runner, job, ended

    def test_the_images_are_ready_while_the_tests_run_and_recorded_after_them(self):
        runner, job, ended = self.build()
        image, log = host.Runner.build(runner, b"blob", "j1", "api")
        self.assertNotIn("tests passed", log)
        self.assertEqual((image, ""), host.Runner.build(runner, b"blob", "j1", "loop"))
        self.assertNotIn("image_receipts", job)
        self.assertNotIn("compiler_checkpoint", job)
        ended.set()
        self.assertEqual("tests passed\n", runner.tests_pending()["j1"].settle())
        self.assertEqual({"api", "loop"}, set(job["image_receipts"]))

    def test_without_every_proof_it_waits_for_the_tests(self):
        runner, job, ended = self.build(prove=False)
        ended.set()
        self.assertIn("tests passed", host.Runner.build(runner, b"blob", "j1", "api")[1])
        self.assertEqual({}, runner.tests_pending())
        runner, job, ended = self.build(prove=ValueError("results differ"))
        threading.Timer(0.2, ended.set).start()
        with self.assertRaisesRegex(ValueError, "results differ"):
            host.Runner.build(runner, b"blob", "j1", "api")
        self.assertTrue(ended.is_set())  # the tests used its folder: they ended first


class ReleaseTests(publication.CapturedBackendRestorationTests):
    """Whole releases through the broker: nothing of the base class's own tests runs here."""
    MODE = "always"

    def setUp(self):
        name, self._testMethodName = self._testMethodName, "test_automatic"
        try:
            super().setUp()
        finally:
            self._testMethodName = name
        fast = patch.dict(host.CONFIG["scheduler"], {"fast_lane": {"mode": self.MODE}})
        fast.start()
        self.addCleanup(fast.stop)
        self.ended, self.error, self.watch = threading.Event(), None, executor.SuiteWatch()
        self.watch.ready = lambda seconds: self.watch.possible()
        self.addCleanup(self.ended.set)
        self.pending, build = {}, self.runner.build
        self.runner.tests_pending = lambda: self.pending
        def settle():
            self.ended.wait(20)
            if self.error:
                raise self.error
            return "every test passed\n"
        def made(blob, job, role):
            self.pending.setdefault(job, types.SimpleNamespace(settle=settle, done=self.ended.is_set, watch=self.watch))
            return build(blob, job, role)
        self.runner.build = made

    def order(self):
        self.predecessor = self.runner.current_asset_id()
        self.change("captured-backend-task", "src/main.rs", "fn main() {}\n", "fn main() { let _x=3; }\n")
        return self.finish("captured-backend-task")

    def until(self, job, phase):
        deadline = time.monotonic() + 15
        while self.broker.jobs[job].get("phase") != phase:
            self.assertLess(time.monotonic(), deadline, self.broker.jobs[job].get("phase"))
            time.sleep(0.02)
        return self.broker.jobs[job]

    def promoted(self):
        return [call for call in self.runner.calls if call[0] == "promote"]

    def test_it_is_live_before_its_last_tests_and_promoted_after_them(self):
        job = self.order()
        row = self.until(job, "confirming_tests")
        self.assertEqual("running", self.runner.containers[host.TARGETS[0]]["State"]["Status"])
        self.assertEqual((job, True, "running"), (self.runner.current_asset_id(), row["unconfirmed"], row["rust_tests"]["status"]))
        self.assertEqual([], self.promoted())
        self.ended.set()
        self.assertEqual("completed", self.wait([job])[0]["status"])
        self.assertEqual(1, len(self.promoted()))
        row = self.broker.jobs[job]
        self.assertNotIn("unconfirmed", row)
        self.assertLessEqual(row["tests_ahead"]["live_at"], row["tests_ahead"]["confirmed_at"])
        self.assertEqual("passed", row["rust_tests"]["status"])
        self.assertEqual({}, self.pending)

    def taken_back(self, job, reason):
        row = self.wait([job])[0]
        self.assertEqual(("failed", "publication_reconciled"), (row["status"], row["phase"]), row.get("reason"))
        self.assertIn(reason, row["reason"])
        self.verify_originals(job)
        self.assertEqual([], self.promoted())
        self.assertNotIn("unconfirmed", self.broker.jobs[job])

    def test_a_later_failure_brings_the_version_before_back(self):
        job = self.order()
        self.until(job, "confirming_tests")
        self.error = RuntimeError("test later::x ... FAILED")
        self.ended.set()
        self.taken_back(job, "later::x")

    def test_a_failed_step_after_it_went_live_takes_it_back_too(self):
        self.runner.fail_verify_ui = True
        original = self.runner.activate_assets
        def back(identity):
            self.runner.fail_verify_ui = identity != self.predecessor
            return original(identity)
        self.runner.activate_assets = back
        job = self.order()
        threading.Timer(1, self.ended.set).start()
        self.taken_back(job, "UI response mismatch")
        self.assertEqual({}, self.pending)

    def test_a_stop_while_it_is_confirmed_takes_it_back(self):
        job = self.order()
        row = self.until(job, "confirming_tests")
        with self.broker.lock:
            row.update(cancel_request={"request_id": "x"}, revoked=True)
        threading.Timer(1, self.ended.set).start()
        self.taken_back(job, "stopped while its last tests")

    def test_after_an_early_failure_nothing_goes_live_until_every_test_ended(self):
        self.watch.failed.append("access::b")
        job = self.order()
        time.sleep(1)
        self.assertFalse(self.broker.jobs[job].get("effects_started"))
        self.assertEqual(self.predecessor, self.runner.current_asset_id())
        with self.subTest("the failure stands"):
            self.error = RuntimeError("test access::b ... FAILED")
            self.ended.set()
            row = self.wait([job])[0]
            self.assertEqual("failed", row["status"])
            self.assertFalse(self.broker.jobs[job].get("effects_started"))
            self.assertEqual(self.predecessor, self.runner.current_asset_id())

    def test_after_a_false_alarm_it_goes_live_proven(self):
        self.watch.failed.append("access::b")
        job = self.order()
        self.ended.set()
        self.assertEqual("completed", self.wait([job])[0]["status"])
        self.assertNotIn("live_at", self.broker.jobs[job]["tests_ahead"])

    def test_one_cut_off_by_a_stopping_broker_is_never_accepted_and_is_taken_back(self):
        job = self.order()
        self.until(job, "confirming_tests")
        self.broker.stopping, self.error = True, PermissionError("host broker stopping")
        self.ended.set()
        row = self.wait([job])[0]
        self.assertEqual("uncertain", row["status"])
        self.broker.stopping = False
        row = self.broker.jobs[job]
        self.assertTrue(row["unconfirmed"])
        for phase in ("confirming_tests", "checking_loop", "checking_ui", "promoting_checkout"):
            with self.subTest(phase), patch.dict(row, {"phase": phase}):
                self.assertFalse(self.broker._runtime_release_matches(row))
                self.assertFalse(self.broker._reconcile(row))
                with self.assertRaises(ValueError):
                    self.broker._adopt_verified_release(row)
        row["revoked"] = True  # what a stop leaves behind
        deadline = time.monotonic() + 5
        while self.broker._release_in_flight() and time.monotonic() < deadline:
            time.sleep(0.02)
        self.broker.uncertain_watch()
        self.taken_back(job, "restored automatically")

    def switch_audit_on(self, job, state):
        with self.broker.lock:
            self.broker.jobs[job]["audit_id"] = "aud-late"
        for target, name, value in ((self.broker, "_audit_gate", lambda identity: dict(state)), (host, "audit_known", lambda *args: True),
                                    (host, "audit_task", lambda *args: {}), (self.broker, "_audit_start_waiting", lambda job: None),
                                    (self.broker, "_audit_skip_unassigned", lambda identity: None), (self.broker, "_watch_parked", lambda: None),
                                    (self.broker.audit, "sweep_timeouts", lambda: None), (self.broker, "_audit_hold_clock", lambda *args: None)):
            patched = patch.object(target, name, value)
            patched.start()
            self.addCleanup(patched.stop)

    def test_an_audit_switched_on_while_it_waits_never_hides_a_later_failure(self):
        for when in ("while it waits", "after the gate"):
            with self.subTest(when):
                job = {"job_id": "x", "audit_id": "aud-late", "tests_ahead": {"gate_seconds": 1}, "images": {"api": "i"}}
                broker = self.broker
                done = threading.Event()
                def settle():
                    done.set()
                    raise RuntimeError("test later::x ... FAILED")
                self.pending["x"] = types.SimpleNamespace(settle=settle, done=lambda: False, watch=self.watch)
                self.switch_audit_on(self.order_row(job), {"decision": "hold", "reason": "waiting"})
                with patch.object(broker, "_save"), patch.object(broker, "_batch_lease"), patch.object(broker, "_park_job") as park, self.assertRaisesRegex(RuntimeError, "later::x"):
                    if when == "while it waits":
                        job.pop("audit_id")
                        def turned_on(seconds):
                            job["audit_id"] = "aud-late"
                            return True
                        self.watch.ready = turned_on
                        with patch.object(self.watch, "possible", lambda: False):
                            broker._tests_gate(job)
                    else:
                        broker._audit_deploy_allowed(job, park=True)
                park.assert_not_called()
                self.assertTrue(done.is_set())
                broker._tests_dropped(job)
                self.assertEqual(({}, {}), (job["images"], self.pending))  # a retry builds again
                self.broker.jobs.pop("x")

    def order_row(self, job):
        self.broker.jobs[job["job_id"]] = job
        return job["job_id"]

    def test_an_audit_switched_on_late_parks_it_only_after_its_tests(self):
        job = {"job_id": "x", "fast_lane": {}, "log": ""}
        self.pending["x"] = types.SimpleNamespace(settle=lambda: "ok\n", done=lambda: False, watch=self.watch)
        self.switch_audit_on(self.order_row(job), {"decision": "hold", "reason": "waiting"})
        with patch.object(self.broker, "_save"):
            self.assertFalse(self.broker._audit_deploy_allowed(job, park=True))
        self.assertEqual(("parked", "passed", {}), (job["status"], job["rust_tests"]["status"], self.pending))
        self.broker.jobs.pop("x")

    def test_a_refused_restore_leaves_the_live_version_running_and_is_tried_once(self):
        job = self.order()
        self.until(job, "confirming_tests")
        loop, matches = host.TARGETS[1], self.runner.checkout_matches
        self.runner.checkout_matches = lambda *args: False  # a file of the release was edited meanwhile
        self.error = RuntimeError("test later::x ... FAILED")
        self.ended.set()
        row = self.wait([job])[0]
        self.assertEqual("uncertain", row["status"])
        self.assertIn("agent loop was started again", row["reason"])
        self.assertEqual("running", self.runner.containers[loop]["State"]["Status"])
        deadline = time.monotonic() + 5
        while self.broker._release_in_flight() and time.monotonic() < deadline:
            time.sleep(0.02)
        calls = len(self.runner.calls)
        self.broker._restore_unconfirmed(job)
        self.assertEqual((row["reason"], []), (self.broker.jobs[job]["reason"],
                         [call for call in self.runner.calls[calls:] if call[0] in ("stop", "start")]))
        # The operator takes it back once the file is settled, also after a stop ended its authority.
        self.runner.checkout_matches = matches
        self.broker.jobs[job]["revoked"] = True
        self.recovery("captured-backend-task", job, "restore_captured_backend", "auto-restore-" + job)
        self.taken_back(job, "")

    def test_a_fault_after_the_last_test_passed_can_be_accepted(self):
        job = self.order()
        self.until(job, "confirming_tests")
        self.runner.engine_execution_modes = lambda *args, **kwargs: (_ for _ in ()).throw(RuntimeError("modes unreadable"))
        self.ended.set()
        row = self.wait([job])[0]
        self.assertEqual(("uncertain", "checking_ui"), (row["status"], row["phase"]))
        self.assertNotIn("unconfirmed", self.broker.jobs[job])
        self.assertTrue(self.broker._comparable_phase(self.broker.jobs[job]))

    def test_its_settings_decide_whether_it_goes_ahead_at_all(self):
        self.ended.set()
        job = self.order()
        self.wait([job])
        ahead = self.broker.jobs[job]["tests_ahead"]
        self.assertEqual(180, ahead["gate_seconds"])
        self.assertIn("sign_in", ahead["always_tests"])

    def test_the_gate_waits_for_an_audit_still_running_without_waiting_for_every_test(self):
        job = {"job_id": "x", "audit_id": "aud-late", "tests_ahead": {"gate_seconds": 1}, "log": ""}
        self.pending["x"] = types.SimpleNamespace(settle=Mock(side_effect=AssertionError("waited for every test")), done=lambda: False, watch=self.watch)
        answers = iter(["hold", "hold"])
        self.switch_audit_on(self.order_row(job), {"decision": "hold", "reason": "waiting"})
        with patch.object(self.broker, "_save"), patch.object(self.broker, "_batch_lease"), patch.object(
                self.broker, "_audit_gate", lambda identity: {"decision": next(answers, "pass")}):
            self.broker._tests_gate(job)
        self.assertIn("x", self.pending)
        self.pending.clear()
        self.broker.jobs.pop("x")


for _name in dir(publication.CapturedBackendRestorationTests):
    if _name.startswith("test_") and _name not in vars(ReleaseTests):
        setattr(ReleaseTests, _name, None)


class FullReleaseTests(ReleaseTests):
    """The same for a release built optimised, with the fast releases off."""
    MODE = "off"

    def test_it_is_an_ordinary_build(self):
        self.ended.set()
        job = self.order()
        self.wait([job])
        row = self.broker.jobs[job]
        self.assertEqual("dev", row["release_mode"])
        self.assertNotIn("fast_lane", row)
        self.assertEqual(180, row["tests_ahead"]["gate_seconds"])


if __name__ == "__main__":
    unittest.main()
