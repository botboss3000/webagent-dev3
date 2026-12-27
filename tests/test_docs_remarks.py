"""Tests for the docs pages an audit is told about, and the small docs remarks filed as issues."""
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def _load(name):
    sys.path.insert(0, str(SERVICE))
    try:
        spec = importlib.util.spec_from_file_location("docs_remarks_" + name, SERVICE / (name + ".py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module
    finally:
        sys.path.remove(str(SERVICE))


AUDIT = _load("audit")


def remark(change):
    return {"criterion": "guide", "verdict": "partly", "evidence": "read the page and the code",
            "required_change": change, "harm": "none", "confidence": "proven"}


class CoveringDocsTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.root = Path(self.folder.name)
        (self.root / "nested").mkdir()
        (self.root / "audit.md").write_text("---\nstatus: current\ncovers: build-service/audit.py, abilities/X/**\n---\n\n# A\n")
        (self.root / "nested" / "other.md").write_text("---\ncovers: web/**\n---\n\n# B\n")
        (self.root / "plain.md").write_text("# No front matter\n")

    def tearDown(self):
        self.folder.cleanup()

    def test_pages_whose_covers_match_a_changed_path_are_returned(self):
        found = AUDIT.docs_covering(["v3/build-service/audit.py", "v3/abilities/X/y/z.py"], self.root)
        self.assertEqual(found, ["docs/audit.md"])

    def test_nested_pages_use_their_docs_relative_path(self):
        self.assertEqual(AUDIT.docs_covering(["web/a/b.js"], self.root), ["docs/nested/other.md"])

    def test_docs_paths_and_unmatched_paths_cover_nothing(self):
        self.assertEqual(AUDIT.docs_covering(["docs/audit.md", "crates/x.rs"], self.root), [])


class DocsPageTests(unittest.TestCase):
    def test_the_first_file_a_change_names_decides(self):
        for change, page in (("In docs/a.md, say it in minutes. See src/a.rs", "docs/a.md"),
                             ("Correct v3/docs/x/b.md.", "docs/x/b.md"),
                             ("In `docs/a.md` and docs/b.md write `levels`", "docs/a.md"),
                             ("Fix src/a.rs, or the sentence in docs/a.md", None),
                             ("Say it in the docs", None), ("In docs/a.json drop the key", None)):
            self.assertEqual(AUDIT._docs_page(change), page, change)


class DocsRemarkTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = AUDIT.AuditStore(Path(folder.name) / "audit.sqlite")

    def released(self, findings, verdict="pass"):
        aid = self.store.create_audit("task-1", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(aid, "a" * 64)
        self.store.record_verdict(aid, "pre", "auditor", verdict, findings)
        self.store.mark_deployed(aid, "job-12345678")
        return aid

    def filed(self):
        return [item for item in self.store.pending_feedback() if item["feedback_id"] is None]

    def test_a_remark_is_filed_once_and_only_after_the_release(self):
        aid = self.released([remark("In docs/a.md, name the limit"), remark("Rename x in src/a.rs"),
                             remark("In docs/b.md, " + "é" * 5000)])
        first, second = self.filed()
        request = first["issue_request"]
        self.assertEqual((request["feature"], request["priority"], request["kind"]), ("docs", "low", "bug"))
        self.assertEqual(request["title"], "docs/a.md: In docs/a.md, name the limit")
        self.assertIn("task-1", request["symptom"])
        for key, limit in (("title", 200), ("symptom", 8000), ("evidence", 8000)):
            self.assertLessEqual(len(second["issue_request"][key].encode()), limit, key)
        self.store.feedback_filed(first["occurrence_id"], 41)
        self.assertEqual([item["occurrence_id"] for item in self.filed()], [aid + "#2"])

    def test_a_remark_never_counts_as_a_finding_that_held_the_release(self):
        aid = self.released([remark("In docs/a.md, name the limit")])
        self.assertEqual(len(self.filed()), 1)
        self.assertEqual(self.store.metrics(30)["pipeline"]["blocking_findings"], 0)

    def test_beside_a_settled_finding_a_remark_stays_a_follow_up(self):
        harm = dict(remark("Fix src/a.rs"), verdict="not met", harm="broken behaviour")
        aid = self.store.create_audit("task-2", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(aid, "a" * 64)
        self.store.record_verdict(aid, "pre", "auditor", "revise", [harm, remark("In docs/a.md, name the limit")])
        with self.store.db:  # the finding was withdrawn, so the release may go
            self.store.db.execute("UPDATE audit_findings SET status='withdrawn' WHERE audit_id=?", (aid,))
            self.store.db.execute("UPDATE audits SET state='prebuild_passed' WHERE id=?", (aid,))
        self.store.mark_deployed(aid, "job-12345678")
        sent = self.store.send_back(aid)
        self.assertEqual(([f["number"] for f in sent["findings"]], len(sent["follow_ups"])), ([1], 1))
        self.assertEqual([item["occurrence_id"] for item in self.filed()], [aid + "#2"])

    def test_a_pass_without_docs_remarks_files_nothing(self):
        self.released([remark("Rename x in src/a.rs")])
        self.assertEqual(self.filed(), [])


class RetiredTimerTests(unittest.TestCase):
    def test_an_install_takes_away_the_daily_docs_timer_of_an_earlier_one(self):
        lifecycle, calls = _load("lifecycle"), []
        with tempfile.TemporaryDirectory() as units:
            old = [Path(units) / ("webagent-dev-docs-review" + kind) for kind in (".service", ".timer")]
            for unit in old:
                unit.write_text("old")
            install = lambda: lifecycle.install_nightly_tests(
                {"instance": "development"}, "/srv/build", "owner", units, lambda *a, **k: calls.append(a[0]))
            self.assertTrue(install()["changed"])
            self.assertFalse(any(unit.exists() for unit in old))
            self.assertIn(["systemctl", "disable", "--now", "webagent-dev-docs-review.timer"], calls)
            self.assertFalse(install()["changed"])


if __name__ == "__main__":
    unittest.main()
