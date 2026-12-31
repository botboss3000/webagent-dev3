"""A UI fixture whose reads the import graph cannot bound reuses its pass while every file it read is unchanged."""
import contextlib
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host


class TracedFixtureReuseTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        # b.test.mjs reads a file by a computed path, so the import graph cannot bound it.
        self.write({"v3/ui/a.js": "export const a=1;", "v3/ui/a.test.mjs": "import './a.js';",
                    "v3/ui/b.test.mjs": "import fs from 'node:fs'; fs.readFileSync(variable);",
                    "v3/ui/page.html": "<p>page</p>", "v3/ui/unrelated.js": "const other=1;"})
        self.trace = {"test": "/candidate/v3/ui/b.test.mjs", "unsafe": "", "listed": ["/candidate/v3/ui/data"],
                      "touched": ["/candidate/v3/ui/page.html", "/candidate/v3/ui/absent.json", "/candidate/v3/favicon.ico"]}
        (self.root / "v3/ui/data").mkdir()
        self.calls = []
        self.job = {"job_id": "first"}
        self.runner = types.SimpleNamespace(job_context=types.SimpleNamespace(job=self.job), ui_test_timeout=lambda tests, job=None: 120,
                                            index_command=self.index_command)
        self.config = {**host.CONFIG, "scheduler": {**host.CONFIG.get("scheduler", {}), "ui_test_image": "sha256:" + "1" * 64}}
        state = patch.object(host, "STATE", self.root / "state")
        state.start()
        self.addCleanup(state.stop)

    def write(self, files):
        for name, body in files.items():
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(body)

    def files(self):
        return {str(p.relative_to(self.root)): (0o644, p.read_bytes())
                for p in self.root.rglob("*") if p.is_file() and "state" not in p.relative_to(self.root).parts}

    def index_command(self, argv, **kwargs):
        self.calls.append(argv)
        self.assertTrue(kwargs.get("traces"))
        self.assertIn("NODE_OPTIONS=--require=/candidate/.ui-trace.cjs", argv)
        return "ok", json.dumps([self.trace])

    def run_tests(self):
        evidence = host.ui_policy_module.dependencies(self.files(), ["v3/ui/a.js"])
        evidence["runtime_images"] = {}
        with patch.object(host, "CONFIG", self.config):
            return host.Runner.validate_selected_tests(self.runner, "job-" + str(len(self.calls)), self.root, evidence)

    def test_trimming_survives_a_record_another_job_removed(self):
        """A full store is trimmed by every job at once, so a listed file may be gone (issue 792)."""
        store = self.root / "records"
        store.mkdir()
        for age, name in enumerate(("newest", "middle", "oldest")):
            (store / (name + ".json")).write_text("{}")
            os.utime(store / (name + ".json"), (1000 - age, 1000 - age))
        (store / "gone.json").symlink_to(store / "missing")  # Listed, but reading its age fails.
        with patch.object(host, "UI_TEST_EVIDENCE_KEEP", 3):
            host.Runner.record_ui_test(store, "a", "v3/ui/a.test.mjs", "job", 1.0)
            host.Runner.trim_ui_records(store)
            self.assertEqual({"a.json", "newest.json", "middle.json"}, {p.name for p in store.glob("*.json")} - {"gone.json"})
            host.Runner.trim_ui_records(store, 1)
            self.assertEqual({"a.json"}, {p.name for p in store.glob("*.json")} - {"gone.json"})

    def test_a_record_removed_while_read_counts_as_read_or_absent(self):
        store = self.root / "records"
        host.Runner.record_ui_test(store, "a", "v3/ui/a.test.mjs", "job", 1.0)
        with patch.object(host.os, "utime", side_effect=FileNotFoundError):
            self.assertEqual("job", host.Runner.ui_test_record(store, "a")["verified_job_id"])
        self.assertIsNone(host.Runner.ui_test_record(store, "b"))

    def test_unread_change_reuses_the_traced_pass(self):
        first = self.run_tests()
        self.assertIn("v3/ui/b.test.mjs", first["executed_tests"])
        self.write({"v3/ui/unrelated.js": "const other=2;"})
        second = self.run_tests()
        self.assertIn("v3/ui/b.test.mjs", second["reused_tests"])
        self.assertTrue(second["fixtures"]["v3/ui/b.test.mjs"]["traced"])
        self.assertEqual(second["fixtures"]["v3/ui/b.test.mjs"]["reused_from"], first["fixtures"]["v3/ui/b.test.mjs"]["verified_job_id"])

    def test_a_drafts_pass_stays_beside_the_live_sources(self):
        """12-30: each draft's run replaced the only trace of a test, so the next release of the live source ran it again."""
        self.run_tests()
        for body in ("draft one", "draft two"):
            self.write({"v3/ui/page.html": body})
            self.assertIn("v3/ui/b.test.mjs", self.run_tests()["executed_tests"])
        for body in ("<p>page</p>", "draft one", "draft two"):
            self.write({"v3/ui/page.html": body, "v3/ui/unrelated.js": "const other='" + body + "';"})
            self.assertEqual([], self.run_tests()["executed_tests"], body)

    def test_the_newest_traces_of_a_test_are_kept(self):
        store = self.root / "traces"
        with patch.object(host, "UI_TRACES_PER_TEST", 2):
            for n in range(4):
                host.Runner.record_ui_trace(store, "k", "t", "job" + str(n), n, {"files": {"v3/ui/x": str(n)}, "folders": {}})
                for path in store.glob("*.json"):
                    os.utime(path, (json.loads(path.read_text())["verified_at"] + 1,) * 2)
            host.Runner.record_ui_trace(store, "other", "t", "job", 1.0, {"files": {}, "folders": {}})
        found = host.Runner.ui_trace_paths(store)
        self.assertEqual(["job3", "job2"], [json.loads(p.read_text())["verified_job_id"] for p in found["k"]])
        self.assertEqual(1, len(found["other"]))

    def test_read_change_new_file_listing_change_or_test_change_executes(self):
        changes = [{"v3/ui/page.html": "<p>changed</p>"}, {"v3/ui/absent.json": "{}"},
                   {"v3/ui/data/new.json": "{}"}, {"v3/ui/b.test.mjs": "import fs from 'node:fs'; fs.readFileSync(other);"}]
        for change in changes:
            with self.subTest(change=change):
                self.run_tests()
                self.write(change)
                self.assertIn("v3/ui/b.test.mjs", self.run_tests()["executed_tests"])

    def test_unsafe_or_direct_file_fixtures_are_never_traced(self):
        self.trace["unsafe"] = "subprocess"
        self.run_tests()
        self.write({"v3/ui/unrelated.js": "const other=3;"})
        self.assertIn("v3/ui/b.test.mjs", self.run_tests()["executed_tests"])
        self.trace["unsafe"] = ""
        self.write({"v3/ui/b.test.mjs": "import fs from 'node:fs'; fs.readFileSync(variable); page.goto('file://x');"})
        self.run_tests()
        self.write({"v3/ui/unrelated.js": "const other=4;"})
        self.assertIn("v3/ui/b.test.mjs", self.run_tests()["executed_tests"])

    def test_inventory_marks_missing_and_refuses_symlinks_and_escapes(self):
        inventory = host.Runner.ui_trace_inventory(self.root, {"v3/ui/page.html", "v3/ui/absent.json"}, {"v3/ui/data"})
        self.assertEqual(inventory["files"]["v3/ui/absent.json"], "missing")
        self.assertEqual(inventory["folders"]["v3/ui/data"], [])
        (self.root / "v3/ui/link.js").symlink_to(self.root / "v3/ui/a.js")
        self.assertIsNone(host.Runner.ui_trace_inventory(self.root, {"v3/ui/link.js"}, set()))
        self.assertIsNone(host.Runner.ui_trace_inventory(self.root, {"v3/ui/../../etc/passwd"}, set()))
        self.assertIsNone(host.Runner.ui_trace_inventory(self.root, {"v3/src/main.rs"}, set()))

    def test_tracer_is_written_into_the_mount(self):
        written = []
        def index_command(argv, **kwargs):
            mount = Path(argv[argv.index("--mount") + 1].split("src=", 1)[1].split(",", 1)[0])
            written.append((mount / ".ui-trace.cjs").read_text())
            return "ok", "[]"
        self.runner.index_command = index_command
        self.run_tests()
        self.assertEqual(written, [host.UI_TRACER])

    COMPLETE = "ℹ tests 2\nℹ suites 0\nℹ pass 1\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\nℹ duration_ms 9\n"

    def failing_run(self, summary=COMPLETE, traces=None):
        """index_command for a node run that completed with v3/ui/a.test.mjs failing."""
        def index_command(argv, **kwargs):
            self.calls.append(argv)
            error = RuntimeError("fixed command failed: " + summary + "\n✖ failing tests:\n\n"
                                 "test at v3/ui/a.test.mjs:1:1\n✖ a fails (1.5ms)\n")
            error.ui_traces = json.dumps([self.trace] if traces is None else traces)
            raise error
        return index_command

    def test_failed_run_records_its_passes_so_a_repeat_runs_only_the_failing_file(self):
        self.runner.index_command = self.failing_run()
        with self.assertRaises(RuntimeError):
            self.run_tests()
        # Another release changes a file the passed fixture never read before the repeat.
        self.write({"v3/ui/unrelated.js": "const other=9;"})
        self.runner.index_command = self.index_command
        repeat = self.run_tests()
        self.assertEqual(repeat["executed_tests"], ["v3/ui/a.test.mjs"])
        self.assertTrue(repeat["fixtures"]["v3/ui/b.test.mjs"].get("traced"))
        # An input the passed file read changes after the pass: it runs again.
        self.write({"v3/ui/page.html": "<p>changed after the pass</p>"})
        self.assertIn("v3/ui/b.test.mjs", self.run_tests()["executed_tests"])

    def test_incomplete_failed_run_records_nothing(self):
        # Cancelled tests, a summary that does not add up, or no summary (timeout, kill, memory) prove nothing.
        for summary in (self.COMPLETE.replace("cancelled 0", "cancelled 1"), self.COMPLETE.replace("pass 1", "pass 0"),
                        self.COMPLETE.replace("ℹ todo 0\n", ""), ""):
            with self.subTest(summary=summary):
                self.runner.index_command = self.failing_run(summary)
                self.write({"v3/ui/unrelated.js": "const other=" + str(len(self.calls)) + ";"})
                with self.assertRaises(RuntimeError):
                    self.run_tests()
                self.runner.index_command = self.index_command
                self.assertEqual(sorted(self.run_tests()["executed_tests"]), ["v3/ui/a.test.mjs", "v3/ui/b.test.mjs"])
                (self.root / "state").exists() and __import__("shutil").rmtree(self.root / "state")

    def test_a_file_without_its_own_trace_is_not_recorded_and_runs_again(self):
        # b.test.mjs is not in the failing list but left no trace: it may have crashed outside node's reporting.
        self.runner.index_command = self.failing_run(traces=[{**self.trace, "test": "/candidate/v3/ui/other.test.mjs"}])
        with self.assertRaises(RuntimeError):
            self.run_tests()
        self.runner.index_command = self.index_command
        self.assertEqual(sorted(self.run_tests()["executed_tests"]), ["v3/ui/a.test.mjs", "v3/ui/b.test.mjs"])

    def test_summary_must_add_up(self):
        self.assertTrue(host.Runner.ui_summary_complete("out\n" + self.COMPLETE))
        self.assertFalse(host.Runner.ui_summary_complete(self.COMPLETE.replace("ℹ tests 2", "ℹ tests 3")))
        self.assertFalse(host.Runner.ui_summary_complete("no summary"))

    def test_traces_compare_web_modules_without_release_stamps(self):
        # A release stamps every module import with one version over all web files, so any web change moves
        # the stamped bytes of every module; traces compare the plain bytes the fixtures actually run.
        def release(version, body="export const b=1;"):
            self.write({"v3/web/shell/version.js": "export const WEB_ASSET_VERSION='" + version + "';",
                        "v3/web/a.js": "import {b} from './b.js?v=" + version + "';", "v3/web/b.js": body,
                        "v3/web/vendor/lib.js": "import './x.js?v=" + version + "';"})
            return host.Runner.ui_trace_inventory(self.root, {"v3/web/a.js", "v3/web/shell/version.js", "v3/web/b.js"}, set())
        first = release("aaaaaaaaaaaa")
        self.assertEqual(release("bbbbbbbbbbbb"), first, "another web file's change moves only the stamps")
        self.assertNotEqual(release("cccccccccccc", "export const b=2;"), first, "a real change still differs")
        plain = host.release.web_unstamper(self.root / "v3/web")
        self.assertEqual(plain("vendor/lib.js", b"import './x.js?v=cccccccccccc';"), b"import './x.js?v=cccccccccccc';", "vendor stays as shipped")
        self.assertEqual(plain("shell/version.js", (self.root / "v3/web/shell/version.js").read_bytes()), b"export const WEB_ASSET_VERSION='dev';")


