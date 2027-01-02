"""The broker's side of issue work attempts (docs/issue-reporting.md "Work attempts"): which issues a task names,
the begin/released/ended events it owes the app, and the issue_attempts exchange."""
import unittest
from types import SimpleNamespace

import test_admin_build as fixtures
import test_build_overlaps as overlaps

host = fixtures.host
NOW = host.ISSUE_EVENTS_SINCE + 100


def task(task_id="t1", summary="Fix issue #12", **extra):
    return {"task_id": task_id, "summary": summary, "status": "open", "created_at": NOW, "applies": {},
            "provenance": {"session_name": "Builds page fixes"}, **extra}


class TaskIssuesTests(unittest.TestCase):
    def test_summary_purpose_and_explicit_list(self):
        self.assertEqual(host.task_issues(task(summary="Fix issues #12, #13 and #14")), [12, 13, 14])
        self.assertEqual(host.task_issues(task(summary="x", purpose="see issues=7,8")), [7, 8])
        self.assertEqual(host.task_issues(task(summary="x", issues=[5])), [5])
        # A bare number or an issue without # names nothing.
        self.assertEqual(host.task_issues(task(summary="Raise the limit to 30; the issue 4 of them had")), [])


class IssueEventsTests(unittest.TestCase):
    def test_operator_task_claims_then_finishes_with_its_commit(self):
        item = task()
        events = host.issue_events(item, None)
        self.assertEqual([e["event"] for e in events], ["begin"])
        self.assertEqual(events[0]["worker"], "Builds page fixes")
        item["issue_events"] = ["begin"]
        item.update(status="closed", release_commit="abc1234")
        self.assertEqual(host.issue_events(item, None), [
            {"id": "t1:released", "task": "t1", "event": "released", "commit": "abc1234"}])

    def test_a_task_released_between_polls_sends_both(self):
        item = task(status="closed", release_commit="abc1234")
        self.assertEqual([e["event"] for e in host.issue_events(item, None)], ["begin", "released"])
        item = task()
        item.update(status="abandoned", applies={"r1": {}})
        self.assertEqual(host.issue_events(item, None), [])  # abandoned before the app heard of it

    def test_abandoned_in_app_task_ends_with_its_effects(self):
        item = task(issues=[3], issue_events=["begin"], status="abandoned")
        self.assertEqual(host.issue_events(item, None)[0]["had_effect"], False)
        item["applies"] = {"r1": {}}
        self.assertEqual(host.issue_events(item, None)[0]["had_effect"], True)

    def test_a_reopened_task_claims_again_and_still_ends(self):
        item = task(issue_events=["begin"])
        host.scheduler_module.claim_issues_again(item)
        self.assertEqual([e["event"] for e in host.issue_events(item, None)], ["begin"])
        # Abandoned before the second begin was applied: the first one's attempts still end.
        self.assertEqual([e["event"] for e in host.issue_events({**item, "status": "abandoned"}, None)], ["ended"])
        item["issue_events"].append("begin")
        host.scheduler_module.claim_issues_again(item)
        self.assertEqual(item["issue_events"], ["begun"])
        # A task whose first begin was never applied has nothing to repeat.
        fresh = task()
        host.scheduler_module.claim_issues_again(fresh)
        self.assertNotIn("issue_events", fresh)

    def test_old_tasks_send_nothing(self):
        self.assertEqual(host.issue_events(task(created_at=1), None), [])
        self.assertEqual(host.issues_brief(task(created_at=1))["issues"]["claiming"], [])
        self.assertEqual(host.issues_brief(task())["issues"]["claiming"], [12])


class PurposeTests(unittest.TestCase):
    def test_numbers_in_the_purpose_outlive_it(self):
        item = task(summary="x", purpose="Fix issue #12")
        host.drop_purpose(item)
        self.assertNotIn("purpose", item)
        self.assertEqual(host.task_issues(item), [12])


