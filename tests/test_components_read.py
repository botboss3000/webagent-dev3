"""Write ownership follows edited paths only, so no ownership request reads the installed compiler list (12-23: the read
was a docker exec on the application container inside the broker lock, never used, and refused the request whenever the
manifest could not be read)."""
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures  # noqa: F401 - loads the broker modules the fixture below uses


class ComponentsReadTests(unittest.TestCase):
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp = _base.setUp
    tearDown = _base.tearDown
    call = _base.call
    begin = _base.begin
    action = _base.action

    def test_reserve_and_check_go_through_while_the_installed_manifest_cannot_be_read(self):
        item = self.begin("manifest-unreadable")
        unreadable = ValueError("Installed compiler dependency manifest unavailable")
        with patch.object(self.runner, "core_compile_inputs", side_effect=unreadable, create=True) as read, \
                patch.object(self.broker, "_start_next"):
            reserved, _ = self.action("manifest-unreadable", "reserve", paths=["README.md"])
            self.assertTrue(reserved["acquired"])
            tree = Path(item["workspace_path"]).parent
            queued = self.call("build_work", {
                "action": "check", "task_id": item["task_id"], "check": "check", "timeout_seconds": 30,
                "expected_inputs_sha256": self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),
                "request_id": "manifest-unreadable-check"})
        self.assertEqual("queued", queued["status"])
        read.assert_not_called()


if __name__ == "__main__":
    unittest.main()
