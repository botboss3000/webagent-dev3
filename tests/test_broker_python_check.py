"""check=python_test runs named broker tests in a locked container and fails only on failures it introduced."""
from pathlib import Path
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import test_admin_build as fixtures

host = fixtures.host
PASSED = "test_a (test_x.A.test_a) ... ok\n\nRan 1 test in 0.01s\n\nOK\n"


def failed(*names):
    error = RuntimeError("fixed command failed")
    error.log = "".join("FAIL: %s (test_x.A.%s)\n" % (n, n) for n in names) + "Ran 2 tests in 0.01s\n\nFAILED\n"
    return error


class PythonCheckTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.root = Path(self.temp.name) / "task"
        (self.root / "v3/tests").mkdir(parents=True)
        (self.root / "v3/tests/test_x.py").write_text("")
        self.job = {"job_id": str(uuid.uuid4())}
        self.argv = []

    def tearDown(self):
        self.broker.shutdown(); self.temp.cleanup()

    def check(self, outputs, published=("v3/tests/test_x.py",)):
        def command(argv, timeout=0):
            self.argv.append(argv); value = outputs.pop(0)
            if isinstance(value, Exception): raise value
            return value
        # The task tree holds test_x (python_test_check checks named files in its snapshot); live holds `published`.
        with patch.object(self.broker.runner, "command", command, create=True), \
                patch.object(host.release, "snapshot", return_value=b"tree"), \
                patch.object(host.release, "extract", lambda root, blob, validate: root.mkdir(parents=True)), \
                patch.object(host.release, "entries", lambda blob, validate: {p: (0o644, b"") for p in
                             (("v3/tests/test_x.py",) if blob == b"tree" else published)}), \
                patch.object(self.broker, "_current_release_blob", return_value=b"live"), \
                patch.dict(host.CONFIG["scheduler"], {"ui_test_image": "sha256:" + "e" * 64}), \
                patch.object(host, "STATE", Path(self.temp.name)):
            return self.broker.python_test_check(self.job, self.root, ["test_x"], 60)

    def test_a_passing_run_is_locked_down_and_recorded(self):
        self.assertIn("ran 1; 0 new failure", self.check([PASSED]))
        argv = self.argv[0]
        for flag in ("--network", "none", "--read-only", "--cap-drop", "ALL", "--entrypoint", "python3"):
            self.assertIn(flag, argv)
        self.assertEqual(argv[-4:], ["-c", host.PYTHON_TEST_WATCHDOG, str(host.PYTHON_TEST_LIMIT), "test_x"])
        self.assertEqual(self.job["python_test_result"]["status"], "passed")

    def test_only_failures_the_published_source_lacks_fail_the_check(self):
        summary = self.check([failed("test_a"), failed("test_a")])
        self.assertIn("not caused by this task): test_x.A.test_a", summary)
        with self.assertRaises(RuntimeError) as raised:
            self.check([failed("test_a", "test_b"), failed("test_a")])
        self.assertEqual(raised.exception.failed_tests, ["test_x.A.test_b"])
        self.assertEqual(self.job["python_test_result"]["failing_on_published_too"], ["test_x.A.test_a"])

    def test_a_test_the_watchdog_stopped_is_a_new_failure(self):
        hung = RuntimeError("fixed command failed")
        hung.log = "WATCHDOG-START test_x.A.test_a\ntest_a (test_x.A.test_a) ... Timeout (0:01:00)!\n"
        with self.assertRaises(RuntimeError) as raised:
            self.check([hung, PASSED])
        self.assertEqual(raised.exception.failed_tests, ["test_x.A.test_a"])

    def test_a_new_test_file_has_no_published_baseline(self):
        with self.assertRaises(RuntimeError):
            self.check([failed("test_a")], published=())
        self.assertEqual(len(self.argv), 1)

    def test_requests_name_existing_test_files_only(self):
        for bad in (["../x.py"], ["tests/x.py"], [], ["tests/test_x.py"] * 17):
            with self.assertRaises(ValueError):
                host.python_test_target(bad[0]) if len(bad) == 1 else self.broker.cargo_request(
                    {"task_id": "task-12345", "task": "python_test", "expected_inputs_sha256": "1" * 64, "python_tests": bad},
                    {"user_id": "u", "lease_until": time.time() + 60, "access_fingerprint": "f" * 64}, "w")
        with self.assertRaisesRegex(ValueError, "do not exist"):
            with patch.object(host.release, "snapshot", return_value=b"tree"), \
                    patch.object(host.release, "entries", return_value={"v3/tests/test_x.py": (0o644, b"")}), \
                    patch.dict(host.CONFIG["scheduler"], {"ui_test_image": "sha256:" + "e" * 64}):
                self.broker.python_test_check(self.job, self.root, ["test_missing"], 60)



