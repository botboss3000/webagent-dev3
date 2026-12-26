"""Release priority (build-service/README.md "Release priority"): the live read of scheduler.release_priority is
parsed again only when the installed settings file changes, and a bad file keeps the start values."""
import os
import tempfile
import unittest
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host


class LiveReadTests(unittest.TestCase):
    def test_parsed_once_per_file_change_and_falls_back(self):
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "build-service.json")
            with open(path, "w") as out:
                out.write("{}")
            calls = []
            on = {"scheduler": {"release_priority": {"weight": 6, "other_release_weight": 3, "check_shares": 64,
                                                     "check_floor_millis": 200, "preempt_checks": True, "compiler_margin_percent": 20}}}
            broker = host.Broker.__new__(host.Broker)
            with patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": path}), \
                    patch.object(host._config_module, "load", lambda p=None: calls.append(p) or on):
                self.assertEqual(6, host.Broker._release_priority(broker)["weight"])
                self.assertEqual(6, host.Broker._release_priority(broker)["weight"])
                self.assertEqual(1, len(calls))
                with open(path, "w") as out:
                    out.write("{ }")   # size changes: read again
                host.Broker._release_priority(broker)
                self.assertEqual(2, len(calls))
            with patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": path}), \
                    patch.object(host._config_module, "load", side_effect=ValueError("Configuration raced an edit")):
                os.utime(path, ns=(1, 1))
                fallback = host.Broker._release_priority(host.Broker.__new__(host.Broker))
                self.assertEqual(host._config_module.release_priority(host.CONFIG.get("scheduler", {})), fallback)


if __name__ == "__main__":
    unittest.main()
