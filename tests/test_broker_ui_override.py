"""A failing UI fixture reruns once, then pauses for exact operator acceptance bound to the candidate."""
import importlib.util
from pathlib import Path
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

import test_admin_build as fixtures

ROOT = Path(__file__).resolve().parents[1] / "build-service"


def load(name):
    spec = importlib.util.spec_from_file_location(name + "_under_test", ROOT / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


publication = load("ui_publication")
A, B = "v3/ui/boot/signed-out.browser.test.mjs", "v3/ui/chat/composer.browser.test.mjs"


def failure(*paths):
    return RuntimeError("fixed command failed: ok 1\n✖ failing tests:\n\n" + "".join(
        "test at " + p.removeprefix("v3/") + ":1:1\n✖ /candidate/" + p + " (5ms)\n" for p in paths))


class Runner:
    def __init__(self, outcomes):
        self.outcomes = list(outcomes); self.calls = []

    def validate_selected_tests(self, job_id, root, evidence):
        self.calls.append(list(evidence["tests"]))
        outcome = self.outcomes.pop(0)
        if isinstance(outcome, Exception): raise outcome
        return {"status": "passed" if evidence["tests"] else "not_applicable", "tests": list(evidence["tests"])}


def unit(outcomes, operation="build_deploy", jobs=None):
    saves = []
    broker = SimpleNamespace(lock=threading.RLock(), _save=saves.append, runner=Runner(outcomes), jobs=jobs or {}, task_ui_waivers=lambda job: [])
    job = {"job_id": "j", "operation": operation, "inputs_sha256": "1" * 64, "status": "running"}
    return publication.UIPublication(broker, None, None, None, None, None), broker, job, saves


EVIDENCE = {"tests": [A, B], "sha256": "2" * 64}


class RerunAndPauseTests(unittest.TestCase):
    def test_parser_restricts_to_selected_fixtures_and_fails_closed(self):
        self.assertEqual(publication.failing_fixtures(str(failure(A)), [A, B]), [A])
        self.assertIsNone(publication.failing_fixtures(str(failure("v3/ui/other.test.mjs")), [A, B]))
        self.assertIsNone(publication.failing_fixtures("fixed command failed: timeout", [A, B]))

    def test_a_retry_runs_last_failed_page_tests_first_then_all(self):
        """R1 (12-20): a retry of a failed release runs the page tests that failed last time first, then the full set."""
        ui, broker, job, _ = unit([{"status": "passed"}, {"status": "passed"}])
        job["retry_failed_first"] = {"from_job": "old", "rust": [], "ui": [B, "v3/ui/gone.test.mjs"]}
        result = ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertEqual(broker.runner.calls, [[B], [A, B]]);self.assertEqual(result["status"], "passed")
        # Still broken: the first run fails and today's path (rerun the failing file once, then decide) follows.
        ui, broker, job, _ = unit([failure(B), failure(B)])
        job["retry_failed_first"] = {"from_job": "old", "rust": [], "ui": [B]}
        self.assertIsNone(ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev"))
        self.assertEqual(broker.runner.calls, [[B], [B]]);self.assertEqual(job["status"], "needs_decision")

    def test_files_no_run_got_to_run_after_the_rerun(self):
        """12-30: the time ran out after a failure; the rerun of the failing file alone must not count for the rest."""
        late = failure(A); late.ui_unfinished = [B]
        ui, broker, job, _ = unit([late, {"status": "passed"}, {"status": "passed"}])
        result = ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertEqual(broker.runner.calls, [[A, B], [A], [B]])
        self.assertEqual((result["status"], result["tests"], result["rerun_files"]), ("passed", [A, B], [A]))
        # A file among them that fails gets its own rerun, then the pause.
        late = failure(A); late.ui_unfinished = [B]
        ui, broker, job, _ = unit([late, {"status": "passed"}, failure(B), failure(B)])
        self.assertIsNone(ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev"))
        self.assertEqual((job["status"], job["ui_test_failure"]["files"]), ("needs_decision", [B]))

    def test_a_first_run_that_passes_on_rerun_still_runs_every_other_file(self):
        ui, broker, job, _ = unit([failure(B), {"status": "passed"}, {"status": "passed"}])
        job["retry_failed_first"] = {"from_job": "old", "rust": [], "ui": [B]}
        result = ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertEqual(broker.runner.calls, [[B], [B], [A]])
        self.assertEqual((result["status"], result["tests"]), ("passed", [A, B]))

    def test_rerun_passes_only_failing_files_and_continues(self):
        ui, broker, job, _ = unit([failure(A), {"status": "passed"}])
        result = ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertEqual(broker.runner.calls, [[A, B], [A]])
        self.assertEqual((result["status"], result["rerun"], result["rerun_files"], result["tests"]), ("passed", True, [A], [A, B]))
        history = job["ui_verification_history"]
        self.assertEqual([e["result"]["status"] for e in history], ["failed", "passed"])
        self.assertTrue(history[1]["rerun"]); self.assertEqual(job["status"], "running")

    def test_rerun_failure_pauses_with_files_and_history(self):
        prior = {"status": "completed", "finished_at": 1, "ui_test_evidence": {"status": "passed", "tests": [A, B]}}
        flaky = {"status": "failed", "finished_at": 2, "reason": str(failure(A))}
        ui, broker, job, saves = unit([failure(A, B), failure(A)], jobs={"p": prior, "f": flaky})
        self.assertIsNone(ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev"))
        self.assertEqual((job["status"], job["phase"]), ("needs_decision", "awaiting_ui_test_decision"))
        record = job["ui_test_failure"]
        self.assertEqual((record["files"], record["attempts"], record["inputs_sha256"]), ([A], 2, "1" * 64))
        self.assertLessEqual(len(record["output_tail"]), 4000); self.assertIn(A, job["reason"])
        self.assertEqual(record["history"]["files"][A], {"passed": 1, "failed": 1})
        self.assertEqual(broker.runner.calls, [[A, B], [A, B]]); self.assertIs(saves[-1], job)

    def test_unparseable_or_other_lane_failure_keeps_failing(self):
        ui, _, job, _ = unit([RuntimeError("fixed command failed: killed")])
        with self.assertRaisesRegex(RuntimeError, "killed"): ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        ui, _, job, _ = unit([failure(A), failure(A)], operation="plugin_deploy")
        with self.assertRaises(RuntimeError): ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertNotIn("ui_test_failure", job)

    def test_ui_only_release_pauses_too(self):
        ui, _, job, _ = unit([failure(A), failure(A)], operation="ui_deploy")
        self.assertIsNone(ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev"))
        self.assertEqual(job["phase"], "awaiting_ui_test_decision")

    def test_bound_override_skips_only_accepted_files(self):
        ui, broker, job, _ = unit([{"status": "passed"}])
        job["ui_test_override"] = {"files": [A], "reason": "known flaky boot fixture", "inputs_sha256": "1" * 64}
        result = ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")
        self.assertEqual(broker.runner.calls, [[B]])
        self.assertEqual((result["status"], result["accepted_files"], result["tests"]), ("accepted_override", [A], [A, B]))

    def test_override_for_other_inputs_reruns_everything(self):
        ui, broker, job, _ = unit([{"status": "passed"}])
        job["ui_test_override"] = {"files": [A], "reason": "known flaky boot fixture", "inputs_sha256": "9" * 64}
        self.assertEqual(ui.frontend_tests(job, Path("/x"), EVIDENCE, 1, "rev")["status"], "passed")
        self.assertEqual(broker.runner.calls, [[A, B]])


class OperatorAcceptTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = fixtures.host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.local = {"user_id": "codex-local", "session_id": fixtures.host.LOCAL_WORKSPACE, "lease_until": time.time() + 60,
                      "access_fingerprint": "f" * 64, "local_caller": True}
        self.job = {"job_id": str(uuid.uuid4()), "operation": "build_deploy", "status": "needs_decision", "phase": "awaiting_ui_test_decision",
                    "inputs_sha256": "1" * 64, "user_id": "codex-local", "workspace": fixtures.host.LOCAL_WORKSPACE, "access_fingerprint": "f" * 64,
                    "isolated": True, "lease_until": time.time() - 1, "images": {},
                    "ui_test_failure": {"files": [A, B], "attempts": 2, "inputs_sha256": "1" * 64, "output_tail": "", "at": 1}}
        self.broker.jobs[self.job["job_id"]] = self.job

    def tearDown(self):
        self.broker.shutdown(); self.temp.cleanup()

    def accept(self, files, reason="flaky boot fixture, verified manually", trusted=None, workspace=fixtures.host.LOCAL_WORKSPACE):
        return self.broker.handle({"id": "x", "name": "v3_build_adopt_release", "workspace": workspace, "trusted": trusted or self.local,
                                   "arguments": {"job_id": self.job["job_id"], "accept_ui_failure": files, "reason": reason}})

    def test_exact_files_and_reason_record_override_and_requeue(self):
        with patch.object(self.broker, "_start_next") as start:
            result = self.accept([B, A])
        start.assert_called_once()
        override = self.job["ui_test_override"]
        self.assertEqual((override["files"], override["by"], override["inputs_sha256"]), (sorted([A, B]), "codex-local", "1" * 64))
        self.assertIn("history", override)
        self.assertEqual((self.job["status"], self.job["phase"], self.job["sync_resume"]), ("queued", "waiting", True))
        self.assertGreater(self.job["lease_until"], time.time() + 4 * 3600 - 60); self.assertEqual(result["status"], "queued")
        self.assertAlmostEqual(self.job["queue_renew_from"], time.time(), delta=60)  # its 48 hours in the queue start again
        self.assertIn("ui_test_override", self.broker._view(self.job)); self.assertIn("ui_test_failure", self.broker._view(self.job))

    def test_rejections_leave_job_paused(self):
        with patch.object(self.broker, "_start_next"):
            with self.assertRaisesRegex(ValueError, "exactly equal"): self.accept([A])
            with self.assertRaisesRegex(ValueError, "exactly equal"): self.accept([A, B, "v3/ui/x.test.mjs"])
            with self.assertRaisesRegex(ValueError, "10-300"): self.accept([A, B], reason="  short   ")
            with self.assertRaisesRegex(ValueError, "10-300"): self.accept([A, B], reason="x" * 301)
            other = {"user_id": "fixture-user", "session_id": self.local["session_id"], "lease_until": time.time() + 30, "access_fingerprint": "f" * 64}
            with self.assertRaises(PermissionError): self.accept([A, B], trusted=other)
            app = dict(self.local); app.pop("local_caller")
            with self.assertRaises(PermissionError): self.accept([A, B], trusted=app)
            self.job["phase"] = "building"
            with self.assertRaisesRegex(ValueError, "not paused"): self.accept([A, B])
            self.job["phase"] = "awaiting_ui_test_decision"; self.job["ui_test_failure"]["inputs_sha256"] = "9" * 64
            with self.assertRaisesRegex(ValueError, "stale"): self.accept([A, B])
        self.assertEqual((self.job["status"], self.job.get("ui_test_override")), ("needs_decision", None))



class AgentAcceptTests(unittest.TestCase):
    """The job's own agent accepts only failing tests whose folder its change left alone."""
    tearDown = OperatorAcceptTests.tearDown

    def setUp(self):
        OperatorAcceptTests.setUp(self)
        self.job.update(user_id="admin", workspace="w", changed_paths=["v3/ui/settings/page.js"])
        self.agent = {"user_id": "admin", "session_id": "w", "lease_until": time.time() + 60, "access_fingerprint": "f" * 64}

    def agent_accept(self, files):
        return self.broker.unified_build({"id": "x", "name": "build_work", "workspace": "w", "trusted": self.agent},
                                         {"action": "accept_ui_failure", "job_id": self.job["job_id"], "paths": files,
                                          "reason": "edge swipe flake, unrelated to settings"})

    def test_unrelated_failure_resumes_and_records_the_agent(self):
        with patch.object(self.broker, "_owned", return_value=True), patch.object(self.broker, "_start_next"):
            self.agent_accept([A.removeprefix("v3/"), B])
        override = self.job["ui_test_override"]
        self.assertEqual((override["by"], override["self_accepted"], self.job["status"]), ("admin", True, "queued"))

    def test_failure_in_a_touched_folder_needs_the_operator(self):
        self.job["changed_paths"] = ["v3/ui/chat/composer.css"]
        with patch.object(self.broker, "_owned", return_value=True), patch.object(self.broker, "_start_next"):
            with self.assertRaisesRegex(PermissionError, "ui/chat/"): self.agent_accept([A, B])
        self.assertEqual(self.job["status"], "needs_decision")

    def test_paused_view_names_the_call_and_frequent_failures(self):
        self.job["ui_test_failure"]["history"] = {"jobs": 10, "files": {A: {"passed": 6, "failed": 4}, B: {"passed": 9, "failed": 1}}}
        step = self.broker._view(self.job)["next_step"]
        self.assertIn("accept_ui_failure with job_id " + self.job["job_id"], step)
        self.assertIn(A.removeprefix("v3/") + " failed in 4 of the last 10 releases", step)
        self.assertNotIn(B.removeprefix("v3/") + " failed in", step)


class MarkNotInstalledTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = fixtures.host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.local = {"user_id": "codex-local", "session_id": fixtures.host.LOCAL_WORKSPACE, "lease_until": time.time() + 60,
                      "access_fingerprint": "f" * 64, "local_caller": True}
        self.job = {"job_id": str(uuid.uuid4()), "operation": "ui_deploy", "status": "uncertain", "phase": "installing_prepared_assets",
                    "inputs_sha256": "1" * 64, "user_id": "admin", "workspace": "w", "isolated": True, "created_at": 1,
                    "effects_started": True, "changed_paths": ["v3/ui/chat/x.js"], "images": {}}
        self.broker.jobs[self.job["job_id"]] = self.job
        self.served = []
        self.broker.runner.current_asset_id = lambda: "previous"
        self.broker.runner.verify_ui = self.served.append

    def tearDown(self):
        self.broker.shutdown(); self.temp.cleanup()

    def mark(self, trusted=None):
        return self.broker.handle({"id": "x", "name": "v3_build_mark_not_installed", "workspace": fixtures.host.LOCAL_WORKSPACE,
                                   "trusted": trusted or self.local, "arguments": {"job_id": self.job["job_id"]}})

    def test_unswitched_release_closes_and_resumes_queue(self):
        with patch.object(self.broker, "_start_next") as start:
            result = self.mark()
        start.assert_called_once()
        self.assertEqual((result["status"], self.job["status"]), ("failed", "failed"))
        self.assertIn("not installed", self.job["reason"]); self.assertIn("operator_not_installed_at", self.job)
        self.assertEqual(self.served, [["v3/ui/chat/x.js"]])
        self.assertFalse(self.broker._has_unresolved_release())

    def test_live_or_mismatched_release_is_refused(self):
        with patch.object(self.broker, "_start_next"):
            self.broker.runner.current_asset_id = lambda: self.job["job_id"]
            with self.assertRaisesRegex(ValueError, "adopt it instead"): self.mark()
            self.broker.runner.current_asset_id = lambda: "previous"
            def mismatch(changed): raise RuntimeError("served UI does not match frozen asset release")
            self.broker.runner.verify_ui = mismatch
            with self.assertRaisesRegex(RuntimeError, "does not match"): self.mark()
            self.assertEqual(self.job["status"], "uncertain")
            app = dict(self.local); app.pop("local_caller")
            with self.assertRaises(PermissionError): self.mark(trusted=app)
            self.job["status"] = "completed"
            with self.assertRaisesRegex(ValueError, "only an uncertain"): self.mark()

class PublicationOrderTests(unittest.TestCase):
    """#1065: the publication lock goes to the waiter that came first; a Rust release ready to publish counts as earlier (12-20)."""
    def setUp(self):
        self.ui, self.broker, _, _ = unit([], operation="ui_deploy", jobs={})
        self.broker.deploy_lock = threading.RLock(); self.broker.stopping = False; self.broker.job_cancellations = {}
        self.broker._batch_lease = lambda job: None
        self.order, self.threads = [], []
        self.ui.acquire(self.job("holder")); self.addCleanup(lambda: [t.join(5) for t in self.threads])

    def job(self, name, operation="ui_deploy"):
        return {"job_id": name, "operation": operation, "status": "running"}

    def come(self, name, operation="ui_deploy", purpose="publication", slow=0.0):
        """Another release starts to wait; slow: it looks at the lock that much later than the others."""
        job, before = self.job(name, operation), len(self.ui.line)
        def run():
            try: self.ui.acquire(job, purpose)
            except PermissionError: return
            self.order.append(name); time.sleep(0.02); self.ui.release_locks(None)
        if slow:
            real = self.ui.cancelled
            self.ui.cancelled = lambda asked: (time.sleep(slow) if asked is job else None, real(asked))[1]
        self.threads.append(threading.Thread(target=run, daemon=True)); self.threads[-1].start()
        deadline = time.monotonic() + 3
        while len(self.ui.line) == before and time.monotonic() < deadline: time.sleep(0.005)
        return job

    def finish(self):
        self.ui.release_locks(None)
        for thread in self.threads: thread.join(5)
        self.assertEqual(self.ui.line, {})
        return self.order

    def test_the_first_to_come_goes_first_even_when_it_looks_last(self):
        self.come("first", slow=0.15)
        for name in ("second", "third", "fourth"): self.come(name)
        self.assertEqual(self.finish(), ["first", "second", "third", "fourth"])

    def test_a_rust_release_passes_page_releases_that_came_just_before_it(self):
        self.come("page"); self.come("rust-1", "build_deploy"); self.come("rust-2", "build_deploy")
        self.assertEqual(self.finish(), ["rust-1", "rust-2", "page"])

    def test_a_page_release_that_waited_longer_is_passed_by_no_later_one(self):
        self.ui.wait_timeout = 0.4
        self.come("page"); time.sleep(0.3)
        self.come("rust", "build_deploy")
        self.assertEqual(self.finish(), ["page", "rust"])

    def test_only_a_rust_release_ready_to_publish_counts_as_earlier(self):
        self.come("page"); self.come("rust", "build_deploy", "capture_publication_base")
        self.assertEqual(self.finish(), ["page", "rust"])

    def test_a_cancelled_waiter_leaves_the_line_and_a_held_back_one_names_who_is_next(self):
        gone = self.come("gone", slow=0.05); self.come("next")
        gone["revoked"] = True
        self.assertEqual(self.finish(), ["next"])
        self.ui.line["x"] = ((0, 0, "ahead"), "publication")
        waiter = self.come("behind"); deadline = time.monotonic() + 3
        while "publication_wait" not in waiter and time.monotonic() < deadline: time.sleep(0.01)
        self.assertEqual(waiter["publication_wait"]["owner"], {"job_id": "ahead"})
        del self.ui.line["x"]; self.threads[-1].join(5); self.assertEqual(self.order, ["next", "behind"])

    def test_the_thread_that_holds_the_lock_takes_it_again_past_a_waiter(self):
        self.come("waits")
        started = time.monotonic(); self.ui.acquire(self.job("holder")); self.assertLess(time.monotonic() - started, 1)
        self.broker.deploy_lock.release(); self.assertEqual(self.finish(), ["waits"])


class CheckRerunTests(unittest.TestCase):
    """check ui_test (prewarm with rerun=True) reruns failing files once, like the release stage."""

    def run_check(self, outcomes, rerun=True):
        broker = SimpleNamespace(runner=Runner(outcomes), task_ui_waivers=lambda job: [])
        release = SimpleNamespace(entries=lambda blob, validate: [], extract=lambda folder, blob, validate: folder.mkdir(parents=True))
        policy = SimpleNamespace(dependencies=lambda entries, paths: dict(EVIDENCE))
        with tempfile.TemporaryDirectory() as assets:
            ui = publication.UIPublication(broker, release, None, None, Path(assets), policy, scrub=lambda text: text.replace("secret", "[x]"))
            job = self.job = {"job_id": "j", "changed_paths": [A], "lease_until": 0}
            try:
                return ui.prewarm(job, b"", rerun=rerun), broker.runner.calls
            except RuntimeError as error:
                return error, broker.runner.calls

    def test_a_rerun_that_got_no_turn_leaves_the_first_failure_standing(self):
        # #567 review: "no room" must not replace page tests that failed.
        no_room = TimeoutError("Resource admission timed out: headroom")
        no_room.recoverable_admission = True
        first = failure(A)
        result, calls = self.run_check([first, no_room])
        self.assertIs(result, first)
        self.assertEqual(calls, [[A, B], [A]])

    def test_check_reruns_only_failing_files_once_and_marks_flaky(self):
        result, calls = self.run_check([failure(A), {"status": "passed"}])
        self.assertEqual(calls, [[A, B], [A]])
        self.assertEqual((result["status"], result["rerun"], result["rerun_files"], result["tests"]), ("passed", True, [A], [A, B]))
        self.assertIn(A.removeprefix("v3/"), result["first_failure"])
        self.assertGreater(self.job["lease_until"], time.time() + 300)
        self.assertTrue(fixtures.host.ui_check_summary(result).endswith("fix its timing or shared state)"))
        self.assertIn("FLAKY: failed once, passed when rerun alone: " + A, fixtures.host.ui_check_summary(result))

    def test_a_check_runs_the_files_no_run_got_to(self):
        late = failure(A); late.ui_unfinished = [B]
        result, calls = self.run_check([late, {"status": "passed"}, {"status": "passed"}])
        self.assertEqual(calls, [[A, B], [A], [B]])
        self.assertEqual(("passed", [A, B], [A]), (result["status"], result["tests"], result["rerun_files"]))
        row = lambda name, **more: {"status": "passed", "executed_tests": [name], "file_results": {name: "passed"}, "tests": [name]} | more
        joined = publication.with_rest(row(A, rerun_files=[A]), row(B, status="passed_with_waivers"))
        self.assertEqual(("passed_with_waivers", [A, B], [A]), (joined["status"], joined["executed_tests"], joined["rerun_files"]))
        self.assertEqual({A: "passed", B: "passed"}, joined["file_results"])
        late = failure(A); late.ui_unfinished = [B]
        result, calls = self.run_check([late, row(A), failure(B), failure(B)])
        self.assertIsInstance(result, RuntimeError); self.assertEqual(calls[-1], [B])

    def test_no_rerun_leaves_the_lease_alone(self):
        result, _ = self.run_check([{"status": "passed"}])
        self.assertEqual(("passed", 0), (result["status"], self.job["lease_until"]))

    def test_check_rerun_that_fails_again_propagates_the_second_failure(self):
        result, calls = self.run_check([failure(A), failure(A)])
        self.assertIsInstance(result, RuntimeError); self.assertEqual(calls, [[A, B], [A]])

    def test_probe_unparseable_and_outside_failures_are_not_rerun(self):
        for outcomes, rerun in (([failure(A)], False), ([RuntimeError("fixed command failed: killed")], True),
                                ([failure("v3/ui/other.browser.test.mjs")], True)):
            result, calls = self.run_check(outcomes, rerun)
            self.assertIsInstance(result, RuntimeError); self.assertEqual(calls, [[A, B]])

    def test_summary_without_rerun_is_unchanged(self):
        plain = {"status": "passed", "tests": [A], "executed_tests": [A]}
        self.assertEqual(fixtures.host.ui_check_summary(plain), "UI fixtures passed: requested " + A + "; executed: " + A)

    def test_rerun_report_counts_ui_reruns_in_release_lanes(self):
        jobs = [{"operation": "build_deploy", "finished_at": 1, "ui_test_evidence": {"rerun_files": [A]}},
                {"operation": "plugin_deploy", "finished_at": 2, "ui_test_evidence": {"rerun_files": [A]}},
                {"operation": "ui_deploy", "finished_at": 3},
                {"operation": "check", "finished_at": 4, "ui_test_result": {"rerun_files": [A]}}]
        report = fixtures.host.rerun_report(jobs[-1], jobs)
        self.assertEqual((report["tests"], report["releases"], report["counts"]), ([A], 3, {A: 2}))
        self.assertIsNone(fixtures.host.rerun_report(jobs[2], jobs))


if __name__ == "__main__":
    unittest.main()
