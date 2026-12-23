"""#404: an administrator's Take over is not made stale by the owner's heartbeats; a real change since the preview (claims,
owner, state) still refuses it, in plain words. The calls are the Builds page's own: preview, create, takeover."""
import time
import unittest
import uuid
import test_admin_build as fixtures
import test_scheduler_broker as base
host = fixtures.host


class TakeoverFenceTests(unittest.TestCase):
    tearDown = base.SchedulerBrokerTests.tearDown
    call = base.SchedulerBrokerTests.call
    begin = base.SchedulerBrokerTests.begin
    action = base.SchedulerBrokerTests.action

    def setUp(self):
        base.SchedulerBrokerTests.setUp(self)
        self.page_admin = {"user_id": "admin", "session_id": host.ADMIN_WORKSPACE, "administrator": True,
                      "lease_until": time.time() + 120, "access_fingerprint": "e" * 64}

    def page(self, args):
        return self.broker.handle({"name": "v3_build_scheduler", "arguments": args, "trusted": self.page_admin,
                                   "workspace": host.ADMIN_WORKSPACE})

    def owned_task(self, label):
        item = self.begin(label)
        self.action(label, "reserve", paths=["README.md"])
        return item

    def take_over(self, item, preview, between=lambda: None):
        target = "followup-" + str(uuid.uuid4())
        self.page({"action": "create", "task_id": target, "summary": "Administrator followup for " + item["task_id"]})
        between()
        task = preview["task"]
        return self.page({"action": "takeover", "task_id": item["task_id"], "task_key": item["key"],
                          "expected_revision": task["revision"], "expected_epoch": task["epoch"],
                          "target_task_id": target, "reason": "Taken over from the Builds page",
                          "request_id": str(uuid.uuid4())})

    def preview(self, item):
        return self.page({"action": "takeover_preview", "task_id": item["task_id"], "task_key": item["key"]})

    def test_heartbeats_between_preview_and_takeover_do_not_make_it_stale(self):
        item = self.owned_task("live-owner-task")
        preview = self.preview(item)
        def beats():
            for n in range(3):
                self.call("build_work", {"action": "heartbeat", "task_id": "live-owner-task", "request_id": "beat-%d" % n})
        self.take_over(item, preview, beats)
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["state"], "abandoned")  # moved to the follow-up

    def test_a_claim_change_after_the_preview_refuses_in_plain_words(self):
        item = self.owned_task("changing-task")
        preview = self.preview(item)
        with self.assertRaisesRegex(ValueError, "This task changed after you opened it"):
            self.take_over(item, preview, lambda: self.action("changing-task", "reserve", paths=["README.md", "Cargo.toml"]))
        self.assertNotEqual(self.broker.scheduler.store.get(item["key"])["state"], "abandoned")


if __name__ == "__main__":
    unittest.main()
