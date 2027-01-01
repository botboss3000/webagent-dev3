"""#994 (2027-01-01): a release started the app's containers during a Wi-Fi drop. Docker gave them the home router as name
server, which the app's firewall blocks: no website, model or push message was reachable while the release read healthy."""
import importlib.util
import threading
import unittest
from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import test_admin_build as fixtures

host = fixtures.host
config = host._config_module
SERVERS = ["1.1.1.1", "9.9.9.9"]


class SettingTests(unittest.TestCase):
    def test_the_default_is_two_public_servers(self):
        self.assertEqual(config.app_name_servers({}), SERVERS)

    def test_a_server_the_firewall_blocks_or_a_single_one_is_refused(self):
        for value in (["1.1.1.1"], ["1.1.1.1", "1.1.1.1"], ["1.1.1.1", "10.0.0.1"], ["1.1.1.1", "100.100.100.100"],
                      ["1.1.1.1", "dns.example"], ["1.1.1.1", 9], "1.1.1.1", None, ["1.1.1.1", "9.9.9.9", "8.8.8.8", "8.8.4.4"]):
            with self.subTest(value), self.assertRaisesRegex(ValueError, "app_name_servers"):
                config.app_name_servers({"app_name_servers": value})


class ContainerTests(unittest.TestCase):
    def test_every_app_container_of_a_release_gets_them(self):
        runner = host.Runner()
        runner.command = Mock(return_value='[{"Config": {"Env": [], "Labels": {}}}]')
        previous = {"Image": "sha256:" + "1" * 64, "Config": {"Env": [], "Labels": {}},
                    "HostConfig": {"Dns": ["10.0.0.1"], "Mounts": []}}
        body = runner.container_config(host.BROWSER, "sha256:" + "2" * 64, previous)
        self.assertEqual(body["HostConfig"]["Dns"], SERVERS)
        runner.worker_external_ready = lambda: False
        runner.published_runtime_source = lambda root: root
        runner.job_context.job = {"job_id": "0" * 36}
        with patch.object(host.release, "release_mounts", lambda host_config, *args: dict(host_config)), \
                patch.object(host, "runtime_layout", lambda body, host_config, *args: (body, host_config)), \
                patch.object(host, "loop_plugin_mounts", lambda host_config: dict(host_config)), \
                patch.object(host, "validate_container_mounts", lambda host_config: None):
            for name in host.TARGETS:
                self.assertEqual(runner.container_config(name, "sha256:" + "2" * 64, previous, "/frozen")["HostConfig"]["Dns"], SERVERS)
        api = {"Mounts": [{"Destination": "/workspaces", "Source": "/w"}], "Config": {"Env": []}}
        self.assertEqual(host.worker_container_body(api, "sha256:x")["HostConfig"]["Dns"], SERVERS)

    def test_the_first_start_gives_them_to_docker_run(self):
        spec = importlib.util.spec_from_file_location("deploy_994", Path(host.__file__).with_name("deploy.py"))
        deploy = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(deploy)
        self.assertEqual(deploy.name_servers({}), ["--dns", "1.1.1.1", "--dns", "9.9.9.9"])


class LookUpTests(unittest.TestCase):
    def runner(self, blind):
        """blind: the containers (None: the server itself) that find no name; "gone" containers can't be asked."""
        def command(argv, timeout):
            name = argv[2] if argv[0] == "docker" else None
            if blind.get(name) == "gone":
                raise RuntimeError("no such container")
            if blind.get(name) == "slow":
                raise TimeoutError()
            return "none\n" if blind.get(name) else "93.184.216.34 STREAM example.com\n"
        def background(work, name):
            value = work()
            return SimpleNamespace(result=lambda: value)
        return SimpleNamespace(command=command, executor=SimpleNamespace(background=background))

    def look(self, blind):
        with patch.object(host.time, "sleep"):
            return host.Runner.outside_names(self.runner(blind))

    def test_it_names_what_is_cut_off_and_whether_the_server_is_too(self):
        self.assertEqual(self.look({}), {"failed": []})
        self.assertEqual(self.look({host.WORKER: "gone"}), {"failed": []})
        found = self.look({host.TARGETS[0]: True, host.TARGETS[1]: "slow"})
        self.assertEqual(found, {"failed": ["the app", "its agents"], "host": True})
        self.assertIn("firewall", host.outside_names_text(found))
        found = self.look({host.TARGETS[0]: True, None: True})
        self.assertFalse(found["host"])
        self.assertIn("its own internet connection is most likely down", host.outside_names_text(found))

    def test_a_release_says_so_and_still_completes(self):
        for answer, status in (({"failed": ["the app"], "host": False}, "failed"), ({"failed": []}, "ok"), (OSError("docker"), "unknown")):
            job = {"job_id": "j"}
            look = Mock(side_effect=answer) if isinstance(answer, Exception) else Mock(return_value=answer)
            broker = SimpleNamespace(runner=SimpleNamespace(outside_names=look), _save=Mock())
            with patch.object(host, "host_phase", lambda *args: nullcontext()):
                host.Broker._check_outside_names(broker, job)
            self.assertEqual(job["outside_names"]["status"], status)
            self.assertEqual("WARNING" in host.outside_names_note(job), status == "failed")


class LastingTests(unittest.TestCase):
    def test_only_a_lasting_failure_is_shown_and_it_ends_by_itself(self):
        answers = []
        broker = SimpleNamespace(runner=SimpleNamespace(outside_names=lambda: answers[-1]))
        def at(now):
            shown = host.Broker._offline_incidents(broker, now)
            for thread in threading.enumerate():
                if thread.name == "outside-names":
                    thread.join()
            return shown
        answers.append({"failed": ["the app"], "host": True})
        self.assertEqual([at(1000), at(1300), at(1600)], [{}, {}, {}])
        (incident,) = at(1900).values()
        self.assertEqual((incident["rule"], incident["since"], incident["waiting_on_user"]), ("app_offline", 1000, True))
        self.assertIn(incident["rule"], host.scheduler_module.ownership.RULE_TITLES)
        answers.append({"failed": []})
        at(2200)
        self.assertEqual(at(2201), {})


if __name__ == "__main__":
    unittest.main()