class BatchTests(unittest.TestCase):
    """12-30: a run that reached its time limit threw away the files that had passed (sidekick 1802 s, then all again)."""
    COMPLETE = TracedFixtureReuseTests.COMPLETE

    def setUp(self):
        self.case = case = TracedFixtureReuseTests("test_unread_change_reuses_the_traced_pass")
        case.setUp()
        self.addCleanup(case.doCleanups)
        self.names = ["v3/ui/t%d.test.mjs" % n for n in range(6)]
        shutil.rmtree(case.root / "v3")
        case.write({"v3/ui/a.js": "export const a=1;", **{name: "import './a.js'; // " + name for name in self.names}})
        self.plan = []  # what each container run does; "ok" once it is empty
        self.ran = []
        self.timeouts = []
        case.runner.index_command = self.index_command
        batch = patch.object(host, "UI_TEST_BATCH", 2)
        batch.start()
        self.addCleanup(batch.stop)

    def index_command(self, argv, timeout=None, **kwargs):
        self.ran.append([a.removeprefix("/candidate/") for a in argv if a.endswith(".test.mjs")])
        self.timeouts.append(timeout)
        step = self.plan.pop(0) if self.plan else "ok"
        if callable(step):
            step = step()
        if isinstance(step, BaseException):
            raise step
        return "ok", "[]"

    def failure(self, name, traced=()):
        error = RuntimeError("fixed command failed: ✖ t (1ms)\n" + self.COMPLETE + "\n✖ failing tests:\n\ntest at " + name
                             + ":1:1\n✖ t fails (1.5ms)\n  AssertionError\n")
        error.exit_code = 1
        error.ui_traces = json.dumps([{"test": "/candidate/" + t, "touched": [], "listed": [], "unsafe": ""} for t in traced])
        return error

    late = staticmethod(lambda: TimeoutError("fixed build task timeout after 7s; stage frontend_tests; last test reported: x"))

    def test_a_time_out_keeps_the_finished_runs_and_says_so(self):
        self.plan = ["ok", self.late()]
        with self.assertRaises(TimeoutError) as caught:
            self.case.run_tests()
        text = str(caught.exception)
        self.assertRegex(text, r"^fixed build task timeout after \d+s; stage frontend_tests; last test reported: x; "
                               r"2 page test files passed before that and are kept, 4 are left$")
        self.assertTrue(host.PAGE_TESTS_OUT_OF_TIME.match(text))
        self.ran.clear()
        self.assertEqual(self.names[2:], self.case.run_tests()["executed_tests"])
        self.assertEqual([self.names[2:4], self.names[4:]], self.ran)

    def test_failing_tests_do_not_stop_later_runs_and_are_named_together(self):
        self.plan = [self.failure(self.names[0], self.names[:2]), "ok", self.failure(self.names[5], self.names[4:])]
        with self.assertRaises(RuntimeError) as caught:
            self.case.run_tests()
        text = str(caught.exception)
        self.assertEqual([(self.names[0], "t fails"), (self.names[5], "t fails")], host.ui_publication_module.failing_tests(text))
        self.assertEqual([self.names[0], self.names[5]], host.ui_publication_module.failing_fixtures(text, self.names))
        self.assertEqual((1, []), (caught.exception.exit_code, caught.exception.ui_unfinished))
        self.assertEqual("test", host.failure_fields(caught.exception)["failure_kind"])
        self.assertEqual([self.names[0], self.names[5]], self.case.run_tests()["executed_tests"])

    def test_files_that_passed_on_the_sidekick_count_and_only_the_rest_run_here(self):
        def there(name, traced):
            error = self.failure(name, traced)
            error.ran_elsewhere = True
            return error
        self.plan = [there(self.names[0], self.names[:2])]
        proof = self.case.run_tests()
        self.assertEqual("passed", proof["status"])
        self.assertEqual([self.names[:2], self.names[:1], self.names[2:4], self.names[4:]], self.ran)
        # A file without a trace of its own is not proven: it runs here too. A failure here is the one that counts.
        self.case.write({"v3/ui/a.js": "export const a=2;"})
        self.ran.clear()
        self.plan = [there(self.names[0], self.names[:1]), self.failure(self.names[0], self.names[:2])]
        with self.assertRaises(RuntimeError) as caught:
            self.case.run_tests()
        self.assertEqual([self.names[:2]] * 2, self.ran[:2])
        self.assertFalse(getattr(caught.exception, "ran_elsewhere", False))

    def test_time_out_after_a_failure_names_the_failure_and_the_files_left(self):
        self.plan = [self.failure(self.names[1], self.names[:2]), self.late()]
        with self.assertRaises(RuntimeError) as caught:
            self.case.run_tests()
        self.assertEqual([(self.names[1], "t fails")], host.ui_publication_module.failing_tests(str(caught.exception)))
        self.assertEqual(self.names[2:], caught.exception.ui_unfinished)

    def test_a_run_that_says_nothing_about_its_files_ends_it(self):
        self.plan = [self.failure(self.names[0]), RuntimeError("UI tests exceeded memory budget")]
        with self.assertRaisesRegex(RuntimeError, "memory budget"):
            self.case.run_tests()
        self.assertEqual(2, len(self.ran))

    def test_the_runs_share_one_time_limit_that_only_uncounted_time_moves(self):
        clock = [1000.0]
        def spend(seconds, back=0):
            def step():
                clock[0] += seconds
                self.case.job["lease_until"] += 180  # the app renews its checks' leases all the time: no reason to run longer
                self.case.runner.job_context.uncounted += back
                return "ok"
            return step
        self.case.job.update(lease_until=5000, phase="frontend_tests")
        with patch.object(host.time, "monotonic", lambda: clock[0]):
            self.plan = [spend(100)]
            with self.assertRaisesRegex(TimeoutError, "^fixed build task timeout after 100s; stage frontend_tests; 2 page test files passed"):
                self.case.run_tests()
            self.assertEqual(1, len(self.ran))
            # A sidekick attempt of 90 s that did not count is given back.
            self.plan = [spend(100, 90)]
            self.timeouts.clear()
            self.assertEqual(4, len(self.case.run_tests()["executed_tests"]))
            self.assertEqual([120, 110], [round(t) for t in self.timeouts])

    def lanes(self, count=3, seconds=None):
        """Lanes in place of one row of runs, with the seconds of earlier runs."""
        self.case.config["scheduler"] = {**self.case.config["scheduler"], "page_test_lanes": count}
        self.case.runner.job_context = threading.local()
        self.case.runner.job_context.job = self.case.job
        if seconds:
            store = self.case.root / "state/ui-test-seconds"
            store.mkdir(parents=True, exist_ok=True)
            (store / "seconds.json").write_text(json.dumps(seconds))

    def test_lanes_run_the_groups_at_the_same_time(self):
        self.lanes()
        together = threading.Barrier(3, timeout=10)
        self.plan = [lambda: together.wait() and "ok" or "ok"] * 3
        proof = self.case.run_tests()
        self.assertEqual(sorted(self.names), sorted(proof["executed_tests"]))
        self.assertEqual(sorted(self.names), sorted(t for run in self.ran for t in run))
        self.assertEqual({"passed"}, set(proof["file_results"].values()))

    def test_groups_take_about_equal_time_and_the_slowest_goes_first(self):
        seconds = dict(zip(self.names, (10, 200, 10, 90, 100, 10)))
        with patch.object(host, "UI_TEST_BATCH", 40):
            groups = host.Runner.ui_groups(self.names, 3, seconds)
            self.assertEqual([self.names[1]], groups[0])
            self.assertEqual(sorted(self.names), sorted(t for g in groups for t in g))
            costs = [sum(seconds[t] for t in g) for g in groups]
            self.assertEqual(sorted(costs, reverse=True), costs)
            self.assertEqual([self.names], host.Runner.ui_groups(self.names, 1, seconds))  # one lane: as before
            self.assertEqual(1, len(host.Runner.ui_groups(self.names, 3, dict.fromkeys(self.names, 2))))  # short work is not split
        many = ["v3/web/%03d.test.mjs" % n for n in range(9)]
        groups = host.Runner.ui_groups(many, 3, {})  # never timed
        self.assertTrue(all(len(g) <= host.UI_TEST_BATCH for g in groups))
        self.assertEqual(many, sorted(t for g in groups for t in g))

    def test_a_failure_in_one_lane_keeps_what_the_others_passed(self):
        self.lanes(2)
        self.case.runner.index_command = lambda argv, **kwargs: self.answer(argv, self.names[3])
        with self.assertRaises(RuntimeError) as caught:
            self.case.run_tests()
        self.assertEqual([(self.names[3], "t fails")], host.ui_publication_module.failing_tests(str(caught.exception)))
        self.assertEqual([], caught.exception.ui_unfinished)
        self.case.runner.index_command = self.index_command
        self.assertEqual([self.names[3]], self.case.run_tests()["executed_tests"])

    def answer(self, argv, failing):
        batch = [a.removeprefix("/candidate/") for a in argv if a.endswith(".test.mjs")]
        self.ran.append(batch)
        if failing in batch:
            raise self.failure(failing, batch)
        return "ok", "[]"

    def test_a_late_lane_names_what_is_left_and_a_fault_ends_the_run(self):
        self.lanes(2)
        def late(argv, **kwargs):
            if self.names[0] in self.answer_batch(argv):
                raise self.late()
            return "ok", "[]"
        self.case.runner.index_command = late
        with self.assertRaisesRegex(TimeoutError, "^fixed build task timeout after"):
            self.case.run_tests()
        def fault(argv, **kwargs):
            raise PermissionError("host job stop requested") if self.names[0] in self.answer_batch(argv) else RuntimeError("no room")
        self.case.runner.index_command = fault
        with self.assertRaisesRegex(PermissionError, "stop requested"):
            self.case.run_tests()
        self.assertEqual([], list(self.case.root.glob("state/ui-test-mounts/*")))

    def test_a_lane_without_room_leaves_its_group_to_the_others(self):
        self.lanes(2)
        refused = threading.Event()
        def answer(argv, **kwargs):
            batch = self.answer_batch(argv)
            if threading.current_thread().name.startswith("page-tests-") and not refused.is_set():
                refused.set()
                raise host.resource_module.AdmissionTimeout("no room")
            refused.wait(10)
            self.ran.append(batch)
            return "ok", "[]"
        self.case.runner.index_command = answer
        self.assertEqual("passed", self.case.run_tests()["status"])
        self.assertEqual(sorted(self.names), sorted(t for run in self.ran for t in run))

    def test_without_room_for_any_lane_the_admission_error_is_raised(self):
        self.lanes(2)
        def full(argv, **kwargs):
            raise host.resource_module.AdmissionTimeout("no room")
        self.case.runner.index_command = full
        with self.assertRaises(host.resource_module.AdmissionTimeout):
            self.case.run_tests()

    def test_an_error_while_recording_waits_for_the_other_lane(self):
        self.lanes(2)
        inside, ended = threading.Event(), []
        def answer(argv, **kwargs):
            if threading.current_thread().name.startswith("page-tests-"):
                inside.set()
                time.sleep(0.3)
                mount = next(a for a in argv if "dst=/candidate" in a).split("src=")[1].split(",")[0]
                ended.append(Path(mount).is_dir())
            else:
                inside.wait(10)
            self.ran.append(self.answer_batch(argv))
            return "ok", "[]"
        self.case.runner.index_command = answer
        with patch.object(host, "record_ui_test", side_effect=OSError("disk full"), create=True), \
                patch.object(host.Runner, "record_ui_test", side_effect=OSError("disk full"), create=True), \
                self.assertRaisesRegex(OSError, "disk full"):
            self.case.run_tests()
        self.assertEqual([True], ended)
        self.assertEqual(2, len(self.ran))

    @staticmethod
    def answer_batch(argv):
        return [a.removeprefix("/candidate/") for a in argv if a.endswith(".test.mjs")]

    def test_the_seconds_of_each_file_are_kept_from_its_run(self):
        store = self.case.root / "state/ui-test-seconds"
        # Two at once: t0 100-110, t1 100-105, then t2 from 105 to 125 and t3 from 110 to 111.
        rows = [{"test": "/candidate/" + self.names[n], "began": 100, "ended": end} for n, end in enumerate((110, 105, 125, 111))]
        host.Runner.record_ui_seconds(store, rows, 2)
        self.assertEqual(dict(zip(self.names, (10, 5, 20, 1))), host.Runner.ui_file_seconds(store))
        host.Runner.record_ui_seconds(store, [{"test": "/candidate/" + self.names[0], "began": 0, "ended": 3}, {"test": 1}, None], 2)
        self.assertEqual(3, host.Runner.ui_file_seconds(store)[self.names[0]])
        self.assertEqual(20, host.Runner.ui_file_seconds(store)[self.names[2]])
        host.Runner.record_ui_seconds(store, [{"test": "/candidate/x", "touched": []}], 2)  # an older sidekick program
        self.assertEqual(4, len(host.Runner.ui_file_seconds(store)))
        (store / "seconds.json").write_text("broken")
        self.assertEqual({}, host.Runner.ui_file_seconds(store))

    def test_a_sidekick_run_names_its_failed_files_and_its_own_files_at_once(self):
        error = self.failure(self.names[0], self.names[:2])
        error.ran_elsewhere, error.ui_record = True, {"files_at_once": 3}
        self.plan = [error]
        with patch.object(host.Runner, "record_ui_seconds") as kept:
            self.assertEqual("passed", self.case.run_tests()["status"])
        self.assertEqual([self.names[0]], error.ui_record["failed_files"])
        self.assertEqual(3, kept.call_args_list[0].args[2])

    def test_the_waived_failure_of_one_run_leaves_the_others_plain(self):
        self.plan = [self.failure(self.names[0])]
        evidence = host.ui_policy_module.dependencies(self.case.files(), ["v3/ui/a.js"])
        evidence["ui_waivers"] = [{"test": self.names[0], "name": "t fails", "reason": "known"}]
        with patch.object(host, "CONFIG", self.case.config):
            result = host.Runner.validate_selected_tests(self.case.runner, "job", self.case.root, evidence)
        self.assertEqual("passed_with_waivers", result["status"])
        self.assertEqual({"waived", "passed"}, set(result["file_results"].values()))
        self.assertEqual([self.names[0]], self.case.run_tests()["executed_tests"])


