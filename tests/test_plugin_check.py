"""#417 (12-23): check=plugin compiles and tests an ability with its own Cargo workspace (abilities/Core/automation) on
the task draft with the release's own plugin_test/plugin_compile phases, without publishing; a crate check that meets
such a package names check=plugin instead of failing on an unknown package."""
import importlib.util
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
spec = importlib.util.spec_from_file_location("plugin_check_executor", Path(host.__file__).with_name("executor.py"))
executor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(executor)


class CratePackageTests(unittest.TestCase):
    def test_an_ability_workspace_names_check_plugin(self):
        with tempfile.TemporaryDirectory() as root:
            app = Path(root)
            (app / "Cargo.toml").write_text('[workspace]\nmembers = []\n')
            ability = app / "abilities/Core/automation"
            (ability / "service").mkdir(parents=True)
            (ability / "Cargo.toml").write_text('[package]\nname = "automation"\n')
            (ability / "plugin.json").write_text("{}")
            with self.assertRaisesRegex(ValueError, "abilities/Core/automation is an ability with its own Cargo workspace "
                                        r"\(package automation\): use check=plugin"):
                executor.crate_packages(app, ["abilities/Core/automation/service/main.rs"])
            # Its tools/ and tests/ files are compiled into the engine: the plugin build would not touch them.
            (ability / "tools").mkdir()
            with self.assertRaisesRegex(ValueError, "abilities/Core/automation/tools is compiled into the engine"):
                executor.crate_packages(app, ["abilities/Core/automation/tools/run.rs"])
            # An ordinary crate is unchanged.
            (app / "crates/x/src").mkdir(parents=True)
            (app / "crates/x/Cargo.toml").write_text('[package]\nname = "x"\n')
            self.assertEqual(executor.crate_packages(app, ["crates/x/src/lib.rs"]), ["x"])


class PluginCheckTests(unittest.TestCase):
    def broker(self, state, outputs):
        calls = []

        def build(job_id, source_root=None):
            calls.append((job_id, source_root, sorted(p.name for p in Path(source_root).iterdir()), self.job.get("release_root")))
            return outputs
        return types.SimpleNamespace(state=Path(state), runner=types.SimpleNamespace(build_ability_artifacts=build)), calls

    def run_check(self, outputs):
        with tempfile.TemporaryDirectory() as state:
            broker, calls = self.broker(state, outputs)
            job = self.job = {"job_id": "0845a771-30b4-4e94-9149-ec723040144f"}

            def extract(folder, blob, validate):
                folder.mkdir(parents=True)
                (folder / "v3").mkdir()
            with patch.object(host.release, "snapshot", return_value=b"draft"), patch.object(host.release, "extract", extract):
                try:
                    return host.Broker._plugin_check(broker, job, Path(state) / "tree"), job, calls, Path(state)
                finally:
                    folder = Path(state) / "checks" / job["job_id"]
                    self.left = list(folder.iterdir()) if folder.exists() else []

    def test_the_release_builder_runs_on_a_copy_of_the_draft_and_the_copy_goes(self):
        rows = [{"package": "automation", "reused": False}, {"package": "web_search", "reused": True}]
        log, job, calls, _ = self.run_check(rows)
        self.assertEqual(calls[0][0], job["job_id"])
        self.assertEqual(calls[0][2], ["v3"])
        self.assertEqual(calls[0][3], str(calls[0][1]))  # the guard's release_root during the build
        self.assertEqual(log, "Ability automation: tests passed and release build compiled\n"
                              "Ability web_search: reused its verified build (unchanged inputs)\n")
        self.assertEqual(self.left, [])  # the draft copy is removed
        self.assertNotIn("release_root", job)

    def test_no_ability_to_build_is_a_named_failure(self):
        with self.assertRaisesRegex(ValueError, "No ability in the draft has its own Cargo workspace"):
            self.run_check([])


if __name__ == "__main__":
    unittest.main()
