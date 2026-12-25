"""The Build Auditor's mode texts are documented, fit the agent's limits and stay out of the shared skill."""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "abilities/Administrator/prebuild_audit/skills/prebuild_audit.skill.md"
MARKER = "Most dangerous path"


def modes():
    found = {}
    for part in (ROOT / "docs/build-audit-modes.md").read_text(encoding="utf-8").split("\n## Mode `")[1:]:
        name, body = part.split("`", 1)
        fields = dict(re.findall(r"^- (Label|Description|Step label): `([^`]*)`$", body, re.M))
        fields["prompt"], fields["turn"] = re.findall(r"^```text\n(.*?)\n```$", body, re.M | re.S)
        found[name] = fields
    return found


class BuildAuditModesTests(unittest.TestCase):
    def test_each_mode_is_documented_and_fits_the_agents_limits(self):
        found = modes()
        self.assertEqual(list(found), ["prebuild", "dispute", "postbuild"])
        limits = {"Label": 40, "Description": 240, "Step label": 60, "prompt": 30000, "turn": 4000}  # modes.rs normalize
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
