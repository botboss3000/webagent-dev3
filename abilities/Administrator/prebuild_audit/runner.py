#!/usr/bin/env python3
"""Validate a pre-build audit verdict mapped to the frozen intent criteria."""
import json
import re
import sys

CRITERION_VERDICTS = ("met", "partly", "not met", "unclear", "out of scope")
VERDICTS = ("pass", "revise", "ask", "stop")
TOOL = "prebuild_audit_verdict"
# Read-only view of the audited task; the app fills in the caller's own session.
TASK_VIEW = "prebuild_audit_task_view"
MAX_REQUEST_BYTES = 1024 * 1024


class Invalid(ValueError):
    """The submitted verdict does not match the frozen criteria contract."""


def _criteria(items):
    if not isinstance(items, list) or not items:
        raise Invalid("criteria must be a non-empty list")
    seen = set()
    output = []
    for item in items:
        if not isinstance(item, dict):
            raise Invalid("each criterion must be an object")
        cid = item.get("id")
        text = item.get("text")
        if not isinstance(cid, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{1,40}", cid):
            raise Invalid("criterion id must be a short lowercase slug")
        if cid in seen:
            raise Invalid("criterion ids must be unique")
        seen.add(cid)
        if not isinstance(text, str) or not text.strip() or len(text) > 500:
            raise Invalid("criterion text must be 1-500 characters")
        output.append({"id": cid, "text": text.strip()})
    return output


FEEDBACK_CAUSES = (
    "unclear intent", "missing guidance", "missing or weak tool",
    "model limitation", "auditor false positive",
)


HARMS = ("none", "broken behaviour", "security", "data loss", "failed build")


def _findings(items, ids):
    if not isinstance(items, list) or not items:
        raise Invalid("a verdict needs at least one finding")
    output = []
    for item in items:
        if not isinstance(item, dict):
            raise Invalid("each finding must be an object")
        criterion = item.get("criterion")
        if criterion not in ids:
            raise Invalid("finding criterion must name a criterion in the frozen intent record")
        status = item.get("verdict")
        if status not in CRITERION_VERDICTS:
            raise Invalid("finding verdict must be met, partly, not met, unclear or out of scope")
        evidence = item.get("evidence")
        change = item.get("required_change", "")
        user_input = item.get("user_input_needed", False)
        if not isinstance(evidence, str) or not evidence.strip():
            raise Invalid("a finding needs evidence")
        if not isinstance(change, str):
            raise Invalid("required_change must be text")
        if not isinstance(user_input, bool):
            raise Invalid("user_input_needed must be a boolean")
        row = {
            "criterion": criterion, "verdict": status, "evidence": evidence.strip(),
            "required_change": change.strip(), "user_input_needed": user_input,
        }
        harm = item.get("harm")
        if harm is not None and harm not in HARMS:
            raise Invalid("finding harm must be one of: " + ", ".join(HARMS))
        if harm is not None:
            row["harm"] = harm
        cause, area = item.get("cause"), item.get("area")
        if cause is not None or area is not None:
            if cause not in FEEDBACK_CAUSES:
                raise Invalid("finding cause must be one of: " + ", ".join(FEEDBACK_CAUSES))
            if not isinstance(area, str) or not area.strip() or len(area.strip()) > 120:
                raise Invalid("a finding with a cause needs an area of 1-120 characters")
            row["cause"], row["area"] = cause, area.strip()
        row["tests"] = _tests(item.get("tests"))
        question, choices = item.get("question"), item.get("choices")
        if question is not None or choices is not None:
            # The user-facing card question for an ask: short, plain, with its own choices.
            if not isinstance(question, str) or not 1 <= len(question.strip()) <= 200:
                raise Invalid("question must be 1-200 characters")
            if (not isinstance(choices, list) or not 2 <= len(choices) <= 3
                    or not all(isinstance(c, str) and 1 <= len(c.strip()) <= 80 for c in choices)):
                raise Invalid("question needs 2-3 choices of 1-80 characters")
            row["question"], row["choices"] = question.strip(), [c.strip() for c in choices]
        output.append(row)
    return output


TEST_COVERAGE = ("adequate", "weak", "missing", "not needed")


def _tests(tests):
    """Every finding reviews the tests behind its criterion; weak or missing names the cases."""
    if not isinstance(tests, dict) or set(tests) - {"coverage", "missing_cases"}:
        raise Invalid("each finding needs tests: {coverage, missing_cases}")
    coverage = tests.get("coverage")
    if coverage not in TEST_COVERAGE:
        raise Invalid("tests coverage must be one of: " + ", ".join(TEST_COVERAGE))
    cases = tests.get("missing_cases", [])
    if not isinstance(cases, list) or len(cases) > 8 or not all(
            isinstance(case, str) and 1 <= len(case.strip()) <= 300 for case in cases):
        raise Invalid("missing_cases must be up to 8 test cases of 1-300 characters")
    if coverage in ("weak", "missing") and not cases:
        raise Invalid("weak or missing test coverage must name the missing_cases to add")
    return {"coverage": coverage, "missing_cases": [case.strip() for case in cases]}


def check(arguments):
    """Return the canonical verdict payload or raise Invalid."""
    if not isinstance(arguments, dict):
        raise Invalid("arguments must be an object")
    criteria = _criteria(arguments.get("criteria"))
    verdict = arguments.get("verdict")
    if verdict not in VERDICTS:
        raise Invalid("verdict must be pass, revise, ask or stop")
    findings = _findings(arguments.get("findings"), {item["id"] for item in criteria})
    if verdict == "pass" and any(item["verdict"] == "not met" for item in findings):
        raise Invalid("pass cannot include a not met criterion")
    if verdict == "revise" and not any(
        item["verdict"] in ("not met", "partly", "unclear") and item["required_change"] for item in findings
    ):
        raise Invalid("revise needs a not met, partly or unclear finding with a required change")
    if verdict == "revise" and any(item["required_change"] and "harm" not in item
                                   and item["verdict"] not in ("met", "out of scope") for item in findings):
        raise Invalid("a finding with a required_change needs harm: " + ", ".join(HARMS)
                      + "; none for wording, documentation, style and test gaps")
    covered = [
        item["id"] for item in criteria
        if any(row["criterion"] == item["id"] for row in findings)
    ]
    return {
        "verdict": verdict, "findings": findings, "criteria_covered": covered,
        "unmet_criteria": [row["criterion"] for row in findings if row["verdict"] == "not met"],
    }


def respond(request):
    """Validate one protocol 1 request and return the JSON response object."""
    if not isinstance(request, dict) or request.get("protocol") != 1:
        raise Invalid("unsupported protocol")
    invocation = request.get("invocation_id")
    if not isinstance(invocation, str) or not invocation:
        raise Invalid("invocation_id is required")

    def reply(status, output):
        return {"protocol": 1, "invocation_id": invocation, "status": status, "output": output}

    if request.get("tool") == TASK_VIEW:
        view = request.get("arguments") or {}
        if not isinstance(view, dict) or set(view) - {"path"} or not (
                isinstance(view.get("path", "-"), str) and 1 <= len(view.get("path", "-")) <= 400):
            return reply("failed", {"error": "prebuild_audit_task_view takes only path: one changed file "
                                             "as the brief lists it, or no arguments for the overview"})
        return reply("success", {})
    if request.get("tool") != TOOL:
        return reply("failed", {"error": "unknown tool"})
    try:
        return reply("success", check(request.get("arguments")))
    except Invalid as error:
        return reply("failed", {"error": str(error)})


def main():
    raw = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
    request = {}
    if len(raw) <= MAX_REQUEST_BYTES:
        try:
            request = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            request = {}
    try:
        response = respond(request)
    except Invalid as error:
        invocation = request.get("invocation_id") if isinstance(request, dict) else None
        response = {
            "protocol": 1, "invocation_id": invocation,
            "status": "failed", "output": {"error": str(error)},
        }
    sys.stdout.write(json.dumps(response, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
