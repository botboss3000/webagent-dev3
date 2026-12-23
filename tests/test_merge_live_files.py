"""A merged build keeps every member's live files (docs, config, ability Markdown and JSON; #558): the checkout's bytes
were put back for each member, so only the last member's survived (12-23, merged build 187b8ce2)."""
import json
import unittest
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
LIVE = {"v3/live-files.json": json.dumps({"version": 1, "files": ["docs/*.md", "config/*/*.json"]}), "v3/docs/one.md": "one\n",
        "v3/docs/two.md": "two\n", "v3/config/system/a.json": "{}\n", "v3/docs/app.md": "saved by the release\n"}


class MergedLiveFilesTests(unittest.TestCase):
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    start = qm.QueueMergeTests.start
    group_of = qm.QueueMergeTests.group_of

    def setUp(self):
        qm.QueueMergeTests.setUp(self)
        self.base = qm.fixtures.context(extra={**qm.CRATES, **LIVE})
        self.runner.blob = self.base

    def merged(self, checkout):
        jobs = [self.queued({**LIVE, "v3/docs/one.md": "one changed\n", "v3/crates/a/src/lib.rs": "a"}, session="s1"),
                self.queued({**LIVE, "v3/config/system/a.json": '{"b": 1}\n', "v3/docs/new.md": "new\n"}, session="s2"),
                self.queued({**LIVE, "v3/docs/two.md": "two changed\n"}, session="s3")]
        blob, union, _ = self.broker._merge_candidate(jobs, self.base, checkout)
        files = host.release.entries(blob, host.context_digest)
        return {name: value[1].decode() for name, value in files.items()}, union

    def test_the_fixture_files_are_live(self):
        patterns = host.release.live_patterns(host.release.entries(self.base, host.context_digest))
        self.assertTrue(all(host.release.is_live(p, patterns) for p in LIVE if p != "v3/live-files.json"))

    def test_every_member_keeps_its_live_files(self):
        checkout = qm.fixtures.context(extra={**qm.CRATES, **LIVE, "v3/docs/app.md": "saved by the app\n"})
        for current in (checkout, None):
            with self.subTest(checkout=current is not None):
                files, union = self.merged(current)
                self.assertEqual(["one changed\n", '{"b": 1}\n', "new\n", "two changed\n", "a"],
                                 [files[p] for p in ("v3/docs/one.md", "v3/config/system/a.json", "v3/docs/new.md",
                                                     "v3/docs/two.md", "v3/crates/a/src/lib.rs")])
                self.assertLessEqual({"v3/docs/one.md", "v3/config/system/a.json", "v3/docs/new.md", "v3/docs/two.md"}, set(union))
                # What the app saved in the checkout since the release still wins over the release's old bytes.
                self.assertEqual("saved by the app\n" if current else "saved by the release\n", files["v3/docs/app.md"])

    def test_a_merged_source_that_lost_a_change_is_refused_and_the_head_builds_alone(self):
        jobs = [self.queued({**LIVE, "v3/docs/one.md": "one changed\n"}, session="s1"),
                self.queued({**LIVE, "v3/docs/two.md": "two changed\n"}, session="s2")]
        with self.assertRaisesRegex(ValueError, "lacks changes of task-1: v3/docs/one.md"):
            self.broker._merge_complete(jobs, self.base, self.base, (self.state / jobs[1]["job_id"] / "task.tar").read_bytes())
        with patch.object(host.Broker, "_merge_complete", side_effect=ValueError("merged source lacks changes of task-1")):
            calls = self.start()
        self.assertIs(jobs[0], calls[0][1][0])
        self.assertNotIn("merge", jobs[0])
        self.assertEqual("queued", jobs[1]["status"])


if __name__ == "__main__":
    unittest.main()
