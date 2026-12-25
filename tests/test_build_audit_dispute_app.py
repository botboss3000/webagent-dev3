"""The dispute check's result tool (prebuild_audit runner) and the dispute action of the build tools."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "abilities/Administrator/host_admin/tools"
# The broker's first test run has no app files (abilities included); these tests run in its second run.
ADMINISTRATOR_PACK = (ROOT / "abilities/Administrator").is_dir()


def run(tool, arguments):
    request = {"protocol": 1, "invocation_id": "inv-1", "tool": tool, "arguments": arguments}
    done = subprocess.run([sys.executable, str(ROOT / "abilities/Administrator/prebuild_audit/runner.py")],
                          input=json.dumps(request), capture_output=True, text=True, check=True)
    return json.loads(done.stdout)


def dispute(*rows):
    return run("prebuild_audit_dispute_result", {"results": list(rows)})


def row(number=3, result="stands", **extra):
    return {"number": number, "result": result, "evidence": "Opened a.rs line 4; the guard is missing.", **extra}


@unittest.skipUnless(ADMINISTRATOR_PACK, "needs the Administrator pack")
class DisputeResultTests(unittest.TestCase):
    def test_each_result_with_its_fields_is_accepted_and_a_quote_kept_exactly(self):
        done = dispute(row(1), row(2, "unproven"),
                       row(3, "withdrawn", quote_from="build-service/audit.py", quote="    if guard:"),
                       row(4, "user decides", question="Should Z stay?"),
                       row(5, "stands", quote_from="request", quote="keep Z for admins"))
        self.assertEqual(done["status"], "success", done)
        results = done["output"]["results"]
        self.assertEqual([item["number"] for item in results], [1, 2, 3, 4, 5])
        self.assertEqual(results[2]["quote"], "    if guard:")
        self.assertEqual(results[3]["question"], "Should Z stay?")

    def test_a_result_without_the_fields_it_needs_is_refused(self):
        self.assertIn("needs quote_from", dispute(row(3, "withdrawn"))["output"]["error"])
        self.assertIn("needs question", dispute(row(3, "user decides"))["output"]["error"])
        self.assertIn("needs quote_from", dispute(row(3, "stands", quote="only half"))["output"]["error"])

    def test_a_question_belongs_only_to_user_decides(self):
        self.assertIn("takes no question", dispute(row(3, question="Why?"))["output"]["error"])
        for empty in (None, "", "  "):
            done = dispute(row(3, question=empty))
            self.assertEqual(done["status"], "success", empty)
            self.assertNotIn("question", done["output"]["results"][0])

    def test_malformed_results_are_refused(self):
        bad = [
            {"results": []},
            {"results": [row(n) for n in range(1, 18)]},
            {"results": [row(3), row(3)]},
            {"results": [row(True)]},
            {"results": [row(0)]},
            {"results": [row(3, colour="red")]},
            {"results": [row(3, evidence="x" * 4001)]},
            {"results": [row(3)], "verdict": "pass"},
        ]
        for arguments in bad:
            self.assertEqual(run("prebuild_audit_dispute_result", arguments)["status"], "failed", arguments)

    def test_an_unknown_tool_is_still_refused(self):
        self.assertEqual(run("prebuild_audit_nothing", {})["output"], {"error": "unknown tool"})


@unittest.skipUnless(ADMINISTRATOR_PACK, "needs the Administrator pack")
class BuildToolDisputeTests(unittest.TestCase):
    def test_both_build_tools_offer_the_same_dispute(self):
        schemas = [json.loads((TOOLS / name / (name + ".tool.json")).read_text(encoding="utf-8"))["parameters"]
                   for name in ("build_release", "build_work")]
        for schema in schemas:
            self.assertIn("dispute", schema["properties"]["action"]["enum"])
        self.assertEqual(schemas[0]["properties"]["findings"], schemas[1]["properties"]["findings"])


if __name__ == "__main__":
    unittest.main()