class BeginTests(unittest.TestCase):
    """begin with issues through the broker's own handler: the operator route and the in-app route."""
    setUp = fixtures.BuildTests.setUp
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call
    item = overlaps.HandlerTests.item

    def test_operator_begin_takes_issues_and_a_later_number_claims_again(self):
        reply = self.call("v3_build_work", {"action": "begin", "task_id": "task-operator", "summary": "S",
                                            "mode": "isolated", "issues": [12]})
        self.assertEqual(reply["issues"]["claiming"], [12])
        item = self.item("task-operator")
        self.assertEqual(item["issues"], [12])
        item["issue_events"] = ["begin"]
        self.call("v3_build_work", {"action": "begin", "task_id": "task-operator", "summary": "S", "mode": "isolated",
                                    "issues": [13]})
        self.assertEqual(item["issues"], [12, 13])
        self.assertNotIn("begin", item["issue_events"])
        self.assertIn("task-operator:begin", [e["id"] for e in host.issue_events(item, None)])
        with self.assertRaisesRegex(ValueError, "begin issues takes"):
            self.call("v3_build_work", {"action": "begin", "task_id": "task-wrongargs", "summary": "S", "mode": "isolated",
                                        "issues": ["12"]})

    def test_in_app_begin_takes_issues(self):
        self.call("build_work", {"action": "begin", "task_id": "task-app", "summary": "S", "issues": [7]})
        self.assertEqual(self.item("task-app")["issues"], [7])


class ExchangeTests(unittest.TestCase):
    def broker(self, *items):
        posted = []
        saved = []
        rows = {}
        fake = SimpleNamespace(work={i["task_id"]: i for i in items}, jobs={}, rows=rows,
                               scheduler=SimpleNamespace(board=SimpleNamespace(call=posted.append),
                                                         store=SimpleNamespace(get=rows.get)),
                               _suspended=lambda item: bool(item.get("suspended")),
                               _save_work=lambda: saved.append(1))
        return fake, posted, saved

    def test_open_tasks_renew_and_acks_stop_events(self):
        fake, posted, saved = self.broker(task(), task("t2", summary="no issues", status="closed", applies={"a": {}}))
        answer = host.Broker._issue_attempts(fake, {"action": "issue_attempts", "tasks": ["t1", "t2", "gone"]})
        self.assertEqual(answer["tasks"], {"t1": {"open": True, "had_effect": False},
                                           "t2": {"open": False, "had_effect": True}})
        self.assertEqual([e["id"] for e in answer["events"]], ["t1:begin"])
        answer = host.Broker._issue_attempts(fake, {"action": "issue_attempts", "acked": ["t1:begin"],
                                                   "notes": [{"task": "t1", "text": "Issue #12: taken over", "attempt": 4},
                                                             {"task": "gone", "text": "x", "attempt": 5}]})
        self.assertEqual(answer["events"], [])
        self.assertEqual(answer["noted"], [4, 5])
        self.assertEqual(fake.work["t1"]["issue_events"], ["begin"])
        self.assertEqual(saved, [1, 1])  # what the begin named, then its ack
        self.assertEqual(posted[0]["to_task"], "t1")

    def test_a_number_added_before_the_ack_is_still_sent(self):
        for abandoned in (False, True):
            item = task(summary="x", issues=[12])
            fake, _, _ = self.broker(item)
            ask = lambda **extra: host.Broker._issue_attempts(fake, {"action": "issue_attempts", **extra})["events"]
            self.assertEqual(ask()[0]["issues"], [12])
            item["issues"] = [12, 13]
            if abandoned:
                item["status"] = "abandoned"
                self.assertEqual([e["event"] for e in ask(acked=["t1:begin"])], ["ended"])
                continue
            self.assertEqual(ask(acked=["t1:begin"])[0]["issues"], [12, 13])
            self.assertEqual(ask(acked=["t1:begin"]), [])

    def test_orphaned_or_suspended_tasks_are_not_alive(self):
        fake, _, _ = self.broker(task(key="k1"), task("t2", key="k2", suspended=True))
        fake.rows["k1"] = {"state": "orphaned"}
        answer = host.Broker._issue_attempts(fake, {"action": "issue_attempts", "tasks": ["t1", "t2"]})
        self.assertFalse(answer["tasks"]["t1"]["open"])
        self.assertFalse(answer["tasks"]["t2"]["open"])

    def test_bad_arguments_are_refused(self):
        fake, _, _ = self.broker()
        for bad in ({"action": "issue_attempts", "extra": 1}, {"action": "issue_attempts", "tasks": "t1"}):
            with self.assertRaises(ValueError):
                host.Broker._issue_attempts(fake, bad)


if __name__ == "__main__":
    unittest.main()
