"""When a build audit starts and what a send-back stops (build-service/README.md "When the audit runs", setting
scheduler.audit_timing): early once the code compiled while the broker is backed up, late after the tests while it is
not; a full check before hand-in may start it; a send-back stops the tests still running, before any deployment effect."""
import sys
import threading
import time
import types
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm
import test_scheduler_executor as executor_fixtures

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "build-service"))
import buildctl  # noqa: E402

host = qm.host
scheduler = qm.scheduler
config = host._config_module
SETTINGS = {"mode": "auto", "busy_waiting_jobs": 3, "busy_wait_minutes": 15, "calm_minutes": 10, "auditor_restarts": 2,
            "audit_checks": True, "stop_on_send_back": True}
REVISE = [{"criterion": "request-1", "verdict": "not met", "evidence": "README.md lacks it", "required_change": "Add it",
           "user_input_needed": False, "harm": "broken behaviour"}]


class DecisionTests(unittest.TestCase):
    def when(self, count=0, longest=0, busy_at=None, now=10_000, **settings):
        return scheduler.audit_timing({**SETTINGS, **settings}, count, longest, busy_at, now)[0]

    def test_auto_follows_either_threshold(self):
        self.assertEqual("late", self.when())
        self.assertEqual("late", self.when(2, 899))
        self.assertEqual("early", self.when(3, 0))
        self.assertEqual("early", self.when(1, 900))

    def test_it_goes_back_to_late_only_after_the_calm_time(self):
        self.assertEqual("early", self.when(busy_at=10_000 - 599))
        self.assertEqual("late", self.when(busy_at=10_000 - 600))
        self.assertEqual("late", self.when(busy_at=9_999, calm_minutes=0))

    def test_a_fixed_mode_ignores_the_load(self):
        self.assertEqual("early", self.when(mode="early"))
        self.assertEqual("late", self.when(50, 9_000, 9_999, mode="late"))

    def test_the_reason_names_the_limit(self):
        self.assertIn("4 builds and checks wait (limit 3)", scheduler.audit_timing(SETTINGS, 4, 60, None, 0)[1])
        self.assertIn("waited 20 min (limit 15)", scheduler.audit_timing(SETTINGS, 1, 1200, None, 0)[1])

    def test_only_waits_for_the_build_slot_or_a_rust_check_place_count(self):
        def job(name, operation="check", **extra):
            return {"job_id": name, "status": "queued", "operation": operation, "created_at": 400, **extra}
        jobs = [job("a", "build_deploy"), job("b", check_task="test", queue_created_at=700),
                job("c", check_task="python_test"), job("d", "ui_deploy"), job("e", "build_deploy", status="running"),
                job("f", "build_deploy", waiting_reason="waits for the build audit: the user"), job("g", check_task="test")]
        self.assertEqual((2, 600), scheduler.audit_load(jobs, {"g"}, 1000))
        self.assertEqual((1, 300), scheduler.audit_load(jobs[1:6], set(), 1000))
        self.assertEqual((0, 0), scheduler.audit_load([], set(), 1000))

    def test_every_setting_is_live_and_bounded(self):
        self.assertEqual(SETTINGS, config.scheduler_defaults()["audit_timing"])
        self.assertEqual("live", config.how_applied("audit_timing"))
        def validated(**changes):
            value = config.defaults()
            value["scheduler"] = {**value["scheduler"], "audit_timing": changes}
            return config.validate(value)["scheduler"]["audit_timing"]
        # The service accounts do not exist on a test runner; give each name its own stand-in account.
        uids = {}
        def account(name):
            return types.SimpleNamespace(pw_name=name, pw_uid=uids.setdefault(name, 2300 + len(uids)), pw_gid=2300, pw_dir="/srv/build-home")
        patcher = patch.object(config.pwd, "getpwnam", side_effect=account)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.assertEqual({**SETTINGS, "mode": "early"}, validated(mode="early"))
        for bad in ({"mode": "sometimes"}, {"busy_waiting_jobs": 0}, {"busy_wait_minutes": True}, {"calm_minutes": -1},
                    {"audit_checks": 1}, {"stop_on_send_back": "no"}, {"other": 1}):
            with self.subTest(bad), self.assertRaisesRegex(ValueError, "audit_timing"):
                validated(**bad)


