"""Kept compile folders for checks (executor.warm_check_*, scheduler.warm_check_targets): real folders on disk, a fake
Cargo that decides freshness by file times exactly as Cargo does for path crates, and the real combined_check around it.
Planner conditions (12-21): the freshness audit is mandatory; the folder goes back before any test runs and no test
process can write it; the false-pass case is rehearsed; a check never waits; size_bytes is recorded and folders count
toward the disk floor; the setting stays 0 until the planner switches it."""
import hashlib, importlib.util, json, os, shlex, tempfile, threading, time, types, unittest, uuid
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("warm_check_executor", Path(__file__).parents[1] / "build-service/executor.py")
module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
config_spec = importlib.util.spec_from_file_location("warm_check_config", Path(__file__).parents[1] / "build-service/config.py")
config_module = importlib.util.module_from_spec(config_spec); config_spec.loader.exec_module(config_module)

APP = "app 0.1.0 (path+file:///build)"
CTX = "context-service 0.1.0 (path+file:///build/crates/context-service)"
# unit name -> (message target, package, executable file under target/debug, test?, sources)
UNITS = {
    "app": ({"name": "app", "kind": ["lib"], "src_path": "/build/src/lib.rs"}, APP, "deps/app-1111111111111111", True,
            ["src/lib.rs", "src/main.rs"]),
    "service": ({"name": "service", "kind": ["test"], "src_path": "/build/crates/context-service/tests/service.rs"}, CTX,
                "deps/service-2222222222222222", True, ["crates/context-service/tests/service.rs"]),
    "bin": ({"name": "webagent-context-service", "kind": ["bin"], "src_path": module.SERVICE_SOURCES["webagent-context-service"]}, CTX,
            "webagent-context-service", False, ["crates/context-service/src/main.rs"]),
}
SOURCE_A = {"src/lib.rs": "pub fn answer() -> u32 { 1 }", "src/main.rs": "fn main() {}",
            "crates/context-service/tests/service.rs": "#[test] fn s() {}", "crates/context-service/src/main.rs": "fn main() {}"}


class FakeCargo:
    """compile_test: per unit, fresh when its output exists and no source is newer (Cargo's path-crate rule), else
    rebuilt with the sources' content; Cargo JSON messages when the argv asks for them. test: runs the named
    executables (copied ones under /output/artifacts, or Cargo's own under target) and reports their content."""
    def __init__(self, case, fail=None):
        self.case, self.fail, self.calls = case, dict(fail or {}), []

    def __call__(self, job, phase, kind, application, output, argv, recipe, *args, **kwargs):
        self.calls.append((phase, list(argv), recipe))
        if phase in self.fail:
            raise self.fail.pop(phase)
        if phase == "test":
            return self.test(output, argv)
        target = output / "target" / "debug"; (target / "deps").mkdir(parents=True, exist_ok=True)
        lines = []
        for name, (meta, package, file, test, sources) in UNITS.items():
            path = target / file; paths = [application / s for s in sources]
            fresh = path.is_file() and max(p.stat().st_mtime_ns for p in paths) <= path.stat().st_mtime_ns
            if not fresh:
                body = b"\x7fELF" + hashlib.sha256(b"".join(p.read_bytes() for p in paths)).hexdigest().encode()
                if path.exists(): path.unlink()
                path.write_bytes(body)
                stem = (file.split("/")[-1].replace("-", "_") + "-3333333333333333") if not test else file.split("/")[-1]
                info = target / "deps" / (stem + ".d")
                info.write_text("/output/target/debug/" + file + ": " + " ".join("/build/" + s for s in sources) + "\n")
                if not test:
                    linked = target / "deps" / stem
                    if linked.exists(): linked.unlink()
                    os.link(path, linked)
            lines.append(json.dumps({"reason": "compiler-artifact", "package_id": package, "target": meta, "profile": {"test": test},
                                     "filenames": ["/output/target/debug/" + file], "executable": "/output/target/debug/" + file, "fresh": fresh}))
        if argv[:2] == ["sh", "-c"] and "--message-format=json-render-diagnostics" in argv[2]:
            destination = argv[2].rsplit("> ", 1)[1].strip()
            (output / destination.removeprefix("/output/")).parent.mkdir(parents=True, exist_ok=True)
            (output / destination.removeprefix("/output/")).write_text("\n".join(lines) + "\n")
        if self.case.get("compile_error") and phase == "compile_test":
            self.case.pop("compile_error")
            error = RuntimeError("error[E0308]: mismatched types\nerror: could not compile `app`"); error.exit_code = 101
            raise error
        return "compiled\n"

    def test(self, output, argv):
        # What a test process could do: write into whatever target it can reach.
        probe = output / "target" / "debug" / "deps" / "written-by-a-test"
        probe.parent.mkdir(parents=True, exist_ok=True); probe.write_text("test wrote this")
        if argv[:2] == ["sh", "-c"] and "\nexec cargo " not in argv[2]:  # a filtered run wraps cargo in a script
            files = [line.split("&& ", 1)[1].removeprefix("sh /tmp/webagent-one-test.sh ").split()[0] for line in argv[2].splitlines() if line.lstrip("(").startswith("cd ")]
            bodies = [(output / f.removeprefix("/output/")).read_bytes() for f in files if "app-" in f]
            self.case["tests_from"] = "copies"
        else:
            bodies = [(output / "target/debug" / UNITS["app"][2]).read_bytes()]
            self.case["tests_from"] = "target"
        self.case["result"] = bodies[0][4:].decode()
        return "test tests::answer ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored\n"


class WarmCheckTargetTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.scheduler = {"warm_check_targets": 2, "disk_min_free_bytes": 1}
        self.files = {}
        runner = types.SimpleNamespace(execution_application_blob=lambda b: b, execution_source_digest=lambda p: "fixed",
                                       execution_entries=lambda blob: {"v3/" + k: None for k in self.files},
                                       compiler_runtime=lambda *a: {"image": "sha256:" + "7" * 64})
        self.worker = module.Executor(runner, None, {"state_root": str(self.root), "scheduler": self.scheduler})
        patcher = patch.object(module, "WARM_CHECK_FOLDER_BYTES", 1024); patcher.start(); self.addCleanup(patcher.stop)
        self.certified = []

    def pool(self):
        return self.worker.warm_check_pool()

    def check(self, source, task="task-a", parts=("compile:default", "test:answer"), cargo=None, older=(), case=None, single=None):
        """One combined check (single: that one check task instead, test with the filter "answer") on source (relative path -> text). older: files given an mtime older than every object."""
        self.files = dict(source); case = case if case is not None else {}
        cargo = cargo or FakeCargo(case)
        job = {"job_id": str(uuid.uuid4()), "task_id": task, "check_parts": list(parts)}
        if single: job = {"job_id": job["job_id"], "task_id": task, **({"test_filter": "answer"} if single == "test" else {})}
        def extract(root, blob):
            for name, text in source.items():
                path = root / "v3" / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_text(text)
            for name in older:
                os.utime(root / "v3" / name, ns=(1_000_000_000, 1_000_000_000))
        def dependencies(job, application, output, **kwargs):
            metadata = {"packages": [{"id": APP, "manifest_path": "/build/Cargo.toml", "source": None},
                                     {"id": CTX, "manifest_path": "/build/crates/context-service/Cargo.toml", "source": None}]}
            (output / "dependency-metadata.json").write_text(json.dumps(metadata))
            return "dependencies ok\n"
        def record(job, binding, key, log):
            self.certified.append((key, dict(job.get("warm_check_target") or {})))
        with patch.object(self.worker, "verification_binding", side_effect=lambda job, blob, task, profile: {
                    "task": task, "feature_profile": profile, "test_filter": job.get("test_filter")}), \
                patch.object(self.worker, "cached_check_result", side_effect=lambda binding: (str(binding), None)), \
                patch.object(self.worker, "record_check_result", side_effect=record), \
                patch.object(self.worker, "dependencies", side_effect=dependencies), \
                patch.object(self.worker, "sidekick_compile_check", return_value=None), \
                patch.object(self.worker, "phase", side_effect=cargo):
            try:
                self.worker.check(job, b"snapshot", single or "combined", 600, extract); error = None
            except RuntimeError as raised:
                error = raised
        return job, case, cargo, error

    def kept(self, n="1"):
        return self.pool() / n / "target"

    # --- off ---------------------------------------------------------------------------------------------------
    def test_off_touches_nothing_and_keeps_todays_order(self):
        for value in ({}, {"warm_check_targets": 0}):
            self.scheduler.clear(); self.scheduler.update(value)
            job, case, cargo, error = self.check(SOURCE_A)
            self.assertIsNone(error); self.assertNotIn("warm_check_target", job)
            self.assertFalse((self.root / "check-targets").exists())
            self.assertEqual(["compile_test", "test"], [c[0] for c in cargo.calls])          # build, tests (default covered)
            self.assertEqual(module.check_argv("test"), cargo.calls[0][1])                     # argv unchanged
            self.assertEqual("target", case["tests_from"])

    # --- first and next check --------------------------------------------------------------------------------------
    def test_first_check_starts_cold_and_its_target_is_kept_with_its_size(self):
        job, case, cargo, error = self.check(SOURCE_A)
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("cold", "no_warm_target", "adopted", "passed"), (record["decision"], record["reason"], record["returned"], record["audit"]))
        self.assertTrue((self.kept() / "debug" / UNITS["app"][2]).is_file())
        state = json.loads((self.kept().parent / "state.json").read_text())
        self.assertEqual((1, "task-a"), (state["builds"], state["last_task_id"]))
        self.assertGreater(record["size_bytes"], 0); self.assertEqual(record["size_bytes"], state["size_bytes"])
        self.assertFalse((self.kept().parent / "in-use.json").exists())

    def test_next_check_reuses_the_folder_and_rebuilds_only_what_changed(self):
        self.check(SOURCE_A)
        changed = dict(SOURCE_A, **{"crates/context-service/tests/service.rs": "#[test] fn s2() {}"})
        job, case, cargo, error = self.check(changed)
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("used", 2, "passed", "adopted"), (record["decision"], record["builds"], record["audit"], record["returned"]))
        self.assertEqual(2, record["audited"]["test_build"]["fresh_units"])                 # app and the service binary
        self.assertEqual("copies", case["tests_from"])

    # --- condition 3: the false-pass rehearsal ---------------------------------------------------------------------
    def test_a_changed_file_with_an_older_mtime_is_rebuilt_and_the_result_is_the_new_source(self):
        self.check(SOURCE_A)
        source_b = dict(SOURCE_A, **{"src/lib.rs": "pub fn answer() -> u32 { 2 }"})
        job, case, cargo, error = self.check(source_b, older=["src/lib.rs"])
        self.assertIsNone(error)
        expected = hashlib.sha256((source_b["src/lib.rs"] + source_b["src/main.rs"]).encode()).hexdigest()
        self.assertEqual(expected, case["result"])                                           # B's result, not A's
        self.assertEqual(("used", "passed"), (job["warm_check_target"]["decision"], job["warm_check_target"]["audit"]))

    def test_if_the_mtime_rule_were_broken_the_audit_reruns_cold_and_drops_the_folder(self):
        self.check(SOURCE_A); self.certified.clear()
        source_b = dict(SOURCE_A, **{"src/lib.rs": "pub fn answer() -> u32 { 2 }"})
        original = module.Executor.warm_sources
        def broken(source, recorded, target):
            # The bug the audit exists for: every file gets the recorded (old) mtime, changed or not.
            restored, newer, table = original(source, recorded, target)
            for path, value in recorded.items():
                if (source / path).is_file(): os.utime(source / path, ns=(value[1], value[1]))
            return restored, newer, table
        with patch.object(module.Executor, "warm_sources", staticmethod(broken)):
            job, case, cargo, error = self.check(source_b)
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("stale_fresh_unit", "discarded", True), (record["audit"], record["returned"], record["reran_cold"]))
        self.assertIn("v3/src/lib.rs", record["stale_units"][0]["files"])
        expected = hashlib.sha256((source_b["src/lib.rs"] + source_b["src/main.rs"]).encode()).hexdigest()
        self.assertEqual(expected, case["result"])                                           # the cold rerun's B
        self.assertEqual(2, len([c for c in cargo.calls if c[0] == "compile_test"]))         # warm, then cold
        self.assertFalse(self.kept().exists())
        # Condition 1: no certificate was recorded from the doubtful warm build.
        self.assertTrue(all(snapshot.get("reran_cold") for _, snapshot in self.certified))

    def test_a_unit_an_earlier_compile_of_the_same_check_rebuilt_is_no_false_alarm(self):
        # 12-21 f1a9834c: with the sidekick taken, compile:core rebuilt webagent_chat here from the changed file, then
        # compile:stable reported the same unit fresh; the audit dropped the folder and the check lost about 260 s.
        self.check(SOURCE_A)
        source_b = dict(SOURCE_A, **{"src/lib.rs": "pub fn answer() -> u32 { 2 }"})
        parts = ("compile:default", "compile:live", "compile:core", "compile:stable", "test:answer")
        job, case, cargo, error = self.check(source_b, parts=parts)
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("used", "passed", "adopted"), (record["decision"], record["audit"], record["returned"]))
        self.assertNotIn("reran_cold", record)
        self.assertEqual({"test_build", "compile_live", "compile_core", "compile_stable"}, set(record["audited"]))
        self.assertEqual(4, len([c for c in cargo.calls if c[0] == "compile_test"]))         # each compile once
        self.assertEqual("copies", case["tests_from"])
        self.assertEqual(hashlib.sha256((source_b["src/lib.rs"] + source_b["src/main.rs"]).encode()).hexdigest(), case["result"])

    def test_a_cold_first_check_with_several_compiles_keeps_its_folder(self):
        # Cold, every file counts as changed, so the second compile found every unit of the first one "stale".
        job, case, cargo, error = self.check(SOURCE_A, parts=("compile:default", "compile:live", "test:answer"))
        self.assertIsNone(error)
        self.assertEqual(("cold", "passed", "adopted"), tuple(job["warm_check_target"][k] for k in ("decision", "audit", "returned")))

    def test_a_stale_unit_first_seen_by_a_later_compile_is_still_caught(self):
        # The first compile rebuilds the changed unit; a second changed file is one only the live compile reaches,
        # with the old file time the audit exists for. What another unit's rebuild proved does not cover it.
        extra = {"live_only": ({"name": "live_only", "kind": ["lib"], "src_path": "/build/src/live.rs"}, APP,
                               "deps/live_only-4444444444444444", True, ["src/live.rs"])}
        class LiveOnly(FakeCargo):
            def __call__(inner, job, phase, kind, application, output, argv, recipe, *args, **kwargs):
                units = {**UNITS, **extra} if "live" in recipe else UNITS
                with patch.dict(UNITS, units):
                    return FakeCargo.__call__(inner, job, phase, kind, application, output, argv, recipe, *args, **kwargs)
        first = dict(SOURCE_A, **{"src/live.rs": "pub fn live() {}"})
        parts = ("compile:default", "compile:live")
        self.check(first, parts=(*parts, "test:answer"), cargo=LiveOnly({}))
        changed = dict(first, **{"src/lib.rs": "pub fn answer() -> u32 { 2 }", "src/live.rs": "pub fn live() { panic!() }"})
        original = module.Executor.warm_sources
        def broken(source, recorded, target):
            restored, newer, table = original(source, recorded, target)
            old = recorded.get("v3/src/live.rs")
            if old: os.utime(source / "v3/src/live.rs", ns=(old[1], old[1]))
            return restored, newer, table
        with patch.object(module.Executor, "warm_sources", staticmethod(broken)):
            job, case, cargo, error = self.check(changed, parts=(*parts, "test:answer"), cargo=LiveOnly({}))
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("stale_fresh_unit", "discarded", True), (record["audit"], record["returned"], record["reran_cold"]))
        self.assertEqual("live_only-4444444444444444.d", record["stale_units"][0]["unit"])

    def test_every_certificate_from_a_kept_folder_carries_a_passed_audit(self):
        self.check(SOURCE_A); self.certified.clear()
        self.check(dict(SOURCE_A, **{"src/main.rs": "fn main() { let _ = 1; }"}))
        self.assertTrue(self.certified)
        self.assertTrue(all(snapshot.get("audit") == "passed" or snapshot.get("reran_cold") for _, snapshot in self.certified))

    # --- condition 2: back before tests, unreachable by them -------------------------------------------------------
    def test_the_folder_is_back_before_any_test_runs_and_a_test_cannot_write_it(self):
        self.check(SOURCE_A)
        seen = {}
        class Watching(FakeCargo):
            def test(inner, output, argv):
                seen["kept_present"] = (self.kept() / "debug" / UNITS["app"][2]).is_file()
                seen["marker"] = (self.kept().parent / "in-use.json").exists()
                seen["output_has_objects"] = (output / "target/debug" / UNITS["app"][2]).exists()
                seen["pool_under_output"] = str(self.pool()).startswith(str(output))
                return FakeCargo.test(inner, output, argv)
        case = {}
        job, case, cargo, error = self.check(dict(SOURCE_A, **{"src/main.rs": "fn main() { }"}), cargo=Watching(case), case=case)
        self.assertIsNone(error)
        self.assertEqual({"kept_present": True, "marker": False, "output_has_objects": False, "pool_under_output": False}, seen)
        self.assertFalse((self.kept() / "debug/deps/written-by-a-test").exists())              # the test wrote elsewhere
        self.assertEqual("copied_executables", job["warm_check_target"]["tests"])
        # The service binary integration tests spawn is back at its compile-time path.
        self.assertTrue(list((self.root / "checks").glob("*/output/target/debug/webagent-context-service")))

    def test_when_the_executables_cannot_be_copied_tests_run_as_before_and_the_folder_is_not_kept(self):
        self.check(SOURCE_A)
        with patch.object(self.worker, "retain_test_manifest", side_effect=ValueError("Official service integration/support provenance missing")):
            job, case, cargo, error = self.check(dict(SOURCE_A, **{"src/main.rs": "fn main() { }"}))
        self.assertIsNone(error)
        record = job["warm_check_target"]
        self.assertEqual(("in_target", "discarded", "seen_by_tests"), (record["tests"], record["returned"], record["return_reason"]))
        self.assertEqual("target", case["tests_from"]); self.assertFalse(self.kept().exists())

    # --- condition 4: never waits ----------------------------------------------------------------------------------
    def test_checks_side_by_side_take_separate_folders_and_one_too_many_compiles_cold_at_once(self):
        self.check(SOURCE_A)
        jobs = [{"job_id": str(uuid.uuid4()), "task_id": "t%d" % n} for n in range(3)]
        outputs = []
        self.files = dict(SOURCE_A)
        for job in jobs:
            root = self.root / "checks" / job["job_id"]; source = root / "source"; output = root / "output"
            for name, text in SOURCE_A.items():
                path = source / "v3" / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_text(text)
            output.mkdir(parents=True); outputs.append(output)
            started = time.monotonic()
            self.worker.warm_check_take(job, b"snapshot", source, output)
            self.assertLess(time.monotonic() - started, 5)
        decisions = [job["warm_check_target"].get("decision") for job in jobs]
        self.assertEqual(["used", "used", "unavailable"], decisions)                            # the first from a copy
        self.assertEqual("no_folder_free", jobs[2]["warm_check_target"]["reason"])
        self.assertEqual({"1", "2"}, {jobs[0]["warm_check_target"]["folder"], jobs[1]["warm_check_target"]["folder"]})
        self.assertFalse((outputs[2] / "target").exists())                                     # cold, as before
        for job in jobs: self.worker.warm_check_return(job, None)

    def test_the_same_tasks_folder_is_preferred(self):
        # Two checks at once fill both folders (task-a in one, task-b in the other); task-b returns last.
        self.files = dict(SOURCE_A); held = []
        for task in ("task-a", "task-b"):
            job = {"job_id": str(uuid.uuid4()), "task_id": task}
            root = self.root / "checks" / job["job_id"]; source = root / "source"; output = root / "output"
            for name, text in SOURCE_A.items():
                path = source / "v3" / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_text(text)
            output.mkdir(parents=True); self.worker.warm_check_take(job, b"snapshot", source, output)
            (output / "target" / "debug").mkdir(parents=True, exist_ok=True)
            held.append(job)
        for job in held:
            self.worker.warm_check_return(job, None); time.sleep(0.01)
        folders = {job["task_id"]: job["warm_check_target"]["folder"] for job in held}
        job, _, _, _ = self.check(SOURCE_A, task="task-a")
        self.assertEqual(folders["task-a"], job["warm_check_target"]["folder"])
        self.assertTrue(job["warm_check_target"]["same_task"])

    def test_a_task_without_a_folder_starts_from_a_copy_and_leaves_the_other_tasks_folder(self):
        self.check(SOURCE_A, task="task-a")
        before = self.worker.warm_inventory(self.kept("1"))
        job, _, _, error = self.check({**SOURCE_A, "src/lib.rs": "pub fn answer() -> u32 { 2 }"}, task="task-b")
        self.assertIsNone(error); record = job["warm_check_target"]
        self.assertEqual(("used", "1", "2", False, "adopted"), tuple(record[k] for k in ("decision", "copied_from", "folder", "same_task", "returned")))
        self.assertNotIn("reason", record)
        self.assertEqual(before, self.worker.warm_inventory(self.kept("1")))
        again, _, _, _ = self.check(SOURCE_A, task="task-a")
        self.assertEqual(("1", True), (again["warm_check_target"]["folder"], again["warm_check_target"]["same_task"]))
        self.assertEqual([], self.worker.warm_check_copying)

    def test_with_every_place_taken_the_folder_unused_longest_goes(self):
        for task in ("task-a", "task-b"): self.check(SOURCE_A, task=task); time.sleep(0.01)
        job, _, _, _ = self.check(SOURCE_A, task="task-c")
        self.assertEqual(("used", "1", "task-a"), tuple(job["warm_check_target"][k] for k in ("decision", "folder", "last_task_id")))

    def test_a_failed_or_cancelled_copy_compiles_cold_and_frees_both_folders(self):
        self.check(SOURCE_A, task="task-a")
        with patch.object(self.worker, "warm_copy", return_value=False):
            job, case, _, error = self.check(SOURCE_A, task="task-b")
        self.assertIsNone(error); record = job["warm_check_target"]
        self.assertEqual(("cold", "adopted"), (record["decision"], record["returned"])); self.assertIn("copy incomplete", record["copy_error"])
        self.assertTrue(self.kept("1").is_dir()); self.assertEqual([], self.worker.warm_check_copying)

    # --- single checks ----------------------------------------------------------------------------------------------
    def test_a_filtered_check_and_a_compile_check_use_the_tasks_folder(self):
        self.check(SOURCE_A, single="test")
        changed = {**SOURCE_A, "src/lib.rs": "pub fn answer() -> u32 { 2 }"}
        job, case, cargo, error = self.check(changed, single="test")
        self.assertIsNone(error); record = job["warm_check_target"]
        self.assertEqual(("used", True, "passed", "copied_executables", "adopted"), tuple(record[k] for k in ("decision", "same_task", "audit", "tests", "returned")))
        self.assertEqual(hashlib.sha256("".join(changed[f] for f in UNITS["app"][4]).encode()).hexdigest(), case["result"])
        self.assertFalse((self.kept() / "debug/deps/written-by-a-test").exists())
        job, _, _, error = self.check(changed, single="check")
        self.assertIsNone(error)
        self.assertEqual(("used", "adopted"), (job["warm_check_target"]["decision"], job["warm_check_target"]["returned"]))

    def test_a_single_check_gives_its_place_back_however_it_ends(self):
        failed = RuntimeError("test tests::answer ... FAILED"); failed.exit_code = 101
        for copies in (True, False):
            with patch.object(self.worker, "retain_test_manifest", **({"wraps": self.worker.retain_test_manifest} if copies
                              else {"side_effect": ValueError("no copies")})):
                job, _, _, error = self.check(SOURCE_A, single="test", cargo=FakeCargo({}, fail={"test": failed}))
            self.assertIsNotNone(error); self.assertEqual({}, self.worker.warm_check_owners)
            self.assertFalse(list(self.pool().glob("*/in-use.json")))
            self.assertEqual("adopted" if copies else "discarded", job["warm_check_target"]["returned"])

    # --- damage ----------------------------------------------------------------------------------------------------
    def test_a_leftover_marker_or_a_changed_inventory_starts_cold(self):
        self.check(SOURCE_A)
        (self.kept().parent / "in-use.json").write_text(json.dumps({"job_id": str(uuid.uuid4())}))
        job, _, _, _ = self.check(SOURCE_A)
        self.assertEqual(("cold", "interrupted_previous_build"), (job["warm_check_target"]["decision"], job["warm_check_target"]["reason"]))
        (self.kept() / "debug" / UNITS["app"][2]).write_bytes(b"")                          # a file emptied on disk
        job, _, _, _ = self.check(SOURCE_A)
        self.assertEqual(("cold", "target_damaged"), (job["warm_check_target"]["decision"], job["warm_check_target"]["reason"]))

    def test_a_compile_error_keeps_the_folder_and_a_killed_compile_drops_it(self):
        self.check(SOURCE_A)
        job, case, cargo, error = self.check(SOURCE_A, case={"compile_error": True})
        self.assertIsNotNone(error); self.assertEqual("adopted", job["warm_check_target"]["returned"])
        killed = RuntimeError("error: could not compile `app` (signal: 9, SIGKILL: kill)"); killed.exit_code = 101
        job, case, cargo, error = self.check(SOURCE_A, cargo=FakeCargo({}, fail={"compile_test": killed}))
        self.assertIsNotNone(error)
        self.assertEqual(("discarded", "failure_not_trusted"), (job["warm_check_target"]["returned"], job["warm_check_target"]["return_reason"]))
        self.assertFalse(self.kept().exists())

    # --- condition 5: disk ------------------------------------------------------------------------------------------
    def test_folders_count_toward_the_disk_floor(self):
        self.check(SOURCE_A, task="a")
        usage = module.shutil.disk_usage(self.root)
        self.scheduler["disk_min_free_bytes"] = usage.free + 10 * 1024 ** 3
        job, _, _, _ = self.check(SOURCE_A, task="b")
        record = job["warm_check_target"]
        self.assertEqual(("unavailable", "disk_below_floor"), (record["decision"], record["reason"]))
        self.assertFalse(self.kept().exists())                                                # idle folder dropped for space

    # --- configuration ------------------------------------------------------------------------------------------------
    def test_setting_is_off_by_default_and_bounded(self):
        defaults = json.loads((Path(__file__).parents[1] / "build-service/scheduler-defaults.json").read_text())
        self.assertEqual(0, defaults["warm_check_targets"])
        self.assertEqual(0, module.Executor(types.SimpleNamespace(), None, {"state_root": str(self.root), "scheduler": {}}).warm_check_count())
        source = (Path(__file__).parents[1] / "build-service/config.py").read_text()
        self.assertIn('"warm_check_targets"', source)
        self.assertIn('policy.get("warm_check_targets",0)<=32', source)


if __name__ == "__main__":
    unittest.main()