@unittest.skipUnless(shutil.which("node"), "needs node")
class HungPageTestFileTests(unittest.TestCase):
    def test_a_file_that_never_ends_is_stopped_and_named_and_the_others_finish(self):
        # #598: an open browser held the whole run for its 404 s and no file was named.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertIn("}, 240000).unref();", host.UI_TRACER)
            (root / "trace.cjs").write_text(host.UI_TRACER.replace("240000", "1500").replace("'/candidate/'", json.dumps(folder + "/"))
                                            .replace("/tmp/ui-trace", folder + "/traces"))
            (root / "open.test.mjs").write_text("import test from 'node:test';test('done',()=>{});setInterval(()=>{},1000);")
            (root / "late.test.mjs").write_text("import test from 'node:test';test('a',()=>{});await new Promise(r=>setTimeout(r,300));test('late',()=>{});")
            env = {k: v for k, v in os.environ.items() if k != "NODE_TEST_CONTEXT"}
            done = subprocess.run(["node", "--test", "--test-reporter=spec", str(root / "open.test.mjs"), str(root / "late.test.mjs")],
                                  env={**env, "NODE_OPTIONS": "--require=" + str(root / "trace.cjs")}, capture_output=True, text=True, timeout=60)
            self.assertEqual(1, done.returncode, done.stdout + done.stderr)
            self.assertIn("late (", done.stdout)
            failed = done.stdout.rsplit("failing tests:", 1)[1]
            self.assertIn("open.test.mjs", failed)
            self.assertNotIn("late.test.mjs", failed)


