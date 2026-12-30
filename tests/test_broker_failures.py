"""Brief 11 (12-22): broker start failures and broker-side release failures, as the app's issue intake reads them
from the dashboard answer (build-service/README.md "Broker failures"). Content-free: types and locations only."""
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
spec = importlib.util.spec_from_file_location("failures_install", Path(host.__file__).with_name("install.py"))
install = importlib.util.module_from_spec(spec)
spec.loader.exec_module(install)


class Owned:
    """Files written in the test are 'root-owned' for the installer's checks."""
    def uid(self): return 0
    def owner(self, info): return 0
    def chown(self, fd, uid, gid): pass


class StartFailureTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.runtime = os.open(self.folder.name, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, self.runtime)
        owned = patch.object(install, "PRIVILEGES", Owned())
        owned.start()
        self.addCleanup(owned.stop)

    def test_child_traceback_names_type_and_place_without_message(self):
        log = (b"2026-12-22 05:42:40 broker note\nTraceback (most recent call last):\n"
               b'  File "/srv/host.py", line 12, in <module>\n    import retention\n'
               b"ModuleNotFoundError: No module named 'retention' secret-text\n")
        kind = install.start_failure_kind(RuntimeError("broker exited during startup"), log)
        self.assertEqual(kind, "ModuleNotFoundError at host.py:12 (broker)")
        multi = (b'Traceback (most recent call last):\n  File "/srv/host.py", line 7, in load\n'
                 b"ValueError: bad config\nsecret_name: value\n")
        self.assertEqual(install.start_failure_kind(RuntimeError("broker exited during startup"), multi),
                         "ValueError at host.py:7 (broker)")
        self.assertEqual(install.start_failure_kind(RuntimeError("broker exited during startup"), b""),
                         "broker exited during startup without a traceback")
        self.assertEqual(install.start_failure_kind(RuntimeError("broker did not become ready within 90 seconds")),
                         "broker did not become ready in time")
        try:
            raise PermissionError("protected host code replaced")
        except PermissionError as error:
            kind = install.start_failure_kind(error)
        self.assertTrue(kind.startswith("PermissionError at test_broker_failures.py:"), kind)
        self.assertNotIn("protected", kind)

    def test_failures_collect_until_a_good_start_then_one_bounded_row(self):
        for second in range(3):
            install.record_start_failure(self.runtime, "A at x.py:1 (broker)", now=100.0 + second)
        install.record_start_failure(self.runtime, "B at y.py:2 (supervisor)", now=110.0)
        path = Path(self.folder.name) / install.START_FAILURES
        self.assertEqual(json.loads(path.read_text())["pending"]["count"], 4)
        self.assertEqual(path.stat().st_mode & 0o777, 0o644)
        install.record_start_success(self.runtime, now=120.0)
        install.record_start_success(self.runtime, now=130.0)  # nothing pending: no second row
        record = json.loads(path.read_text())
        self.assertIsNone(record["pending"])
        self.assertEqual(record["recovered"], [{"count": 4, "first_at": 100.0, "last_at": 110.0, "id": 100,
                                                "recovered_at": 120.0,
                                                "kinds": {"A at x.py:1 (broker)": 3, "B at y.py:2 (supervisor)": 1}}])
        for start in range(25):
            install.record_start_failure(self.runtime, "C", now=1000.0 + start)
            install.record_start_success(self.runtime, now=1000.5 + start)
        self.assertEqual(len(json.loads(path.read_text())["recovered"]), install.START_FAILURES_KEEP)
        many = Path(self.folder.name)
        for index in range(12):
            install.record_start_failure(self.runtime, "kind %d" % index, now=2000.0)
        kinds = json.loads((many / install.START_FAILURES).read_text())["pending"]["kinds"]
        self.assertEqual(len(kinds), 9)
        self.assertEqual(kinds["other"], 4)

    def test_dashboard_view_reads_recovered_rows_and_broker_side_releases(self):
        install.record_start_failure(self.runtime, "A at x.py:1 (broker)", now=100.0)
        install.record_start_success(self.runtime, now=120.0)
        jobs = [
            {"job_id": "j1", "operation": "build_deploy", "status": "failed", "phase": "admission_failed",
             "failure_kind": "input-drift", "finished_at": 5.0, "reason": "inputs changed: secret"},
            {"job_id": "j2", "operation": "build_deploy", "status": "failed", "phase": "building_api", "failure_kind": "test"},
            {"job_id": "j3", "operation": "build_deploy", "status": "failed", "phase": "admitted", "failure_kind": "contract",
             "reason": "build audit holds this job in state awaiting_user"},
            {"job_id": "j4", "operation": "check", "status": "failed", "failure_kind": "contract"},
            {"job_id": "j5", "operation": "host_service_deploy", "status": "failed", "phase": "admitted",
             "failure_kind": "contract", "finished_at": 9.0},
            {"job_id": "j6", "operation": "build_deploy", "status": "completed", "failure_kind": "contract"},
        ]
        jobs.append({"job_id": "j7", "operation": "build_deploy", "status": "failed", "phase": "frontend_tests",
                     "failure_kind": "contract", "finished_at": 12.0, "task_id": "auditors-app-side",
                     "failure_line": "AdmissionTimeout at resources.py:433 in enter: Resource admission timed out: secret"})
        jobs.append({"job_id": "j8", "operation": "ui_deploy", "status": "failed", "phase": "deploying", "finished_at": 3.0})
        jobs.append({"job_id": "j9", "operation": "build_deploy", "status": "failed", "phase": "admitted",
                     "failure_kind": "contract", "finished_at": 14.0,
                     "failure_line": "ValueError at host.py:23596 in _run: Index maintenance requires hot publication; container replacement is forbidden"})
        view = host.broker_failures(jobs, Path(self.folder.name) / install.START_FAILURES)
        # #464 rule: listed only with a named exception (j7) or a missing or unknown kind (j8); input-drift (j1),
        # a policy refusal without an exception (j5) and a ValueError refusal in words (j9) are outcomes the task's
        # session already sees.
        self.assertEqual([row["job_id"] for row in view["releases"]], ["j7", "j8"])
        # #421: the fault's type and place, never its message.
        self.assertEqual(view["releases"][0]["reason"], "AdmissionTimeout at resources.py:433")
        self.assertEqual(view["releases"][0]["task"], "auditors-app-side")
        self.assertEqual((view["releases"][1]["kind"], "reason" in view["releases"][1]), ("unknown", False))
        self.assertNotIn("secret", json.dumps(view))
        self.assertEqual(view["starts"][0]["id"], 100)
        self.assertEqual(host.broker_failures([], Path(self.folder.name) / "missing.json"), {"starts": [], "releases": []})


if __name__ == "__main__":
    unittest.main()