class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner()); self.addCleanup(self.broker.shutdown)
        self.root = Path(self.temp.name) / "task"; (self.root / "v3/tests").mkdir(parents=True)

    def test_the_gate_runs_every_test_file_that_reaches_a_changed_broker_module(self):
        with tempfile.TemporaryDirectory() as temp:
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\n")
            (tests / "test_uses.py").write_text("import test_fix as fixtures\n")
            (tests / "test_other.py").write_text("import json\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/host.py", "v3/tests/test_other.py"]),
                             ["test_fix", "test_other", "test_uses"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/docs/x.md"]), [])

    def test_a_test_that_scans_every_module_runs_for_any_broker_change(self):
        # 12-23 check 0c2a19e4: test_boot_supervisor globs build-service/*.py for docker calls, names no module, and
        # was left out of a lifecycle.py gate that it fails.
        with tempfile.TemporaryDirectory() as temp:
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_scan.py").write_text('for f in (ROOT/"build-service").glob("*.py"):\n    f.read_text()\n')
            (tests / "test_fix.py").write_text("host = load('host.py')\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/lifecycle.py"]), ["test_scan"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/host.py"]), ["test_fix", "test_scan"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/docs/x.md"]), [])
            (tests / "test_list.py").write_text('for f in sorted((ROOT / "build-service").iterdir()):\n    f.read_text()\n')
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/lifecycle.py"]), ["test_list", "test_scan"])
            for scan in ('os.listdir(ROOT / "build-service")', 'os.walk("build-service")', 'glob.glob("build-service/**")'):
                self.assertIn("*", host.test_file_refs(scan))
            self.assertNotIn("*", host.test_file_refs('tmp.glob("*.py")'))        # a listing that is not the broker folder

    def test_computed_loads_and_non_python_broker_files_reach_their_tests(self):
        # 12-23 Night R: load("resources") builds the file name, so no "resources.py" literal; README.md,
        # scheduler-defaults.json or a Dockerfile alone selected nothing.
        with tempfile.TemporaryDirectory() as temp:
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_dyn.py").write_text('def load(name):\n    return SERVICE / (name + ".py")\nresources = load("resources")\n')
            (tests / "test_doc.py").write_text('text = (ROOT / "build-service/README.md").read_text()\n')
            (tests / "test_cfg.py").write_text("import config\n")
            (tests / "test_path.py").write_text('fixture = root / "README.md"\nfixture.read_text()\n')
            (tests / "test_parts.py").write_text('(ROOT / "build-service" / "README.md").read_text()\n')
            (tests / "test_folder.py").write_text('SERVICE = ROOT / "build-service"\n(SERVICE / "README.md").read_text()\n')
            (tests / "test_name.py").write_text('Path(host.__file__).with_name("README.md").read_text()\n')
            (tests / "test_var.py").write_text('GUIDE = SERVICE / "build-service/README.md"\n\ndef test():\n    GUIDE.read_text()\n')
            (tests / "test_other.py").write_text("import json\n")
            (tests / "test_sib.py").write_text('retention = scheduler.sibling("retention")\n')
            (tests / "test_pct.py").write_text('def load(name):\n    return "%s.py" % name\nload("retention")\n')
            gate = lambda *paths: host.broker_gate_tests(Path(temp), ["v3/build-service/" + p for p in paths])
            self.assertEqual(gate("resources.py"), ["test_dyn"])
            self.assertEqual(gate("retention.py"), ["test_pct", "test_sib"])
            self.assertEqual(gate("README.md"), ["test_doc", "test_folder", "test_name", "test_parts", "test_var"])
            self.assertEqual(gate("scheduler-defaults.json"), ["test_cfg"])
            self.assertEqual(gate("compiler.Dockerfile"), [])

    def test_a_module_loaded_by_another_reaches_the_loaders_tests(self):
        # #467 note 3: host.py loads config.py by path, so a config.py change runs host's tests.
        with tempfile.TemporaryDirectory() as temp:
            service = Path(temp, "v3/build-service"); service.mkdir(parents=True)
            (service / "host.py").write_text('config = load("config.py")\n')
            (service / "config.py").write_text("X = 1\n")
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_host.py").write_text("host = load('host.py')\n")
            (tests / "test_other.py").write_text("import json\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/config.py"]), ["test_host"])
            (service / "scheduler.py").write_text('ownership = sibling("ownership")\n')
            (service / "ownership.py").write_text("X = 1\n")
            (tests / "test_sched.py").write_text("scheduler = load('scheduler.py')\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/ownership.py"]), ["test_sched"])
            # The path built on one line and loaded on the next (host.py loads release.py so).
            (service / "host.py").write_text('_f = _module_root / "release.py"\nspec = spec_from_file_location("r", _f)\n')
            (service / "release.py").write_text("X = 1\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/build-service/release.py"]), ["test_host"])

    # Tests that name build-service but need no broker gate, each with why. Keep it short.
    GATE_EXCEPTIONS = {}

    def test_every_test_touching_the_broker_is_selected_by_some_broker_file(self):
        # 12-23 #467: the gate's text rule must reach every test that imports, reads or loads from build-service, for
        # at least one broker file (each *.py, README.md, scheduler-defaults.json, *Dockerfile).
        v3 = Path(__file__).resolve().parents[1]; service = v3 / "build-service"
        names = [p.name for p in service.iterdir() if p.is_file() and (p.suffix == ".py" or p.name.endswith("Dockerfile")
                 or p.name in ("README.md", "scheduler-defaults.json"))]
        selected = set()
        for name in names:
            selected |= set(host.broker_gate_tests(v3.parent, ["v3/build-service/" + name]))
        # A full-line comment is no use (test_build_audit_modes says why it names no broker file).
        code = lambda p: re.sub(r"(?m)^\s*#.*$", "", p.read_text(errors="replace"))
        touching = {p.stem for p in (v3 / "tests").glob("test_*.py") if "build-service" in code(p)}
        self.assertEqual(sorted(touching - selected - set(self.GATE_EXCEPTIONS)), [])
        # The misses #467 was filed for, file by file (each was reached by some other broker file, so the union above
        # alone passed on the old rule).
        for name, tests in (("lifecycle.py", ["test_boot_supervisor"]),
                            ("artifact_prune.py", ["test_broker_events"]), ("docker_retention.py", ["test_broker_events"]),
                            ("buildctl.py", ["test_operator_identities"]),
                            ("scheduler-defaults.json", ["test_scheduler_memory_limits"]),
                            ("README.md", ["test_broker_python_check"]),
                            ("compiler.Dockerfile", ["test_compiler_mold", "test_scheduler_image_reuse"]),
                            ("ui-test.Dockerfile", ["test_begin_staging"])):
            with self.subTest(name):
                chosen = host.broker_gate_tests(v3.parent, ["v3/build-service/" + name])
                self.assertEqual([t for t in tests if t not in chosen], [])
        # A test listing the folder of a named broker file runs itself on any broker file, its importers do not.
        lister = "test_admin_build_install"
        for name in names:
            if name != "README.md":
                self.assertIn(lister, host.broker_gate_tests(v3.parent, ["v3/build-service/" + name]), name)
        self.assertNotIn("test_admin_build", host.broker_gate_tests(v3.parent, ["v3/build-service/docker_guard_dispatch.py"]))

    def test_deleted_broker_tests_and_shared_helpers_start_the_gate(self):
        """12-23: a deleted broker test file or a changed/deleted shared test helper ran no broker gate."""
        with tempfile.TemporaryDirectory() as temp, tempfile.TemporaryDirectory() as checkout:
            Path(temp, "v3/build-service").mkdir(parents=True); Path(temp, "v3/build-service/host.py").write_text("")
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\nimport broker_support\n")
            (tests / "broker_support.py").write_text("X = 1\n")
            (tests / "app_support.py").write_text("Y = 1\n")
            (tests / "test_app.py").write_text("import app_support\n")
            old = Path(checkout, "tests"); old.mkdir()
            (old / "test_gone.py").write_text("host = load('host.py')\n")
            (old / "test_gone_app.py").write_text("import json\n")
            (old / "gone_support.py").write_text("Z = 1\n")
            files = lambda changed: host.broker_test_files(Path(temp), changed, base=checkout)
            # Deleted: judged by the checkout copy.
            self.assertEqual(files(["v3/tests/test_gone.py"]), ["test_gone"])
            self.assertEqual(files(["v3/tests/test_gone_app.py"]), ["test_gone_app"])
            # A shared helper starts the gate only when a test file imports it.
            self.assertEqual(files(["v3/tests/broker_support.py"]), ["broker_support"])
            self.assertEqual(files(["v3/tests/app_support.py"]), ["app_support"])
            self.assertEqual(files(["v3/tests/gone_support.py"]), [])
            (tests / "test_fix.py").write_text("host = load('host.py')\nimport json, broker_support as bs, gone_support\n")
            self.assertEqual(files(["v3/tests/gone_support.py"]), ["gone_support"])
            # The gate then runs the broker test files that import the helper.
            with patch.object(host, "SOURCE", Path(checkout)):
                self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/broker_support.py"]), ["test_fix"])
                self.assertTrue(host.broker_change({"operation": "build_deploy", "release_root": temp,
                                                    "changed_paths": ["v3/tests/test_gone.py"]}))

    def test_every_module_of_an_import_line_is_a_reference(self):
        self.assertEqual(host.test_file_refs("import a, b as c,d.e\nfrom f import g\nx = load('h.py')\n"), {"a", "b", "d", "f", "h"})

    def test_a_module_loaded_by_a_name_built_in_code_is_a_reference(self):
        """#675: load("ownership") with name+".py" was no reference, so the gate left those test files out."""
        loader = "def load(name): return spec_from_file_location('x_'+name, SERVICE/(name+\".py\"))\n"
        self.assertEqual(host.test_file_refs(loader + "a=load(\"ownership\");b=load('config').c\n"), {"ownership", "config"})
        # #467: names in a list the loader loops over (test_broker_events), also over several lines.
        loop = "for name in (\"lifecycle\",\n             \"artifact_prune\"):\n    load(name)\n"
        self.assertEqual(host.test_file_refs(loader + loop), {"lifecycle", "artifact_prune"})
        self.assertEqual(host.test_file_refs(loop), set())
        # #467: another test file loaded by name (test_operator_identities).
        self.assertEqual(host.test_file_refs("c = importlib.import_module(\"test_buildctl_wait\").client\n"), {"test_buildctl_wait"})
        # Without such a loader a quoted word names no module.
        self.assertEqual(host.test_file_refs("job.get('host')\n"), set())
        # The real test files: with every broker module changed, none that loads them this way is left out.
        source = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "v3").symlink_to(source)
            changed = ["v3/build-service/" + path.name for path in (source / "build-service").glob("*.py")]
            gate = host.broker_gate_tests(Path(temp), changed)
        built = [path.stem for path in (source / "tests").glob("test_*.py") for text in [path.read_text(errors="replace")]
                 if "build-service" in text and "spec_from_file_location" in text and '(name+".py")' in text.replace(" ", "")]
        self.assertIn("test_scheduler_resources", built)
        self.assertEqual(sorted(set(built) - set(gate)), [])

    def test_the_boot_read_wait_is_a_scheduler_setting(self):
        with patch.dict(host.CONFIG["scheduler"], {"boot_read_seconds": 45}):
            self.assertEqual(host.boot_read_seconds(), 45)
        with patch.dict(host.CONFIG["scheduler"]):
            host.CONFIG["scheduler"].pop("boot_read_seconds", None)
            self.assertEqual(host.boot_read_seconds(), 30)

    def test_a_changed_broker_test_file_alone_starts_the_gate(self):
        """12-22: a release changing only broker tests (no build-service file) ran no broker gate."""
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "v3/build-service").mkdir(parents=True); Path(temp, "v3/build-service/host.py").write_text("")
            tests = Path(temp, "v3/tests"); tests.mkdir(parents=True)
            (tests / "test_fix.py").write_text("host = load('host.py')\n")
            (tests / "test_uses.py").write_text("import test_fix as fixtures\n")
            (tests / "test_app.py").write_text("import json\n")
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/test_fix.py"]), ["test_fix", "test_uses"])
            # #996: also one that reaches the broker only through another test file, or not at all.
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/test_uses.py"]), ["test_uses"])
            self.assertEqual(host.broker_gate_tests(Path(temp), ["v3/tests/test_app.py"]), ["test_app"])
            # A merged build whose other member changed Rust: the broker test file still starts the gate.
            merged = {"operation": "build_deploy", "release_root": temp, "merge_members": ["a", "b"],
                      "changed_paths": ["v3/src/main.rs", "v3/tests/test_fix.py"]}
            self.assertTrue(host.broker_change(merged))
            self.assertTrue(host.broker_change({**merged, "changed_paths": ["v3/src/main.rs", "v3/build-service/host.py"]}))
            self.assertTrue(host.broker_change({**merged, "changed_paths": ["v3/src/main.rs", "v3/tests/test_app.py"]}))
            self.assertFalse(host.broker_change({**merged, "changed_paths": ["v3/src/main.rs", "v3/web/a.test.mjs"]}))

    def test_every_real_test_file_runs_itself_when_changed(self):
        source = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "v3").symlink_to(source)
            changed = ["v3/tests/" + path.name for path in (source / "tests").glob("test_*.py")]
            self.assertEqual([p for p in changed if not host.broker_test_files(Path(temp), [p])], [])
            self.assertIn("test_waiting_reasons", host.broker_gate_tests(Path(temp), ["v3/tests/test_waiting_reasons.py"]))

    def test_a_host_only_release_runs_its_gate_before_publication_starts(self):
        # A gate failure must fail the release before any publication effect, never leave it uncertain.
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = {"job_id": str(uuid.uuid4()), "operation": "host_service_deploy", "release_root": temp,
                   "changed_paths": ["v3/build-service/host.py"], "lease_until": time.time() + 120}
            broker._save = lambda item: None
            with patch.object(host, "broker_gate_tests", return_value=["test_fix"]), \
                    patch.object(broker, "python_test_check", side_effect=RuntimeError("1 new failure")), \
                    patch.object(broker.ui_publication, "enabled", return_value=True), \
                    patch.object(broker.ui_publication, "run") as publish:
                with self.assertRaises(RuntimeError):
                    broker._run_ui_hot(job, b"tree")
            publish.assert_not_called()
            self.assertFalse(job.get("effects_started"))

    TREE = {"v3/build-service/host.py": (0o644, b"broker"), "v3/tests/test_a.py": (0o644, b"a"), "v3/tests/test_b.py": (0o644, b"b"),
            "v3/tests/test_builds_page_contract.py": (0o644, b"c"), "v3/config/system/build-audit.json": (0o644, b"{}"),
            "v3/config/web/page.json": (0o644, b"{}"), "v3/src/main.rs": (0o644, b"rust"), "v3/docs/a.md": (0o644, b"doc"),
            "v3/README.md": (0o644, b"readme")}
    GATE = ["test_a", "test_b", "test_builds_page_contract"]
    IMAGE = "sha256:" + "e" * 64

    def gate_run(self, broker, job, tree, outputs, image=IMAGE, gate=None, call=None, limits=None, live=None):
        """Runs call (a gate check by default) on tree; returns [(files in the container's tree, tests named)] per run."""
        runs = []
        def command(argv, timeout=0):
            if limits is not None: limits.append(timeout)
            mount = Path(next(a for a in argv if a.startswith("type=bind"))[len("type=bind,src="):].split(",dst=")[0])
            runs.append(({p.relative_to(mount).as_posix() for p in mount.rglob("*") if p.is_file()},
                         argv[argv.index(str(host.PYTHON_TEST_LIMIT)) + 1:]))
            value = outputs.pop(0)
            if isinstance(value, Exception): raise value
            return value
        def extract(root, blob, validate):
            for name, (_mode, body) in tree.items():
                (root / name).parent.mkdir(parents=True, exist_ok=True); (root / name).write_bytes(body)
        gate = gate or self.GATE
        for name in gate:
            (self.root / "v3/tests" / (name + ".py")).write_text("")
        with patch.object(broker.runner, "command", command, create=True), patch.object(host, "STATE", Path(self.temp.name)), \
                patch.object(host.release, "snapshot", return_value=b"tree"), patch.object(host.release, "extract", extract), \
                patch.object(host.release, "entries", lambda blob, validate: live if blob == b"live" and live is not None else tree), \
                patch.object(broker, "_current_release_blob", return_value=b"live"), \
                patch.object(host, "broker_gate_tests", return_value=gate), \
                patch.dict(host.CONFIG["scheduler"], {"ui_test_image": image}):
            (call or (lambda: broker.python_test_check(job, self.root, gate, 60, gate=True)))()
        return runs

    def counted_check(self, outputs=None, **change):
        check = self.passed_check(self.broker, list(self.GATE), inputs="o" * 64)
        self.gate_run(self.broker, check, self.TREE, outputs or [PASSED, PASSED])
        check.update(change)
        return check

    def release_gate(self, tree, outputs, **kwargs):
        job = self.gate_release(self.broker, str(self.root))
        return job, self.gate_run(self.broker, job, tree, outputs, call=lambda: self.broker._python_gate(job), **kwargs)

    def changed(self, name, body=b"other"):
        return {**self.TREE, name: (0o644, body)}

    def test_a_gate_run_hides_the_apps_files_from_every_test_that_does_not_declare_them(self):
        check = self.counted_check()
        runs = self.gate_run(self.broker, {"job_id": "x"}, self.TREE, [PASSED, PASSED])
        self.assertEqual([names for _files, names in runs], [["test_a", "test_b"], ["test_builds_page_contract"]])
        self.assertEqual(runs[0][0], set(self.TREE) - {"v3/config/web/page.json", "v3/src/main.rs", "v3/docs/a.md"})
        self.assertEqual(runs[1][0], set(self.TREE))
        self.assertEqual(check["python_gate_proof"]["files"], ["test_a", "test_b"])

    def test_a_check_still_counts_after_only_app_files_changed(self):
        """12-24: 30 of 34 broker releases ran the whole gate again because another release had changed app files."""
        check = self.counted_check()
        for name in ("v3/src/main.rs", "v3/docs/a.md", "v3/config/web/page.json", "v3/crates/new/lib.rs"):
            with self.subTest(name):
                job, runs = self.release_gate(self.changed(name), [PASSED])
                self.assertEqual([names for _files, names in runs], [["test_builds_page_contract"]])
                choice = job["python_gate_choice"]
                self.assertEqual((choice["source"], choice["job_id"], choice["files"], choice["ran_again"]),
                                 ("check_part", check["job_id"], 2, ["test_builds_page_contract"]))
                self.assertEqual(choice["inputs"], check["python_gate_proof"]["inputs"])
                self.assertIn(check["job_id"], job["python_gate"])

    def test_anything_the_tests_can_read_makes_the_whole_gate_run_again(self):
        self.counted_check()
        gone = {k: v for k, v in self.TREE.items() if k != "v3/README.md"}
        for label, tree, kwargs, reason in (
                ("broker code", self.changed("v3/build-service/host.py"), {}, "build-service"),
                ("a test", self.changed("v3/tests/test_a.py"), {}, "tests"),
                ("a kept setting", self.changed("v3/config/system/build-audit.json"), {}, "config"),
                ("a file at the top", self.changed("v3/README.md"), {}, "README.md"),
                ("a file of an unknown folder", self.changed("v3/somewhere/new.txt"), {}, "somewhere"),
                ("a removed file", gone, {}, "README.md"),
                ("the image", self.TREE, {"image": "sha256:" + "f" * 64}, "recipe"),
                ("a gate file the check did not run", self.TREE, {"gate": [*self.GATE, "test_z"]}, "did not run test_z")):
            with self.subTest(label):
                job, runs = self.release_gate(tree, [PASSED, PASSED], **kwargs)
                self.assertEqual(len(runs), 2)
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
                self.assertIn(reason, job["python_gate_choice"]["reason"])
        with patch.object(host, "PYTHON_TEST_WATCHDOG", host.PYTHON_TEST_WATCHDOG + "#"):
            self.assertEqual(len(self.release_gate(self.TREE, [PASSED, PASSED])[1]), 2)

    def test_a_live_edit_of_the_build_lessons_never_reruns_the_gate(self):
        """#723: sessions edit that file many times a day, and no broker test reads the live one."""
        self.counted_check()
        runs = self.release_gate(self.changed("v3/config/system/build-lessons.json"), [PASSED])[1]
        self.assertEqual([names for _files, names in runs], [["test_builds_page_contract"]])
        self.assertNotIn("v3/config/system/build-lessons.json", host.gate_tree(self.changed("v3/config/system/build-lessons.json")))

    def front_receipt(self, **change):
        """An install's front-check receipt whose gate ran on TREE, as root writes it; returns the release job of its task."""
        check = {}
        self.gate_run(self.broker, check, self.TREE, [PASSED, PASSED])
        folder = Path(self.temp.name) / "install/front-checks"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / ("a" * 64 + ".json")).write_text(json.dumps({"passed": True, "at": 5.0, "gate_proof": check["python_gate_proof"], **change}))
        return {**self.gate_release(self.broker, str(self.root)), "ownership_id": "a" * 64}

    def release_after_install(self, job, tree, outputs, owner=0, mode=0o644):
        real = os.fstat
        def fstat(fd):
            info = list(real(fd)); info[0] = info[0] & ~0o777 | mode; info[4] = owner
            return os.stat_result(info)
        with patch.dict(host.CONFIG, {"service_dir": str(Path(self.temp.name) / "install/releases/r1")}), patch.object(host.os, "fstat", fstat):
            return self.gate_run(self.broker, job, tree, outputs, call=lambda: self.broker._python_gate(job))

    def test_an_installs_passed_front_check_counts_in_its_own_release(self):
        """#723: about 30 of 40 broker releases ran the whole gate (7-9 min) again right after an install that had just run
        the broker tests, while every other release waited for them."""
        job = self.front_receipt()
        runs = self.release_after_install(job, self.TREE, [PASSED])
        self.assertEqual([names for _files, names in runs], [["test_builds_page_contract"]])
        self.assertEqual((job["python_gate_choice"]["source"], job["python_gate_choice"]["job_id"]), ("check_part", "front-check"))
        self.assertIn("Reused the install's front check for 2 gate files", job["python_gate"])

    def test_an_unreadable_front_check_record_is_named(self):
        job = self.front_receipt()
        (Path(self.temp.name) / "install/front-checks" / ("a" * 64 + ".json")).chmod(0)
        if os.geteuid():
            self.assertEqual(len(self.release_after_install(job, self.TREE, [PASSED, PASSED])), 2)
            self.assertIn("front check record cannot be read (PermissionError)", json.dumps(job["python_gate_choice"]))

    def test_a_front_check_that_does_not_cover_this_release_never_counts(self):
        for label, receipt, tree, kw in (("other code", {}, self.changed("v3/build-service/host.py"), {}), ("not passed", {"passed": False}, self.TREE, {}),
                                         ("an excused failure", {"gate_proof": None}, self.TREE, {}), ("not root's file", {}, self.TREE, {"owner": 1000}),
                                         ("writable by others", {}, self.TREE, {"mode": 0o666})):
            with self.subTest(label):
                job = self.front_receipt(**receipt)
                self.assertEqual(len(self.release_after_install(job, tree, [PASSED, PASSED], **kw)), 2)
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
        job = {**self.front_receipt(), "ownership_id": "b" * 64}  # another task's install
        self.assertEqual(len(self.release_after_install(job, self.TREE, [PASSED, PASSED])), 2)

    def draft(self, name, base, files):
        """A task's draft folder: baseline.tar with base and the tree with files (None: deleted)."""
        folder = Path(self.temp.name) / "trees" / name
        host.release.extract(folder, fixtures.context(extra={**base, **{k: v for k, v in files.items() if v is not None}}), host.context_digest)
        for path, text in files.items():
            if text is None: (folder / path).unlink()
        (folder / "baseline.tar").write_bytes(fixtures.context(extra=base))
        return folder

    LINES = "one\ntwo\nthree\nfour\nfive\n"

    def front(self, mine, base=None, live=None, holders=(), code=None, outputs=(PASSED,), ask=None, jobs=None):
        """front_gate for a draft changing mine, over live source; returns (result, runs as [(names, {path: text}), ...])."""
        base = {"v3/build-service/host.py": self.LINES, "v3/build-service/README.md": "docs\n", "v3/tests/test_a.py": 'load("build-service/host.py")\n',
                "v3/tests/test_z.py": "import json\n", **(base or {})}
        scratch = Path(tempfile.mkdtemp(dir=self.temp.name))
        tree, outputs, runs = self.draft(scratch.name, base, mine), list(outputs), []
        folder = scratch / "code"; folder.mkdir()
        for path in (tree / "v3/build-service").iterdir(): (folder / path.name).write_bytes(path.read_bytes())
        for name, text in (code or {}).items(): (folder / name).write_text(text)
        names = [self.draft(scratch.name + "-h%d" % i, base, files).name for i, files in enumerate(holders)]
        def command(argv, timeout):
            mount = Path(next(a for a in argv if a.startswith("type=bind"))[len("type=bind,src="):].split(",dst=")[0])
            runs.append((argv[argv.index(str(host.PYTHON_TEST_LIMIT)) + 1:], {p.relative_to(mount).as_posix(): p.read_text() for p in mount.rglob("*") if p.is_file()}))
            value = outputs.pop(0)
            if isinstance(value, Exception): raise value
            return value
        with patch.object(host, "STATE", Path(self.temp.name)), patch.dict(host.CONFIG["scheduler"], {"ui_test_image": self.IMAGE}):
            return host.front_gate(tree, folder, {"task": "gate-task", "holders": names, **(ask or {})}, fixtures.context(extra={**base, **(live or {})}),
                                   None, jobs or {}, scratch, command), runs

    def test_the_front_check_runs_the_releases_gate_on_what_it_will_publish(self):
        mine = {"v3/build-service/host.py": self.LINES.replace("one", "ONE")}
        # Committed meanwhile: another line of the same file, and the test that goes with it (#725).
        live = {"v3/build-service/host.py": self.LINES.replace("five", "FIVE"), "v3/tests/test_a.py": 'load("build-service/host.py")  # new\n'}
        both = self.LINES.replace("one", "ONE").replace("five", "FIVE")
        result, runs = self.front(mine, live=live, code={"host.py": both, "README.md": "the draft's copy"})
        self.assertEqual([names for names, _files in runs], [["test_a"]])
        self.assertEqual(runs[0][1]["v3/build-service/host.py"], both)
        self.assertEqual(runs[0][1]["v3/tests/test_a.py"], live["v3/tests/test_a.py"])
        self.assertEqual(runs[0][1]["v3/build-service/README.md"], "docs\n")
        self.assertEqual((result["passed"], result["files"], result["ran"]), (True, ["test_a"], 1))
        # The record is the one a release of exactly this source looks for.
        published = {name: (0o644, text.encode()) for name, text in runs[0][1].items()}
        self.assertEqual(result["gate_proof"], {"inputs": host.gate_inputs(published, self.broker._python_test_argv(self.IMAGE, "TREE", ())), "files": ["test_a"], "whole": []})
        self.assertEqual(result["inputs"], result["gate_proof"]["inputs"])

    def test_the_tests_of_a_stacked_install_come_with_its_code(self):
        """#725: the merged code of another open install ran against this task's older copy of that task's tests."""
        use = 'load("build-service/host.py")\n'
        base = {"v3/tests/test_old.py": use, "v3/tests/test_both.py": use + self.LINES, "v3/tests/test_mine.py": use, "v3/tests/test_dropped.py": use}
        holder = {"v3/build-service/README.md": "the holder's words\n", "v3/tests/test_a.py": use + "# holder\n", "v3/tests/test_new.py": use + "# added\n", "v3/tests/test_old.py": None,
                  "v3/tests/test_both.py": use + self.LINES.replace("five", "FIVE"), "v3/tests/test_mine.py": use + "# holder\n", "v3/tests/test_dropped.py": use + "# holder\n"}
        mine = {"v3/build-service/host.py": "mine\n", "v3/tests/test_both.py": use + self.LINES.replace("one", "ONE"), "v3/tests/test_mine.py": use + "# mine\n", "v3/tests/test_dropped.py": None}
        result, [(names, files)] = self.front(mine, base=base, holders=[holder], code={"host.py": "mine and holder\n"})
        self.assertEqual(names, ["test_a", "test_both", "test_mine", "test_new"])
        self.assertEqual(files["v3/tests/test_a.py"], use + "# holder\n")
        self.assertEqual(files["v3/build-service/README.md"], "the holder's words\n")  # a test of its own may read its docs
        self.assertEqual(files["v3/tests/test_both.py"], use + self.LINES.replace("one", "ONE").replace("five", "FIVE"))
        self.assertEqual(files["v3/tests/test_mine.py"], use + "# mine\n")
        self.assertTrue(result["passed"])

    def test_a_holders_tests_written_after_its_install_are_left_out(self):
        """Its draft went on after the install: the new tests need not fit the installed code this install carries."""
        use = 'load("build-service/host.py")\n'
        holder = {"v3/build-service/host.py": self.LINES + "fixed after its install\n", "v3/tests/test_a.py": use + "# needs the fix\n"}
        mine = {"v3/build-service/host.py": "mine\n"}
        base = {"v3/tests/test_b.py": use}
        result, [(names, files)] = self.front(mine, base=base, holders=[holder], code={"host.py": "mine and holder\n"})
        self.assertEqual((names, result["files"], files["v3/tests/test_a.py"]), (["test_b"], ["test_b"], use))
        [(names, _files)] = self.front(mine, base=base, holders=[holder], code={"host.py": "mine\nfixed after its install\n"})[1]
        self.assertEqual(names, ["test_a", "test_b"])

    def test_a_clash_with_live_source_refuses_and_says_how_to_go_on(self):
        result, runs = self.front({"v3/tests/test_a.py": "mine\n"}, live={"v3/tests/test_a.py": "theirs\n"})
        self.assertEqual(runs, [])
        self.assertEqual((result["passed"], result["error"]), (False, "this task and the live source changed the same lines (tests/test_a.py): "
                                                                     "apply again to rebase, then install again"))

    def test_an_earlier_pass_or_a_passed_check_of_the_same_source_is_not_run_again(self):
        mine = {"v3/build-service/host.py": "mine\n"}
        first, _runs = self.front(mine)
        again, runs = self.front(mine, ask={"previous": {"inputs": first["inputs"], "files": first["files"]}})
        self.assertEqual((again, runs), ({"passed": True, "reused": True}, []))
        self.assertEqual(len(self.front({"v3/build-service/host.py": "other\n"}, ask={"previous": {"inputs": first["inputs"], "files": first["files"]}})[1]), 1)
        # #492: a passed gate check of this task, run on the same bytes.
        check = {"job_id": "c1", "operation": "check", "check_task": "python_test", "task_id": "gate-task", "status": "completed", "finished_at": 1.0,
                 "python_test_result": {"status": "passed"}, "python_gate_proof": first["gate_proof"]}
        result, runs = self.front(mine, jobs={"c1": check})
        self.assertEqual((result["passed"], result["check"], result["gate_proof"], runs), (True, "c1", first["gate_proof"], []))
        self.assertEqual(len(self.front(mine, jobs={"c1": {**check, "task_id": "another"}})[1]), 1)

    def test_a_failing_or_stopped_front_check_names_why(self):
        mine = {"v3/build-service/host.py": "mine\n", "v3/tests/test_x.py": 'load("build-service/host.py")\n'}
        result, _runs = self.front(mine, outputs=[failed("test_new"), failed("test_new"), PASSED])
        self.assertEqual((result["passed"], result["failed"], result["gate_proof"]), (False, ["test_x.A.test_new"], None))
        result, _runs = self.front(mine, outputs=[TimeoutError("the front check passed its upper limit (1200 s) and was stopped")])
        self.assertEqual((result["passed"], result["error"]), (False, "the front check passed its upper limit (1200 s) and was stopped"))
        result, _runs = self.front(mine, outputs=[RuntimeError("the test container ended with exit code 137")])
        self.assertIn("exit code 137", result["error"])
        self.assertEqual(self.front({"v3/docs/a.md": "text\n"})[0], {"passed": True, "files": [], "skipped": "no broker test reaches a changed module"})

    def test_only_a_completed_check_without_any_failure_and_with_its_record_counts(self):
        for change in ({"status": "failed"}, {"status": "cancelled"}, {"status": "running"}, {"status": "stale"}, {"task_id": "other-task"},
                       {"python_test_result": {"status": "failed"}}, {"python_test_result": None}, {"operation": "build_deploy"},
                       {"python_test_result": {"status": "passed", "failing_on_published_too": ["test_a.A.x"]}},
                       {"python_gate_proof": None}, {"python_gate_proof": {}}, {"python_gate_proof": {"inputs": {}, "files": self.GATE, "whole": []}}):
            with self.subTest(**change):
                self.broker.jobs.clear(); self.counted_check(**change)
                job, runs = self.release_gate(self.TREE, [PASSED, PASSED])
                self.assertEqual((len(runs), job["python_gate_choice"]["source"]), (2, "ran"))

    def test_a_failure_on_the_smaller_tree_is_judged_on_the_whole_tree(self):
        """Compared on the smaller tree, a test that needs app files failed in the published source too and was excused."""
        job = {"job_id": "x", "python_gate_proof": {"old": 1}}
        fail = failed("test_1"); fail.log = fail.log.replace("test_x", "test_a")
        runs = self.gate_run(self.broker, job, self.TREE, [fail, fail, fail])
        again = ["test_builds_page_contract", "test_a"]
        self.assertEqual([names for _files, names in runs], [["test_a", "test_b"], again, again])
        self.assertTrue(all(files == set(self.TREE) for files, _names in runs[1:]))
        self.assertEqual((job["python_test_result"]["status"], job["python_test_result"]["failing_on_published_too"]), ("passed", ["test_a.A.test_1"]))
        self.assertNotIn("python_gate_proof", job)
        with self.assertRaisesRegex(RuntimeError, r"passed in the second \(with them\): test_a.A.test_1. .*GATE_WHOLE_TREE.*"
                                    "if not, the test fails by chance") as raised:  # 12-24: a clean-up race was blamed on missing files
            self.gate_run(self.broker, job, self.TREE, [fail, PASSED, fail])  # the last: run again without those files
        self.assertEqual(raised.exception.failed_tests, ["test_a.A.test_1"])
        self.assertNotIn("python_gate_proof", job)

    def chance_failure(self, name="test_1"):
        fail = failed(name); fail.log = fail.log.replace("test_x", "test_a")
        return fail

    def test_a_failure_that_passes_every_rerun_of_an_unchanged_test_is_chance_and_goes_to_the_steward(self):
        """12-27 (#750): one such failure ended release e43f91e0, undid its good install and stopped the queue for 30 min."""
        logged, fail = [], self.chance_failure()
        with patch.object(self.broker, "log_event", lambda kind, **fields: logged.append((kind, fields["detail"]))):
            job = {"job_id": "x"}
            runs = self.gate_run(self.broker, job, self.TREE, [fail, PASSED, PASSED, PASSED, PASSED])
            # Failed without the app's files: run again on that same smaller tree, twice its file alone, then with the files it failed among.
            self.assertEqual([names for _files, names in runs[2:]], [["test_a"], ["test_a"], ["test_a", "test_b"]])
            self.assertTrue(all(files == runs[0][0] for files, _names in runs[2:]))
            result = job["python_test_result"]
            self.assertEqual((result["status"], result["new_failures"], result["by_chance"]), ("passed", [], ["test_a.A.test_1"]))
            self.assertNotIn("python_gate_proof", job)  # the next release runs the test again
            [(kind, detail)] = logged
            self.assertEqual((kind, detail["test"], detail["file"]), ("test_by_chance", "test_a.A.test_1", "tests/test_a.py"))
            self.assertEqual(detail["file_sha256"], hashlib.sha256(b"a").hexdigest())
            # Failed on the whole tree (and not in the published source): run again there.
            runs = self.gate_run(self.broker, {"job_id": "x"}, self.TREE, [fail, fail, PASSED, PASSED, PASSED, PASSED])
            self.assertTrue(all(files == set(self.TREE) for files, _names in runs[3:]))
            self.assertEqual(runs[-1][1], runs[1][1])

    def test_a_failure_that_may_be_the_tasks_own_still_fails_the_gate(self):
        fail, other = self.chance_failure(), self.changed("v3/tests/test_a.py", b"published")
        hung = RuntimeError("stopped"); hung.log = "WATCHDOG-START test_a.A.test_1\nTimeout (0:01:00)!\n"
        many = RuntimeError("many"); many.log = "\n".join("FAIL: test_1 (test_%s.A.test_1)" % n for n in "abcd") + "\nRan 4 tests in 1s\n\nFAILED (failures=4)\n"
        for label, outputs, live, reruns in (("fails again", [fail, PASSED, PASSED, fail], None, 2),
                                             ("fails every time among the other files", [fail, PASSED, PASSED, PASSED, fail], None, 3), ("the task changed the test", [fail, PASSED], other, 0),
                                             ("a new test", [fail, PASSED], {}, 0), ("a rerun ran out of time", [fail, PASSED, TimeoutError("540 s")], None, 1),
                                             ("too many files", [many, PASSED], None, 0)):
            with self.subTest(label), patch.object(self.broker, "log_event", side_effect=AssertionError("nothing to report")):
                job = {"job_id": "x"}
                with self.assertRaises(RuntimeError) as raised:
                    self.gate_run(self.broker, job, self.TREE, outputs, live=live, gate=[*self.GATE, "test_c", "test_d"] if "many" in label else None)
                self.assertIn("test_a.A.test_1", raised.exception.failed_tests)
                self.assertEqual((outputs, job["python_test_result"]["status"]), ([], "failed"))
        with self.assertRaises(RuntimeError):  # a test that hung is never run again
            self.gate_run(self.broker, {"job_id": "x"}, self.TREE, [hung, hung, PASSED])
        with self.assertRaises(RuntimeError):  # a check of named tests keeps every failure
            self.gate_run(self.broker, {"job_id": "x"}, self.TREE, [fail, PASSED],
                          call=lambda: self.broker.python_test_check({"job_id": "x"}, self.root, ["test_a"], 60))

    def test_a_run_that_does_not_name_every_skipped_test_counts_for_nothing(self):
        cut = PASSED.replace("OK", "OK (skipped=2)")
        for first in (cut, "WATCHDOG-SKIP test_a.A.test_1\n" + cut, "output without an end\n"):
            with self.subTest(first):
                job = {"job_id": "x"}
                runs = self.gate_run(self.broker, job, self.TREE, [first, PASSED])
                self.assertEqual((runs[1][0], runs[1][1]), (set(self.TREE), self.GATE))
                self.assertNotIn("python_gate_proof", job)

    def test_every_run_of_the_gate_has_its_own_time_limit(self):
        limits = []
        self.gate_run(self.broker, {"job_id": "x"}, self.TREE, [PASSED, PASSED], limits=limits)
        self.assertEqual(limits, [60, 60])

    def test_a_failure_in_either_part_fails_the_gate(self):
        for outputs in ([failed("test_a"), PASSED], [PASSED, failed("test_a"), PASSED]):
            with self.subTest(), self.assertRaises(RuntimeError) as raised:
                self.gate_run(self.broker, {"job_id": "x"}, self.TREE, outputs)
            self.assertEqual(raised.exception.failed_tests, ["test_x.A.test_a"])
        self.counted_check()
        with self.assertRaises(RuntimeError):  # the part that runs again beside a counted check
            self.release_gate(self.changed("v3/src/main.rs"), [failed("test_a"), PASSED])

    def test_a_test_that_skips_itself_without_the_apps_files_runs_on_the_whole_tree(self):
        skip = "WATCHDOG-SKIP test_b.B.test_pack\nWATCHDOG-SKIP setUpClass (test_a.Pack)\n" + PASSED.replace("OK", "OK (skipped=2)")
        check = self.counted_check([skip, PASSED])
        again = ["test_builds_page_contract", "test_a.Pack", "test_b.B.test_pack"]
        self.assertEqual(check["python_gate_proof"]["whole"], again)
        job, runs = self.release_gate(self.changed("v3/abilities/x.json"), [PASSED])
        self.assertEqual([names for _files, names in runs], [again])
        self.assertEqual(job["python_gate_choice"]["ran_again"], again)

    def test_the_watchdog_names_every_kind_of_skipped_test(self):
        """12-24: the marker shared a line with the test's own output, so a real run found no skipped test at all."""
        with tempfile.TemporaryDirectory() as folder:
            Path(folder, "test_skips.py").write_text(
                "import unittest\n@unittest.skip('no pack')\nclass Whole(unittest.TestCase):\n def test_a(self):pass\n"
                "class Setup(unittest.TestCase):\n @classmethod\n def setUpClass(cls):raise unittest.SkipTest('no pack')\n def test_b(self):pass\n"
                "class One(unittest.TestCase):\n @unittest.skipUnless(False,'no pack')\n def test_c(self):\n  'With a docstring.'\n"
                " def test_d(self):self.skipTest('late')\n def test_e(self):\n  with self.subTest(case='x'):self.skipTest('part')\n def test_f(self):pass\n")
            Path(folder, "test_module.py").write_text("import unittest\ndef setUpModule():raise unittest.SkipTest('no pack')\n"
                                                      "class M(unittest.TestCase):\n def test_g(self):pass\n")
            done = subprocess.run([sys.executable, "-B", "-c", host.PYTHON_TEST_WATCHDOG, "60", "test_skips", "test_module"],
                                  cwd=folder, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(host.skipped_test_ids(done.stdout + done.stderr),
                         ["test_module", "test_skips.One.test_c", "test_skips.One.test_d", "test_skips.One.test_e", "test_skips.Setup",
                          "test_skips.Whole.test_a"])
        self.assertIn(("test_skips.One.test_d", "late"), host.skipped_tests(done.stderr))
        # The kept log is cut from its start: its last part alone still names every skipped test, and a passed test
        # leaves only its start line.
        self.assertEqual(host.skipped_test_ids(done.stderr[done.stderr.index("\nRan "):]), host.skipped_test_ids(done.stderr))
        self.assertNotIn("... ok", done.stderr)
        with self.assertRaises(ValueError):
            host.skipped_test_ids("WATCHDOG-SKIP ???\n" + PASSED.replace("OK", "OK (skipped=1)"))

    def gate_release(self, broker, temp, inputs="i" * 64):
        job = {"job_id": str(uuid.uuid4()), "operation": "host_service_deploy", "release_root": temp, "task_id": "gate-task",
               "inputs_sha256": inputs, "changed_paths": ["v3/build-service/host.py"], "lease_until": time.time() + 120}
        broker._save = lambda item: None
        return job

    def passed_check(self, broker, files, inputs="i" * 64, gate=True):
        check = {"job_id": str(uuid.uuid4()), "operation": "check", "check_task": "python_test", "task_id": "gate-task",
                 "status": "completed", "inputs_sha256": inputs, "finished_at": time.time(),
                 "python_test_result": {"status": "passed"}}
        if gate:check["python_gate_files"] = files
        else:check["python_test_selection"] = files
        broker.jobs[check["job_id"]] = check
        return check

    def test_a_passed_check_covering_every_gate_file_on_identical_inputs_replaces_the_gate(self):
        """12-21 group I: the release skips its broker test gate only for full coverage on byte-identical inputs."""
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = self.gate_release(broker, temp)
            check = self.passed_check(broker, ["test_a", "test_b"])
            with patch.object(host, "broker_gate_tests", return_value=["test_a", "test_b"]), \
                    patch.object(broker, "python_test_check") as ran, \
                    patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                broker._run_ui_hot(job, b"tree")
            ran.assert_not_called()
            self.assertEqual(job["python_gate_choice"], {"source": "check", "job_id": check["job_id"], "files": 2})
            self.assertNotIn("broker_tests", [p["phase"] for p in job.get("phase_history", [])])

    def test_the_gate_runs_in_its_own_phase_when_no_check_covers_it_and_says_why(self):
        cases = [("other inputs", dict(inputs="o" * 64), "ran on other inputs"),
                 ("a gate file missing", dict(), "did not run 1 gate file(s): test_b"),
                 ("a hand-picked check that left a file out", dict(gate=False), "did not run 1 gate file(s): test_b")]
        for label, kwargs, reason in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as temp:
                broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
                job = self.gate_release(broker, temp)
                self.passed_check(broker, ["test_a"] if "inputs" not in kwargs else ["test_a", "test_b"], **kwargs)
                with patch.object(host, "broker_gate_tests", return_value=["test_a", "test_b"]), \
                        patch.object(broker, "python_test_check", return_value="Python tests: ran 9; 0 new failure(s)") as ran, \
                        patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                    broker._run_ui_hot(job, b"tree")
                ran.assert_called_once()
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
                self.assertIn(reason, job["python_gate_choice"]["reason"])
                self.assertIn("broker_tests", [p["phase"] for p in job["phase_history"]])
                self.assertEqual(host.progress_note({"phase": "broker_tests"}), "Testing...")

    def run_gate(self, operation, paths, check=False):
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job = self.gate_release(broker, temp)
            job.update(operation=operation, changed_paths=paths)
            if check:
                self.passed_check(broker, ["test_a"])
            with patch.object(host, "broker_gate_tests", return_value=["test_a"]), \
                    patch.object(broker, "python_test_check", return_value="Python tests: ran 3; 0 new failure(s)") as ran, \
                    patch.object(broker.ui_publication, "enabled", return_value=True), patch.object(broker.ui_publication, "run"):
                broker._run_ui_hot(job, b"tree")
            return job, ran
    def test_a_ui_deploy_that_changes_broker_files_runs_the_gate(self):
        """12-22: ui_deploy 2fb78177 (commit ddd42bb8) released build-service/*.py with no broker tests."""
        for operation in ("ui_deploy", "plugin_deploy"):
            with self.subTest(operation):
                job, ran = self.run_gate(operation, ["v3/web/app.js", "v3/build-service/boot_host.py"])
                ran.assert_called_once()
                self.assertEqual(job["python_gate_choice"]["source"], "ran")
    def test_a_ui_deploy_with_only_web_files_runs_no_gate(self):
        job, ran = self.run_gate("ui_deploy", ["v3/web/app.js"])
        ran.assert_not_called()
        self.assertNotIn("python_gate_choice", job)
    def test_a_ui_deploy_with_broker_files_still_reuses_a_counted_check(self):
        job, ran = self.run_gate("ui_deploy", ["v3/web/app.js", "v3/build-service/boot_host.py"], check=True)
        ran.assert_not_called()
        self.assertEqual(job["python_gate_choice"]["source"], "check")
    def test_an_image_release_with_broker_files_runs_the_gate_before_publication(self):
        self.assertTrue(host.broker_change({"operation": "build_deploy", "changed_paths": ["v3/src/main.rs", "v3/build-service/host.py"]}))
        self.assertFalse(host.broker_change({"operation": "build_deploy", "changed_paths": ["v3/src/main.rs"]}))
        source = Path(host.__file__).read_text()
        run = source[source.index("    def _run(self, job, blob):"):]
        self.assertLess(run.index("if broker_change(job) and \"python_gate\" not in job:"), run.index("self.ui_publication.admit(job,blob"))
    def test_a_gate_check_request_is_accepted_and_resolved_to_the_gate_file_set(self):
        broker = host.Broker(Path(tempfile.mkdtemp()) / "jobs", fixtures.FakeRunner())
        with self.assertRaisesRegex(ValueError, "gate"):  # "gate" stands alone
            broker.cargo_request({"task_id": "gate-task", "task": "python_test", "expected_inputs_sha256": "a" * 64,
                                       "python_tests": ["gate", "tests/test_x.py"]}, {"user_id": "u"}, "w")
        source = Path(host.__file__).read_text()
        self.assertIn('python_targets=["gate"]if args["python_tests"]==["gate"]', source)

    def test_a_regex_search_that_backtracks_forever_is_stopped(self):
        with tempfile.TemporaryDirectory() as temp:
            sample = Path(temp, "a.rs"); sample.write_text("a" * 40 + "!\n")
            self.assertEqual(host.regex_search("a+!", [sample], 5), ([[0, 1, "a" * 40 + "!"]], False, []))
            with self.assertRaisesRegex(ValueError, "simpler pattern"):
                host.regex_search("(a+)+$", [sample], 5, timeout=1)

    def test_a_test_that_hangs_and_ignores_signals_is_stopped_after_its_own_limit(self):
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "test_hang.py").write_text(
                "import signal, time, unittest\n"
                "class H(unittest.TestCase):\n"
                "    def test_hang(self):\n"
                "        signal.signal(signal.SIGALRM, signal.SIG_IGN)\n"
                "        time.sleep(60)\n")
            started = time.monotonic()
            run = subprocess.run([sys.executable, "-B", "-c", host.PYTHON_TEST_WATCHDOG, "1", "test_hang"],
                                 cwd=temp, capture_output=True, text=True, timeout=30)
            self.assertLess(time.monotonic() - started, 20)
            self.assertEqual(host.hung_test(run.stdout + run.stderr), "test_hang.H.test_hang")

    def test_several_files_run_side_by_side_and_read_like_one_run(self):
        """#491: a process per file; the counts, failures, skips and a hung test are found as in a single run."""
        with tempfile.TemporaryDirectory() as temp:
            case = "import sys, time, unittest\nclass C(unittest.TestCase):\n"
            bodies = {"test_pass": " def test_a(self):time.sleep(0.5)\n", "test_slow": " def test_a(self):time.sleep(0.5)\n",
                      "test_fail": " def test_a(self):self.fail('broken here')\n def test_b(self):pass\n",
                      "test_skip": " @unittest.skip('no pack')\n def test_a(self):pass\n", "test_hang": " def test_a(self):time.sleep(60)\n"}
            for name, body in bodies.items(): Path(temp, name + ".py").write_text(case + body)
            def run(*names):
                done = subprocess.run([sys.executable, "-B", "-c", host.PYTHON_TEST_WATCHDOG, "2", *names], cwd=temp, capture_output=True, text=True, timeout=30)
                return done.returncode, done.stdout + done.stderr
            code, text = run("test_pass", "test_slow", "test_skip")
            self.assertEqual((code, host.skipped_test_ids(text)), (0, ["test_skip.C.test_a"]), text)
            self.assertRegex(text, r"(?m)^Ran 3 tests in")
            code, text = run("test_pass", "test_fail.C.test_a", "test_fail.C.test_b", "test_skip", "test_missing")
            self.assertEqual((code, host.skipped_test_ids(text)), (1, ["test_skip.C.test_a"]), text)
            self.assertEqual(host.unittest_failures(text), ["test_fail.C.test_a", "test_missing (import failed)"])
            self.assertIn("broken here", host.unittest_failure_blocks(text)["test_fail.C.test_a"])
            self.assertRegex(text, r"(?m)^Ran 5 tests in[^\n]*\n\nFAILED \(failures=1, errors=1, skipped=1\)$")
            code, text = run("test_hang", "test_pass", "test_fail")
            self.assertEqual((code, host.hung_test(text), host.skipped_test_ids(text)), (1, "test_hang.C.test_a", None))
            self.assertEqual(host.unittest_failures(text), ["test_fail.C.test_a"])
            # A file that dies without a word never passes unseen beside failures the published source shares.
            Path(temp, "test_dies.py").write_text("import os, unittest\nclass C(unittest.TestCase):\n def test_a(self):os._exit(3)\n")
            code, text = run("test_dies", "test_fail")
            self.assertEqual((code, host.unittest_failures(text)), (1, ["test_dies (import failed)", "test_fail.C.test_a"]), text)

    def test_text_without_a_line_end_hides_neither_the_hung_test_nor_a_traceback(self):
        with tempfile.TemporaryDirectory() as temp:
            Path(temp, "test_print.py").write_text(
                "import sys, time, unittest\n"
                "def say():sys.stderr.write('partial');sys.stderr.flush()\n"
                "class P(unittest.TestCase):\n"
                " def test_a(self):say();self.fail('broken here')\n"
                " def test_b(self):say()\n"
                " def test_c(self):\n"
                "  if sys.argv[-1]=='test_print':time.sleep(60)\n")
            def run(*names):
                done = subprocess.run([sys.executable, "-B", "-c", host.PYTHON_TEST_WATCHDOG, "1", *names],
                                      cwd=temp, capture_output=True, text=True, timeout=30)
                return done.stdout + done.stderr
            text = run("test_print")
            self.assertEqual(host.hung_test(text), "test_print.P.test_c")
            self.assertIn("\nWATCHDOG-FAIL test_print.P.test_a\n", text)  # no traceback in a run that was stopped
            text = run("test_print.P.test_a", "test_print.P.test_b")
            self.assertEqual(host.unittest_failures(text), ["test_print.P.test_a"])
            self.assertIn("broken here", host.unittest_failure_blocks(text)["test_print.P.test_a"])