@unittest.skipUnless(shutil.which("node"), "needs node")
class DeepListingTests(unittest.TestCase):
    def test_a_listing_of_everything_below_a_folder_names_every_folder(self):
        # 12-31: only the top folder was recorded, so a new nested file left a stale pass in use.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "web/a/b").mkdir(parents=True)
            (root / "web/c").mkdir()
            (root / "trace.cjs").write_text(host.UI_TRACER.replace("'/candidate/'", json.dumps(folder + "/"))
                                            .replace("/tmp/ui-trace", folder + "/traces"))
            for name, call in (("deep", "{recursive: true}"), ("flat", "{}")):
                (root / (name + ".test.mjs")).write_text(
                    "import test from 'node:test';import {readdir} from 'node:fs/promises';"
                    "test('lists',async()=>{await readdir(" + json.dumps(folder + "/web") + "," + call + ");});")
            env = {k: v for k, v in os.environ.items() if k != "NODE_TEST_CONTEXT"}
            subprocess.run(["node", "--test", str(root / "deep.test.mjs"), str(root / "flat.test.mjs")], check=True, capture_output=True,
                           env={**env, "NODE_OPTIONS": "--require=" + str(root / "trace.cjs")}, timeout=60)
            listed = {Path(row["test"]).name: {str(Path(p).relative_to(root)) for p in row["listed"]}
                      for row in (json.loads(p.read_text()) for p in (root / "traces").iterdir())}
            self.assertEqual({"web", "web/a", "web/a/b", "web/c"}, listed["deep.test.mjs"])
            self.assertEqual({"web"}, listed["flat.test.mjs"])

    def test_a_new_folder_directly_in_web_ends_the_reuse(self):
        case = TracedFixtureReuseTests("test_unread_change_reuses_the_traced_pass")
        case.setUp()
        self.addCleanup(case.doCleanups)
        case.write({"v3/web/old/a.css": "a{}", "v3/ui/b.test.mjs": "import fs from 'node:fs'; fs.readdirSync(variable,{recursive:true});"})
        case.trace = {**case.trace, "listed": ["/candidate/v3/web", "/candidate/v3/web/old"]}
        case.run_tests()
        self.assertIn("v3/ui/b.test.mjs", case.run_tests()["reused_tests"])
        case.write({"v3/web/new/bar.css": "b{}"})
        self.assertIn("v3/ui/b.test.mjs", case.run_tests()["executed_tests"])

    def test_only_tests_that_list_deep_lose_their_older_passes(self):
        for body, runs in (("fs.readFileSync(variable);", False), ("fs.readdirSync(variable,{recursive:true});", True)):
            with self.subTest(body=body):
                case = TracedFixtureReuseTests("test_unread_change_reuses_the_traced_pass")
                case.setUp()
                self.addCleanup(case.doCleanups)
                case.write({"v3/ui/b.test.mjs": "import fs from 'node:fs'; " + body})
                keys = []
                record = host.Runner.record_ui_trace
                with patch.object(host.Runner, "record_ui_trace", lambda store, key, *rest: (keys.append(key), record(store, key, *rest))):
                    case.run_tests()
                # The key the broker before this change used: the old tracer text, nothing about listings.
                old = host.UI_TRACER.replace(host.UI_DEEP_WALK, "").replace(host.UI_DEEP_CALL, "")
                self.assertNotIn("deep", old)
                real, asked = host.canonical, []
                with patch.object(host, "canonical", lambda value: (asked.append(value), real(value))[1]):
                    case.write({"v3/ui/unrelated.js": "const other=3;"})
                    self.assertIn("v3/ui/b.test.mjs", case.run_tests()["reused_tests"])
                tracers = {value["tracer"] for value in asked if isinstance(value, dict) and "tracer" in value}
                self.assertEqual({old}, tracers)
                traced = [value for value in asked if isinstance(value, dict) and value.get("test") == "v3/ui/b.test.mjs" and "policy" in value]
                self.assertTrue(traced and all(("deep_listing" in value) is runs for value in traced))
                self.assertEqual(1, len(set(keys)))


