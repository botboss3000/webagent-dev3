"""Tests for the docs pages an audit is told about, and the small docs remarks filed as issues."""
import importlib.util
import subprocess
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


AUDIT, INDEX = _load("audit"), _load("docs_index")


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

    def test_remarks_wait_for_the_docs_check_and_become_one_issue_per_page(self):
        aid = self.released([remark("In docs/a.md, name the limit"), remark("Rename x in src/a.rs"),
                             remark("In docs/a.md, say minutes"), remark("In docs/b.md, " + "\u00e9" * 5000)])
        self.assertEqual(self.filed(), [])
        self.assertEqual(self.store.docs_follow_ups(aid)["state"], "checking")
        self.store.docs_checked(aid, {"docs/a.md": {"names": ["old_name"], "size": "In docs/a.md, split it"}})
        first, second = self.filed()
        request = first["issue_request"]
        self.assertEqual((request["feature"], request["priority"], request["kind"], request["error_signature"]),
                         ("docs", "low", "bug", "docs-page:docs/a.md"))
        for text in ("task-1", "name the limit", "say minutes", "`old_name`", "split it"):
            self.assertIn(text, request["symptom"])
        for key, limit in (("title", 200), ("symptom", 8000), ("evidence", 8000)):
            self.assertLessEqual(len(second["issue_request"][key].encode()), limit, key)
        self.store.feedback_filed(first["occurrence_id"], 41)
        self.assertEqual([item["occurrence_id"] for item in self.filed()], [aid + "#docs/b.md"])
        self.assertEqual(self.store.docs_follow_ups(aid)["state"], "filing")
        self.assertEqual(self.store.undelivered_docs_notes(), [])

    def test_the_builder_is_told_once_with_the_issue_numbers(self):
        aid = self.released([remark("In docs/a.md, name the limit")])
        self.store.docs_checked(aid, {})
        self.store.feedback_filed(self.filed()[0]["occurrence_id"], 41)
        (note,) = self.store.undelivered_docs_notes()
        self.assertEqual(note[:3], (aid, "task-1", "chat-1"))
        self.assertIn("issue #41, docs/a.md: In docs/a.md, name the limit", note[3])
        self.assertEqual(self.store.docs_follow_ups(aid), {"state": "filed", "text": note[3]})
        self.store.verdict_delivered("docs-" + aid)
        self.assertEqual(self.store.undelivered_docs_notes(), [])
        with self.assertRaises(AUDIT.AuditError):
            self.store.verdict_delivered("docs-aud-0000")
        with self.assertRaises(AUDIT.AuditError):
            self.store.feedback_filed(aid + "#docs/none.md", 3)

    def test_an_outdated_name_is_reported_once_per_page(self):
        found = {"docs/a.md": {"names": ["old_name"]}}
        other = [remark("Rename x in src/a.rs")]
        self.store.docs_checked(self.released(other), found)
        self.assertEqual(len(self.filed()), 1)
        self.store.docs_checked(self.released(other), found)
        self.assertEqual(len(self.filed()), 1)

    def test_names_past_the_limit_are_reported_by_the_next_release(self):
        names = ["name_%02d" % number for number in range(AUDIT.DOCS_NAMES_SHOWN + 1)]
        for shown in (names[:-1], names[-1:]):
            aid = self.released([remark("Rename x in src/a.rs")])
            self.store.docs_checked(aid, {"docs/a.md": {"names": names}})
            (item,) = [item for item in self.filed() if item["occurrence_id"].startswith(aid)]
            self.assertEqual([name for name in names if "`%s`" % name in item["issue_request"]["symptom"]], shown)

    def test_a_check_lost_in_a_restart_holds_the_remarks_back_only_for_a_while(self):
        aid = self.released([remark("In docs/a.md, name the limit")])
        with self.store.db:
            self.store.db.execute("UPDATE docs_follow_ups SET created_at=created_at-?", (AUDIT.DOCS_CHECK_SECONDS + 1,))
            self.store.db.execute("UPDATE audits SET updated_at=updated_at-?", (AUDIT.DOCS_CHECK_SECONDS + 1,))
        self.assertEqual(len(self.filed()), 1)
        self.assertEqual(self.store.docs_follow_ups(aid)["state"], "filing")

    def test_a_remark_never_counts_as_a_finding_that_held_the_release(self):
        self.store.docs_checked(self.released([remark("In docs/a.md, name the limit")]), {})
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
        self.store.docs_checked(aid, {})
        sent = self.store.send_back(aid)
        self.assertEqual(([f["number"] for f in sent["findings"]], len(sent["follow_ups"])), ([1], 1))
        self.assertEqual([item["occurrence_id"] for item in self.filed()], [aid + "#docs/a.md"])

    def test_a_pass_without_docs_remarks_files_nothing(self):
        aid = self.released([remark("Rename x in src/a.rs")])
        self.store.docs_checked(aid, {})
        self.assertEqual(self.filed(), [])
        self.assertEqual(self.store.docs_follow_ups(aid)["state"], "none")

    def test_a_docs_fault_never_holds_and_sets_the_issue_priority(self):
        proven = {"harm": "broken behaviour", "confidence": "proven", "verdict": "not met"}
        for fault, priority in (("false page", "normal"), ("false security page", "high"), ("incomplete", "low")):
            aid = self.released([{**remark("In docs/%s.md, correct it" % fault.replace(" ", "-")), **proven, "docs": fault}], "revise")
            self.store.docs_checked(aid, {})
            (item,) = [item for item in self.filed() if item["occurrence_id"].startswith(aid)]
            self.assertEqual(item["issue_request"]["priority"], priority, fault)
        with self.assertRaisesRegex(AUDIT.AuditError, "starts with the page"):
            AUDIT._validate_findings([{**remark("Fix src/a.rs"), "docs": "false page"}], [{"id": "guide", "text": "x"}])
        with self.assertRaisesRegex(AUDIT.AuditError, "finding docs must be"):
            AUDIT._validate_findings([{**remark("In docs/a.md, x"), "docs": "old"}], [{"id": "guide", "text": "x"}])


