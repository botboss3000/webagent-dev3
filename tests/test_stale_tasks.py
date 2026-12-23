"""Stale broker tasks (#398, build-service/README.md "Stale tasks"): real task trees, archives and git patches on disk."""
import json
import subprocess
import time
import unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures
host = fixtures.host
DAY = 86400


class StaleTaskTests(unittest.TestCase):
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.runner.blob = fixtures.context(extra={"v3/README.md": "released\n", "v3/src/a.txt": "a\n"})
        self.policy({})

    def policy(self, extra):
        (self.broker.work_dir / "leftover-notice-policy.json").write_text(json.dumps({"stale_after_seconds": DAY, "mode": "on", **extra}))

    def begin(self, task_id):
        task = self.call("v3_build_work", {"action": "begin", "task_id": task_id, "summary": "fixture " + task_id, "mode": "isolated"})
        key = next(k for k, item in self.broker.work.items() if item["task_id"] == task_id)
        return Path(task["workspace_path"]), key, self.broker.work[key]

    def prune(self, days):
        with patch.object(self.broker, "_draft_notice") as notice:
            result = self.broker.prune_stale_tasks(now=time.time() + days * DAY)
        self.notices = [call.args[1] for call in notice.call_args_list]
        self.passive = [call.kwargs.get("passive") for call in notice.call_args_list]
        return {row["task"]: row for row in result["tasks"]}

    def row(self, key):
        return self.broker.scheduler.store.get(key)

    def give_claims(self, key, scopes):
        store = self.broker.scheduler.store
        with store.transaction() as db:
            store.update(db, store.get(key, db), state="orphaned", scopes=scopes)

    def archives(self):
        root = self.broker.work_dir / "archived-tasks"
        return sorted(p for p in root.iterdir() if not p.name.startswith(".")) if root.is_dir() else []

    def test_no_edits_closes_at_once_when_stale(self):
        _, key, item = self.begin("quiet-task")
        self.assertNotIn("quiet-task", self.prune(0.5))  # not stale yet
        rows = self.prune(1.1)
        self.assertEqual((rows["quiet-task"]["action"], rows["quiet-task"]["reason"]), ("close", "no edits"))
        self.assertEqual(item["status"], "abandoned")
        self.assertEqual(self.row(key)["state"], "abandoned")
        self.assertEqual(self.passive, [True])

    def test_edits_already_published_close(self):
        tree, key, item = self.begin("published")
        (tree / "README.md").write_text("now live\n")
        self.runner.blob = fixtures.context(extra={"v3/README.md": "now live\n", "v3/src/a.txt": "a\n"})
        rows = self.prune(1.1)
        self.assertEqual(rows["published"]["reason"], "every edit is already in the published source")
        self.assertEqual(item["status"], "abandoned")

    def test_unpublished_edits_kept_then_archived_verified_and_restored(self):
        tree, key, item = self.begin("unique-work")
        (tree / "README.md").write_text("unique change\n")
        (tree / "src" / "new.bin").write_bytes(b"\x00\x01binary")
        (tree / "src" / "a.txt").unlink()
        item["last_activity_at"] = time.time()
        rows = self.prune(3)
        self.assertEqual(rows["unique-work"]["action"], "keep")
        self.assertEqual(item["status"], "open")
        self.assertEqual(self.archives(), [])
        rows = self.prune(8)
        self.assertEqual(rows["unique-work"]["action"], "archive")
        [folder] = self.archives()
        meta = json.loads((folder / "meta.json").read_text())
        self.assertEqual(meta["changed_paths"], ["v3/README.md", "v3/src/a.txt", "v3/src/new.bin"])
        self.assertTrue((folder / "verified.json").is_file() and (folder / "baseline.tar").is_file())
        self.assertEqual(item["status"], "abandoned")
        self.assertEqual(item["archived"]["id"], folder.name)
        self.assertFalse(tree.exists())  # working copy freed only after the verified archive
        self.assertIn("buildctl restore-task " + folder.name, self.notices[0])
        listed = self.call("v3_build_leftovers", trusted=dict(self.trusted, local_caller=True))
        self.assertEqual(listed["archived_tasks"][0]["id"], folder.name)
        self.assertEqual(listed["stale_tasks"]["tasks"][0]["action"], "archive")
        # Restore: a new open task whose tree holds the archived edits.
        restored = self.call("v3_build_task_restore", {"archive_id": folder.name}, trusted=dict(self.trusted, local_caller=True))
        self.assertTrue(restored["restored"], restored)
        self.assertEqual(restored["task_id"], "unique-work-r1")
        new = Path(restored["workspace_path"])
        self.assertEqual((new / "README.md").read_text(), "unique change\n")
        self.assertEqual((new / "src" / "new.bin").read_bytes(), b"\x00\x01binary")
        self.assertFalse((new / "src" / "a.txt").exists())
        self.assertEqual(json.loads((folder / "meta.json").read_text())["restored_as"], "unique-work-r1")
        with self.assertRaises(PermissionError):
            self.call("v3_build_task_restore", {"archive_id": folder.name})
        with self.assertRaises(ValueError):
            self.call("v3_build_task_restore", {"archive_id": "../x"}, trusted=dict(self.trusted, local_caller=True))

    def test_crash_between_archive_and_close_finishes_on_next_pass(self):
        tree, key, item = self.begin("crashy-task")
        (tree / "README.md").write_text("unpublished\n")
        with patch.object(self.broker, "mark_abandoned", side_effect=RuntimeError("power cut")):
            rows = self.prune(8)
        self.assertEqual(rows["crashy-task"]["action"], "keep")  # the error left it alone
        [folder] = self.archives()
        self.assertTrue((folder / "verified.json").is_file())
        self.assertTrue(tree.is_dir())  # not freed: the task was not closed
        self.assertEqual(item["status"], "open")
        rows = self.prune(8)
        self.assertEqual(rows["crashy-task"]["action"], "archive")
        self.assertEqual(self.archives(), [folder])  # the same verified archive, not a second one
        self.assertEqual(item["status"], "abandoned")
        self.assertFalse(tree.exists())

    def test_crash_before_verified_leaves_no_archive_and_keeps_the_copy(self):
        tree, key, item = self.begin("unverified")
        (tree / "README.md").write_text("unpublished\n")
        with patch.object(self.broker, "_stale_verify", side_effect=ValueError("does not apply")):
            rows = self.prune(8)
        self.assertEqual(rows["unverified"]["action"], "keep")
        self.assertEqual(self.archives(), [])
        self.assertEqual(list((self.broker.work_dir / "archived-tasks").iterdir()), [])  # no partial folder left
        self.assertTrue(tree.is_dir())
        self.assertEqual(item["status"], "open")

    def test_session_gone_releases_claims_after_a_day_and_keeps_the_draft(self):
        tree, key, item = self.begin("gone-task")
        (tree / "README.md").write_text("unpublished\n")
        self.give_claims(key, ["path:v3/README.md"])
        item["last_activity_at"] = time.time() + 1.5 * DAY
        rows = self.prune(2)
        self.assertEqual(rows["gone-task"]["action"], "release_claims")
        self.assertEqual(self.row(key)["scopes"], [])
        self.assertEqual(self.row(key)["state"], "waiting")
        self.assertEqual(item["status"], "open")
        self.assertTrue(tree.is_dir())

    def test_report_mode_changes_nothing(self):
        tree, key, item = self.begin("reported")
        (tree / "README.md").write_text("unpublished\n")
        self.policy({"mode": "report"})
        rows = self.prune(8)
        self.assertEqual(rows["reported"]["action"], "archive")
        self.assertNotIn("done", rows["reported"])
        self.assertEqual((item["status"], self.archives(), self.notices), ("open", [], []))
        self.assertTrue(tree.is_dir())
        report = json.loads((self.broker.work_dir / "stale-task-report.json").read_text())
        self.assertEqual(report["mode"], "report")

    def test_left_alone(self):
        tree, key, item = self.begin("kept-task")
        self.policy({"keep": ["kept-task"]})
        self.assertEqual(self.prune(8)["kept-task"]["reason"], "marked keep")
        self.policy({})
        item["job_id"] = host.PINNED_JOB
        self.assertTrue(self.prune(8)["kept-task"]["reason"].startswith("pinned"))
        item.pop("job_id")
        with patch.object(self.broker.scheduler, "unsettled", return_value=[{"status": "queued"}]):
            self.assertEqual(self.prune(8)["kept-task"]["action"], "keep")
        with patch.object(self.broker, "_suspended", return_value=True):
            self.assertIn("suspended", self.prune(8)["kept-task"]["reason"])
        self.assertEqual(item["status"], "open")

    def test_missing_working_copy_and_failed_release(self):
        tree, key, item = self.begin("no-copy-task")
        import shutil
        shutil.rmtree(tree)
        rows = self.prune(1.1)
        self.assertEqual(rows["no-copy-task"]["reason"], "working copy gone; nothing to archive")
        self.assertEqual(item["status"], "abandoned")
        tree, key, item = self.begin("failed-release")
        (tree / "README.md").write_text("unpublished\n")
        job_id = "11111111-1111-4111-8111-111111111111"
        self.broker.jobs[job_id] = {"job_id": job_id, "status": "failed", "created_at": 1, "finished_at": 2}
        item.update(status="closed", job_id=job_id)
        rows = self.prune(8)
        self.assertEqual(rows["failed-release"]["action"], "archive")
        self.assertEqual(item["status"], "abandoned")

    def test_archive_task_by_hand_keeps_the_task(self):
        tree, key, item = self.begin("by-hand-task")
        (tree / "README.md").write_text("draft\n")
        local = dict(self.trusted, local_caller=True)
        with self.assertRaises(PermissionError):
            self.call("v3_build_task_archive", {"task_id": "by-hand-task"})
        done = self.call("v3_build_task_archive", {"task_id": "by-hand-task"}, trusted=local)
        self.assertEqual((done["files"], done["closed"], item["status"]), (1, False, "open"))
        self.assertTrue(tree.is_dir())
        restored = self.call("v3_build_task_restore", {"archive_id": done["archive_id"]}, trusted=local)
        self.assertEqual(Path(restored["workspace_path"], "README.md").read_text(), "draft\n")

    def test_odd_working_copies_and_failed_closeout_are_kept(self):
        tree, key, item = self.begin("no-baseline")
        (tree / "README.md").write_text("unpublished\n")
        (tree.parent / "baseline.tar").unlink()
        rows = self.prune(8)
        self.assertEqual(rows["no-baseline"]["action"], "keep")
        self.assertIn("unexpected shape", rows["no-baseline"]["reason"])
        self.assertEqual(item["status"], "open")
        tree, key, item = self.begin("symlinked")
        (tree / "link").symlink_to("README.md")
        rows = self.prune(8)
        self.assertEqual(rows["symlinked"]["action"], "keep")
        self.assertIn("symlink", rows["symlinked"]["reason"])
        self.assertEqual(item["status"], "open")
        tree, key, item = self.begin("closeout-failed")
        job_id = "22222222-2222-4222-8222-222222222222"
        self.broker.jobs[job_id] = {"job_id": job_id, "status": "completed", "created_at": 1, "finished_at": 2,
                                    "rebuild_closeout": {"status": "failed"}}
        item.update(status="closed", job_id=job_id)
        rows = self.prune(8)
        self.assertEqual(rows["closeout-failed"]["action"], "keep")
        self.assertNotEqual(self.row(key)["state"], "abandoned")

    def test_bad_policy_is_reported_and_nothing_done(self):
        self.begin("policy-task")
        (self.broker.work_dir / "leftover-notice-policy.json").write_text(json.dumps({"stale_after_seconds": DAY, "mode": "x"}))
        with self.assertRaises(ValueError):
            self.broker.prune_stale_tasks(now=time.time() + 8 * DAY)
        report = json.loads((self.broker.work_dir / "stale-task-report.json").read_text())
        self.assertIn("policy", report["error"])

    def test_change_during_the_pass_waits_for_the_next(self):
        tree, key, item = self.begin("racing-task")
        real = self.broker._stale_from_draft
        def touched(*args):
            item["last_activity_at"] = time.time() + 9 * DAY
            return real(*args)
        with patch.object(self.broker, "_stale_from_draft", side_effect=touched):
            rows = self.prune(8)
        self.assertEqual(rows["racing-task"]["action"], "keep")
        self.assertEqual(item["status"], "open")

    def test_policy_validation(self):
        for invalid in ({"mode": "delete"}, {"archive_after_seconds": 5}, {"keep": "x"}, {"orphan_release_seconds": True}):
            self.policy(invalid)
            with self.assertRaises(ValueError):
                self.broker._leftover_policy()


if __name__ == "__main__":
    unittest.main()
