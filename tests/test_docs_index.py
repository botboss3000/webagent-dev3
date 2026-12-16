"""Release-time docs/index.md generation from document front matter and headings."""
import importlib.util
import unittest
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
