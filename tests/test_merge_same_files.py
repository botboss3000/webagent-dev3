"""Releases that change different lines of one file merge (build-service/README.md "Same files", user request 12-24), and the
follow-ups of the same evening: guard tests named at preflight, empty test filters, ahead-of-time verdicts that survive a
documents-only release."""
import unittest
from unittest.mock import patch

import test_merge_live_files as live
import test_queue_merge as qm

host, scheduler, LIVE = qm.host, qm.scheduler, live.LIVE
LONG = "".join("line %d\n" % n for n in range(1, 21))
FILE, DOC = "v3/crates/a/src/long.rs", "v3/docs/long.md"


def edit(*lines):
    return "".join(("changed %d\n" % n if n in lines else "line %d\n" % n) for n in range(1, 21))


class SameFileTests(unittest.TestCase):
    tearDown = qm.QueueMergeTests.tearDown
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of

    def setUp(self):
        qm.QueueMergeTests.setUp(self)
        self.base = qm.fixtures.context(extra={**qm.CRATES, **LIVE, FILE: LONG, DOC: LONG})
        self.runner.blob = self.base

    def queued(self, edits, session, **extra):
        return qm.QueueMergeTests.queued(self, {**LIVE, FILE: LONG, DOC: LONG, **edits}, session=session, **extra)

    def pair(self, first, second):
        return [self.queued({FILE: edit(first), DOC: edit(first)}, "s1"), self.queued({FILE: edit(second), DOC: edit(second)}, "s2")]

    def files(self, blob):
        return {name: value[1].decode() for name, value in host.release.entries(blob, host.context_digest).items()}

    def test_different_lines_merge_and_both_changes_are_there(self):
        jobs = self.pair(2, 18)
        self.start()
        group = self.group_of(jobs[0])
        self.assertEqual([j["job_id"] for j in jobs], group["merge_members"])
        files = self.files((self.state / group["job_id"] / "candidate.tar").read_bytes())
        self.assertEqual((edit(2, 18), edit(2, 18)), (files[FILE], files[DOC]))
        base = self.files((self.state / group["job_id"] / "base.tar").read_bytes())
        self.assertEqual((LONG, LONG), (base[FILE], base[DOC]))            # compared with live, not one member's base
        self.assertTrue(all({FILE, DOC} <= set(j["changed_paths"]) for j in jobs))

    def test_the_same_line_keeps_them_apart(self):
        jobs = self.pair(5, 5)
        (self.state / jobs[1]["job_id"] / "task.tar").write_bytes(
            qm.fixtures.context(extra={**qm.CRATES, **LIVE, FILE: LONG.replace("line 5\n", "other 5\n"), DOC: LONG}))
        self.start()
        self.assertNotIn("merge", jobs[0])
        self.assertEqual("queued", jobs[1]["status"])

    def test_the_switch_brings_the_old_rule_back(self):
        with patch.dict(host.CONFIG["scheduler"], {"merge_same_files": False}):
            jobs = self.pair(2, 18)
            self.start()
        self.assertNotIn("merge", jobs[0])

    def test_a_lost_change_in_a_shared_file_is_refused(self):
        jobs = self.pair(2, 18)
        good, _, _ = self.broker._merge_candidate(jobs, self.base, self.base)
        self.broker._merge_complete(jobs, self.base, self.base, good)
        only_second = (self.state / jobs[1]["job_id"] / "task.tar").read_bytes()
        with self.assertRaisesRegex(ValueError, "lacks changes of task-1"):
            self.broker._merge_complete(jobs, self.base, self.base, only_second)

    def test_a_deleted_file_another_member_edits_keeps_them_apart(self):
        jobs = self.pair(2, 18)
        (self.state / jobs[1]["job_id"] / "task.tar").write_bytes(qm.fixtures.context(extra={**qm.CRATES, **LIVE, DOC: LONG}))
        self.start()
        self.assertNotIn("merge", jobs[0])


class FollowUpTests(unittest.TestCase):
    def test_guard_tests_name_what_the_changed_paths_can_break(self):
        names = lambda *paths: {row["test"] for row in scheduler.guard_tests(paths)}
        self.assertIn("widget_credentials_reach_only_allowlisted_routes", names("v3/src/api/credential_routes.rs"))
        self.assertEqual({"every_new_run_reaches_a_reserving_writer"}, names("v3/crates/modules/chat/host/api/chat_controls.rs"))
        self.assertEqual(set(), names("v3/docs/a.md", "v3/web/x.js"))

    def test_an_empty_filter_is_no_failure_but_a_real_one_is(self):
        empty = {"part": "test:nope", "status": "failed", "reason": "the filter matched no Rust test"}
        self.assertTrue(host.empty_filters_only({"check_parts_result": [{"part": "compile:core", "status": "passed"}, empty]}))
        self.assertFalse(host.empty_filters_only({"check_parts_result": [empty, {"part": "test:x", "status": "failed", "reason": "boom"}]}))
        self.assertFalse(host.empty_filters_only({"check_parts_result": [{"part": "test:x", "status": "passed"}]}))
        self.assertFalse(host.empty_filters_only({}))

    def test_a_verdict_survives_documents_and_pages_only(self):
        base = host.Broker._precheck_base
        blob = lambda **extra: qm.fixtures.context(extra={**qm.CRATES, **extra})
        self.assertEqual(base(blob()), base(blob(**{"v3/docs/a.md": "x", "v3/web/p.js": "y"})))
        self.assertNotEqual(base(blob()), base(blob(**{"v3/crates/a/src/lib.rs": "changed"})))
        self.assertNotEqual(base(blob()), base(blob(**{"v3/config/system/a.json": "{}"})))


if __name__ == "__main__":
    unittest.main()