class CompiledHookTests(unittest.TestCase):
    setUp = executor_fixtures.CacheTests.setUp
    tearDown = executor_fixtures.CacheTests.tearDown

    def test_only_a_finished_test_build_tells_the_broker(self):
        told = []
        self.worker.runner.audit_compiled = told.append
        def phase(phase, recipe, **effect):
            with patch.object(self.worker, "_phase_workload", **effect):
                return self.worker.phase(self.job, phase, "engine", self.root, self.root, ["fixed"], recipe)
        phase("compile_test", "engine:rust1.90:compile_test:core-v1", return_value="ok")
        phase("linked_smoke", "engine:rust1.90:compile_test", return_value="ok")
        with self.assertRaises(RuntimeError):
            phase("compile_test", "engine:rust1.90:compile_test", side_effect=RuntimeError("could not compile"))
        self.assertEqual([], told)
        phase("compile_test", "engine:rust1.90:compile_test", return_value="ok")
        self.assertEqual([self.job], told)


class BrokerTests(unittest.TestCase):
    from test_merge_light_route import FinishEvidenceTests as _evidence
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write

    def setUp(self):
        self._evidence.setUp(self)
        for name, value in (("_audit_config", lambda _: {"prebuild": "agent-pre"}), ("_audit_stages", lambda _: {"prebuild": True}),
                            ("_then_release_ensure_watch", lambda _: None),
                            # The audit threads run in place, so a test sees their result.
                            ("_audit_thread", lambda _, name, target, *args: target(*args))):
            fake = patch.object(host.Broker, name, value)
            fake.start()
            self.addCleanup(fake.stop)
        self.settings(mode="early")
        self.broker.pool = qm.Recorder()

    def settings(self, **changes):
        fake = patch.dict(host.CONFIG["scheduler"], {"audit_timing": {**SETTINGS, **changes}})
        fake.start()
        self.addCleanup(fake.stop)

    def digest(self, item):
        return self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))

    def draft(self, label, requests=("Say hello in the README",)):
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        item["user_id"] = self.trusted["user_id"]
        if requests:
            item["user_requests"] = list(requests)
        return item

    def running(self, item, task="test", status="running", **extra):
        """The item's check as the broker holds it while it runs."""
        job = {"job_id": str(uuid.uuid4()), "operation": "check", "status": status, "check_task": task, "task_id": item["task_id"],
               "user_id": item["user_id"], "workspace": item["workspace"], "ownership_id": item["key"],
               "ownership_epoch": item.get("ownership_epoch"), "source_generation": item.get("source_generation", 0),
               "inputs_sha256": self.digest(item), "created_at": time.time(), "started_at": time.time(), "changed_paths": ["v3/README.md"],
               "lease_until": time.time() + 600, "images": {}, "log": "", "rust_tests": {"status": "passed"}, "tests_compiled": True,
               "access_fingerprint": self.trusted["access_fingerprint"], **extra}
        self.broker.jobs[job["job_id"]] = job
        item["last_check_job_id"] = job["job_id"]
        return job

    def finish(self, item, **extra):
        with patch.object(self.broker, "_start_next"):
            result = self.call("build_work", {"action": "finish", "task_id": item["task_id"],
                                              "expected_inputs_sha256": self.digest(item), **extra})
        return self.broker.jobs[result["job_id"]]

    def local(self, yes=True):
        """The fixture's user as a local operator, whose requests the broker stores before the finish, or as an app user."""
        fake = patch.object(host.scheduler_module, "LOCAL_OPERATORS", frozenset({self.trusted["user_id"] if yes else "someone"}))
        fake.start()
        self.addCleanup(fake.stop)

    def launches(self, item):
        return self.broker.audit.pending_launches() if item.get("audit_id") else []

    def verdict(self, item, verdict="pass", findings=None):
        audit = self.broker.audit
        launch = self.launches(item)[0]
        audit.acknowledge_launch(launch["id"], "chat-1", "model")
        criterion = audit.snapshot(item["audit_id"])["criteria"][0]["id"]
        rows = findings or [{"criterion": criterion, "verdict": "met", "evidence": "README.md", "required_change": "",
                             "user_input_needed": False}]
        audit.record_verdict(item["audit_id"], "pre", "agent-pre", verdict, [{**row, "criterion": criterion} for row in rows],
                             launch_id=launch["id"])
        audit.finish_launches(item["audit_id"], "prebuild", "finished")

    # Checks

    def test_a_full_check_starts_the_audit_and_the_finish_keeps_its_verdict(self):
        self.local()
        item = self.draft("check-audit")
        job = self.running(item)
        self.broker._audit_compiled(job)
        self.assertEqual("early", job["audit_timing"]["when"])
        self.assertEqual(item["audit_id"], job["check_audit_id"])
        self.assertEqual(1, len(self.launches(item)))
        self.verdict(item)
        job["status"] = "completed"
        audit_id = item["audit_id"]
        release = self.finish(item)
        self.assertEqual((audit_id, []), (release["audit_id"], self.launches(item)))
        self.assertTrue(self.broker._audit_gate(audit_id)["deploy"])

    def test_a_changed_draft_is_judged_again_in_the_same_chat(self):
        self.local()
        item = self.draft("check-changed")
        self.broker._audit_compiled(self.running(item, status="completed"))
        self.verdict(item)
        self.write(item, "README.md", "another text\n")
        self.finish(item)
        self.broker._audit_start_waiting(self.broker.jobs[item["job_id"]])
        self.assertEqual(["chat-1"], [launch["resume_session_id"] for launch in self.launches(item)])

    def test_an_edit_ends_an_auditor_that_has_not_decided(self):
        self.local()
        item = self.draft("check-edited")
        self.broker._audit_compiled(self.running(item))
        self.write(item, "README.md", "edited meanwhile\n")
        self.assertEqual([], self.launches(item))
        self.assertTrue(self.broker.audit.prebuild_ended(item["audit_id"]))
        self.assertTrue(self.broker._audit_operator_view(item)["release_ended"])

    def test_a_failed_check_ends_its_auditor_and_a_passed_one_does_not(self):
        self.local()
        item = self.draft("check-ends")
        job = self.running(item)
        self.broker._audit_compiled(job)
        job.update(status="completed", finished_at=time.time() + 1)
        self.broker._audit_end_stopped()
        self.assertEqual(1, len(self.launches(item)))
        job["status"] = "failed"
        self.broker._audit_end_stopped()
        self.assertEqual([], self.launches(item))

    def test_an_abandoned_task_ends_the_auditor_its_check_started(self):
        self.local()
        item = self.draft("check-abandoned")
        self.broker._audit_compiled(self.running(item, status="completed", finished_at=time.time()))
        item["status"] = "abandoned"
        self.broker._audit_end_stopped()
        self.assertEqual([], self.launches(item))

    def test_no_audit_starts_at_a_check_without_reason(self):
        self.local()
        cases = {"filtered": dict(test_filter="one::test"), "fmt": dict(task="fmt"), "probe": dict(check_source="published"),
                 "core profile": dict(task="check", feature_profile="core"), "no core part": dict(task="combined", check_parts=["compile:default"])}
        for number, (name, extra) in enumerate(cases.items()):
            with self.subTest(name):
                item = self.draft("check-none-%d" % number)
                job = self.running(item, **extra)
                self.broker._audit_compiled(job)
                self.broker._audit_check_passed(job)
                self.assertNotIn("audit_timing", job)
                self.assertEqual([], self.launches(item))
        with self.subTest("no request text"):
            item = self.draft("check-no-request", requests=())
            job = self.running(item)
            self.broker._audit_compiled(job)
            self.assertIn("no user request", job["audit_timing"]["why"])
            self.assertEqual([], self.launches(item))
        for changes in ({"mode": "late"}, {"mode": "early", "audit_checks": False}):
            with self.subTest(changes):
                self.settings(**changes)
                item = self.draft("check-off-" + changes["mode"])
                job = self.running(item)
                self.broker._audit_compiled(job)
                self.assertEqual("late", job["audit_timing"]["when"])
                self.assertEqual([], self.launches(item))

    def test_a_compile_only_check_is_timed_when_it_passed(self):
        self.local()
        item = self.draft("check-compile-only")
        job = self.running(item, "combined", "completed", check_parts=["compile:core", "compile:live"])
        self.broker._audit_check_passed(job)
        self.assertEqual(1, len(self.launches(item)))
        one = self.draft("check-then-release")
        job = self.running(one, "check", "completed", then_release={"requested_at": 1})
        self.broker._audit_check_passed(job)
        self.assertNotIn("audit_timing", job)

    def test_an_app_builders_check_needs_the_messages_sent_with_it(self):
        intent = {"raw_messages": [{"role": "user", "text": "Say hello in the README", "label": "u1", "at": time.time()}]}
        self.local(False)
        item = self.draft("check-in-app", requests=())
        job = self.running(item)
        self.broker._audit_compiled(job)
        self.assertEqual("late", job["audit_timing"]["when"])
        job = self.running(item, audit_request={"intent": intent})
        self.broker._audit_compiled(job)
        self.assertEqual(1, len(self.launches(item)))
        self.assertIn("Say hello in the README", self.launches(item)[0]["message"])

    def test_a_check_request_takes_the_messages_only_with_a_full_check(self):
        intent = {"raw_messages": [{"role": "user", "text": "Say hello"}]}
        item = self.draft("check-request", requests=())
        def check(**extra):
            return self.call("build_work", {"action": "check", "task_id": item["task_id"], "intent": intent,
                                            "expected_inputs_sha256": self.digest(item), "request_id": "req-" + uuid.uuid4().hex[:12], **extra})
        with self.assertRaisesRegex(ValueError, "full check finish takes"):
            check(check="test", test_filter="one::two")
        with self.assertRaisesRegex(ValueError, "the user's intent; send them with finish"):  # nothing would read them
            self.call("build_work", {"action": "check", "task_id": item["task_id"], "check": "test", "decisions": ["Kept as is"],
                                     "expected_inputs_sha256": self.digest(item), "request_id": "req-" + uuid.uuid4().hex[:12]})
        result = check(check="test")
        self.assertEqual({"intent": intent}, self.broker.jobs[result["job_id"]]["audit_request"])

    def test_changed_requests_open_a_new_audit_unless_something_was_sent_back(self):
        self.local()
        item = self.draft("check-words")
        self.broker._audit_compiled(self.running(item))
        first = item["audit_id"]
        def ask(text):
            return self.broker.audit_request({}, {"action": "operator_requests", "task_id": item["task_id"], "requests": [text]},
                                             {**self.trusted, "local_caller": True}, self.workspace)
        ask("Say goodbye in the README")
        self.assertIsNone(item["audit_id"])
        self.broker._audit_compiled(self.running(item))
        self.assertNotEqual(first, item["audit_id"])
        self.verdict(item, "revise", REVISE)
        with self.assertRaisesRegex(ValueError, "already judges the requests"):
            ask("Say nothing")

    def test_an_audit_without_a_verdict_is_asked_again_at_the_finish(self):
        self.local()
        item = self.draft("check-silent")
        self.broker._audit_compiled(self.running(item, status="completed"))
        self.broker.audit.record_timeout(item["audit_id"], "pre", "agent-pre", reason="no connection")
        self.broker.audit.finish_launches(item["audit_id"], "prebuild", "timed_out")
        self.assertEqual("prebuild_passed", self.broker.audit.snapshot(item["audit_id"])["state"])
        self.finish(item)
        self.assertIsNotNone(self.broker.audit.waiting_for_build(item["audit_id"]))

    def test_the_finish_raises_the_tier_for_paths_added_since(self):
        self.local()
        item = self.draft("check-tier")
        self.broker._audit_compiled(self.running(item))
        self.assertNotEqual("high", self.broker.audit.snapshot(item["audit_id"])["tier"])
        self.broker.audit.finish_after_check(item["audit_id"], ["v3/crates/modules/access/src/lib.rs"])
        self.assertEqual("high", self.broker.audit.snapshot(item["audit_id"])["tier"])
        self.broker.audit.finish_after_check(item["audit_id"], ["v3/README.md"])
        self.assertEqual("high", self.broker.audit.snapshot(item["audit_id"])["tier"])

    # Releases

    def release(self, label, **extra):
        self.local()
        item = self.draft(label)
        job = self.finish(item)
        self.assertIsNotNone(self.broker.audit.waiting_for_build(job["audit_id"]))
        job.update(extra)
        return item, job

    def test_a_release_starts_it_at_the_compile_only_when_early(self):
        item, job = self.release("release-early", status="running")
        self.broker._audit_compiled(job)
        self.assertEqual(1, len(self.launches(item)))
        self.settings()
        # One that may go live before its last tests is always early (test_fast_lane): this one waits for them all.
        with patch.dict(host.CONFIG["scheduler"], {"fast_lane": {"full_ahead": False}}):
            late, other = self.release("release-late", status="running")
        self.broker._audit_compiled(other)
        self.assertEqual("late", other["audit_timing"]["when"])
        self.assertIsNotNone(self.broker.audit.waiting_for_build(late["audit_id"]))
        self.settings(mode="early")
        self.broker._audit_compiled(other)  # decided once
        self.assertEqual("late", other["audit_timing"]["when"])
        self.assertIsNotNone(self.broker.audit.waiting_for_build(late["audit_id"]))

    def test_a_queued_release_with_a_proven_compile_starts_it_while_it_waits(self):
        item, job = self.release("release-queued")
        self.broker._audit_start_proven()
        self.assertNotIn("audit_timing", job)
        job["check_evidence"] = {"check_task": "ui_test"}
        self.assertFalse(self.broker._audit_proven(job))
        job["check_evidence"] = {"check_task": "combined"}
        self.broker._audit_start_proven()
        self.assertEqual(1, len(self.launches(item)))
        other = self.running(item, status="failed", phase_timings=[
            {"phase": "compile_test", "recipe": "engine:rust1.90:compile_test", "outcome": "failed"}])
        job.pop("check_evidence")
        self.assertFalse(self.broker._audit_proven(job))
        other["phase_timings"][0]["outcome"] = "completed"
        self.assertTrue(self.broker._audit_proven(job))
        other["inputs_sha256"] = "0" * 64
        self.assertFalse(self.broker._audit_proven(job))

    def test_progress_and_the_operator_view_say_when_and_why(self):
        item, job = self.release("release-shown", status="running")
        self.broker._audit_compiled(job)
        self.assertEqual("early", self.broker._audit_operator_view(item)["audit_timing"]["when"])
        shown = self.call("v3_build_progress", {"job_id": job["job_id"]})
        self.assertEqual("early", shown["audit_timing"]["when"])
        self.assertIn("; build audit early: ", buildctl.audit_clause({"status": "running", "audit_timing": shown["audit_timing"]}))
        self.assertEqual("", buildctl.audit_clause({"status": "completed", "audit_timing": shown["audit_timing"]}))
        self.assertEqual("", buildctl.audit_clause({"status": "running"}))

    # Send-backs

    def test_a_send_back_stops_the_release_before_any_effect(self):
        item, job = self.release("stop-release", status="running")
        self.broker._audit_compiled(job)
        self.verdict(item, "revise", REVISE)
        for change in ({"effects_started": True}, {"status": "queued"}, {"audit_gate": {"deploy": True}}):
            with self.subTest(change), patch.dict(job, change):
                self.broker._audit_stop_sent_back()
                self.assertNotIn("audit_send_back", job)
        with self.subTest("switched off"):
            with patch.dict(host.CONFIG["scheduler"], {"audit_timing": {**SETTINGS, "stop_on_send_back": False}}):
                self.broker._audit_stop_sent_back()
            self.assertNotIn("audit_send_back", job)
        self.broker._audit_stop_sent_back()
        self.assertTrue(self.broker.job_cancellations[job["job_id"]].is_set())
        with self.assertRaisesRegex(PermissionError, "build audit sent"):
            self.broker._lease(job)

    def test_a_stopped_release_ends_as_sent_back_with_the_findings(self):
        item, job = self.release("stop-ends")
        def build(*args):
            """The compile is done and the tests run when the verdict arrives."""
            self.broker._audit_compiled(job)
            self.verdict(item, "revise", REVISE)
            with self.broker.lock:
                self.broker._audit_stop_sent_back()
            raise PermissionError("host job stop requested")
        blob = (self.broker.state / job["job_id"] / "task.tar").read_bytes()
        with patch.object(self.runner, "build", build), patch.object(self.broker, "_start_next"), \
                patch.object(self.broker, "_start_early", lambda *a: {}), patch.object(self.broker, "_batch_lease", lambda job: None):
            job["operation"] = "build_deploy"
            self.broker._run(job, blob)
        self.assertEqual(("failed", "finished", True), (job["status"], job["phase"], job["ended_by_audit"]), job.get("reason"))
        self.assertIn("README.md lacks it", job["reason"])
        self.assertNotIn("failure_kind", job)
        self.assertFalse(job.get("effects_started"))

    def test_a_stop_by_the_owner_comes_first(self):
        item, job = self.release("stop-owner", status="running", audit_send_back={"decision": "revise"})
        self.assertTrue(self.broker._audit_sent_back(job))
        for change in ({"cancel_request": {"by": "x"}}, {"revoked": True}, {"lease_until": 1}, {"effects_started": True}):
            with self.subTest(change), patch.dict(job, change):
                self.assertFalse(self.broker._audit_sent_back(job))

    def test_a_stopped_check_is_cancelled_with_the_findings_and_does_not_count_as_failed(self):
        self.local()
        item = self.draft("stop-check")
        root = Path(item["workspace_path"]).parent
        blob = self.broker.scheduler_task_snapshot(root)
        job = self.running(item, status="queued")
        event = self.broker.job_cancellations[job["job_id"]] = threading.Event()
        def tests(*args):
            self.broker._audit_compiled(job)
            self.verdict(item, "revise", REVISE)
            with self.broker.lock:
                self.broker._audit_stop_sent_back()
            self.assertTrue(event.is_set())
            raise PermissionError("host job stop requested")
        with patch.object(self.runner, "cargo_task", tests, create=True), patch.object(self.broker.resources, "enabled", False), \
                patch.object(self.broker, "_start_next"):
            self.broker._execute_check(job, item, root, blob, job["inputs_sha256"], "test", 60, event)
        self.assertEqual(("cancelled", True), (job["status"], job.get("ended_by_audit")), job.get("reason"))
        self.assertTrue(job["reason"].startswith("pre-build audit asked for changes"), job["reason"])
        self.assertIn("finish", job["reason"])
        self.assertNotIn("reopen", job["reason"])
        self.assertEqual("revising", self.broker.audit.snapshot(item["audit_id"])["state"])

    def test_the_broker_remembers_when_it_was_last_backed_up(self):
        self.settings(busy_waiting_jobs=1)
        item = self.draft("busy-memory")
        waiting = self.running(item, status="queued")
        self.assertEqual("early", self.broker._audit_when()[0])
        waiting["status"] = "completed"
        self.assertEqual("early", self.broker._audit_when()[0])
        self.broker._audit_busy_at -= 601
        self.assertEqual("late", self.broker._audit_when()[0])


if __name__ == "__main__":
    unittest.main()
