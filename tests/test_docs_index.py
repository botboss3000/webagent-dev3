"""Release-time docs/index.md generation from document front matter and headings."""
import importlib.util
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import test_admin_build as fixtures

PATH = Path(__file__).resolve().parents[1] / "build-service/docs_index.py"
spec = importlib.util.spec_from_file_location("docs_index", PATH)
docs_index = importlib.util.module_from_spec(spec)
spec.loader.exec_module(docs_index)
release = fixtures.host.release
validate = fixtures.host.context_digest


def entries(**files):
    return {name: (0o644, body.encode()) for name, body in files.items()}


class RegenerateTests(unittest.TestCase):
    def test_sections_front_matter_inline_status_and_exclusions(self):
        docs = entries(**{
            "v3/docs/index.md": "old index\n",
            "v3/docs/alpha.md": "---\nstatus: living\nsummary: Alpha | notes\n---\n# Alpha title\n",
            "v3/docs/beta.md": "# Beta heading\n\nStatus: open (later note)\n",
            "v3/docs/README.md": "# Readme\n",
            "v3/docs/_draft.md": "# Draft\n",
            "v3/docs/hidden.md": "---\nindex: false\n---\n# Hidden\n",
            "v3/docs/sub/gamma.md": "---\ntitle: Gamma\n---\nBody\n",
            "v3/docs/sub/README.md": "# Sub readme\n",
            "v3/README.md": "# Root readme\n",
        })
        mode, body = docs_index.regenerate(docs)
        self.assertEqual(mode, 0o644)
        text = body.decode()
        self.assertIn("[Alpha title](alpha.md) | Alpha \\| notes | living |", text)
        self.assertIn("[Beta heading](beta.md)", text)
        self.assertIn("| open |", text)
        self.assertIn("## sub/\n", text)
        self.assertIn("[Gamma](sub/gamma.md)", text)
        self.assertNotIn("Readme", text)
        self.assertNotIn("Draft", text)
        self.assertNotIn("Hidden", text)
        self.assertNotIn("Root readme", text)
        self.assertLess(text.index("## Documents"), text.index("## sub/"))
        self.assertEqual(docs_index.regenerate(docs), (mode, body))

    def test_missing_index_is_not_created(self):
        docs = entries(**{"v3/docs/alpha.md": "# Alpha\n"})
        self.assertIsNone(docs_index.regenerate(docs))


class CandidateHookTests(unittest.TestCase):
    def test_candidate_adds_index_only_when_generated_bytes_differ(self):
        blob = fixtures.context(extra={
            "v3/docs/index.md": "stale\n",
            "v3/docs/alpha.md": "# Alpha\n\nStatus: planned\n",
        })
        changed = ["v3/docs/alpha.md"]
        updated, changed_paths = fixtures.host.Broker._docs_index_candidate(None, blob, changed)
        self.assertEqual(changed_paths, ["v3/docs/alpha.md", "v3/docs/index.md"])
        docs = release.entries(updated, validate)
        self.assertIn("[Alpha](alpha.md)", docs["v3/docs/index.md"][1].decode())
        self.assertNotIn("stale", docs["v3/docs/index.md"][1].decode())
        again, same_paths = fixtures.host.Broker._docs_index_candidate(None, updated, changed_paths)
        self.assertEqual(again, updated)
        self.assertEqual(same_paths, changed_paths)

    def test_the_same_candidate_is_indexed_once_and_changed_bytes_again(self):
        """12-21 group L: start passes rebuild a queued release's candidate under the broker lock each time."""
        host = fixtures.host
        blob = fixtures.context(extra={"v3/docs/index.md": "stale\n", "v3/docs/alpha.md": "# Alpha\n\nStatus: planned\n"})
        other = fixtures.context(extra={"v3/docs/index.md": "stale\n", "v3/docs/beta.md": "# Beta\n\nStatus: planned\n"})
        host._DOCS_INDEX_CANDIDATES.clear()
        with unittest.mock.patch.object(host.docs_index, "regenerate", wraps=host.docs_index.regenerate) as built:
            first = host.Broker._docs_index_candidate(None, blob, ["v3/docs/alpha.md"])
            first[1].append("caller's own list")
            second = host.Broker._docs_index_candidate(None, blob, ["v3/docs/alpha.md"])
            self.assertEqual(built.call_count, 1)
            self.assertEqual(second, (first[0], ["v3/docs/alpha.md", "v3/docs/index.md"]))
            host.Broker._docs_index_candidate(None, other, ["v3/docs/beta.md"])
            self.assertEqual(built.call_count, 2)

    def test_candidate_keeps_rows_for_docs_the_task_did_not_change(self):
        # The candidate starts from the live release, so docs added after the task's base
        # are in it and the regenerated index keeps their rows.
        blob = fixtures.context(extra={
            "v3/docs/index.md": "stale\n",
            "v3/docs/alpha.md": "# Alpha two\n",
            "v3/docs/roadmap/draft-merging-queue.md": "# Draft merging queue\n",
            "v3/docs/small-model-support.md": "# Small model support\n",
        })
        updated, _ = fixtures.host.Broker._docs_index_candidate(None, blob, ["v3/docs/alpha.md"])
        text = release.entries(updated, validate)["v3/docs/index.md"][1].decode()
        self.assertIn("[Alpha two](alpha.md)", text)
        self.assertIn("[Draft merging queue](roadmap/draft-merging-queue.md)", text)
        self.assertIn("[Small model support](small-model-support.md)", text)

    def test_docs_index_never_pauses_a_release_for_checkout_drift(self):
        class Stub:
            checked = None
            saved = 0
            def _sync_report(self, live, candidate, changed, base=None):
                Stub.checked = list(changed)
                return {"affected": list(changed), "digest": "x"}
            def _task_base(self, job):
                return None
            def _save(self, job):
                Stub.saved += 1
        job = {}
        self.assertTrue(fixtures.host.Broker._sync_job(Stub(), job, None, None, [docs_index.INDEX_PATH]))
        self.assertEqual([], Stub.checked)
        changed = ["v3/docs/alpha.md", docs_index.INDEX_PATH]
        self.assertFalse(fixtures.host.Broker._sync_job(Stub(), job, None, None, changed))
        self.assertEqual(["v3/docs/alpha.md"], Stub.checked)
        self.assertEqual("needs_decision", job["status"])

    def test_candidate_without_index_is_unchanged(self):
        blob = fixtures.context(extra={"v3/docs/alpha.md": "# Alpha\n"})
        unchanged, paths = fixtures.host.Broker._docs_index_candidate(None, blob, ["v3/docs/alpha.md"])
        self.assertEqual(unchanged, blob)
        self.assertEqual(paths, ["v3/docs/alpha.md"])


