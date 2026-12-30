"""Broker fixes of 12-22 (issue triage): source files over 1 MiB, clear refusals, log pages and draft search arguments."""
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest

import test_admin_build as fixtures
from test_admin_build import context, host
import test_build_service  # modules, not classes: unittest would collect an imported class's tests here again
import test_scheduler_broker

MIB = 1024 * 1024
LINE = "value = 'padding padding padding padding padding padding padding'\n"
BIG = LINE * (MIB // len(LINE) + 2000) + "needle_at_the_end = 1\n"
HUGE = LINE * (4 * MIB // len(LINE) + 10) + "needle_in_huge = 1\n"


class DraftFileTests(unittest.TestCase):
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.runner.blob = context(extra={
            "v3/Cargo.toml": '[package]\nname = "webagent-v3"\n', "v3/build-service/big.py": BIG, "v3/docs/huge.md": HUGE, "v3/docs/a.md": "needle " + "x" * 700 + "\n",
            "v3/src/sample.rs": "fn needle() {}\n", "v3/src/deep/er.rs": "// needle\n", "v3/docs/bin.md": "needle\0\n"})

    def read(self, task, path, **extra):
        return self.call("file_read", {"task_id": task, "path": path, **extra})

    def search(self, task, query, **extra):
        return self.call("file_search", {"task_id": task, "query": query, **extra})

    def test_a_file_over_one_mib_is_searched_read_and_edited(self):
        task = "big-file-task"
        for regex in (False, True):
            found = self.search(task, "needle_at_the_end", path="build-service", regex=regex)
            self.assertEqual([m["path"] for m in found["matches"]], ["build-service/big.py"])
            self.assertNotIn("skipped", found)
        line = found["matches"][0]["line"]
        page = self.read(task, "build-service/big.py", offset=line, limit=1)
        self.assertEqual(page["lines"], ["needle_at_the_end = 1"])
        result = self.call("file_edit", {"task_id": task, "path": "build-service/big.py", "old_text": "needle_at_the_end = 1",
                                         "new_text": "needle_at_the_end = 2", "request_id": "big-edit-01"})
        self.assertEqual(result["status"], "success")
        tree = Path(next(iter(self.broker.work.values()))["workspace_path"])
        self.assertTrue((tree / "build-service/big.py").read_text().endswith("needle_at_the_end = 2\n"))
        # Dropping the change restores the live text, over 1 MiB too.
        dropped = self.call("file_write", {"task_id": task, "path": "build-service/big.py", "delete": True,
                                           "request_id": "big-drop-01", "expected_inputs_sha256": result["workspace_inputs_sha256"]})
        self.assertEqual(dropped["status"], "success")
        self.assertEqual((tree / "build-service/big.py").read_text(), BIG)

    def test_a_search_names_the_files_it_skipped_and_edits_name_the_limit(self):
        task = "huge-file-task"
        for regex in (False, True):
            found = self.search(task, "needle_in_huge", path="docs", regex=regex)
            self.assertEqual(found["matches"], [])
            self.assertEqual({r["path"]: r["reason"] for r in found["skipped"]},
                             {"docs/huge.md": "over the size limit", "docs/bin.md": "binary"})
            self.assertIn("docs/huge.md", found["warning"])
        with self.assertRaisesRegex(ValueError, "4 MiB.*docs/huge.md is %d bytes" % len(HUGE)):
            self.read(task, "docs/huge.md")
        with self.assertRaisesRegex(ValueError, "4 MiB.*docs/huge.md is %d bytes" % len(HUGE)):
            self.call("file_edit", {"task_id": task, "path": "docs/huge.md", "old_text": "needle_in_huge", "new_text": "x",
                                    "request_id": "huge-edit-01"})

    def test_search_takes_file_glob_and_full_lines(self):
        task = "glob-search-task"
        paths = lambda **extra: sorted({m["path"] for m in self.search(task, "needle", **extra)["matches"]})
        for regex in (False, True):
            self.assertEqual(paths(file_glob="*.rs", regex=regex), ["src/deep/er.rs", "src/sample.rs"])
        self.assertEqual(paths(file_glob="src/**/*.rs"), ["src/deep/er.rs", "src/sample.rs"])
        self.assertEqual(paths(file_glob="deep/*.rs", path="src"), ["src/deep/er.rs"])
        self.assertEqual(paths(file_glob="{a,sample}.{md,rs}"), ["docs/a.md", "src/sample.rs"])
        none = self.search(task, "needle", file_glob="*.toml", path="src")
        self.assertEqual(none["matches"], [])
        self.assertIn("nothing was searched", none["warning"])
        # Root files are searched too; before, only folders were, so a glob naming one found nothing.
        self.assertEqual([m["path"] for m in self.search(task, "[package]", file_glob="Cargo.toml")["matches"]], ["Cargo.toml"])
        for regex in (False, True):
            width = lambda **extra: len(self.search(task, "needle", path="docs/a.md", regex=regex, **extra)["matches"][0]["text"])
            self.assertEqual((width(), width(full_lines=True)), (host.DRAFT_SEARCH_LINE, 707))
        with self.assertRaisesRegex(ValueError, "file_glob must be"):
            self.search(task, "needle", file_glob="a\\b")
        with self.assertRaisesRegex(ValueError, "more than 64"):
            self.search(task, "needle", file_glob="{a,b}" * 7)

    def test_a_refused_search_names_the_argument_and_its_limit(self):
        """#449: one opaque "bounded task search required" for every wrong argument; the draft limit was 120, the app's 200."""
        task = "named-search-task"
        self.assertEqual(self.search(task, "n" * 500)["matches"], [])  # 500 is allowed (#583)
        with self.assertRaisesRegex(ValueError, "query is 501 characters, 1 to 500 allowed"):
            self.search(task, "n" * 501)
        with self.assertRaisesRegex(ValueError, "query must be one line"):
            self.search(task, "a\nb")
        with self.assertRaisesRegex(ValueError, "limit must be a whole number from 1 to 50"):
            self.search(task, "needle", limit=0)

    def test_a_path_outside_the_source_tree_is_named_as_such(self):
        self.read("outside-tree-task", "docs/a.md")
        for call in (lambda: self.read("outside-tree-task", "AGENTS.md"),
                     lambda: self.search("outside-tree-task", "x", path="AGENTS.md"),
                     lambda: self.call("file_edit", {"task_id": "outside-tree-task", "path": "AGENTS.md", "old_text": "a",
                                                     "new_text": "b", "request_id": "outside-edit"})):
            with self.assertRaisesRegex(ValueError, "AGENTS.md is outside the broker source tree"):
                call()
        with self.assertRaisesRegex(ValueError, "source file does not exist: docs/none.md"):
            self.read("outside-tree-task", "docs/none.md")

    def test_an_empty_log_names_the_failure_and_the_last_page_can_be_asked_for(self):
        job_id = self.wait(self.build())["job_id"]
        job = self.broker.jobs[job_id]
        page = lambda **extra: self.call("build_work", {"action": "status", "job_id": job_id, "detail": "log", **extra})
        job.update(status="failed", log="", failure_line="assertion failed: left == right")
        self.assertIn("assertion failed: left == right", page()["note"])
        self.assertIn("detail=tests", page()["note"])
        job.update(status="completed")
        self.assertEqual(page()["note"], "This job stored no log.")
        job.update(status="running")
        self.assertEqual(page()["note"], "This job has no log yet.")
        job.update(status="failed", log="start\n" + "x" * 9000 + "\nthe end")
        first = page()
        self.assertTrue(first["log"].startswith("start"))
        last = page(offset=-1)
        self.assertTrue(last["log"].endswith("the end"))
        self.assertEqual((last["offset"], last["next_offset"]), (first["last_page_offset"], None))
        with self.assertRaisesRegex(ValueError, "Invalid detail offset"):
            self.call("build_work", {"action": "status", "job_id": job_id, "detail": "phases", "offset": -1})

    build = fixtures.BuildTests.build
    wait = fixtures.BuildTests.wait


class TaskStateTests(unittest.TestCase):
    tearDown = test_scheduler_broker.SchedulerBrokerTests.tearDown
    call = test_scheduler_broker.SchedulerBrokerTests.call
    begin = test_scheduler_broker.SchedulerBrokerTests.begin
    write = test_scheduler_broker.SchedulerBrokerTests.write

    def setUp(self):
        test_scheduler_broker.SchedulerBrokerTests.setUp(self)

    def failed(self, label):
        """An own task closed by a failed release, its draft kept."""
        item = self.begin(label)
        self.write(item, "README.md", "failed draft text\n")
        job_id = "f0000000-0000-4000-8000-000000000001"
        self.broker.jobs[job_id] = {"job_id": job_id, "status": "failed", "operation": "build_deploy", "phase": "finished",
                                    "task_id": label, "ownership_id": item["key"], "effects_started": False}
        item.update(status="closed", job_id=job_id)
        return item, job_id

    def test_a_failed_release_leaves_its_draft_readable_but_not_writable(self):
        self.failed("failed-read-task")
        read = self.call("file_read", {"task_id": "failed-read-task", "path": "README.md"})
        self.assertEqual(read["lines"], ["failed draft text"])
        self.assertIn("read only", read["draft_state"])
        for regex in (False, True):
            found = self.call("file_search", {"task_id": "failed-read-task", "query": "failed draft", "path": "README.md", "regex": regex})
            self.assertEqual(len(found["matches"]), 1)
        with self.assertRaisesRegex(ValueError, "Reopen it with build_work action=reopen"):
            self.call("file_edit", {"task_id": "failed-read-task", "path": "README.md", "old_text": "failed", "new_text": "x",
                                    "request_id": "failed-edit-01"})
        self.assertEqual(self.call("file_read", {"task_id": "failed-read-task", "path": "README.md"})["lines"], ["failed draft text"])

    def test_a_draft_closed_by_a_completed_release_is_still_refused(self):
        item, job_id = self.failed("completed-read-task")
        self.broker.jobs[job_id]["status"] = "completed"
        with self.assertRaisesRegex(ValueError, "no longer open"):
            self.call("file_read", {"task_id": "completed-read-task", "path": "README.md"})

    def test_a_refused_suspend_names_the_job_and_the_way_out(self):
        item, job_id = self.failed("suspend-blocked")
        suspend = lambda: self.call("build_work", {"action": "suspend", "task_id": "suspend-blocked"})
        with self.assertRaisesRegex(ValueError, job_id + ".*action=reopen.*Then suspend it; or abandon"):
            suspend()
        item.update(status="open")
        self.broker.jobs[job_id].update(status="running", operation="check")
        with self.assertRaisesRegex(ValueError, "check job " + job_id + " is running.*action=cancel job_id=" + job_id):
            suspend()
        self.broker.jobs[job_id].update(status="cancelled")
        self.assertTrue(suspend()["suspended"])

    def test_a_check_on_an_old_digest_is_told_the_current_one_and_the_changes(self):
        item = self.begin("stale-check-task")
        old = self.call("file_read", {"task_id": "stale-check-task", "path": "README.md"})["workspace_inputs_sha256"]
        self.write(item, "README.md", "changed\n")
        new = self.call("file_read", {"task_id": "stale-check-task", "path": "README.md"})["workspace_inputs_sha256"]
        self.assertNotEqual(old, new)
        with self.assertRaisesRegex(ValueError, "Stale task source inputs.*" + new + ".*README.md"):
            self.call("build_work", {"action": "check", "task_id": "stale-check-task", "check": "check", "expected_inputs_sha256": old})
        self.assertEqual(self.broker.jobs, {})

    def test_a_check_whose_draft_changed_while_it_ran_names_the_changed_files(self):
        item = self.begin("stale-running-task")
        digest = self.call("file_read", {"task_id": "stale-running-task", "path": "README.md"})["workspace_inputs_sha256"]
        root = Path(item["workspace_path"]).parent
        blob = host.release.snapshot(root, host.TASK_CONTEXT, host.context_digest)
        self.write(item, "README.md", "edited while the check ran\n")
        now = host.release.snapshot(root, host.TASK_CONTEXT, host.context_digest)
        job = {"job_id": "f0000000-0000-4000-8000-000000000002", "task_id": "stale-running-task", "operation": "check", "status": "queued",
               "lease_until": host.time.time() + 600, "log": "", "inputs_sha256": digest, "user_id": self.trusted["user_id"],
               "workspace": item.get("workspace"), "created_at": host.time.time()}
        self.broker.jobs[job["job_id"]] = job
        self.broker._execute_check(job, item, root, blob, digest, "check", 60, host.threading.Event())
        self.assertEqual(job["status"], "stale")
        self.assertEqual(job["reason"], "Task changed during check: README.md changed since it was sent; the draft's digest is now "
                         + host.context_digest(now)[0])

    def test_status_takes_target_task_id(self):
        self.begin("status-target-a")
        self.begin("status-target-b")
        read = lambda **args: self.call("build_work", {"action": "status", **args})
        self.assertEqual(read(target_task_id="status-target-a"), read(task_id="status-target-a"))
        self.assertEqual([row["task_id"] for row in read(broker_id="status-target-b", target_task_id="status-target-a")["own"]], ["status-target-a"])
        with self.assertRaisesRegex(ValueError, "not both"):
            read(task_id="status-target-b", target_task_id="status-target-a")

    def test_a_crate_check_outside_the_workspace_is_refused_before_a_job_exists(self):
        # Only the crate rule is under test: the refusal must come before any job is stored.
        item = self.begin("crate-refused-task")
        tree = Path(item["workspace_path"])
        self.write(item, "Cargo.toml", '[workspace]\nexclude = ["abilities/x"]\n')
        self.write(item, "abilities/x/Cargo.toml", '[package]\nname = "x"\n')
        self.write(item, "abilities/x/src/lib.rs", "pub fn a() {}\n")
        self.assertTrue((tree / "abilities/x/src/lib.rs").is_file())
        self.broker.resources.enabled = True
        try:
            digest = self.call("file_read", {"task_id": "crate-refused-task", "path": "Cargo.toml"})["workspace_inputs_sha256"]
            with self.assertRaisesRegex(ValueError, "abilities/x is outside the workspace; use check=check and check=test"):
                self.call("build_work", {"action": "check", "task_id": "crate-refused-task", "check": "crate", "expected_inputs_sha256": digest})
        finally:
            self.broker.resources.enabled = False
        self.assertEqual(self.broker.jobs, {})


class SuspendedNoticeTests(unittest.TestCase):
    setUp = test_build_service.DraftRemergeTests.setUp
    tearDown = test_build_service.DraftRemergeTests.tearDown
    call = test_build_service.DraftRemergeTests.call
    begin = test_build_service.DraftRemergeTests.begin
    write = test_build_service.DraftRemergeTests.write
    publish = test_build_service.DraftRemergeTests.publish
    land = test_build_service.DraftRemergeTests.land
    _base = test_build_service.DraftRemergeTests._base

    def conflicts(self, item):
        return [n.get("passive", False) for n in self.posted if n["to_task"] == item["task_id"] and "same lines as your draft" in n["text"]]

    def test_the_overlap_notice_wakes_an_active_task_and_not_a_suspended_one(self):
        active, suspended, resumed = self.begin("notice-active"), self.begin("notice-suspended"), self.begin("notice-resumed")
        docs_only, released = self.begin("notice-docs-only"), self.begin("notice-released")
        for item in (active, suspended, resumed, docs_only):
            self.write(item, "docs/r.md", "a\n%s\nc\nd\ne\n" % item["task_id"])
        for item in (suspended, resumed, docs_only):
            self.write(item, "README.md", item["task_id"] + "\n")
            self.call("build_work", {"action": "suspend", "task_id": item["task_id"]})
        self.write(resumed, "README.md", "back at work\n")
        self.write(docs_only, "docs/r.md", "a\nstill at work\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nLIVE\nc\nd\ne\n")
        self.land(released, "docs/r.md")
        self.assertEqual((self.conflicts(active), self.conflicts(suspended), self.conflicts(resumed),
                          self.conflicts(docs_only)), ([False], [True], [False], [False]))


class FixedHelperTests(unittest.TestCase):
    def test_a_filter_ending_in_colons_matches_every_test_below_it(self):
        argv = host.executor_module.test_run_argv
        self.assertNotIn("--exact", argv("tools::,engine::runs::one"))
        self.assertNotIn("--exact", argv("tools::"))
        self.assertIn("--exact", argv("tools::one,engine::runs::one"))
        self.assertIn("--exact", argv("tools::one", 1, ["tools::one"]))
        self.assertIn("--test-threads=8", argv("tools", 8))  # a single filter runs side by side as well

    def test_the_installer_takes_a_broker_file_as_large_as_a_draft_may_hold(self):
        spec = importlib.util.spec_from_file_location("fixes_install", Path(host.__file__).with_name("install.py"))
        install = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(install)
        self.assertEqual(install.MAX_MODULE_FILE, host.SOURCE_TEXT_LIMIT)
        import os
        with tempfile.TemporaryDirectory() as folder:
            Path(folder, "host.py").write_text("#" * (3 * MIB))
            parent = os.open(folder, os.O_RDONLY | os.O_DIRECTORY)
            try:
                body = install.read_regular(parent, "host.py", install.MAX_MODULE_FILE)
            finally:
                os.close(parent)
        self.assertEqual(hashlib.sha256(body).hexdigest(), hashlib.sha256(b"#" * (3 * MIB)).hexdigest())


if __name__ == "__main__":
    unittest.main()
