"""Stacked tasks (build-service/README.md "Stacked tasks", broker task task-stacking): begin on=A starts B from A's
draft, housekeeping re-fits and unstacks B, and B's release waits for A's unless B's owner releases it alone."""
import json
import time
import unittest
from pathlib import Path

import test_admin_build as fixtures

PAGE = "ui/main-panel/shared/page.css"
OTHER = "ui/main-panel/shared/other.css"
THIRD = "ui/main-panel/shared/third.css"


class StackingTests(unittest.TestCase):
    setUp = fixtures.BuildTests.setUp
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def begin(self, task, **extra):
        return self.call("v3_build_work", {"action": "begin", "task_id": task, "summary": "S " + task,
                                           "mode": "isolated", **extra})

    def edit(self, task, request, path=PAGE):
        digest = self.begin(task)["workspace_inputs_sha256"]
        prepared = self.call("v3_source_prepare", {"task_id": task, "files": [{"path": path, "content": request + "\n"}],
                                                   "expected_inputs_sha256": digest})
        return self.call("v3_source_apply_prepared", {"task_id": task, "request_id": request,
                                                      "prepared_id": prepared["prepared_id"],
                                                      "expected_inputs_sha256": digest})

    def item(self, task):
        return next(i for i in self.broker.work.values() if i["task_id"] == task)

    def read(self, task, path):
        file = Path(self.item(task)["workspace_path"]) / path
        return file.read_text() if file.exists() else None

    def notes(self):
        sent = []
        self.broker._draft_notice = lambda item, text, passive=False: sent.append((item["task_id"], text))
        self.broker._post_note = lambda task, text: sent.append((task, text))
        return sent

    def stacked(self):
        self.begin("task-base")
        self.edit("task-base", "base-edit-1")
        reply = self.begin("task-top", on="task-base")
        self.assertEqual(reply["stacked_on"], "task-base")
        return reply

    def test_begin_on_starts_from_the_other_draft(self):
        self.stacked()
        self.assertEqual(self.read("task-top", PAGE), "base-edit-1\n")
        top = self.item("task-top")
        self.assertEqual(top["stacked_on"], "task-base")
        # The stacked draft holds only its own change: nothing yet.
        tree = Path(top["workspace_path"]).parent
        self.assertEqual(self.broker._draft_paths((tree / "baseline.tar").read_bytes(), self.broker._tree_snapshot(tree)), set())

    def test_a_chat_of_the_app_can_stack_a_new_task(self):
        """#1046: its begin made the task first, without the base, and was then refused, leaving an empty task."""
        self.begin("task-base")
        self.edit("task-base", "base-edit-1")
        reply = self.call("build_work", {"action": "begin", "broker_id": "new", "label": "stacked-from-a-chat", "summary": "S chat",
                                         "on": "task-base", "request_id": "stack-from-chat-1"})
        self.assertEqual((reply["stacked_on"], self.item("stacked-from-a-chat")["stacked_on"]), ("task-base", "task-base"))

    def test_begin_on_refusals(self):
        self.begin("task-empty")
        with self.assertRaisesRegex(ValueError, "has no draft yet"):
            self.begin("task-top", on="task-empty")
        with self.assertRaisesRegex(ValueError, "neither an open isolated task"):
            self.begin("task-top", on="task-missing")
        self.stacked()
        with self.assertRaisesRegex(ValueError, "one level only"):
            self.begin("task-third", on="task-top")
        with self.assertRaisesRegex(ValueError, "stacks only a new task"):
            self.begin("task-base", on="task-top")

    def test_begin_on_a_task_already_handed_in(self):
        self.begin("task-base")
        self.edit("task-base", "base-edit-1")
        base = self.item("task-base")
        base.update(status="closed", job_id="job-base-0002", finished_at=1)
        job = self.broker.jobs["job-base-0002"] = {"job_id": "job-base-0002", "task_id": "task-base",
                                                   "operation": "build_deploy", "status": "queued"}
        try:
            # Whatever its release is waiting for, the draft is a base; a release that is over is not.
            for status in ("failed", "cancelled", "completed"):
                job["status"] = status
                with self.assertRaisesRegex(ValueError, "nor one whose release is on its way"):
                    self.begin("task-top", on="task-base")
            job["status"] = "parked"
            # Released without the task it was stacked on, its draft still holds that task's work.
            base["stack_alone"] = "task-older"
            with self.assertRaisesRegex(ValueError, "still holds the unreleased work of task-older"):
                self.begin("task-top", on="task-base")
            del base["stack_alone"]
            self.assertEqual(self.begin("task-top", on="task-base")["stacked_on"], "task-base")
            self.assertEqual(self.read("task-top", PAGE), "base-edit-1\n")
            self.edit("task-top", "top-edit-1", path=OTHER)
            sent = self.notes()
            self.assertIn("waiting_on_base", self.broker._stack_hold({"job_id": "job-top-0004", "task_id": "task-top"}))
            self.broker.stack_upkeep()
            self.assertEqual(sent, [])  # the base is frozen and its release on its way: nothing to do or ask
            job["status"] = "completed"
            self.broker.stack_upkeep()
            self.assertNotIn("stacked_on", self.item("task-top"))
            self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")
        finally:
            del self.broker.jobs["job-base-0002"]

    def test_refit_when_the_base_draft_changes(self):
        self.stacked()
        self.edit("task-top", "top-edit-1", path=OTHER)
        sent = self.notes()
        self.broker.stack_upkeep()
        self.assertEqual(sent, [])  # nothing changed
        self.edit("task-base", "base-edit-2", path=THIRD)
        self.broker.stack_upkeep()
        self.assertEqual(self.read("task-top", THIRD), "base-edit-2\n")
        self.assertEqual(self.read("task-top", PAGE), "base-edit-1\n")
        self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")
        self.assertEqual(len(sent), 1)
        self.assertIn("re-fitted", sent[0][1])
        self.broker.stack_upkeep()
        self.assertEqual(len(sent), 1)

    def test_the_grace_after_a_failed_base_release_runs_from_its_end(self):
        """#1047: it ran from the hand-in, so a release that failed after 15 minutes cost the stacked task its base at once."""
        self.stacked()
        self.item("task-base").update(status="closed", job_id="job-base-0001", finished_at=time.time() - 3600)
        job = self.broker.jobs["job-base-0001"] = {"job_id": "job-base-0001", "task_id": "task-base", "operation": "build_deploy",
                                                   "status": "failed", "finished_at": time.time() - 60}
        try:
            self.assertEqual("waiting", self.broker._stack_state(self.item("task-top")))
            job["finished_at"] = time.time() - 3600
            self.assertEqual("ended", self.broker._stack_state(self.item("task-top")))
        finally:
            del self.broker.jobs["job-base-0001"]

    def test_unstack_when_the_base_task_is_abandoned(self):
        self.stacked()
        self.edit("task-top", "top-edit-1", path=OTHER)
        before = self.read("task-base", PAGE)
        self.call("v3_build_work", {"action": "abandon", "task_id": "task-base"})
        sent = self.notes()
        self.broker.stack_upkeep()
        top = self.item("task-top")
        self.assertNotIn("stacked_on", top)
        self.assertNotEqual(self.read("task-top", PAGE), before)
        self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")
        self.assertIn("ended without a release", sent[0][1])

    def test_release_waits_for_the_base_unless_released_alone(self):
        self.stacked()
        sent = self.notes()
        job = {"job_id": "job-top-0001", "task_id": "task-top"}
        reason = self.broker._stack_hold(job)
        self.assertIn("waiting_on_base", reason)
        self.assertEqual(job["waiting_on_base"], "task-base")
        self.broker._stack_hold(job)
        self.assertEqual(len(sent), 1)  # asked once per release
        self.assertIn("alone?", sent[0][1])
        self.assertTrue(self.broker._stack_joins(job, {"task_id": "task-base"}))
        self.assertFalse(self.broker._stack_joins(job, {"task_id": "task-other"}))
        reply = self.call("build_work", {"action": "stack_alone", "task_id": "task-top"})
        self.assertEqual(reply["released_alone_from"], "task-base")
        self.assertIsNone(self.broker._stack_hold(job))
        self.assertTrue(self.broker._stack_joins(job, {"task_id": "task-other"}))
        self.broker.stack_upkeep()
        self.assertNotIn("stack_alone", self.item("task-top"))

    def test_no_question_while_the_base_release_is_on_its_way(self):
        self.stacked()
        sent = self.notes()
        self.broker.jobs["job-base-0001"] = {"job_id": "job-base-0001", "task_id": "task-base",
                                             "operation": "build_deploy", "status": "queued"}
        try:
            self.assertIn("waiting_on_base", self.broker._stack_hold({"job_id": "job-top-0003", "task_id": "task-top"}))
            self.assertEqual(sent, [])
            self.assertIsNotNone(self.broker._stack_waiting({"job_id": "job-top-0003", "task_id": "task-top"}))
        finally:
            del self.broker.jobs["job-base-0001"]

    def test_another_release_keeps_the_base_work_in_a_stacked_draft(self):
        self.stacked()
        self.edit("task-top", "top-edit-1", path=OTHER)
        self.notes()
        self.broker._remerge_open_drafts({"job_id": "job-c-0001", "changed_paths": ["v3/" + OTHER]},
                                         {"task_id": "task-c"}, self.broker._current_release_blob())
        self.assertEqual(self.read("task-top", PAGE), "base-edit-1\n")
        self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")

    def test_plain_rebase_of_a_stacked_draft_is_refitted_onto_the_base(self):
        self.stacked()
        self.edit("task-top", "top-edit-1", path=OTHER)
        top = self.item("task-top")
        with self.broker.lock:
            self.assertEqual(self.broker.rebase_draft(top)["status"], "rebased")
        self.assertNotEqual(self.read("task-top", PAGE), "base-edit-1\n")
        self.notes()
        self.broker.stack_upkeep()
        self.assertEqual(self.read("task-top", PAGE), "base-edit-1\n")
        self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")
        self.assertEqual(top["stacked_on"], "task-base")

    def test_refit_keeps_the_base_live_file_edits(self):
        # docs/*.md are live files: the published checkout's copies must not replace the base task's (audit finding 3).
        self.runner.blob = fixtures.context(extra={"v3/live-files.json": json.dumps({"version": 1, "files": ["docs/*.md"]})})
        self.begin("task-base")
        self.edit("task-base", "base-doc-1", path="docs/stacking-fixture.md")
        self.begin("task-top", on="task-base")
        self.edit("task-top", "top-edit-1", path=OTHER)
        self.notes()
        self.edit("task-base", "base-edit-2", path=THIRD)
        self.broker.stack_upkeep()
        self.assertEqual(self.read("task-top", THIRD), "base-edit-2\n")
        self.assertEqual(self.read("task-top", "docs/stacking-fixture.md"), "base-doc-1\n")
        self.assertEqual(self.read("task-top", OTHER), "top-edit-1\n")

    def test_no_hold_once_the_base_released(self):
        self.stacked()
        # As a real release leaves it: the work item closed, its release job completed (status never becomes complete).
        base = self.item("task-base")
        base.update(status="closed", job_id="job-base-done")
        self.broker.jobs["job-base-done"] = {"job_id": "job-base-done", "task_id": "task-base",
                                             "operation": "build_deploy", "status": "completed"}
        self.addCleanup(self.broker.jobs.pop, "job-base-done", None)
        waiting = {"job_id": "job-base-done", "task_id": "task-base", "operation": "build_deploy", "status": "queued"}
        self.assertEqual(self.broker._stack_state(self.item("task-top")), "released")
        self.broker.jobs["job-base-done"]["status"] = "queued"
        self.assertEqual(self.broker._stack_state(self.item("task-top")), "waiting")
        self.broker.jobs["job-base-done"] = {**waiting, "status": "completed"}
        self.assertIsNone(self.broker._stack_hold({"job_id": "job-top-0002", "task_id": "task-top"}))
        sent = self.notes()
        self.broker.stack_upkeep()
        self.assertNotIn("stacked_on", self.item("task-top"))
        self.assertIn("released", sent[0][1])

    def test_an_administrator_answers_release_alone_with_a_reason(self):
        self.stacked()
        sent = self.notes()
        key = self.item("task-top")["key"]
        # As the Builds page sees it: the task finished, so it is closed while its release waits.
        self.item("task-top")["status"] = "closed"
        stranger = {**self.trusted, "user_id": "someone-else"}
        args = {"action": "stack_alone", "task_id": "task-top", "task_key": key, "reason": "release it alone",
                "request_id": "builds-page-1"}
        with self.assertRaisesRegex(ValueError, "not registered"):
            self.call("v3_build_work", args, trusted=stranger)
        admin = {**stranger, "administrator": True}
        with self.assertRaisesRegex(ValueError, "takes a reason"):
            self.call("v3_build_work", {**args, "reason": " "}, trusted=admin)
        reply = self.call("v3_build_work", args, trusted=admin)
        self.assertEqual(reply["released_alone_from"], "task-base")
        self.assertIn("answered by an administrator (release it alone)", sent[-1][1])
        self.item("task-top")["status"] = "complete"
        with self.assertRaisesRegex(ValueError, "not a task with work"):
            self.call("v3_build_work", args, trusted=admin)

    def test_stack_alone_on_an_unstacked_task(self):
        self.begin("task-plain")
        self.assertIsNone(self.call("build_work", {"action": "stack_alone", "task_id": "task-plain"})["stacked_on"])


if __name__ == "__main__":
    unittest.main()
