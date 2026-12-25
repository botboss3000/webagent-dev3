"""#406 (12-23): the uncertain-hold, outdated-helper and uncommitted-install incidents never showed on the Steward card:
steward_detect called found.update() on the list detect() returns and silent excepts hid the AttributeError. This
runs steward_detect itself, with each of the three present and with one of them failing."""
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
ownership = host.scheduler_module.ownership


def finding(rule, ident):
    key = rule + ":" + ident
    return {key: {"rule": rule, "key": key, "since": time.time() - 600, "summary": rule + " summary", "task": None,
                  "session_name": None, "session_id": None, "timer": None, "detail": {}, "waiting_on_user": False}}


class StewardExtraRulesTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.events = ownership.EventLog(Path(folder.name) / "events.sqlite")
        self.broker = types.SimpleNamespace(
            events=self.events, _detect_lock=threading.Lock(), lock=threading.RLock(), work={}, jobs={},
            scheduler=types.SimpleNamespace(live=lambda key: False), active=None, active_ui=None,
            steward_job=lambda job, now: job, steward_dropped=lambda job: False,
            steward_policy=lambda: {**ownership.STEWARD_DEFAULTS},
            _uncertain_incidents=lambda now: finding("uncertain_hold", "job-1"),
            _helper_incidents=lambda now: finding("helper_outdated", "abc"),
            _install_incidents=lambda now: finding("install_uncommitted", "task-1:100"),
            _audit_incidents=lambda now: {},
            _late_audit_incidents=lambda now: {},
            _maintenance=lambda: {}, _install_hold=lambda: None, steward_auto=lambda: None, steward_agent=lambda: "")

    def open_rules(self):
        return sorted(i["rule"] for i in self.events.incidents("open", limit=100)["incidents"])

    def test_all_three_rules_open_incidents(self):
        opened = host.Broker.steward_detect(self.broker)
        self.assertEqual(len(opened), 3)
        self.assertEqual(self.open_rules(), ["helper_outdated", "install_uncommitted", "uncertain_hold"])
        self.assertEqual(ownership.RULE_TITLES["install_uncommitted"], "Broker install live and uncommitted")

    def test_a_failing_detector_is_logged_and_hides_no_other(self):
        def broken(now):
            raise KeyError("missing")
        self.broker._helper_incidents = broken
        with patch.object(host, "broker_log") as log:
            host.Broker.steward_detect(self.broker)
        self.assertEqual(self.open_rules(), ["install_uncommitted", "uncertain_hold"])
        log.assert_called_once_with("steward detector helper_outdated failed: KeyError")


    def test_a_detector_that_fails_as_a_whole_says_so_in_the_log(self):
        del self.broker._maintenance
        with patch.object(host, "broker_log") as log:
            self.assertEqual(host.Broker.steward_detect(self.broker), [])
        log.assert_called_once_with("steward detector failed: AttributeError")

    def test_a_detector_missing_from_the_broker_hides_no_other(self):
        del self.broker._uncertain_incidents
        with patch.object(host, "broker_log"):
            host.Broker.steward_detect(self.broker)
        self.assertEqual(self.open_rules(), ["helper_outdated", "install_uncommitted"])


class InstallIncidentTests(unittest.TestCase):
    """The real _install_incidents: an install waits normally during its grace or while its release is queued or running."""

    def broker(self, installs, jobs=()):
        return types.SimpleNamespace(
            lock=threading.RLock(), work={}, jobs={j["job_id"]: j for j in jobs},
            _uncommitted_installs=lambda now: installs, event_owner=lambda item: {})

    def test_only_an_install_past_its_grace_with_no_release_on_the_way_shows(self):
        now = 10_000.0
        installs = [("young", now - 100, 100, 300, 3600), ("releasing", now - 900, 900, 300, 3600),
                    ("forgotten", now - 900, 900, 300, 3600)]
        jobs = [{"job_id": "j1", "task_id": "releasing", "operation": "build_deploy", "status": "running"},
                {"job_id": "j2", "task_id": "forgotten", "operation": "build_deploy", "status": "failed"}]
        found = host.Broker._install_incidents(self.broker(installs, jobs), now)
        self.assertEqual([f["task"] for f in found.values()], ["forgotten"])


if __name__ == "__main__":
    unittest.main()
