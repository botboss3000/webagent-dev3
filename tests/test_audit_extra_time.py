"""Extra time of a pre-build auditor that still works at its limit (#968): build-service/audit.py and host.py,
docs/build-audit/send-backs.md "Extra time"."""
import importlib.util
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest import mock

_spec = importlib.util.spec_from_file_location("wiring_for_extra_time", Path(__file__).with_name("test_build_audit_wiring.py"))
wiring = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(wiring)
audit, host, finding = wiring.audit, wiring.host, wiring.finding
LIMIT, EXTRA = 900, 600


class ExtraTimeTests(unittest.TestCase):
    """One release parked for its audit, with an auditor whose limit ends at self.limit."""

    def setUp(self):
        self.holder = wiring.DeployHoldTests()
        self.holder.setUp()
        self.addCleanup(self.holder.tearDown)
        self.store, self.aid, self.broker = self.holder.store, self.holder.aid, self.holder.broker
        self.store.tries_for = lambda audit_id: 1  # what follows the last try; more tries: test_build_audit_wiring
        self.launch = self.start(self.aid)

    def start(self, aid, acknowledge=True, session="sess-pre"):
        launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Check", timeout_seconds=LIMIT)
        if acknowledge:
            self.store.acknowledge_launch(launch["id"], session, "model-a", "claude")
        return launch

    def ask(self, **args):
        return host.Broker.audit_request(self.broker, {"id": "x"}, args, wiring.ADMIN, "ws")

    def move(self, seconds):
        """Let time pass: every clock of the auditor lies that much further back."""
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET created_at=created_at-?,deadline_at=deadline_at-?,"
                                  "working_at=working_at-?,extra_until=extra_until-?", (seconds,) * 4)

    def works_at_its_limit(self):
        """The app says the auditor works a minute before its limit, then the limit passes."""
        self.move(LIMIT - 60)
        self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
        self.move(61)
        return self.store.sweep_timeouts()

    def status(self):
        return self.store.launch_view(self.launch["id"])["status"]

    def high(self, task="task-high", **start):
        """Use a high-tier audit, whose unanswered limit asks the user."""
        aid = self.store.create_audit(task, "session-1", None, ["config/access/policy.json"], "access")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(aid)
        self.store.finish_launches(self.aid, "prebuild")  # only the new auditor is left
        self.aid, self.launch = aid, self.start(aid, session="sess-high", **start)

    def test_the_app_is_asked_only_near_the_limit_and_only_about_a_pre_build_auditor(self):
        asked = lambda: [row.get("ask_working") for row in self.ask(action="pending")["running"]]
        self.assertEqual(asked(), [None])
        self.move(LIMIT - audit.EXTRA_ASK_SECONDS + 1)
        self.assertEqual(asked(), [True])
        self.assertNotIn("ask_working", self.store.running_launches()[0])  # a report-only audit's list
        self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
        self.move(audit.EXTRA_ASK_SECONDS)
        self.assertEqual(asked(), [None])  # it has its extra time, which comes once

    def test_a_working_auditor_gets_ten_more_minutes_once_and_then_the_user_is_asked(self):
        self.high()
        self.assertEqual(self.works_at_its_limit(), [])
        self.assertEqual((self.status(), self.store.cards(self.aid, "open")), ("launched", []))
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual((gate["decision"], gate["deploy"]), ("hold", False))
        self.assertIn("still working at its limit, so it got 10 extra minutes, until ", gate["reason"])
        self.assertIn("extra_until", self.store.snapshot(self.aid)["launch_sessions"][0])
        # Saying so again changes nothing.
        self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
        self.move(EXTRA)
        self.assertEqual(len(self.store.sweep_timeouts()), 1)
        self.assertEqual(self.status(), "timed_out")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "awaiting_user")
        self.assertEqual(len(self.store.cards(self.aid, "open")), 1)
        self.assertFalse(self.store.deploy_gate(self.aid)["deploy"])
        self.assertNotIn("extra minutes", self.store.deploy_gate(self.aid)["reason"])

    def test_an_auditor_that_does_not_work_is_settled_at_the_normal_limit(self):
        def never_said():
            self.move(LIMIT + 1)

        def stopped():
            self.move(LIMIT - 60)
            for working in (True, False):
                self.ask(action="launch_working", launch_id=self.launch["id"], working=working)
            self.move(61)

        def said_long_before():
            self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
            self.move(LIMIT + 1)

        def switched_off():
            self.move(LIMIT - 60)
            with mock.patch.object(host, "build_limit_seconds", lambda name: 0):
                self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
            self.move(61)
        for n, case in enumerate((never_said, stopped, said_long_before, switched_off)):
            with self.subTest(case=case.__name__):
                self.high("task-case-%d" % n)
                case()
                self.store.sweep_timeouts()
                self.assertEqual((self.status(), self.store.snapshot(self.aid)["state"]), ("timed_out", "awaiting_user"))

    def test_an_auditor_that_never_started_gets_none(self):
        self.high(acknowledge=False)
        self.works_at_its_limit()
        self.assertEqual((self.status(), self.store.snapshot(self.aid)["state"]), ("timed_out", "awaiting_user"))

    def test_an_auditor_that_fails_in_its_extra_time_is_settled_at_once(self):
        self.high()
        self.works_at_its_limit()
        self.ask(action="launch_failed", launch_id=self.launch["id"], reason="no connection")
        self.assertEqual((self.status(), self.store.snapshot(self.aid)["state"]), ("failed", "awaiting_user"))
        self.assertEqual(self.store.pending_launches(time.time() + 3600), [])

    def test_a_verdict_in_the_extra_time_counts(self):
        self.works_at_its_limit()
        self.ask(action="verdict", session_id="sess-pre", verdict="revise", findings=[
            dict(finding("guide", "not met", "Fix it"), harm="security", confidence="proven")])
        self.assertEqual((self.status(), self.store.snapshot(self.aid)["state"]), ("finished", "revising"))
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise")
        self.assertIsNone(self.store.extra_time(self.aid))

    def test_a_parked_release_waits_as_long_and_says_why(self):
        broker, job = self.holder.parked_broker()
        self.works_at_its_limit()
        job["park_expires_at"] = time.time() - 1
        host.Broker._resume_parked(broker, False)
        self.assertEqual(job["status"], "parked")
        self.assertEqual(job["park_expires_at"], self.store.extra_time(self.aid)[0])
        self.assertIn("10 extra minutes", job["progress_note"])
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        host.Broker._resume_parked(broker, False)
        self.assertEqual((job["status"], len(broker.submitted)), ("queued", 1))

    def test_a_release_that_parks_during_the_extra_time_waits_until_it_ends(self):
        # The extra time is longer than the normal limit here, so it ends after the release's own parking time.
        with mock.patch.object(host, "build_limit_seconds", lambda name: 2 * LIMIT if name == "audit_extra_minutes" else LIMIT):
            self.works_at_its_limit()
            broker, job = self.holder.parked_broker()
        self.assertLess(job["park_expires_at"], self.store.extra_time(self.aid)[0])
        with mock.patch.object(host.time, "time", return_value=job["park_expires_at"] + 1):
            host.Broker._resume_parked(broker, False)
        self.assertEqual((job["status"], job["park_expires_at"]), ("parked", self.store.extra_time(self.aid)[0]))

    def test_a_release_that_cannot_park_waits_as_long(self):
        self.works_at_its_limit()
        for kind in ({"operation": "build_deploy", "fast_lane": {"audit_first": True}}, {"operation": "ui_deploy"}):
            job = {"audit_id": self.aid, "audit_wait_until": time.time() - 1, **kind}
            self.assertIn("10 extra minutes", host.Broker._audit_queue_wait(self.broker, job))
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, job))  # the verdict comes at the second look
        self.assertEqual(self.holder.slept, 2)

    def test_a_broker_restart_keeps_the_extra_time(self):
        self.works_at_its_limit()
        until = self.store.extra_time(self.aid)[0]
        again = audit.AuditStore(Path(self.holder.temp.name) / "audit.db")
        self.addCleanup(again.close)
        self.assertEqual(again.sweep_timeouts(), [])
        self.assertEqual(again.extra_time(self.aid), (until, EXTRA))
        again.sweep_timeouts(now=until + 1)
        self.assertEqual(again.launch_view(self.launch["id"])["status"], "timed_out")

    def test_a_broker_down_at_the_limit_decides_the_same_afterwards(self):
        for late, expected in ((120, "launched"), (EXTRA + 1, "timed_out")):
            with self.subTest(late=late):
                self.high("task-late-%d" % late)
                self.move(LIMIT - 60)
                self.ask(action="launch_working", launch_id=self.launch["id"], working=True)
                self.move(60 + late)
                self.store.sweep_timeouts()
                self.assertEqual(self.status(), expected)

    def test_extra_time_after_a_failed_first_run_does_not_pause_the_audits(self):
        self.store.tries_for = lambda audit_id: 2
        self.ask(action="launch_failed", launch_id=self.launch["id"], reason="no connection")
        retry = self.store.pending_launches(time.time() + 600)[0]
        self.store.acknowledge_launch(retry["id"], "sess-two", "model-a", "claude")
        self.launch = retry
        self.works_at_its_limit()
        self.assertFalse(self.store.overdue(self.aid))

    def test_the_minutes_are_a_live_limit(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(host, "SOURCE", Path(folder)):
            path = Path(folder) / "config/system/build-limits.json"
            path.parent.mkdir(parents=True)
            for value, seconds in ((None, 600), (0, 0), (20, 1200), (31, 600), (True, 600)):
                path.write_text(json.dumps({} if value is None else {"audit_extra_minutes": value}))
                self.assertEqual(host.build_limit_seconds("audit_extra_minutes"), seconds, value)


if __name__ == "__main__":
    unittest.main()
