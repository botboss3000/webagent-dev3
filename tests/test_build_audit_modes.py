"""The Build Auditor's mode texts are documented, fit the agent's limits and stay out of the shared skill."""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "abilities/Administrator/prebuild_audit/skills/prebuild_audit.skill.md"
MARKER = "Most dangerous path"


def modes():
    text = (ROOT / "crates/modules/agents/src/build_auditor_setup.md").read_text(encoding="utf-8")
    parts = dict(re.findall(r"^## ((?:Mode|Step reminder): \w+)\n(.*?)(?=^## |\Z)", text, re.M | re.S))
    return {name.split(": ")[1]: {"prompt": body.strip(), "turn": parts["Step reminder: " + name.split(": ")[1]].strip()}
            for name, body in parts.items() if name.startswith("Mode: ")}


class BuildAuditModesTests(unittest.TestCase):
    def test_each_mode_is_documented_and_fits_the_agents_limits(self):
        found = modes()
        self.assertEqual(list(found), ["prebuild", "dispute", "postbuild"])
        limits = {"prompt": 30000, "turn": 4000}  # modes.rs normalize
        for name, fields in found.items():
            for key, limit in limits.items():
                self.assertTrue(0 < len(fields[key]) <= limit, name + " " + key)

    def test_each_mode_names_the_tool_that_records_its_answer(self):
        tools = {"prebuild": "prebuild_audit_verdict", "dispute": "prebuild_audit_dispute_result",
                 "postbuild": "prebuild_audit_verdict"}
        for name, fields in modes().items():
            self.assertIn(tools[name], fields["prompt"])
            self.assertIn(tools[name], fields["turn"])

    def test_the_skill_is_shared_and_the_proof_phrase_is_only_in_the_mode(self):
        skill = " ".join(SKILL.read_text(encoding="utf-8").split())
        self.assertNotIn("You are the", skill)
        self.assertNotIn(MARKER, skill)
        # Name no build-service file in this test: it would join the broker test gate, which runs without docs/ and
        # abilities/, and fail there. That the broker's message lacks the phrase is asserted in test_build_audit_wiring.
        self.assertIn(MARKER, modes()["prebuild"]["prompt"])

    def test_the_skill_accepts_docs_released_separately(self):
        skill = " ".join(SKILL.read_text(encoding="utf-8").split())
        for text in ("never call that a split", "docs/index.md", "prebuild_audit_task_view", "never excuses lost data"):
            self.assertIn(text, skill)


if __name__ == "__main__":
    unittest.main()