def known(relation, entry=7, note="the same refusal"):
    return {"criterion": "guide", "verdict": "met", "evidence": "read it", "required_change": "",
            "known_issues": [{"entry": entry, "relation": relation, "note": note}]}


class KnownIssueTests(DocsRemarkTests):
    """User, 12-31: the auditor names known issues; they are information and never widen the builder's work."""
    def test_seen_again_and_fixed_reach_the_tracker_only_once_live(self):
        aid = self.released([known("seen again"), known("fixed", 8), known("worked on", 9)])
        (again,) = self.filed()
        self.assertEqual((again["issue_request"]["action"], again["issue_request"]["entry"]), ("occurrence", 7))
        self.assertIn("task-1", again["issue_request"]["note"])
        (fixed,) = self.store.pending_resolutions()
        self.assertEqual(fixed["entry"], 8)
        self.assertIn("job-12345678", fixed["note"])
        self.store.feedback_filed(again["occurrence_id"], 7)
        self.store.feedback_filed(fixed["occurrence_id"], 8)
        self.assertEqual((self.filed(), self.store.pending_resolutions()), ([], []))
        with self.assertRaises(AUDIT.AuditError):
            self.store.feedback_filed(aid + "!9", 3)

    def test_the_builder_reads_them_as_information(self):
        note = self.store.pass_note(self.released([known("related")]))
        self.assertIn("Do not fix these in this release", note)
        self.assertIn("issue #7 is about the same code: the same refusal", note)

    def test_a_send_back_names_them_apart_from_what_to_fix(self):
        harm = dict(remark("Fix src/a.rs"), verdict="not met", harm="broken behaviour",
                    known_issues=known("related")["known_issues"])
        aid = self.store.create_audit("task-9", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(aid, "a" * 64)
        self.store.record_verdict(aid, "pre", "auditor", "revise", [harm])
        text = self.store.builder_text(aid)
        self.assertLess(text.index("Fix src/a.rs"), text.index(AUDIT.KNOWN_ISSUES))
        self.assertNotIn(AUDIT.KNOWN_ISSUES, self.store.builder_text(aid, limit=300))

    def test_an_older_fault_holds_nothing_and_becomes_an_issue(self):
        old = dict(remark("In src/b.rs, close the file"), verdict="not met", harm="data loss", existing=True,
                   cause="missing guidance", area="Files")
        aid = self.released([old], "revise")
        (item,) = self.filed()
        request = item["issue_request"]
        self.assertEqual((request["action"], request["feature"], request["priority"]), ("submit", "Files", "high"))
        self.assertIn("do not fix it here", self.store.pass_note(aid))
        self.assertEqual(self.store.send_back(aid), None)

    def test_an_older_fault_with_an_issue_is_not_filed_twice(self):
        old = dict(remark("In src/b.rs, close the file"), existing=True, known_issues=known("seen again")["known_issues"])
        self.released([old])
        self.assertEqual([item["issue_request"]["action"] for item in self.filed()], ["occurrence"])

    def test_every_verdict_of_the_release_counts_and_the_newest_decides(self):
        def fault(path):
            return dict(remark("In %s, close the file" % path), existing=True, known_issues=known("related")["known_issues"])
        aid = self.store.create_audit("task-7", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(aid, "a" * 64)
        harm = dict(remark("Fix src/a.rs"), verdict="not met", harm="broken behaviour")
        self.store.record_verdict(aid, "pre", "auditor", "revise", [harm, fault("src/b.rs"), known("seen again", 9)])
        self.assertIn("do not fix it here", self.store.builder_text(aid, limit=700))
        self.store.bind_inputs(aid, "b" * 64)
        self.store.record_verdict(aid, "pre", "auditor", "pass", [known("fixed", 9), fault("src/b.rs"), fault("src/c.rs")])
        self.store.mark_deployed(aid, "job-12345678")
        changes = [item["issue_request"]["title"] for item in self.filed()]
        self.assertEqual(changes, ["In src/b.rs, close the file", "In src/c.rs, close the file"])
        self.assertEqual([row["entry"] for row in self.store.pending_resolutions()], [9])

    def test_two_older_faults_in_one_file_are_both_filed_and_a_repeat_once(self):
        faults = [dict(remark(change), existing=True) for change in
                  ("In src/b.rs, close the file", "In src/b.rs,  close the\nfile", "In src/b.rs, check the length")]
        self.released(faults)
        self.assertEqual(len(self.filed()), 2)

    def test_a_late_verdict_reaches_the_tracker_too(self):
        aid = self.store.create_audit("task-8", "chat-1", None, ["src/a.rs"], "code")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.skip_stage(aid, "pre")
        self.store.mark_deployed(aid, "job-12345678", {"agent_id": "build_auditor", "message": "Look"})
        self.assertEqual(self.filed(), [])
        old = dict(remark("In src/b.rs, close the file"), existing=True)
        page = dict(remark("In docs/a.md, name the limit"), docs="false page")
        self.store.record_verdict(aid, "post", "auditor", "revise", [old, page, known("seen again")])
        self.store.docs_checked(aid, {})
        self.assertEqual(sorted(item["issue_request"]["action"] for item in self.filed()), ["occurrence", "submit", "submit"])

    def test_malformed_and_too_many_known_issues_are_refused(self):
        bad = [[], [{"entry": 0, "relation": "fixed", "note": "x"}], [{"entry": 1, "relation": "same", "note": "x"}],
               [{"entry": 1, "relation": "fixed", "note": ""}], [{"entry": 1, "relation": "fixed", "note": "x", "more": 1}]]
        for rows in bad:
            with self.subTest(rows), self.assertRaises(AUDIT.AuditError):
                AUDIT._validate_findings([{**known("fixed"), "known_issues": rows}], [{"id": "guide", "text": "x"}])
        with self.assertRaisesRegex(AUDIT.AuditError, "at most 3"):
            AUDIT._validate_findings([known("related", entry) for entry in range(1, 5)], [{"id": "guide", "text": "x"}])


class OpenDocsIssueTests(CoveringDocsTests):
    def setUp(self):
        super().setUp()
        self.store = AUDIT.AuditStore(self.root / "audit.sqlite")
        self.addCleanup(self.store.close)
        self.store.docs_issues_reported([{"entry": 5, "page": "docs/audit.md", "task": "", "detail": "wrong limit"},
                                         {"entry": 6, "page": "docs/nested/other.md", "task": "t-2", "detail": "old name"}])

    def test_pages_that_describe_or_are_the_changed_files(self):
        entries = lambda paths: [row["entry"] for row in self.store.docs_issues(paths, self.root)]
        self.assertEqual(entries(["v3/build-service/audit.py"]), [5])
        self.assertEqual(entries(["docs/nested/other.md"]), [6])
        self.assertEqual(entries(["web/a.js", "build-service/audit.py"]), [6, 5])
        self.assertEqual(entries(["crates/x.rs"]), [])

    def test_a_report_replaces_the_last_one_and_a_malformed_one_changes_nothing(self):
        for bad in ({}, [{"entry": 1}], [{"entry": 1, "page": "src/a.rs", "task": "", "detail": ""}]):
            with self.assertRaises(AUDIT.AuditError):
                self.store.docs_issues_reported(bad)
        self.assertEqual(len(self.store.docs_issues(["web/a.js"], self.root)), 1)
        self.store.docs_issues_reported([])
        self.assertEqual(self.store.docs_issues(["web/a.js"], self.root), [])

    def test_the_brief_names_the_open_issue_beside_its_page(self):
        lines = AUDIT.docs_section(["build-service/audit.py"], ["docs/audit.md", "docs/b.md"], self.store.docs_issues(
            ["build-service/audit.py"], self.root))
        self.assertIn("- docs/audit.md (not edited); open issue #5", lines)
        self.assertIn("- docs/b.md (not edited)", lines)


class PageAdviceTests(unittest.TestCase):
    def test_only_a_release_that_makes_a_page_too_large_is_told(self):
        guide = INDEX.SIZE_GUIDE_BYTES
        for before, after, told in ((guide - 5, guide + 5, True), (0, guide + 5, True), (guide - 9, guide, False),
                                    (guide + 5, guide + 5 + INDEX.SIZE_GROWTH_BYTES, True), (guide + 5, guide + 50, False),
                                    (guide * 3, guide * 2, False)):
            self.assertEqual(INDEX.size_advice("docs/a.md", "x" * before, "x" * after) is not None, told, (before, after))

    def test_names_no_source_file_has_are_found(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name, text in (("crates/a/src/kept.rs", "fn kept_name() {}"), ("src/big.rs", "struct KeptType;"),
                               ("docs/other.md", "gone_name"), (".gitignore", "plugins/"), ("plugins/kept/run", ""), ("docs/planned.md", "---\nstatus: planned\n---\n`gone_name`"),
                               ("docs/a.md", "---\nstatus: living\n---\n# A\n`kept_name()`, `x::KeptType`, `src/kept.rs`, "
                                "`crates/a/`, `plugins/kept/`, `kept.rs`, `plain`, `gone_name`, `src/gone.rs`, `gone.js`\n\n"
                                "`old_thing` was removed.\n\n```\n`in_code`\n```\n\n## Later (Planned)\n\n`new_thing`\n\n"
                                "## Limits\n\n`gone_limit`\n")):
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text)
            subprocess.run(["git", "init", "-q", folder], check=True)
            found = INDEX.outdated_names(root, ["docs/a.md", "docs/planned.md", "docs/missing.md"])
        self.assertEqual(found, {"docs/a.md": ["gone.js", "src/gone.rs", "gone_limit", "gone_name"]})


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
