"""#406 (12-23): the uncertain-hold, outdated-helper and uncommitted-install incidents never showed on the Steward card:
steward_detect called found.update() on the list detect() returns and silent excepts hid the AttributeError. This
runs steward_detect itself, with each of the three present and with one of them failing."""
import hashlib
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
            _audit_incidents=lambda now: {}, _offline_incidents=lambda now: {}, _container_incidents=lambda now: {},
            _late_audit_incidents=lambda now: {}, _chance_incidents=lambda now: {},
            _release_fault_incidents=lambda now: {}, _closeout_incidents=lambda now: {},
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


class BrokerFaultTests(unittest.TestCase):
    """The broker's own faults open problems the Steward agent fixes (12-27): a broker test that fails by chance, a release that
    failed in the broker's code, a release whose closing step keeps being refused."""
    DAY = 86400

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.source = Path(folder.name) / "source"
        (self.source / "tests").mkdir(parents=True)
        self.now = [10 * self.DAY]
        self.events = ownership.EventLog(Path(folder.name) / "events.sqlite", clock=lambda: self.now[0])
        self.broker = types.SimpleNamespace(
            events=self.events, lock=threading.RLock(), jobs={}, runner=types.SimpleNamespace(source=self.source),
            work={"k": {"task_id": "task-1", "job_id": "j1", "provenance": {"session_id": "chat-1"}}},
            event_owner=host.Broker.event_owner, _closeout_claims_held=lambda job: job["held"],
            scheduler=types.SimpleNamespace(closeout_failed=lambda item: self.broker.jobs[item["job_id"]]["rebuild_closeout"]["status"] == "failed"))
        for name in ("_steward_finding", "_steward_unfixed"):
            setattr(self.broker, name, types.MethodType(getattr(host.Broker, name), self.broker))

    def found(self, name):
        return getattr(host.Broker, name)(self.broker, self.now[0])

    def chance(self, body=b"test", test="test_a.A.test_1"):
        self.events.record("test_by_chance", task="task-1", job="j1", detail={"test": test, "file": "tests/test_a.py",
                           "file_sha256": hashlib.sha256(body).hexdigest(), "error": "AssertionError: [1200, 1200] != [1200, 100]"})

    def test_a_test_that_failed_by_chance_starts_the_agent_until_its_file_changes(self):
        path = self.source / "tests/test_a.py"
        path.write_bytes(b"test")
        self.chance()
        found = self.found("_chance_incidents")
        self.assertEqual(list(found), ["test_by_chance:tests/test_a.py"])
        one = found["test_by_chance:tests/test_a.py"]
        self.assertEqual((one["task"], one["session_id"], one["detail"]["job"], one["waiting_on_user"]), ("task-1", "chat-1", "j1", False))
        self.assertIn("[1200, 1200] != [1200, 100]", one["summary"])
        self.events.sync_incidents(list(found.values()))
        self.assertIsNotNone(self.events.queue_run("agent", 1))
        self.chance(test="test_a.A.test_2")  # a second test of the file: the same problem, no second run
        [again] = self.found("_chance_incidents").values()
        self.assertEqual((again["key"], again["detail"]["tests"]), (one["key"], ["test_a.A.test_1", "test_a.A.test_2"]))
        self.assertIn("test_a.A.test_2 (and 1 more of tests/test_a.py)", again["summary"])
        path.write_bytes(b"fixed")
        self.assertEqual(self.found("_chance_incidents"), {})
        path.unlink()
        self.assertEqual(self.found("_chance_incidents"), {})

    def test_a_released_fix_ends_the_problem_until_it_happens_again(self):
        (self.source / "tests/test_a.py").write_bytes(b"test")
        self.chance()
        [incident] = self.events.sync_incidents(list(self.found("_chance_incidents").values()))
        self.events.link_fix(incident, "fix-task")
        self.assertEqual(len(self.found("_chance_incidents")), 1)
        self.now[0] += 100
        self.broker.jobs["f"] = {"job_id": "f", "task_id": "fix-task", "operation": "check", "status": "completed", "finished_at": self.now[0]}
        self.assertEqual(len(self.found("_chance_incidents")), 1)  # a passed check releases nothing
        self.broker.jobs["f"]["operation"] = "host_service_deploy"
        self.events.sync_incidents(list(self.found("_chance_incidents").values()))
        self.assertEqual((self.events.incident(incident)["state"], self.found("_chance_incidents")), ("closed", {}))
        self.now[0] += 100
        self.chance()
        self.events.sync_incidents(list(self.found("_chance_incidents").values()))
        self.assertEqual((self.events.incident(incident)["state"], self.events.incident(incident)["repeats"]), ("open", 1))

    def test_a_release_that_failed_in_the_brokers_code_is_one_problem_per_place(self):
        def job(n, line, **extra):
            self.broker.jobs[n] = {"job_id": n, "task_id": "task-1", "operation": "build_deploy", "status": "failed", "phase": "frontend_tests",
                                   "failure_kind": "contract", "failure_line": line, "finished_at": self.now[0] - 60, **extra}
        job("a", "FileNotFoundError at executor.py:655 in stat: gone")
        job("b", "FileNotFoundError at executor.py:700 in stat: gone again", finished_at=self.now[0] - 30)
        job("c", "test_x failed", failure_kind="test")
        job("e", "ValueError at ui_publication.py:9 in _admit: Reconcile uncertain publication first")  # refused on purpose
        job("f", "FileNotFoundError at executor.py:90 in replay: another fault")
        job("d", "ValueError at host.py:1 in x: old", finished_at=self.now[0] - 3 * self.DAY)
        found = self.found("_release_fault_incidents")
        self.assertEqual(sorted(found), ["release_fault:FileNotFoundError at executor.py in replay", "release_fault:FileNotFoundError at executor.py in stat"])
        self.assertEqual(found["release_fault:FileNotFoundError at executor.py in stat"]["detail"]["job_id"], "b")

    def test_a_closing_step_refused_three_times_is_a_problem_while_its_files_stay_reserved(self):
        job = self.broker.jobs["j1"] = {"job_id": "j1", "task_id": "task-1", "finished_at": 5.0, "held": True,
                                        "rebuild_closeout": {"status": "failed", "tries": 2, "reason": "Release dependency changed"}}
        self.assertEqual(self.found("_closeout_incidents"), {})
        job["rebuild_closeout"]["tries"] = 3
        [one] = self.found("_closeout_incidents").values()
        self.assertEqual((one["key"], one["task"], one["since"]), ("closeout_stuck:j1", "task-1", 5.0))
        self.assertIn("Release dependency changed", one["summary"])
        for change in ({"held": False}, {"rebuild_closeout": {"status": "complete"}}):
            with self.subTest(change), patch.dict(job, change):
                self.assertEqual(self.found("_closeout_incidents"), {})
        self.broker.work["k"]["closeout_waived"] = {"by": "broker"}
        self.assertEqual(self.found("_closeout_incidents"), {})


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
