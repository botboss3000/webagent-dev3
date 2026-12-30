"""#563 (12-24): an auditor's task_view compared a task's files under the broker lock, 22.4 s for one file's diff."""
import threading
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
import test_scheduler_broker

host = fixtures.host


class AuditViewAheadTests(unittest.TestCase):
    begin, call = test_scheduler_broker.SchedulerBrokerTests.begin, test_scheduler_broker.SchedulerBrokerTests.call

    tearDown = test_scheduler_broker.SchedulerBrokerTests.tearDown

    def setUp(self):
        test_scheduler_broker.SchedulerBrokerTests.setUp(self)
        settle = patch.object(host, "TREE_SETTLE_SECONDS", -1);settle.start();self.addCleanup(settle.stop)
        self.runner.blob = fixtures.context(extra={"v3/README.md":"one\n", "v3/docs/a.md":"a\n"})
        item = self.begin("audited-task")
        self.item = self.broker.work[item["key"]] if item.get("key") in self.broker.work else next(iter(self.broker.work.values()))
        self.item["audit_id"] = "audit-1"
        self.tree = Path(self.item["workspace_path"]).parent
        (self.tree / "v3/README.md").write_text("one\ntwo\nthree\n")
        self.launch = {"id":"launch-1", "audit_id":"audit-1"}
        audit = types.SimpleNamespace(launch_for_session=lambda s: self.launch if s == "auditor" else None, asked=lambda audit_id: None,
                                      snapshot=lambda _id: {"evidence":[]})
        report = types.SimpleNamespace(launch_for_session=lambda s: None)
        for name, store in (("audit", audit), ("report_audit", report)):
            each = patch.object(host.Broker, name, store);each.start();self.addCleanup(each.stop)
        self.compared = []
        real = host.Broker._audit_compare
        def compare(*blobs):
            self.compared.append(self.broker.lock.held_here())
            return real(*blobs)
        each = patch.object(host.Broker, "_audit_compare", staticmethod(compare));each.start();self.addCleanup(each.stop)

    def view(self, session="auditor", **args):
        return self.call("v3_build_audit", {"action":"task_view", "session_id":session, **args})

    def test_a_view_is_worked_out_without_the_lock_and_once_for_all_its_pages(self):
        self.assertEqual([{"path":"README.md", "added":2, "removed":0}], self.view()["files"])
        first = self.view(path="README.md")
        self.assertIn("+two", first["diff"])
        self.assertEqual("+three", self.view(path="README.md", offset=len(first["diff"].splitlines()) - 1)["diff"])
        self.assertEqual([False, False], self.compared)  # the list and the diff; the second page from the kept result

    def test_other_requests_get_the_lock_while_a_view_is_worked_out(self):
        got = []
        real = host.Broker._audit_compare
        def compare(*blobs):
            other = threading.Thread(target=lambda: got.append(self.broker.lock.acquire(timeout=5)) or self.broker.lock.release())
            other.start();other.join(10)
            return real(*blobs)
        with patch.object(host.Broker, "_audit_compare", staticmethod(compare)):
            self.view()
        self.assertEqual([True], got)

    def test_an_edit_shows_in_the_next_view(self):
        self.view(path="README.md")
        (self.tree / "v3/README.md").write_text("one\nfour\n")
        self.assertIn("+four", self.view(path="README.md")["diff"])
        self.assertEqual([False, False], self.compared)

    def test_a_result_for_another_launch_or_other_inputs_is_not_used(self):
        for change in (lambda: self.launch.update(id="launch-2"), lambda: (self.tree / "v3/new.md").write_text("late\n")):
            self.compared.clear();self.broker.__dict__.pop("_audit_views", None)
            real = host.Broker._handle
            def handle(broker, request):
                change()
                return real(broker, request)
            with patch.object(host.Broker, "_handle", handle):
                self.assertTrue(self.view()["files"])
            self.assertEqual([False, True], self.compared)

    def test_a_write_during_the_read_is_read_again_before_the_lock(self):
        real, reads = host.release.snapshot, []
        def snapshot(*args):
            reads.append(1)
            blob = real(*args)
            if len(reads) == 1:
                (self.tree / "v3/README.md").write_text("one\nfive\n")
            return blob
        with patch.object(host.release, "snapshot", snapshot):
            self.assertIn("+five", self.view(path="README.md")["diff"])
        self.assertEqual((2, [False]), (len(reads), self.compared))

    def test_a_request_that_will_be_refused_reads_nothing(self):
        for args in ({"path":"x" * 401}, {"offset":3}, {"path":"README.md", "offset":-1}, {"other":1}):
            with self.assertRaises(ValueError):
                self.view(**args)
        self.assertEqual([], self.compared)

    def test_a_draft_that_cannot_be_read_is_said_and_not_kept(self):
        baseline = self.tree / "baseline.tar"
        body = baseline.read_bytes();baseline.write_bytes(b"damaged")
        for args in ({}, {"path":"README.md"}):
            answer = self.view(**args)
            self.assertIn("could not be read", answer["unreadable"])
            self.assertFalse({"files", "diff"} & set(answer))
        baseline.write_bytes(body)
        self.assertIn("+two", self.view(path="README.md")["diff"])

    def test_a_chat_that_is_no_auditor_is_refused_and_nothing_is_read(self):
        with self.assertRaisesRegex(PermissionError, "only for a launched auditor session"):
            self.view("builder")
        self.assertEqual([], self.compared)

    def test_kept_results_are_bounded_and_nothing_stays_on_the_thread(self):
        with patch.object(host, "AUDIT_VIEWS_KEPT", 2):
            for number in range(4):
                (self.tree / "v3/README.md").write_text("one\n" + "x\n" * (number + 1));self.view()
        self.assertEqual(2, len(self.broker._audit_views))
        self.assertIsNone(host._AUDIT_VIEW.value)


if __name__ == "__main__":
    unittest.main()
