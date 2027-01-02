"""The broker notices a worker or browser container that stays down (README, job 84eb434a)."""
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
OK = {"Status": "running", "Health": {"Status": "healthy"}}


class LookTests(unittest.TestCase):
    def look(self, external=True, **states):
        boxes = {host.WORKER: states.get("worker", OK), host.BROWSER: states.get("browser", OK)}
        runner = SimpleNamespace(
            inspect=lambda name: {"Config": {"Env": ["V3_EXTERNAL_WORKER=1"] if external else []}},
            inspect_recovery=lambda name: {"State": boxes[name]} if boxes[name] else None)
        return host.Runner.followers_down(runner)

    def test_it_names_each_container_that_should_run_and_does_not(self):
        self.assertEqual(self.look(), {})
        self.assertEqual(self.look(worker={"Status": "exited", "Health": {"Status": "unhealthy"}}), {host.WORKER: "exited"})
        self.assertEqual(self.look(worker=None), {host.WORKER: "missing"})
        sick = {"Status": "running", "Health": {"Status": "unhealthy"}}
        self.assertEqual(self.look(browser=sick), {host.BROWSER: "running but not healthy"})

    def test_a_worker_switched_off_or_a_browser_never_made_is_no_fault(self):
        self.assertEqual(self.look(external=False, worker={"Status": "exited"}), {})
        self.assertEqual(self.look(browser=None), {})
        self.assertEqual(self.look(browser={"Status": "running"}), {})


class LastingTests(unittest.TestCase):
    def setUp(self):
        self.down, self.looks = {}, 0
        def look():
            self.looks += 1
            if isinstance(self.down, Exception):
                raise self.down
            return dict(self.down)
        self.broker = SimpleNamespace(runner=SimpleNamespace(followers_down=look), jobs={}, lock=threading.RLock())
        self.broker._swapping_containers = lambda: host.Broker._swapping_containers(self.broker)

    def at(self, now):
        shown = host.Broker._container_incidents(self.broker, now)
        for thread in threading.enumerate():
            if thread.name == "followers-down":
                thread.join()
        return shown

    def test_it_is_shown_after_two_minutes_and_ends_by_itself(self):
        self.down = {host.WORKER: "exited"}
        self.assertEqual([self.at(1000), self.at(1060)], [{}, {}])
        (incident,) = self.at(1120).values()
        self.assertEqual((incident["rule"], incident["since"], incident["waiting_on_user"]), ("container_down", 1000, True))
        self.assertIn(host.WORKER + " is exited", incident["summary"])
        self.assertIn(incident["rule"], host.scheduler_module.ownership.RULE_TITLES)
        self.assertNotIn(incident["rule"], host.scheduler_module.ownership.STEWARD_RUN_AFTER)
        self.down = {}
        self.at(1180)
        self.assertEqual(self.at(1181), {})

    def test_it_does_not_look_while_a_release_swaps_containers(self):
        job = self.broker.jobs["j"] = {"status": "running", "effects_started": True, "phase": "stopping_api"}
        self.at(1000)
        self.assertEqual(self.looks, 0)
        # Live already and waiting for its last tests, or not at the swap yet: looked at as always.
        for now, change in ((1060, {"phase": "confirming_tests"}), (1120, {"phase": "building_api", "effects_started": False})):
            job.update(change)
            self.at(now)
        self.assertEqual(self.looks, 2)

    def test_it_looks_once_a_minute_and_survives_an_error(self):
        self.down = {host.BROWSER: "exited"}
        self.at(1000); self.at(1010)
        self.assertEqual(self.looks, 1)
        self.down = OSError("docker")
        with patch.object(host, "broker_log") as log:
            self.assertEqual(len(self.at(1120)), 1)
        log.assert_called_once()


if __name__ == "__main__":
    unittest.main()
