import importlib.util
import types
import unittest
from pathlib import Path
from unittest.mock import patch

PATH = Path(__file__).resolve().parents[1] / "build-service/host.py"
spec = importlib.util.spec_from_file_location("python_test_notice_host", PATH)
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)

SEP = "=" * 70
DASH = "-" * 70


def block(kind, name, where, body):
    return "%s\n%s: %s (%s)\n%s\n%s\n" % (SEP, kind, name, where, DASH, body)


LOG = ("test_a ... ok\n"
       + block("ERROR", "test_old", "test_mod.Old.test_old",
               "Traceback (most recent call last):\nValueError: release mount input unavailable")
       + block("FAIL", "test_new", "test_mod.New.test_new",
               "Traceback (most recent call last):\nAssertionError: None != 'reason'\n" + "\\x00" * 2000)
       + DASH + "\nRan 3 tests in 0.1s\n\nFAILED (failures=1, errors=1)\n")


class FailureNoticeTests(unittest.TestCase):
    def test_new_failure_error_comes_first_and_binary_runs_collapse(self):
        report = host.python_failure_report(LOG, ["test_mod.New.test_new"], ["test_mod.Old.test_old"])
        self.assertTrue(report.startswith("FAIL: test_new"))
        self.assertIn("AssertionError: None != 'reason'", report)
        self.assertIn("x 2000]", report)
        self.assertNotIn("\\x00\\x00\\x00\\x00", report)
        self.assertLess(report.index("test_new"), report.index("release mount input unavailable"))
        self.assertIn("(also failing on published source)", report)
        self.assertLessEqual(len(report), 3000)

    def test_raw_control_bytes_are_escaped(self):
        self.assertEqual(host.readable_log("a\x00b"), "a\\x00b")
        self.assertIn("x 50]", host.readable_log("\x00" * 50))

    def test_without_blocks_the_log_tail_is_used(self):
        self.assertEqual(host.python_failure_report("boom", ["x"], []), "boom")


SERVICE = next(c for c in vars(host).values() if isinstance(c, type) and hasattr(c, "_base_behind_report"))


class BaseBehindTests(unittest.TestCase):
    def report(self, task_files, live_extra, jobs=None, since=None):
        base = {"v3/web/a.js": ("f", b"old")}
        live = {**base, **live_extra}
        blobs = {"live": live, "base": base, "task": {**base, **task_files}}
        me = types.SimpleNamespace(jobs=jobs or {}, _job_promoted=lambda job: True)
        with patch.object(host.release, "entries", side_effect=lambda blob, digest: blobs[blob]), \
                patch.object(host.release, "inspection_path", return_value=False):
            return SERVICE._base_behind_report(me, "live", "base", "task", list(task_files), since)

    def test_only_releases_after_the_task_began_count(self):
        task = {"v3/web/a.js": ("f", b"import './panel.js'")}
        live = {"v3/src/chat/panel.js": ("f", b"new")}
        job = lambda at: {"j": {"job_id": "j", "task_id": "t", "finished_at": at, "changed_paths": ["v3/src/chat/panel.js"]}}
        self.assertIsNone(self.report(task, live, job(100), since=200))
        self.assertEqual(self.report(task, live, job(300), since=200)["releases_total"], 1)

    def test_file_list_is_capped_with_the_total(self):
        changed = {"v3/web/x%d.js" % i: ("f", b"new") for i in range(30)}
        result = self.report({"v3/web/a.js": ("f", b"edit")}, changed)
        self.assertEqual(result["total"], 30)
        self.assertEqual(len(result["files"]), 10)
        self.assertEqual(result["releases_total"], 0)

    def test_build_service_edits_do_not_match_app_paths_by_name(self):
        task = {"v3/build-service/host.py": ("f", b"serves chat.css and panel.js")}
        result = self.report(task, {"v3/web/chat/chat.css": ("f", b"new")})
        self.assertIsNone(result)

    def test_a_markdown_mention_does_not_count(self):
        task = {"v3/docs/notes.md": ("f", b"see src/chat/panel.js and panel.js")}
        self.assertIsNone(self.report(task, {"v3/src/chat/panel.js": ("f", b"new")}))

    def test_a_bare_name_stem_does_not_count(self):
        task = {"v3/web/a.js": ("f", b"open the panel here")}
        self.assertIsNone(self.report(task, {"v3/src/chat/panel.js": ("f", b"new")}))

    def test_a_full_filename_in_code_counts(self):
        task = {"v3/web/a.js": ("f", b"import './panel.js'")}
        self.assertIsNotNone(self.report(task, {"v3/src/chat/panel.js": ("f", b"new")}))


class BrokerModuleFileTests(unittest.TestCase):
    def test_a_broker_run_from_a_file_descriptor_reads_siblings_from_the_module_root(self):
        with patch.object(host, "__file__", "/proc/self/fd/7"):
            path = host._broker_module_file("lifecycle.py")
        self.assertEqual(path, host._module_root / "lifecycle.py")
        self.assertTrue(path.is_file())

    def test_a_broker_run_from_its_file_reads_siblings_beside_it(self):
        self.assertEqual(host._broker_module_file("lifecycle.py").name, "lifecycle.py")
        self.assertTrue(host._broker_module_file("lifecycle.py").is_file())


class QueueBusyTests(unittest.TestCase):
    def test_busy_refusal_names_the_running_job_and_the_wait_call(self):
        me = types.SimpleNamespace(active="job-main-1", active_ui="job-ui-2", jobs={}, work={})
        text = str(SERVICE._queue_busy_error(me))
        self.assertTrue(text.startswith("release queue must be idle"))
        self.assertIn("job-main-1 (task unknown", text)
        self.assertIn("job-ui-2 (task unknown", text)
        self.assertIn("action=wait", text)

    def test_uncertain_publication_refusal_names_the_job_and_working_choices(self):
        def broker(operation):
            job = {"job_id": "job-u-1", "operation": operation}
            return types.SimpleNamespace(_unresolved_releases=lambda current=None: [job])
        text = str(SERVICE._unresolved_release_error(broker("build_deploy")))
        self.assertIn("job-u-1", text)
        self.assertIn("reconcile=adopt", text)
        self.assertNotIn("mark_not_installed", text)
        hot = next(iter(SERVICE.__init__.__globals__["HOT_OPERATIONS"]))
        self.assertIn("mark_not_installed", str(SERVICE._unresolved_release_error(broker(hot))))
        empty = types.SimpleNamespace(_unresolved_releases=lambda current=None: [])
        self.assertIsNone(SERVICE._unresolved_release_error(empty))


if __name__ == "__main__":
    unittest.main()
