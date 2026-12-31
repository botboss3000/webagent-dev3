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
# The result of a dispute check; the app fills in the caller's own session.
DISPUTE = "prebuild_audit_dispute_result"
DISPUTE_RESULTS = ("stands", "withdrawn", "unproven", "user decides")
DISPUTE_TEXTS = (("evidence", 4000), ("quote_from", 400), ("quote", 500), ("question", 200))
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


OTHER = "other"
CONFIDENCE = ("proven", "suspected")
HARMS = ("none", "broken behaviour", "security", "data loss", "failed build")


DOCS_FAULTS = ("false page", "false security page", "incomplete")
DOCS_CHANGE = re.compile(r"(?:In )?`?(?:v3/)?docs/[^\s`]+\.md\b")
ISSUE_RELATIONS = ("seen again", "fixed", "worked on", "related")
MAX_KNOWN_ISSUES = 3


def _findings(items, ids):
    if not isinstance(items, list) or not items:
        raise Invalid("a verdict needs at least one finding")
    output = []
    for item in items:
        if not isinstance(item, dict):
            raise Invalid("each finding must be an object")
        criterion = item.get("criterion")
        if criterion not in ids and criterion != OTHER:
            raise Invalid("finding criterion must name a criterion in the frozen intent record, "
                          "or other for a fault outside the user's requests")
        if criterion == OTHER and (item.get("question") is not None or item.get("user_input_needed")):
            raise Invalid("a question for the user belongs on one of their requests, not on other")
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
        confidence = item.get("confidence")
        if confidence is not None:
            if confidence not in CONFIDENCE:
                raise Invalid("finding confidence must be one of: " + ", ".join(CONFIDENCE))
            row["confidence"] = confidence
        cause, area = item.get("cause"), item.get("area")
        if cause is not None or area is not None:
            if cause not in FEEDBACK_CAUSES:
                raise Invalid("finding cause must be one of: " + ", ".join(FEEDBACK_CAUSES))
            if not isinstance(area, str) or not area.strip() or len(area.strip()) > 120:
                raise Invalid("a finding with a cause needs an area of 1-120 characters")
            row["cause"], row["area"] = cause, area.strip()
        docs, existing = item.get("docs"), item.get("existing")
        if docs is not None:
            if docs not in DOCS_FAULTS:
                raise Invalid("finding docs must be one of: " + ", ".join(DOCS_FAULTS))
            if not DOCS_CHANGE.match(change.strip()):
                raise Invalid("a docs finding's required_change starts with the page: In docs/x.md, ...")
            row["docs"] = docs
        if existing is not None:
            if not isinstance(existing, bool):
                raise Invalid("finding existing must be a boolean")
            if existing:
                if row["verdict"] in ("met", "out of scope") or not change.strip():
                    raise Invalid("an older fault (existing: true) needs the verdict partly, not met or unclear and a "
                                  "required_change, so the broker can file it")
                row["existing"] = True
        if item.get("known_issues"):  # left null or empty counts as not sent
            row["known_issues"] = _known_issues(item["known_issues"])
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
    if all(row["criterion"] == OTHER for row in output):
        raise Invalid("a verdict needs a finding on at least one of the user's requests")
    if len({known["entry"] for row in output for known in row.get("known_issues", ())}) > MAX_KNOWN_ISSUES:
        raise Invalid("a verdict names at most %d known issues; keep those about the same fault or code" % MAX_KNOWN_ISSUES)
    return output


