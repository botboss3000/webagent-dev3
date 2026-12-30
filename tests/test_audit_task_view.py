"""#472 (12-23): an auditor's task_view gave the whole trimmed diff of every file (50 KB+ on mid-sized tasks). Without
path it lists the changed files with line counts; with path one file's diff comes in pages with a stated cut."""
import types
import unittest

import test_queue_merge as qm

host = qm.host


class TaskViewTests(unittest.TestCase):
    def broker(self, files, diff=""):
        work = {"task": {"audit_id": "audit", "workspace_path": "/unused/v3"}}
        return types.SimpleNamespace(work=work, _audit_item=lambda audit_id: work["task"] if audit_id == "audit" else None,
                                     _audit_changes=lambda item: files if item.get("audit_id") == "audit" else [],
                                     _audit_diff=lambda audit_id, path=None: diff)

    def test_the_file_list_counts_lines_and_carries_no_text(self):
        files = [("v3/src/a.rs", "one\ntwo\n", "one\nTWO\nthree\n"), ("v3/docs/new.md", "", "secret line\n")]
        rows = host.Broker._audit_files(self.broker(files), "audit")
        self.assertEqual(rows, [{"path": "src/a.rs", "added": 2, "removed": 1},
                                {"path": "docs/new.md", "added": 1, "removed": 0}])
        self.assertNotIn("secret", repr(rows))

    def test_a_long_diff_is_paged_with_a_cut_note_and_the_next_offset(self):
        line = "+" + "x" * 99
        diff = "\n".join([line] * 1000)
        broker = self.broker([], diff)
        first = host.Broker._audit_diff_page(broker, "audit", "src/a.rs", 0)
        self.assertLessEqual(len(first.encode()), host.AUDIT_PAGE_BYTES + 200)
        self.assertRegex(first.splitlines()[-1], r'^\[cut at line (\d+) of 1000 of this diff; read on with path "src/a.rs" offset \1\]$')
        end = int(first.splitlines()[-1].split()[3])
        rest = host.Broker._audit_diff_page(broker, "audit", "src/a.rs", 999)
        self.assertEqual(rest, line, "the last page has no cut note")
        self.assertGreater(end, 0)

    def test_a_short_diff_comes_whole(self):
        self.assertEqual(host.Broker._audit_diff_page(self.broker([], "+a\n-b"), "audit", "x", 0), "+a\n-b")


if __name__ == "__main__":
    unittest.main()