class ParallelFixtureFilesTests(unittest.TestCase):
    def test_serial_recipe_is_unchanged_and_parallel_scales_each_allowance(self):
        serial = host.release.ui_test_command("/m", "img", 1, 2, [], ["v3/ui/a.test.mjs"])
        self.assertEqual(serial, host.release.ui_test_command("/m", "img", 1, 2, [], ["v3/ui/a.test.mjs"], 1))
        for flag, value in {"--memory": "1g", "--pids-limit": "256", "--cpus": "1", "--shm-size": "256m"}.items():
            self.assertEqual(serial[serial.index(flag) + 1], value)
        self.assertIn("/tmp:rw,size=512m,mode=1777", serial)
        self.assertIn("--test-concurrency=1", serial)
        four = host.release.ui_test_command("/m", "img", 1, 2, [], ["v3/ui/a.test.mjs"], 4)
        for flag, value in {"--memory": "4g", "--pids-limit": "1024", "--cpus": "4", "--shm-size": "1024m"}.items():
            self.assertEqual(four[four.index(flag) + 1], value)
        self.assertIn("/tmp:rw,size=2048m,mode=1777", four)
        self.assertIn("--test-concurrency=4", four)

    def test_concurrency_setting_reaches_the_run_and_keeps_every_pass(self):
        """12-30: 4 to 2 voided every recorded pass, so releases ran all 270 files and ran out of time."""
        case = TracedFixtureReuseTests("test_unread_change_reuses_the_traced_pass")
        case.setUp()
        self.addCleanup(case.doCleanups)
        recipes = {}
        for n in (1, 4):
            case.config["scheduler"] = {**case.config["scheduler"], "ui_test_concurrency": n}
            case.write({"v3/ui/a.js": "export const a='" + str(n) + "';"})
            result = case.run_tests()
            recipes[n] = result["recipe"]
            self.assertIn("--test-concurrency=" + str(n), case.calls[-1])
            self.assertIn("v3/ui/a.test.mjs", result["executed_tests"])
        self.assertEqual(recipes[1], "node:experimental-vm-modules:test-concurrency=1:network-none:ui-trees-v1")
        self.assertEqual(recipes[4], recipes[1] + ":test-concurrency=4")
        case.config["scheduler"] = {**case.config["scheduler"], "ui_test_concurrency": 2}
        self.assertEqual([], case.run_tests()["executed_tests"])
        with patch.object(host, "UI_RECIPE_VERSION", 99):
            self.assertEqual(2, len(case.run_tests()["executed_tests"]))
        with patch.object(host, "UI_TRACER", host.UI_TRACER + "//"):
            self.assertEqual(2, len(case.run_tests()["executed_tests"]))

    def test_setting_is_bounded(self):
        policy = {**host._config_module.scheduler_defaults()}
        self.assertEqual(policy["ui_test_concurrency"], 1)
        for bad in (0, 9, "4"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                host._config_module.validate_tuning({**policy, "ui_test_concurrency": bad})

    def test_measured_container_keeps_traces_of_a_failed_run_and_swap_follows_memory(self):
        import threading
        calls = []
        def command(argv, **kwargs):
            calls.append(argv)
            if argv[:2] == ["docker", "exec"] and argv[3] == "node" and argv[4] == "-e":
                return '[{"test": "/candidate/v3/ui/b.test.mjs"}]'
            if argv[:2] == ["docker", "exec"]:
                raise RuntimeError("fixed command failed: ✖ failing tests:")
            return ""
        resources = types.SimpleNamespace(enabled=True, enter=lambda *a, **k: None, attached=lambda *a: None,
                                          lock=threading.Lock(), rows={})
        def request(value):
            if value["operation"] == "identity":
                return {"container_id": "a" * 64, "state": "created", "phase": "ui_test"}
            return {}
        resources.attached = lambda name, identity: resources.rows.setdefault(name, {})
        runner = host.Runner.__new__(host.Runner)
        runner.resources, runner.command, runner.resource_request = resources, command, request
        runner.job_context = types.SimpleNamespace(job={"job_id": "1" * 32, "phase": "frontend_tests"})
        runner.executor = types.SimpleNamespace(finish_phase=lambda *a: None, sidekick_ui=lambda *a: None)
        argv = host.release.ui_test_command("/m", "sha256:" + "1" * 64, 1, 2, [], ["v3/ui/a.test.mjs"], 4)
        config = {**host.CONFIG, "service_dir": str(Path(host.__file__).parent),
                  "scheduler": {**host.CONFIG.get("scheduler", {}), "component_indexing": True}}
        with patch.object(host, "CONFIG", config), self.assertRaises(RuntimeError) as caught:
            runner.index_command(argv, timeout=60, kind="ui_test", traces=True)
        self.assertIn("b.test.mjs", caught.exception.ui_traces)
        create = next(c for c in calls if c[:2] == ["docker", "create"])
        self.assertEqual(create[create.index("--memory-swap") + 1], "4g")
        # A clean pass on the sidekick is the run's result; nothing runs here.
        calls.clear()
        runner.executor.sidekick_ui = lambda *a: ("output", "[]")
        with patch.object(host, "CONFIG", config):
            self.assertEqual(runner.index_command(argv, timeout=60, kind="ui_test", traces=True), ("output", "[]"))
        self.assertEqual(calls, [])
        # An attempt that does not count leaves the run here the time that was left before it, unless it was revoked.
        entered = []
        def enter(name, job, *a, **k):
            entered.append(job["lease_until"] - host.time.time())
            raise PermissionError("stop here")
        resources.enter = enter
        for revoked, expected in ((False, 100), (True, -500)):
            job = runner.job_context.job = {"job_id": "1" * 32, "lease_until": host.time.time() + 100}
            def attempt(job, *a):
                job.update(revoked=revoked, lease_until=job["lease_until"] - 600)  # 600 s pass
                return None
            runner.executor.sidekick_ui = attempt
            with patch.object(host, "CONFIG", config), self.assertRaises(PermissionError):
                runner.index_command(argv, timeout=60, kind="ui_test", traces=True)
            self.assertAlmostEqual(entered[-1], expected, delta=5)
        # The time an attempt without a result and a wait for room took is told to the shared limit of a page-test run.
        clock = [1000.0]
        def attempt(job, *a):
            clock[0] += 90
        def enter(*a, **k):
            clock[0] += 30
        def create(*a, **k):
            raise RuntimeError("stop here")
        runner.executor.sidekick_ui, resources.enter, runner.job_context.uncounted = attempt, enter, 0.0
        with patch.object(host, "CONFIG", config), patch.object(host.time, "monotonic", lambda: clock[0]), \
                patch.object(runner, "command", create), contextlib.suppress(RuntimeError):
            runner.index_command(argv, timeout=60, kind="ui_test", traces=True)
        self.assertEqual(runner.job_context.uncounted, 120)


if __name__ == "__main__":
    unittest.main()
