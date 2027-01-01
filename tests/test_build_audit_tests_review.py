"""Both auditor runners require a tests review on every finding (docs/build-audit.md)."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
# The broker's first test run has no app files (abilities included); these tests run in its second run.
ADMINISTRATOR_PACK = (ROOT / "abilities/Administrator").is_dir()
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


@unittest.skipUnless(ADMINISTRATOR_PACK, "needs the Administrator pack")
class TestsReviewTests(unittest.TestCase):
    RUNNERS = (("prebuild_audit", "prebuild_audit_verdict"),)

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

    def test_docs_faults_older_faults_and_known_issues_are_checked_and_passed_on(self):
        tests = {"coverage": "not needed", "missing_cases": []}
        known = {"entry": 7, "relation": "seen again", "note": " the same refusal "}
        ask = lambda *extras: run(*self.RUNNERS[0], [finding(**{
            "verdict": "partly", "harm": "none", "tests": tests, "required_change": "In docs/a.md, name the limit",
            **extra}) for extra in extras], verdict="revise")["output"]
        kept = ask({"docs": "false page", "existing": True, "known_issues": [known]})["findings"][0]
        self.assertEqual((kept["docs"], kept["existing"]), ("false page", True))
        self.assertEqual(kept["known_issues"], [{**known, "note": "the same refusal"}])
        plain = ask({"existing": False, "known_issues": []})["findings"][0]
        self.assertFalse({"docs", "existing", "known_issues"} & set(plain))
        for extra, said in (({"docs": "old"}, "docs must be one of"), ({"existing": "yes"}, "must be a boolean"),
                            ({"docs": "incomplete", "required_change": "Fix src/a.rs"}, "starts with the page"),
                            ({"existing": True, "verdict": "out of scope"}, "so the broker can file it"),
                            ({"existing": True, "required_change": ""}, "so the broker can file it"),
                            ({"known_issues": [{**known, "relation": "same"}]}, "relation must be one of"),
                            ({"known_issues": [{**known, "entry": 0}]}, "number in the issue tracker"),
                            ({"known_issues": [{"entry": 7}]}, "exactly entry, relation and note")):
            self.assertIn(said, ask(extra)["error"])
        self.assertIn("at most 3", ask(*({"known_issues": [{**known, "entry": n}]} for n in range(1, 5)))["error"])

    def test_the_broker_accepts_what_the_tool_returns(self):
        sys.path.insert(0, str(ROOT / "build-service"))
        try:
            import audit
        finally:
            sys.path.remove(str(ROOT / "build-service"))
        schema = json.loads((ROOT / "abilities/Administrator/prebuild_audit/tools/prebuild_audit_verdict"
                             / "prebuild_audit_verdict.tool.json").read_text())
        fields = schema["parameters"]["properties"]["findings"]["items"]["properties"]
        self.assertEqual(tuple(fields["docs"]["enum"]), audit.DOCS_FAULTS)
        self.assertEqual(fields["known_issues"]["items"]["properties"]["relation"]["enum"], list(audit.ISSUE_RELATIONS))
        self.assertEqual(fields["known_issues"]["maxItems"], audit.MAX_KNOWN_ISSUES)
        sent = finding(verdict="partly", required_change="In docs/a.md, name the limit", harm="none", docs="incomplete",
                       existing=True, known_issues=[{"entry": 7, "relation": "related", "note": "same page"}],
                       tests={"coverage": "not needed", "missing_cases": []})
        row = run(*self.RUNNERS[0], [sent], verdict="revise")["output"]["findings"]
        self.assertEqual(audit._validate_findings(row, CRITERIA)[0]["known_issues"], sent["known_issues"])


if __name__ == "__main__":
    unittest.main()