class LessonNameTests(unittest.TestCase):
    """Names in a build lesson's hint: only a name the checkout really lost is reported."""

    def test_json_files_and_operator_tools_are_not_outdated(self):
        with tempfile.TemporaryDirectory() as temporary:
            subprocess.run(["git", "init", "-q", temporary], check=True)
            (Path(temporary) / "kept.py").write_text("x = 1\n")
            hint = "Add it to settings-catalog.json and `x.settings.json`, run broker-cycle.py and kept.py, not lost.js or web/gone.js."
            self.assertEqual(["lost.js", "web/gone.js"], sorted(docs_index.missing_names(temporary, {"one": (hint, ()), "two": ("no names", ())})["one"]))


class ContentDriftTests(unittest.TestCase):
    """Issue 198: drift is judged on content, a proceed digest is stable, the index is never drift."""

    def blobs(self, live, checkout, candidate, **other):
        make = lambda text, extra: fixtures.context(extra={"v3/src/a.rs": text, **extra})
        return make(live, {}), make(checkout, other), make(candidate, {})

    def test_merge3_merges_separate_lines_and_refuses_overlaps(self):
        self.assertEqual(release.merge3(b"a\nb\nc\n", b"A\nb\nc\n", b"a\nb\nC\n"), b"A\nb\nC\n")
        self.assertEqual(release.merge3(b"a\nb\n", b"A\nb\n", b"A\nb\n"), b"A\nb\n")
        self.assertIsNone(release.merge3(b"a\nb\nc\n", b"A\nb\nc\n", b"X\nb\nc\n"))

    def test_draft_holding_live_text_plus_its_change_needs_no_decision(self):
        live, checkout, candidate = self.blobs("a\nb\nc\n", "A\nb\nc\n", "A\nb\nC\n")
        report = release.checkout_drift(live, checkout, candidate, ["v3/src/a.rs"], validate)
        self.assertEqual((report["total"], report["affected"], report["promotion_conflicts"]), (1, 0, 0))
        self.assertTrue(report["files"][0]["merges_cleanly"])
        live, checkout, candidate = self.blobs("a\nb\nc\n", "A\nb\nc\n", "X\nb\nc\n")
        report = release.checkout_drift(live, checkout, candidate, ["v3/src/a.rs"], validate)
        self.assertEqual(report["affected"], 1)

    def test_digest_ignores_unrelated_drift_and_index_is_never_drift(self):
        live, checkout, candidate = self.blobs("a\nb\nc\n", "A\nb\nc\n", "X\nb\nc\n")
        first = release.checkout_drift(live, checkout, candidate, ["v3/src/a.rs"], validate)
        _, other, _ = self.blobs("a\nb\nc\n", "A\nb\nc\n", "X\nb\nc\n",
                                 **{"v3/src/other.rs": "drift\n", "v3/docs/index.md": "regenerated\n"})
        again = release.checkout_drift(live, other, candidate, ["v3/src/a.rs", "v3/docs/index.md"], validate)
        self.assertEqual(first["digest"], again["digest"])
        self.assertNotIn("docs/index.md", [row["path"] for row in again["files"]])

    def test_proceed_with_reported_digest_does_not_pause_again(self):
        class Stub:
            def _sync_report(self, live, candidate, changed, base=None):
                return {"affected": 1, "digest": "d1"}
            def _task_base(self, job):
                return None
            def _save(self, job):
                pass
        job = {"sync_ack_digest": "d1"}
        self.assertTrue(fixtures.host.Broker._sync_job(Stub(), job, None, None, ["v3/src/a.rs"]))
        self.assertNotIn("status", job)

    def test_promotion_merges_checkout_edits_and_rewrites_index(self):
        import tempfile
        before = fixtures.context(extra={"v3/src/a.rs": "a\nb\nc\n", "v3/docs/index.md": "old\n"})
        after = fixtures.context(extra={"v3/src/a.rs": "a\nb\nC\n", "v3/docs/index.md": "new\n"})
        with tempfile.TemporaryDirectory() as root:
            for name, text in (("v3/src/a.rs", "A\nb\nc\n"), ("v3/docs/index.md", "changed meanwhile\n")):
                path = Path(root) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
            release.promote_checkout(root, before, after, ["v3/src/a.rs", "v3/docs/index.md"], validate)
            self.assertEqual((Path(root) / "v3/src/a.rs").read_text(), "A\nb\nC\n")
            self.assertEqual((Path(root) / "v3/docs/index.md").read_text(), "new\n")
