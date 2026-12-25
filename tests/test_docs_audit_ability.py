"""Tests for the docs_audit ability package: the runner contract and its manifests."""
import importlib.util
import json
import re
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1] / "abilities" / "Administrator" / "docs_audit"


def _runner():
    spec = importlib.util.spec_from_file_location("docs_audit_runner", PACKAGE / "runner.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


RUNNER = _runner()


def _decision(**changes):
    decision = {
        "doc": "docs/build-audit.md",
        "decision": "unchanged",
        "reason": "The page still matches the code.",
        "necessary": False,
        "plain": True,
        "follow_ups": [],
    }
    decision.update(changes)
    return decision


def _call(arguments):
    return RUNNER.respond({
        "protocol": 1,
        "invocation_id": "inv-1",
        "tool": "docs_audit_verdict",
        "arguments": arguments,
    })


class DocsDecisionTests(unittest.TestCase):
    def test_unchanged_decision_is_accepted(self):
        reply = _call(_decision())
        self.assertEqual(reply["status"], "success")
        self.assertEqual(reply["output"]["decision"], "unchanged")

    def test_update_must_be_necessary_and_plain(self):
        reply = _call(_decision(decision="update", necessary=True, plain=False))
        self.assertEqual(reply["status"], "failed")
        self.assertIn("necessary and plain", reply["output"]["error"])

    def test_necessary_plain_update_is_accepted(self):
        reply = _call(_decision(decision="update", necessary=True, plain=True))
        self.assertEqual(reply["status"], "success")

    def test_doc_path_must_be_a_docs_markdown_file(self):
        for doc in ("README.md", "docs/../secret.md", "docs/notes.txt", "/etc/docs/x.md"):
            with self.subTest(doc=doc):
                self.assertEqual(_call(_decision(doc=doc))["status"], "failed")

    def test_follow_ups_are_capped_and_strict(self):
        many = [{"title": "pointer gone", "detail": "file moved"}] * 9
        self.assertEqual(_call(_decision(follow_ups=many))["status"], "failed")
        extra = [{"title": "pointer gone", "detail": "file moved", "line": 4}]
        self.assertEqual(_call(_decision(follow_ups=extra))["status"], "failed")

    def test_follow_up_is_kept_with_trimmed_text(self):
        follow = [{"title": "  pointer gone  ", "detail": " file moved "}]
        reply = _call(_decision(follow_ups=follow))
        self.assertEqual(reply["output"]["follow_ups"], [{"title": "pointer gone", "detail": "file moved"}])

    def test_unknown_tool_is_refused(self):
        reply = RUNNER.respond({"protocol": 1, "invocation_id": "inv-2", "tool": "other", "arguments": {}})
        self.assertEqual(reply["status"], "failed")


class DocsPackageManifestTests(unittest.TestCase):
    def test_manifest_schema_and_runner_name_the_same_tool(self):
        plugin = json.loads((PACKAGE / "plugin.json").read_text())
        ability = json.loads((PACKAGE / "docs_audit.json").read_text())
        # Tool definitions live in tool folders since 12-18 (9578160a; schemas.json before).
        schemas = [json.loads((PACKAGE / "tools" / name / (name + ".tool.json")).read_text()) for name in plugin["tools"]]
        names = [schema["name"] for schema in schemas]
        self.assertEqual(plugin["tools"], ["docs_audit_verdict"])
        self.assertEqual(ability["tools"], ["docs_audit_verdict"])
        self.assertEqual(names, ["docs_audit_verdict"])
        self.assertEqual(RUNNER.TOOL, "docs_audit_verdict")

    def test_package_is_isolated_administrator_tier_with_existing_assets(self):
        plugin = json.loads((PACKAGE / "plugin.json").read_text())
        self.assertEqual(plugin["dispatch"], "isolated")
        self.assertEqual(plugin["protocol"], 1)
        for asset in plugin["build"]["assets"]:
            self.assertTrue((PACKAGE / asset).is_file(), asset)
        ability = json.loads((PACKAGE / "docs_audit.json").read_text())
        self.assertEqual(ability["owner_tier"], ["administrator"])


class DocsStyleAndCoverageTests(unittest.TestCase):
    ROOT = Path(__file__).resolve().parents[1]

    def _front_matter(self, text):
        lines = text.splitlines()
        self.assertEqual(lines[0], "---")
        end = lines.index("---", 1)
        return dict(line.split(":", 1) for line in lines[1:end] if ":" in line)

    def test_build_audit_doc_lists_covered_paths(self):
        text = (self.ROOT / "docs" / "build-audit.md").read_text()
        covers = self._front_matter(text).get("covers", "").strip()
        self.assertIn("abilities/Administrator/docs_audit/**", covers)
        # The post-build ability package was removed (R7); the doc no longer covers it.
        self.assertNotIn("postbuild_audit", covers)

    def test_skill_states_style_rule_both_examples_and_pointer_format(self):
        skill = (PACKAGE / "skills" / "docs_audit.skill.md").read_text()
        for heading in ("## The style rule", "## Good example", "## Noisy example", "## Where the code is"):
            with self.subTest(heading=heading):
                self.assertIn(heading, skill)
        self.assertIsNone(re.search(r"\bline\s+\d+\s*\)", skill))
        self.assertIn("necessary", skill)
        self.assertIn("plain", skill)
        self.assertNotIn("postbuild_audit", skill)


if __name__ == "__main__":
    unittest.main()