class TestChangeAdviceTests(unittest.TestCase):
    def test_the_gate_reads_each_file_anew_but_works_out_unchanged_text_once(self):
        """#563 (12-25): a finish worked this out once per earlier check, 10.5 s under the broker lock."""
        with tempfile.TemporaryDirectory() as temp:
            tests = Path(temp) / "v3/tests"
            (Path(temp) / "v3/build-service").mkdir(parents=True)
            tests.mkdir()
            (Path(temp) / "v3/build-service/host.py").write_text("")
            (tests / "test_one.py").write_text("import host  # gate-memo one\n")
            (tests / "test_two.py").write_text("import json  # gate-memo two\n")
            gate = lambda: host.broker_gate_tests(Path(temp), ["v3/build-service/host.py"])
            self.assertEqual(["test_one"], gate())
            before = host.test_file_refs.cache_info().misses
            self.assertEqual(["test_one"], gate())
            self.assertEqual(before, host.test_file_refs.cache_info().misses)
            same = (tests / "test_two.py").stat()
            (tests / "test_two.py").write_text("import host  # gate-memo two\n")  # same length and times
            os.utime(tests / "test_two.py", ns=(same.st_atime_ns, same.st_mtime_ns))
            self.assertEqual(["test_one", "test_two"], gate())

    def test_source_without_a_test_gets_advice_and_a_test_silences_it(self):
        rs = "v3/crates/modules/chat/src/lib.rs"
        before, after = {rs: (0o644, b"fn a() {}")}, {rs: (0o644, b"fn a() {} fn b() {}")}
        self.assertIn("crates/modules/chat/src/lib.rs", host.test_change_advice([rs], before, after))
        tested = {rs: (0o644, b"fn a() {} #[test] fn t() {}")}
        self.assertIsNone(host.test_change_advice([rs], before, tested))
        self.assertIsNone(host.test_change_advice([rs, "v3/web/shell/shell.browser.test.mjs"], before, after))
        self.assertIsNone(host.test_change_advice(["v3/docs/x.md", "v3/config/web/a.json"], {}, {}))

    def test_a_change_that_reruns_many_page_tests_says_which_file_causes_it(self):
        with tempfile.TemporaryDirectory() as folder:
            store, menu = Path(folder) / "ui-test-traces", "v3/web/components/popover/popover.js"
            store.mkdir()
            for number in range(host.PAGE_TESTS_MANY):
                (store / f"k{number}-1.json").write_text(json.dumps({"test": f"v3/web/{number}.browser.test.mjs", "verified_at": 2,
                                                                      "inventory": {"files": {menu: "x"}}}))
            # An older pass of a test that no longer reads the other file does not count.
            (store / "k0-0.json").write_text(json.dumps({"test": "v3/web/0.browser.test.mjs", "verified_at": 1,
                                                         "inventory": {"files": {"v3/web/old.js": "x"}}}))
            said = host.page_test_advice([menu, "v3/web/old.js", "v3/crates/a.rs"], Path(folder))
            self.assertIn("60 page test files", said)
            self.assertIn("web/components/popover/popover.js (60 files read it)", said)
            self.assertIsNone(host.page_test_advice(["v3/web/old.js"], Path(folder)))
            self.assertIsNone(host.page_test_advice(["v3/crates/a.rs"], Path(folder)))

if __name__ == "__main__":
    unittest.main()
