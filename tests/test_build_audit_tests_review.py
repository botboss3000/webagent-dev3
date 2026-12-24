"""Both auditor runners require a tests review on every finding (docs/build-audit.md)."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
CRITERIA = [{"id": "guide", "text": "Write the guide"}]


def run(ability, tool, findings, verdict="pass"):
    request = {"protocol": 1, "invocation_id": "inv-1", "tool": tool,
               "arguments": {"criteria": CRITERIA, "verdict": verdict, "findings": findings}}
    done = subprocess.run([sys.executable, str(ROOT / "abilities/Administrator" / ability / "runner.py")],
                          input=json.dumps(request), capture_output=True, text=True, check=True)
    return json.loads(done.stdout)


def finding(**extra):
    return {"criterion": "guide", "verdict": "met", "evidence": "read", "required_change": "",
            "user_input_needed": False, **extra}


class TestsReviewTests(unittest.TestCase):
    RUNNERS = (("prebuild_audit", "prebuild_audit_verdict"), ("postbuild_audit", "postbuild_audit_verdict"))

    def test_a_finding_without_a_tests_review_is_refused(self):
        for ability, tool in self.RUNNERS:
            answer = run(ability, tool, [finding()])
            self.assertEqual(answer["status"], "failed", ability)
            self.assertIn("needs tests", answer["output"]["error"])

    def test_weak_or_missing_coverage_names_the_cases(self):
        for ability, tool in self.RUNNERS:
            answer = run(ability, tool, [finding(tests={"coverage": "weak", "missing_cases": []})])
            self.assertIn("missing_cases", answer["output"]["error"])
            cases = ["empty input returns an error"]
            answer = run(ability, tool, [finding(verdict="not met", required_change="Add the test", harm="none",
                                                 tests={"coverage": "missing", "missing_cases": cases})],
                         verdict="revise")
            self.assertEqual(answer["status"], "success", ability)
            self.assertEqual(answer["output"]["findings"][0]["tests"],
                             {"coverage": "missing", "missing_cases": cases})

    def test_a_prebuild_required_change_names_its_harm(self):
        tests = {"coverage": "not needed", "missing_cases": []}
        ask = lambda **extra: run(*self.RUNNERS[0], [finding(verdict="partly", required_change="Fix it", tests=tests, **extra)],
                                  verdict="revise")
        self.assertIn("needs harm", ask()["output"]["error"])
        self.assertIn("harm must be one of", ask(harm="style")["output"]["error"])
        self.assertIn("needs confidence", ask(harm="security")["output"]["error"])
        kept = ask(harm="security", confidence="proven")["output"]["findings"][0]
        self.assertEqual((kept["harm"], kept["confidence"]), ("security", "proven"))

    def test_a_fault_outside_the_requests_goes_under_other(self):
        tests = {"coverage": "not needed", "missing_cases": []}
        other = finding(criterion="other", verdict="not met", required_change="Fix it", harm="security", confidence="proven", tests=tests)
        self.assertEqual(run(*self.RUNNERS[0], [finding(tests=tests), other], verdict="revise")["status"], "success")
        self.assertIn("at least one", run(*self.RUNNERS[0], [other], verdict="revise")["output"]["error"])
        self.assertIn("not on other", run(*self.RUNNERS[0], [finding(tests=tests), {**other, "user_input_needed": True}],
                                          verdict="ask")["output"]["error"])

    def test_schemas_require_the_review(self):
        for ability, _tool in self.RUNNERS:
            # The verdict tool's definition lives in its tool folder since 12-18 (9578160a; schemas.json before).
            schema = json.loads((ROOT / "abilities/Administrator" / ability / "tools" / _tool / (_tool + ".tool.json")).read_text())
            items = schema["parameters"]["properties"]["findings"]["items"]
            self.assertIn("tests", items["required"])
            self.assertEqual(items["properties"]["tests"]["properties"]["coverage"]["enum"],
                             ["adequate", "weak", "missing", "not needed"])


if __name__ == "__main__":
    unittest.main()
