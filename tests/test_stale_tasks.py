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
        again = self.call("v3_build_task_restore", {"archive_id": folder.name}, trusted=dict(self.trusted, local_caller=True))
        self.assertEqual((again["task_id"], again.get("already_restored")), ("unique-work-r1", True))
        self.assertEqual(sum(i["task_id"].startswith("unique-work-r") for i in self.broker.work.values()), 1)
        # Restored today: the next passes neither archive nor close it (its time counts from the restore).
        for days in (0.5, 3):
            rows = self.prune(days)
            self.assertNotIn(rows.get("unique-work-r1", {}).get("action"), ("archive", "close", "archive_raw"))
        self.assertEqual(new.is_dir(), True)
        with self.assertRaises(PermissionError):
            self.call("v3_build_task_restore", {"archive_id": folder.name})
        with self.assertRaises(ValueError):
            self.call("v3_build_task_restore", {"archive_id": "../x"}, trusted=dict(self.trusted, local_caller=True))

    def test_restore_that_does_not_fit_opens_no_task(self):
        tree, key, item = self.begin("misfit-task")
        (tree / "README.md").write_text("draft\n")
        local = dict(self.trusted, local_caller=True)
        name = self.call("v3_build_task_archive", {"task_id": "misfit-task"}, trusted=local)["archive_id"]
        self.runner.blob = fixtures.context(extra={"v3/README.md": "moved on\n", "v3/src/a.txt": "a\n"})
        before = len(self.broker.work)
        for _ in range(2):
            answer = self.call("v3_build_task_restore", {"archive_id": name}, trusted=local)
            self.assertEqual((answer["restored"], answer["task_id"], answer["status"]), (False, None, "not_restored"))
            self.assertTrue(answer["patch_path"].endswith(name + "/patch.diff"))
            self.assertIn("no task was opened", answer["message"])
        self.assertEqual(len(self.broker.work), before)
        [row] = [r for r in self.broker._stale_archives() if r["id"] == name]
        self.assertEqual((row["restored_as"], row["restored_open"]), (None, False))

    def test_restored_row_is_open_only_while_its_task_is_and_older_archives_stay_listed(self):
        tree, key, item = self.begin("reopened-task")
        (tree / "README.md").write_text("draft\n")
        local = dict(self.trusted, local_caller=True)
        name = self.call("v3_build_task_archive", {"task_id": "reopened-task"}, trusted=local)["archive_id"]
        first = self.call("v3_build_task_restore", {"archive_id": name}, trusted=local)
        row = lambda: [r for r in self.broker._stale_archives() if r["id"] == name][0]
        self.assertEqual((row()["restored_as"], row()["restored_open"]), (first["task_id"], True))
        self.call("v3_build_work", {"action": "abandon", "task_id": first["task_id"]}, trusted=local)
        self.assertFalse(row()["restored_open"])
        second = self.call("v3_build_task_restore", {"archive_id": name}, trusted=local)
        self.assertEqual(second["task_id"], "reopened-task-r2")  # restore is offered again and works
        # Archives older than the page's 14 days are still listed, marked older.
        meta_path = self.broker.work_dir / "archived-tasks" / name / "meta.json"
        meta = json.loads(meta_path.read_text())
        meta["archived_at"] -= 30 * DAY
        meta_path.write_text(json.dumps(meta))
        self.assertTrue(row()["older"])

    def test_page_abandon_with_request_id_acts_once(self):
        tree, key, item = self.begin("page-abandon-task")
        admin = dict(self.trusted, administrator=True)
        args = {"action": "abandon", "task_id": "page-abandon-task", "task_key": key, "reason": "From the Builds page",
                "request_id": "page-12345678"}
        first = self.call("v3_build_work", args, trusted=admin)
        again = self.call("v3_build_work", args, trusted=admin)
        self.assertEqual((first["status"], again["status"], again.get("repeated")), ("abandoned", "abandoned", True))
        tree2, key2, _ = self.begin("page-suspend-task")
        suspended = self.call("v3_build_work", {"action": "suspend", "task_id": "page-suspend-task", "task_key": key2,
                                                "reason": "From the Builds page", "request_id": "page-87654321"}, trusted=admin)
        self.assertNotIn("unsupported", json.dumps(suspended))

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
        self.assertIn("save raw", rows["no-baseline"]["reason"])  # past 7 days: raw save tried, impossible, kept
        self.assertEqual(item["status"], "open")
        tree, key, item = self.begin("symlinked")
        (tree / "link").symlink_to("README.md")
        rows = self.prune(8)
        self.assertEqual(rows["symlinked"]["action"], "keep")
        self.assertIn("symlink", rows["symlinked"]["reason"])
        self.assertEqual(item["status"], "open")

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

    def test_edit_between_snapshot_and_close_is_not_lost(self):
        tree, key, item = self.begin("late-edit-task")
        (tree / "README.md").write_text("first\n")
        real = self.broker._stale_archive
        def archive_then_edit(*args):
            name = real(*args)
            (tree / "README.md").write_text("late edit\n")  # lands after the snapshot, without touching the work item
            return name
        with patch.object(self.broker, "_stale_archive", side_effect=archive_then_edit):
            rows = self.prune(8)
        self.assertEqual(rows["late-edit-task"]["action"], "keep")
        self.assertEqual(item["status"], "open")
        self.assertEqual((tree / "README.md").read_text(), "late edit\n")
        rows = self.prune(8)  # the next pass archives the edit too, then closes
        self.assertEqual(rows["late-edit-task"]["action"], "archive")
        archived = [f for f in self.archives() if json.loads((f / "meta.json").read_text())["task"] == "late-edit-task"
                    and (f / "patch.diff").read_bytes().count(b"late edit")]
        self.assertEqual(len(archived), 1)
        self.assertFalse(tree.exists())

    def released(self, task_id, files, scopes=()):
        """A closed task whose release completed but whose close-out failed, with its published files on disk."""
        tree, key, item = self.begin(task_id)
        job_id = str(__import__("uuid").uuid4())
        folder = self.broker.state / job_id
        folder.mkdir()
        (folder / "candidate.tar").write_bytes(fixtures.context(extra={k: v for k, v in files.items() if v is not None}))
        self.broker.jobs[job_id] = {"job_id": job_id, "status": "completed", "created_at": 1, "finished_at": 2,
                                    "changed_paths": sorted(files), "rebuild_closeout": {"status": "failed"}}
        item.update(status="closed", job_id=job_id)
        if scopes:
            self.give_claims(key, list(scopes))
        return key, item

    def git_checkout(self, files):
        root = Path(self.temp.name) / "checkout"
        root.mkdir(exist_ok=True)
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.test", "-C", str(root)]
        subprocess.run(git + ["init", "-q"], check=True)
        for name, body in files.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(body)
        subprocess.run(git + ["add", "-A"], check=True)
        subprocess.run(git + ["commit", "-qm", "release"], check=True)
        return root, subprocess.run(git + ["rev-parse", "HEAD"], check=True, capture_output=True).stdout.decode().strip()

    def test_released_task_closes_only_when_git_holds_every_published_file(self):
        root, head = self.git_checkout({"src/a.txt": "published\n", "README.md": "readme\n", "crates/modules/chat/lib.rs": "x\n"})
        with patch.object(host, "SOURCE", root):
            key, item = self.released("committed-release", {"v3/src/a.txt": "published\n", "v3/gone.txt": None},
                                      scopes=["path:v3/src/a.txt"])
            rows = self.prune(1.1)
            self.assertEqual(rows["committed-release"]["action"], "close", rows["committed-release"])
            self.assertIn(head[:12], rows["committed-release"]["reason"])
            self.assertEqual(self.row(key)["state"], "abandoned")
            # Published, then replaced by a later commit, checkout clean: nothing at risk, closes.
            self.released("replaced-release", {"v3/src/a.txt": "an older release\n"}, scopes=["path:v3/src/a.txt"])
            row = self.prune(1.1)["replaced-release"]
            self.assertEqual(row["action"], "close", row)
            self.assertIn("src/a.txt last committed", row["reason"])
            # Published and still uncommitted in the checkout: stays.
            (root / "src" / "a.txt").write_text("never committed\n")
            key, item = self.released("uncommitted-release", {"v3/src/a.txt": "never committed\n"}, scopes=["path:v3/src/a.txt"])
            rows = self.prune(8)
            self.assertEqual(rows["uncommitted-release"]["action"], "keep")
            self.assertIn("src/a.txt", rows["uncommitted-release"]["reason"])
            self.assertEqual(self.row(key)["scopes"], ["path:v3/src/a.txt"])  # its claims protect the uncommitted bytes
            self.assertTrue(rows["uncommitted-release"]["stuck"])
            # c) shown as a leftover notice with the reason
            listed = self.call("v3_build_leftovers", trusted=dict(self.trusted, local_caller=True))
            kept = [n for n in listed["notices"] if n["task_id"] == "uncommitted-release"]
            self.assertEqual(kept[0]["status"], "kept")
            self.assertIn("not committed (src/a.txt)", kept[0]["notification"])
            # Released and committed, but the draft was edited afterwards: those edits keep it (archived after 7 days).
            key6, item6 = self.released("edited-after-release", {"v3/src/a.txt": "published\n"})
            Path(item6["workspace_path"], "README.md").write_text("edited after release\n")
            row = self.prune(1.1)["edited-after-release"]
            self.assertEqual(row["action"], "keep")
            self.assertIn("but 1 unpublished", row["reason"])
            self.assertEqual(self.prune(8)["edited-after-release"]["action"], "archive")
            # A later commit changing the file again does not stop it closing.
            (root / "src" / "a.txt").write_text("newer\n")
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.test", "-C", str(root), "commit", "-qam", "later"], check=True)
            self.released("changed-later-release", {"v3/src/a.txt": "published\n"})
            self.assertEqual(self.prune(1.1)["changed-later-release"]["action"], "close")
            # Bytes only in a commit older than the release, replaced since:
            _, old = self.released("old-bytes-release", {"v3/src/a.txt": "published\n"})
            self.broker.jobs[old["job_id"]]["started_at"] = time.time() + 3600
            # Its bytes were never committed after the release, but later commits replaced them and the checkout is
            # clean, so nothing is at risk (the planning rule of 12-22 11PM): it closes, naming the path's last commit.
            row = self.prune(1.1)["old-bytes-release"]
            self.assertEqual(row["action"], "close")
            self.assertIn("src/a.txt last committed", row["reason"])
            # Release files gone: claims go after a day when nothing under them is uncommitted, module claims included.
            key3, item3 = self.released("pruned-release", {"v3/README.md": "readme\n"},
                                        scopes=["path:v3/README.md", "module:backend:chat"])
            (self.broker.state / item3["job_id"] / "candidate.tar").unlink()
            self.assertEqual(self.prune(2)["pruned-release"]["action"], "release_claims")
            self.assertEqual(self.row(key3)["scopes"], [])
            key4, item4 = self.released("dirty-release", {"v3/README.md": "readme\n"}, scopes=["module:backend:chat"])
            (self.broker.state / item4["job_id"] / "candidate.tar").unlink()
            (root / "crates" / "modules" / "chat" / "lib.rs").write_text("uncommitted\n")
            row = self.prune(2)["dirty-release"]
            self.assertEqual(row["action"], "keep")
            self.assertIn("crates/modules/chat/lib.rs", row["reason"])
            self.assertEqual(self.row(key4)["scopes"], ["module:backend:chat"])
            key5, item5 = self.released("unknown-module-release", {"v3/README.md": "readme\n"}, scopes=["module:weird:thing"])
            (self.broker.state / item5["job_id"] / "candidate.tar").unlink()
            row = self.prune(2)["unknown-module-release"]
            self.assertIn("cannot be named", row["reason"])
            self.assertTrue(row["stuck"])
            # Release files gone and nothing held: closes.
            key7, item7 = self.released("nothing-held-release", {"v3/README.md": "readme\n"})
            (self.broker.state / item7["job_id"] / "candidate.tar").unlink()
            import shutil
            shutil.rmtree(item7["workspace_path"])
            self.assertEqual(self.prune(1.1)["nothing-held-release"]["action"], "close")
            # Release files gone but a working copy with edits: the 7-day archive rule, never a direct close.
            key9, item9 = self.released("copy-left-release", {"v3/README.md": "readme\n"})
            (self.broker.state / item9["job_id"] / "candidate.tar").unlink()
            Path(item9["workspace_path"], "README.md").write_text("draft edit\n")
            self.assertEqual(self.prune(1.1)["copy-left-release"]["action"], "keep")
            self.assertEqual(self.prune(8)["copy-left-release"]["action"], "archive")
            # Replaced by later commits while the working copy still holds the released bytes: closes.
            key10, item10 = self.released("copy-is-release", {"v3/src/b.txt": "released b\n"})
            Path(item10["workspace_path"], "src", "b.txt").write_text("released b\n")
            (root / "src" / "b.txt").write_text("later b\n")
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.test", "-C", str(root), "add", "-A"], check=True)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.test", "-C", str(root), "commit", "-qm", "b"], check=True)
            row = self.prune(1.1)["copy-is-release"]
            self.assertEqual(row["action"], "close", row)
            # A git error is not "nothing to check": the same kind of task stays.
            key8, item8 = self.released("git-error-release", {"v3/README.md": "readme\n"})
            shutil.rmtree(item8["workspace_path"])
            with patch.object(self.broker, "_stale_git", return_value=subprocess.CompletedProcess([], 128, b"", b"")):
                self.assertEqual(self.prune(1.1)["git-error-release"]["action"], "keep")
    def test_unreadable_draft_saved_raw_verified_then_closed(self):
        tree, key, item = self.begin("unreadable-task")
        (tree / "README.md").write_text("raw edit\n")
        (tree / "empty.py").write_text("")
        (tree / "src" / "a.txt").unlink()
        with patch.object(self.broker, "_stale_draft", side_effect=ValueError("snapshot escaped build allowlist")):
            rows = self.prune(3)
            self.assertEqual(rows["unreadable-task"]["action"], "keep")
            self.assertFalse(rows["unreadable-task"]["stuck"])  # waits for the 7 days
            rows = self.prune(8)
        self.assertEqual(rows["unreadable-task"]["action"], "archive_raw", rows["unreadable-task"])
        [folder] = self.archives()
        meta = json.loads((folder / "meta.json").read_text())
        self.assertEqual((meta["restore"], meta["changed_paths"]), ("by hand", ["v3/README.md", "v3/empty.py", "v3/src/a.txt"]))
        self.assertEqual((folder / "draft" / "v3" / "README.md").read_text(), "raw edit\n")
        self.assertEqual((folder / "base" / "v3" / "src" / "a.txt").read_text(), "a\n")
        self.assertFalse((folder / "draft" / "v3" / "src" / "a.txt").exists())
        self.assertEqual(item["status"], "abandoned")
        self.assertFalse(tree.exists())
        with self.assertRaises(ValueError):
            self.call("v3_build_task_restore", {"archive_id": folder.name}, trusted=dict(self.trusted, local_caller=True))

    def test_policy_validation(self):
        for invalid in ({"mode": "delete"}, {"archive_after_seconds": 5}, {"keep": "x"}, {"orphan_release_seconds": True}):
            self.policy(invalid)
            with self.assertRaises(ValueError):
                self.broker._leftover_policy()


if __name__ == "__main__":
    unittest.main()
