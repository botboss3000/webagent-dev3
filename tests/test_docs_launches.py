"""Tests for the docs reviewer launch queue and its daily timer."""
import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def _load(name):
    sys.path.insert(0, str(SERVICE))
    try:
        spec = importlib.util.spec_from_file_location("docs_launch_" + name, SERVICE / (name + ".py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module
    finally:
        sys.path.remove(str(SERVICE))


AUDIT = _load("audit")


class CoveringDocsTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.root = Path(self.folder.name)
        (self.root / "nested").mkdir()
        (self.root / "audit.md").write_text("---\nstatus: current\ncovers: build-service/audit.py, abilities/X/**\n---\n\n# A\n")
        (self.root / "nested" / "other.md").write_text("---\ncovers: web/**\n---\n\n# B\n")
        (self.root / "plain.md").write_text("# No front matter\n")

    def tearDown(self):
        self.folder.cleanup()

    def test_pages_whose_covers_match_a_changed_path_are_returned(self):
        found = AUDIT.docs_covering(["v3/build-service/audit.py", "v3/abilities/X/y/z.py"], self.root)
        self.assertEqual(found, ["docs/audit.md"])

    def test_nested_pages_use_their_docs_relative_path(self):
        self.assertEqual(AUDIT.docs_covering(["web/a/b.js"], self.root), ["docs/nested/other.md"])

    def test_docs_paths_and_unmatched_paths_cover_nothing(self):
        self.assertEqual(AUDIT.docs_covering(["docs/audit.md", "crates/x.rs"], self.root), [])


class DocsLaunchStoreTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.store = AUDIT.DocsLaunchStore(Path(self.folder.name) / "docs.sqlite")

    def tearDown(self):
        self.store.db.close()
        self.folder.cleanup()

    def _queue(self, key="job-1", kind="release"):
        return self.store.enqueue(kind, key, "agent-docs", ["docs/audit.md"], ["a.py"], "Review the docs.")

    def test_a_release_is_queued_once_and_listed_as_pending(self):
        first = self._queue()
        self.assertEqual(self._queue()["id"], first["id"])
        self.assertEqual([item["id"] for item in self.store.pending()], [first["id"]])

    def test_acknowledging_a_launch_removes_it_from_pending(self):
        launch = self._queue()
        done = self.store.acknowledge(launch["id"], "session-1", "haiku")
        self.assertEqual((done["status"], done["session_id"]), ("launched", "session-1"))
        self.assertEqual(self.store.pending(), [])
        self.assertEqual(self.store.acknowledge(launch["id"], "session-1", "haiku")["status"], "launched")

    def test_bad_requests_are_refused(self):
        with self.assertRaises(AUDIT.AuditError):
            self.store.enqueue("weekly", "k", "agent", [], [], "m")
        with self.assertRaises(AUDIT.AuditError):
            self.store.enqueue("daily", "k", " ", [], [], "m")
        with self.assertRaises(AUDIT.AuditError):
            self.store.acknowledge("missing", "s", "m")

    def test_daily_and_release_launches_are_separate_rows(self):
        self.assertNotEqual(self._queue("same", "release")["id"], self._queue("same", "daily")["id"])


class DocsMessageTests(unittest.TestCase):
    def test_release_message_names_the_docs_and_forbids_blocking(self):
        text = AUDIT.docs_review_message("release", ["docs/audit.md"], ["a.py"], "job-1")
        self.assertIn("Report only faults you confirmed in the code", text)
        self.assertIn("With none, file nothing", text)
        self.assertIn("docs/audit.md", text)
        self.assertIn("never hold or block a build", text)

    def test_release_message_uses_repository_paths_and_the_app_reader(self):
        text = AUDIT.docs_review_message("release", ["docs/audit.md"], ["v3/build-service/audit.py"], "job-1")
        self.assertIn("changed: build-service/audit.py.", text)
        self.assertNotIn("v3/", text)
        self.assertIn("file_read", text)

    def test_daily_message_scopes_the_fix_to_docs_only(self):
        self.assertIn("docs-only", AUDIT.docs_review_message("daily", [], [], "docs-daily-20260101"))


class DocsDailySwitchTests(unittest.TestCase):
    """#625: only the daily run is switched off; the look after each release stays on."""

    def broker(self, scheduler):
        import test_admin_build as fixtures
        host = fixtures.host
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        broker = host.Broker(Path(folder.name) / "jobs", fixtures.FakeRunner())
        for change in (mock.patch.dict(host.CONFIG, {"scheduler": scheduler}),
                       mock.patch.object(broker, "_audit_config", return_value={"docs": "docs-agent"})):
            change.start()
            self.addCleanup(change.stop)
        return host, broker

    def daily(self, broker):
        return broker.docs_daily_request({"action": "docs_daily", "request_id": "docs-daily-20261225"}, {"local_caller": True})

    def test_the_daily_run_is_skipped_unless_switched_on(self):
        for scheduler in ({}, {"docs_daily": False}):
            _, broker = self.broker(scheduler)
            reply = self.daily(broker)
            self.assertEqual(reply["status"], "skipped")
            self.assertIn("scheduler.docs_daily", reply["reason"])
            self.assertEqual(broker._docs_store().pending(), [])

    def test_the_daily_run_is_queued_when_switched_on(self):
        _, broker = self.broker({"docs_daily": True})
        self.assertEqual(self.daily(broker)["status"], "queued")

    def test_a_release_still_gets_its_docs_review_with_the_daily_run_off(self):
        host, broker = self.broker({"docs_daily": False})
        with mock.patch.object(host.audit_sibling(), "docs_covering", return_value=["docs/a.md"]):
            broker._docs_release_launch({"job_id": "job-1", "changed_paths": ["v3/build-service/audit.py"]})
        self.assertEqual([row["kind"] for row in broker._docs_store().pending()], ["release"])


class DocsTimerTests(unittest.TestCase):
    def test_install_writes_and_enables_the_daily_docs_timer(self):
        lifecycle = _load("lifecycle")
        calls = []
        with tempfile.TemporaryDirectory() as units:
            result = lifecycle.install_nightly_tests(
                {"instance": "development"}, "/srv/build", "owner", units, lambda *a, **k: calls.append(a[0]))
            service = (Path(units) / "webagent-dev-docs-review.service").read_text()
            self.assertTrue(service.rstrip().endswith("TimeoutStartSec=10min"))
            self.assertIn(" docs-daily\n", service)
            self.assertTrue((Path(units) / "webagent-dev-docs-review.timer").is_file())
        self.assertEqual(result["timer"], "webagent-dev-opt-in-tests.timer")
        enabled = [call[-1] for call in calls if call[:3] == ["systemctl", "enable", "--now"]]
        self.assertEqual(enabled, ["webagent-dev-opt-in-tests.timer", "webagent-dev-docs-review.timer"])


class DocsDailyRetryTests(unittest.TestCase):
    """The daily request survives a broker that an install is restarting."""

    def setUp(self):
        self.buildctl = _load("buildctl")

    def test_docs_daily_retries_a_refused_connection(self):
        reply = {"status": "queued"}
        output = io.StringIO()
        with mock.patch.object(self.buildctl, "call", side_effect=[ConnectionRefusedError(111, "Connection refused"), reply]) as call, \
                mock.patch.object(self.buildctl.time, "sleep") as sleep, \
                mock.patch.object(sys, "argv", ["buildctl.py", "docs-daily"]), \
                contextlib.redirect_stdout(output), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(self.buildctl.main(), 0)
        self.assertEqual(json.loads(output.getvalue()), reply)
        self.assertEqual(call.call_count, 2)
        self.assertEqual(call.call_args_list[0], call.call_args_list[1])
        sleep.assert_called_once_with(10)

    def test_docs_daily_fails_after_the_time_limit(self):
        now = [0]
        with mock.patch.object(self.buildctl, "call", side_effect=ConnectionRefusedError(111, "Connection refused")), \
                mock.patch.object(self.buildctl.time, "monotonic", lambda: now[0]), \
                mock.patch.object(self.buildctl.time, "sleep", lambda seconds: now.__setitem__(0, now[0] + seconds)), \
                contextlib.redirect_stderr(io.StringIO()), self.assertRaises(ConnectionRefusedError):
            self.buildctl.docs_daily()
        self.assertEqual(now[0], 300)

    def test_docs_daily_does_not_retry_a_broker_refusal(self):
        with mock.patch.object(self.buildctl, "call", side_effect=RuntimeError("requires the local operator")) as call, \
                self.assertRaises(RuntimeError):
            self.buildctl.docs_daily()
        call.assert_called_once()


if __name__ == "__main__":
    unittest.main()
