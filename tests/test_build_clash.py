"""A page or plugin release waits for a running image build only when both changed the same lines (README "Docs never
claim or block"). Case of 12-26 12:38: owner-notices-doc published docs/push-notifications.md while shared-safe-r1, which
changed the same lines, was building; that build then failed its re-merge after 37 minutes."""
import unittest
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
DOC = "v3/docs/push.md"
LINES = ["line %d\n" % n for n in range(1, 21)]


def doc(**edits):
    """The page with some lines replaced: doc(l3="x") changes line 3."""
    lines = list(LINES)
    for key, text in edits.items():
        lines[int(key[1:]) - 1] = text + "\n"
    return "".join(lines)


class BuildClashTests(unittest.TestCase):
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of

    def setUp(self):
        added = patch.dict(qm.CRATES, {DOC: doc()})
        added.start()
        self.addCleanup(added.stop)
        qm.QueueMergeTests.setUp(self)

    def building(self, edits, **extra):
        build = self.queued({"v3/crates/a/src/lib.rs": "a", **edits}, session="build", **extra)
        self.start()
        self.assertTrue(self.started(build))
        return build

    def started(self, job):
        return job["job_id"] in self.broker.active_jobs     # the stand-in pool runs nothing, so no status changes

    def small(self, edits, operation="plugin_deploy"):
        return self.queued(edits, session="small", operation=operation)

    def test_the_same_lines_wait_and_say_for_what_then_start_when_the_build_ends(self):
        build = self.building({DOC: doc(l3="from the build")})
        for operation in ("plugin_deploy", "ui_deploy"):
            with self.subTest(operation=operation):
                small = self.small({DOC: doc(l3="from the page")}, operation)
                self.start()
                self.assertFalse(self.started(small))
                self.assertEqual({"build": build["job_id"], "task": build["task_id"], "files": ["docs/push.md"]}, small["build_clash"])
                self.assertIn(build["job_id"][:8], small["waiting_reason"])
                self.assertIn("same lines of docs/push.md", small["waiting_reason"])
                self.broker.jobs.pop(small["job_id"])
        small = self.small({DOC: doc(l3="from the page")})
        self.start()
        with patch.object(self.broker, "_build_clash", side_effect=AssertionError("worked out again")):
            self.start()                                     # a later pass while the build runs
        build["status"] = "failed"
        self.broker.active_jobs.discard(build["job_id"])
        self.start()
        self.assertTrue(self.started(small))
        self.assertNotIn("build_clash", small)

    def test_a_release_resumed_after_a_decision_still_resumes_after_the_wait(self):
        build = self.building({DOC: doc(l3="from the build")})
        small = self.small({DOC: doc(l3="from the page")})
        folder = self.state / small["job_id"]
        (folder / "admitted_base.tar").write_bytes((folder / "base.tar").read_bytes())
        (folder / "candidate.tar").write_bytes((folder / "task.tar").read_bytes())
        small["sync_resume"] = True
        self.start()
        self.assertEqual(build["job_id"], small["build_clash"]["build"])
        self.assertTrue(small["sync_resume"])

    def test_other_lines_of_the_same_file_or_other_files_start_at_once(self):
        self.building({DOC: doc(l3="from the build")})
        for edits in ({DOC: doc(l18="from the page")}, {"v3/docs/other.md": "new"}):
            small = self.small(edits)
            self.start()
            self.assertTrue(self.started(small), small.get("waiting_reason"))
            self.broker.active_jobs.discard(small["job_id"])
            self.broker.jobs.pop(small["job_id"])

    def test_a_merged_build_is_asked_for_every_member(self):
        first = self.queued({"v3/crates/a/src/lib.rs": "a"}, session="one")
        second = self.queued({"v3/crates/c/src/lib.rs": "c", DOC: doc(l3="from a member")}, session="two")
        self.start()
        group = self.group_of(first)
        self.assertEqual([first["job_id"], second["job_id"]], group["merge_members"])
        small = self.small({DOC: doc(l3="from the page")})
        self.start()
        self.assertEqual(group["job_id"], small["build_clash"]["build"])

    def test_a_broker_release_and_an_unreadable_build_never_wait(self):
        build = self.building({DOC: doc(l3="from the build")})
        job = {"operation": "host_service_deploy"}
        self.assertIsNone(self.broker._build_clash(job, b"", [DOC]))    # its bytes are already installed
        (self.state / build["job_id"] / "base.tar").unlink()
        small = self.small({DOC: doc(l3="from the page")})
        self.start()
        self.assertTrue(self.started(small))


if __name__ == "__main__":
    unittest.main()