def _known_issues(rows):
    """Entries of the issue tracker a finding names, as information for the builder."""
    if not isinstance(rows, list):
        raise Invalid("known_issues must be a list of 1-%d issues" % MAX_KNOWN_ISSUES)
    output = []
    for row in rows:
        if not isinstance(row, dict) or set(row) != {"entry", "relation", "note"}:
            raise Invalid("each known issue needs exactly entry, relation and note")
        if type(row["entry"]) is not int or row["entry"] < 1:
            raise Invalid("a known issue's entry is its number in the issue tracker")
        if row["relation"] not in ISSUE_RELATIONS:
            raise Invalid("a known issue's relation must be one of: " + ", ".join(ISSUE_RELATIONS))
        if not isinstance(row["note"], str) or not 1 <= len(row["note"].strip()) <= 300:
            raise Invalid("a known issue needs a note of 1-300 characters")
        output.append({**row, "note": row["note"].strip()})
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
    if verdict == "revise" and any(item.get("harm", "none") != "none" and "confidence" not in item
                                   and item["verdict"] not in ("met", "out of scope") for item in findings):
        raise Invalid("a finding with a harm needs confidence: proven (you traced it in the code or a check showed it) "
                      "or suspected")
    covered = [
        item["id"] for item in criteria
        if any(row["criterion"] == item["id"] for row in findings)
    ]
    return {
        "verdict": verdict, "findings": findings, "criteria_covered": covered,
        "unmet_criteria": [row["criterion"] for row in findings if row["verdict"] == "not met"],
    }


def dispute_results(arguments):
    """Return the results of one dispute, one for each contested finding, or raise Invalid."""
    if not isinstance(arguments, dict) or set(arguments) != {"results"}:
        raise Invalid(DISPUTE + " takes only results")
    rows = arguments["results"]
    if not isinstance(rows, list) or not 1 <= len(rows) <= 16:
        raise Invalid("results must be a list of 1-16 results")
    output, seen = [], set()
    for row in rows:
        if not isinstance(row, dict) or set(row) - {"number", "result"} - {name for name, _ in DISPUTE_TEXTS}:
            raise Invalid("each result takes only number, result, evidence, quote_from, quote and question")
        number, result = row.get("number"), row.get("result")
        if type(number) is not int or number < 1:
            raise Invalid("number must be the number of a disputed finding")
        if number in seen:
            raise Invalid("finding %d has two results; give one" % number)
        seen.add(number)
        if result not in DISPUTE_RESULTS:
            raise Invalid("result must be one of: " + ", ".join(DISPUTE_RESULTS))
        # A field left null or blank counts as not sent.
        sent = {name: row[name] for name, _ in DISPUTE_TEXTS
                if row.get(name) is not None and not (isinstance(row[name], str) and not row[name].strip())}
        needed = {"evidence"}
        if result == "withdrawn" or "quote" in sent or "quote_from" in sent:
            needed |= {"quote_from", "quote"}
        if result == "user decides":
            needed.add("question")
        entry = {"number": number, "result": result}
        for name, limit in DISPUTE_TEXTS:
            if name in needed and name not in sent:
                raise Invalid("finding %d needs %s for the result %s" % (number, name, result))
            if name not in sent:
                continue
            if name not in needed:
                raise Invalid("finding %d takes no %s for the result %s" % (number, name, result))
            if not isinstance(sent[name], str) or len(sent[name]) > limit:
                raise Invalid("finding %d: %s must be 1-%d characters" % (number, name, limit))
            entry[name] = sent[name] if name == "quote" else sent[name].strip()
        output.append(entry)
    return {"results": output}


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
        if (not isinstance(view, dict) or set(view) - {"path", "offset", "file", "from_line"} or {"path", "file"} <= set(view)
                or ("from_line" in view and "file" not in view) or ("offset" in view and "path" not in view)
                or not all(isinstance(view.get(key, "-"), str) and 1 <= len(view.get(key, "-")) <= 400
                           for key in ("path", "file"))
                or type(view.get("from_line", 1)) is not int or view.get("from_line", 1) < 1
                or type(view.get("offset", 0)) is not int or view.get("offset", 0) < 0):
            return reply("failed", {"error": "prebuild_audit_task_view takes path (one changed file's diff) with an optional offset, or file with "
                                             "an optional from_line (a finished file), or no arguments for the overview"})
        return reply("success", {})
    judge = {TOOL: check, DISPUTE: dispute_results}.get(request.get("tool"))
    if judge is None:
        return reply("failed", {"error": "unknown tool"})
    try:
        return reply("success", judge(request.get("arguments")))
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
