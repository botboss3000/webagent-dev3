"""Broker-owned build audit state: versioned intent, verdicts, cards and starting tier.

The broker is the only writer. Auditors supply findings and verdicts; builders supply
intent snapshots and card answers through the app. Nothing here calls a model.
"""
import difflib
import hashlib
import json
import math
import re
import sqlite3
import time
import uuid

TIERS = ("low", "normal", "high")
VERDICTS = ("pass", "revise", "ask", "stop")
CRITERION_VERDICTS = ("met", "partly", "not met", "unclear", "out of scope")
STATES = (
    "intent_draft", "intent_frozen", "building", "prebuild_passed", "revising",
    "awaiting_user", "prebuild_hold", "stopped", "deployed", "postbuilding",
    "second_review", "complete",
)
MAX_FIX_ROUNDS = 3
AUDITOR_ROLES = ("prebuild", "dispute", "postbuild")
AUDITOR_ABILITIES = {
    "prebuild": "prebuild_audit", "postbuild": "prebuild_audit",
    "dispute": "prebuild_audit",
}
# Every tier gives an auditor the same time: audit_minutes on the Builds page (default 15). The host
# sets these before each launch (Broker._audit_enqueue_launch); this is the default until then.
AUDITOR_TIMEOUT_SECONDS = dict.fromkeys(TIERS, 900)
# In the last seconds before an auditor's limit the app says whether its chat still works (`launch_working`). One that
# does gets audit_extra_minutes more, once (sweep_timeouts).
EXTRA_ASK_SECONDS = 300
FEEDBACK_CAUSES = (
    "unclear intent", "missing guidance", "missing or weak tool",
    "model limitation", "auditor false positive",
)
FEEDBACK_LABEL = "audit-feedback"
# A finding's review of the tests behind its criterion. weak and missing name the cases to add.
TEST_COVERAGE = ("adequate", "weak", "missing", "not needed")
# Root causes a better prompt, skill or tool can fix, as opposed to a model limitation or an
# auditor mistake; the performance tracker counts problems by this split.
FIXABLE_CAUSES = ("unclear intent", "missing guidance", "missing or weak tool")
# Causes that belong in the auditors' statistics only: no change to the app or the auditors settles them.
UNFILED_CAUSES = ("model limitation", "unclear intent")
# One audit's finding is its builder's to fix; an Issue is for what keeps coming back in this many audits.
FEEDBACK_MIN_AUDITS = 3
TRACKER_WINDOWS = (7, 30, 90, 365)
ACCURACY_KINDS = ("user_override", "bug_after_pass")
SHADOW_CONTROLS = ("path_rules", "permission_detectors", "coverage_gate", "diff_size_limit")
SHADOW_DIFF_LIMIT = 400
# The auditor brief's diff budget, shared evenly by the changed files, and the cap on one file's whole diff.
AUDIT_DIFF_BYTES = 24000
# The brief's limit: the app takes messages up to 65536 bytes. The user's own request keeps its room when the rest is long.
AUDIT_MESSAGE_BYTES = 60000
AUDIT_REQUEST_CHARS = 8000
AUDIT_FILE_DIFF_FLOOR = 300
AUDIT_FULL_DIFF_BYTES = 60000
SHADOW_COVERAGE_MIN = 0.6
PERMISSION_PATTERNS = (
    re.compile(r"\bis_admin\b"), re.compile(r"\bcan_manage\b"),
    re.compile(r"\bhas_permission\b"), re.compile(r"\bcheck_access\b"),
    re.compile(r"\brequire_auth\b"), re.compile(r"\bPermission::"),
    re.compile(r"\b(?:allowed_)?roles?\b"),
)


# How many runs in a row one build's audit may lose (a crash, or no verdict in time) before it is given up: the default of
# build_limit "audit_tries" (Builds page); one build may set its own (build_settings). AuditStore.tries_for asks the host.
AUDIT_TRIES = 3
# Seconds before the run that follows the first, second, ... one that crashed; the last value repeats. One that ran out
# of time is followed at once. Each run has its own time.
AUDITOR_RETRY_DELAYS = (60, 300)
# How long the app is told to stop the chat of an auditor whose verdict no longer counts.
STOP_CHAT_SECONDS = 900
WAITS_BUILD = "the pre-build audit starts once this release has compiled, or after its tests while the broker is not backed up"
# Why a launch that was handed out, or could have been, gave no verdict: an ordinary no-verdict that counts for the pause.
NOT_STARTED_REASON = "the auditor could not be started"
# The mode the app switches an auditor's chat to. A role without one keeps the chat's mode.
LAUNCH_MODES = {"prebuild": "prebuild", "dispute": "dispute", "postbuild": "postbuild"}
AUDIT_RERUNS = 2  # default of scheduler.audit_timing.auditor_restarts: how often a stage may run again without a verdict
LATE_TRY_SECONDS = 3600        # before the first try of a late audit and between two tries
LATE_AUDIT_SECONDS = 24 * 3600  # this long after the release a late audit is given up
LATE_BRIEF_PENDING = "(the late audit's brief is being written)"
LATE_REFUSAL = "Not recorded: a late audit answers only pass or revise; nobody is waiting for it."
LATE_SECTION = (
    "## This release is already live\n"
    "{about} The files of this task are the released ones; prebuild_audit_task_view shows each diff and each finished "
    "file.\n"
    "Your verdict holds, changes and takes back nothing. Every fault with a harm and the confidence proven becomes one "
    "entry in the issue tracker, written from your evidence and required_change, so write both for a reader who has "
    "not seen this change.\n"
    "Answer revise when you found at least one such fault, else pass. Never answer ask or stop: nobody is waiting for "
    "you. A request you could not check gets the verdict unclear, and its evidence says what you could not check; never "
    "call it met.")
# An audit after release done by an agent outside the app (docs/build-audit/per-build.md): its verdict carries this prefix.
OUTSIDE_AUDITOR = "outside: "
OUTSIDE_GUIDE = """## You do this audit from outside the app
The tools named above belong to the app's own auditor; you do not have them. Work on the development server instead, and only read:
- The change: git -C {source} show --stat {commit}, then git -C {source} show {commit} -- PATH for one file.
- A finished file: git -C {source} show {commit}:PATH. Paths above that start with v3/ are the same paths without it.
- Whether a fault is still there: compare with the checkout at {source}. Edit nothing there, and start no build.

Record your result once. Write it to a JSON file outside the checkout:
{{"verdict": "pass or revise", "findings": [{{"criterion": "an id from the frozen intent record, or other", "verdict": "met, partly, not met, unclear or out of scope", "evidence": "what you read and saw, with file and line", "required_change": "empty when met", "harm": "none, broken behaviour, security, data loss or failed build", "confidence": "proven or suspected"}}]}}
Give at least one finding for each id of the record. Then run:
WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B {source}/build-service/buildctl.py audit {audit} --outside FILE --by "YOUR NAME"
The build's card then shows the result as given by an outside agent. Each proven fault with a harm becomes an entry in the issue tracker."""
LATE_ABOUT = "Release {job} went live without a pre-build verdict ({why}). You are its only audit."
# An administrator pressed "Audit now" on the release's card.
ASKED_ABOUT = ("Release {job} is live, and an administrator asked for this audit of it. Another auditor may have judged it "
               "before: judge it afresh. Code released since then may differ from it; report only a fault that is still there.")
# How the question of a stage without a verdict begins (record_timeout); only such a question may a repeat close.
NO_VERDICT_QUESTIONS = ("The auditor could not run (", "The auditor did not reply in time")
# What a required change is about. Only a finding that names real harm (or, from an older auditor, names nothing) sends
# a release back; "none" makes it a follow-up (12-23: a third of the change requests were wording or tests only).
HARMS = ("none", "broken behaviour", "security", "data loss", "failed build")
# The off switch: this many audits in a row given up without a verdict, or releases kept waiting while no auditor answers,
# stop the pre-build audits from holding releases for AUDIT_PAUSE_SECONDS; then they are tried again. High-tier changes
# and releases sent back before still wait for the user. The default; the Builds page sets it (host.build_limit "audit_pause_failures").
AUDIT_PAUSE_SECONDS = 3600
AUDIT_PAUSE_FAILURES = 3
PAUSED_AUDITOR = "broker (audits paused)"
# The third send-back of one audit asks the user, whatever the finding.
SEND_BACKS_BEFORE_USER = 3
FINDING_CHOICES = ["Proceed anyway", "Fix it first", "Stop this change"]
FINDING_QUESTION_CHARS = 600
# Statuses of a numbered finding that still hold its release (audit_findings.status).
BLOCKING_FINDINGS = ("open", "disputed", "stands", "fix first", "user decides")
# Stages of a verdict given before the release. R3a records `dispute`; after it that is an audit's latest verdict.
PRE_STAGES = ("pre", "dispute")
TEXT_CHOICE = "choose Proceed anyway, Fix it first or Stop this change; your text is kept with it"
VERDICT_SETTLED = "Not recorded: the builder contested this send-back or the user was asked about it; stop here."
TEXT_CHANGED = "closed: the change was finished again, and an auditor judges the new version"
TEXT_ABANDONED = "closed: the task was abandoned"
TEXT_OFF = "closed: no build auditor is assigned any more"
TEXT_STOPPED = "closed: the user stopped this change"
TEXT_FORGOTTEN = "closed: the task ended and the broker no longer keeps it, so no release waits for the answer"
TEXT_REBUILD = "Waiting for the user's answer; it builds again after it"
TEXT_RELEASES_AGAIN = "closed: the task releases again and gets an audit of its own"
# What a dispute check may decide about one contested finding.
DISPUTE_RESULTS = ("stands", "withdrawn", "unproven", "user decides")
# Statuses of a numbered finding that no longer hold its release.
SETTLED_FINDINGS = ("withdrawn", "unproven", "allowed")
GRAVE_HARMS = ("security", "data loss")
# The status of a passed audit's small remark on a docs page; it holds nothing, the app files it as an issue.
DOCS_REMARK = "docs remark"  # findings numbered before docs_follow_ups had a table of its own
DOCS_NAMES_SHOWN = 20  # per page and release; the next release that touches the page reports the rest
DOCS_CHECK_SECONDS = 600  # a docs check not done by then was lost in a restart; the remarks are filed without it
DOCS_FOLLOW_UP_NEXT = ("Correct these pages now in one docs-only release: a new task, or a task of yours that is still open and "
                       "edits them. Then close each issue with that commit; when a page is right as it is, close its issue "
                       "and say why. Nothing waits for this.")
DISPUTE_HOLD = "the build auditor is checking a disputed finding; deployment held"
SENT_BACK = "pre-build audit asked for changes. "
FOLLOW_UPS = "pre-build audit passed with follow-ups that do not hold the release:"
D0 = "dispute needs findings: 1-16 items, each with number and reason (1-2000 characters), no number twice"
V0 = ("Not recorded: results needs 1-16 items, each with number, result (stands, withdrawn, unproven or user decides) "
      "and evidence (1-4000 characters); quote_from takes 1-400, quote 1-500 and question 1-200 characters.")
V1 = "Not recorded: this chat checks a dispute. Record it with prebuild_audit_dispute_result."
V2 = "Not recorded: this chat was not started for a dispute. Record it with prebuild_audit_verdict."
V8 = "The task changed after this dispute started, so its result was not recorded; stop here."
V9 = "Not recorded: the time for this dispute is over, and the finding stands; stop here."
V10 = "Not recorded: this dispute already has its result; stop here."
V12 = ("Not recorded: the quote for finding %d is too short to prove anything. Copy at least one whole line, or choose "
       "another result.")
QUOTE_MIN_CHARS = 8  # characters other than spaces and line ends a dispute's quote holds at least


class AuditError(ValueError):
    """A refused audit transition, finding or card answer."""


def _now():
    return time.time()


def _canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def normalize_paths(paths):
    """Source-relative paths with leading './' and repeated slashes removed."""
    cleaned = []
    for raw in paths or ():
        if not isinstance(raw, str) or not raw.strip():
            raise AuditError("paths must be non-empty strings")
        path = raw.strip().replace("\\", "/")
        while path.startswith("./"):
            path = path[2:]
        path = re.sub(r"/+", "/", path).lstrip("/")
        if path and path not in cleaned:
            cleaned.append(path)
    return cleaned


LOW_RULES = (
    (re.compile(r"^docs/"), "documentation path"),
    (re.compile(r"\.(md|txt)$"), "prose file"),
    (re.compile(r"^web/.*\.css$"), "styling file"),
    (re.compile(r"^web/.*\.html$"), "static page copy"),
    (re.compile(r"(^|/)(copy|i18n|locales?)/"), "copy catalog"),
)
HIGH_RULES = (
    (re.compile(r"(^|/)config/access/"), "access policy configuration"),
    (re.compile(r"(^|/)credential_routes\.rs$"), "credential route table"),
    (re.compile(r"(^|/)crates/modules/access/"), "access-control module"),
    (re.compile(r"(^|/)(permissions?|authorization|auth|roles?)(/|\.|_)"), "permission or role gate"),
    (re.compile(r"(^|/)(payments?|billing|checkout)(/|\.|_)"), "payment path"),
    (re.compile(r"(^|/)(delete|deletion|destruct|purge|retention)(/|\.|_)"), "data deletion path"),
    (re.compile(r"(^|/)tools/(?:[^/]+/)?[^/]+\.tool\.json$"), "tool permission definition"),
    (re.compile(r"^build-service/(ownership|access|host_helper|config)\.py$"), "broker authority code"),
)


def starting_tier(paths):
    """Return (tier, reasons, files) from deterministic path rules; mixed scope is high."""
    files = normalize_paths(paths)
    high = []
    low = []
    for path in files:
        low_hit = next((reason for rule, reason in LOW_RULES if rule.search(path)), None)
        if low_hit:
            low.append({"path": path, "reason": low_hit})
            continue
        high_hit = next((reason for rule, reason in HIGH_RULES if rule.search(path)), None)
        if high_hit:
            high.append({"path": path, "reason": high_hit})
    if high:
        return "high", [row["reason"] for row in high], [row["path"] for row in high]
    if files and len(low) == len(files):
        return "low", [row["reason"] for row in low], [row["path"] for row in low]
    reasons = ["ordinary implementation path"]
    if low:
        reasons.append("styling or documentation included")
    return "normal", reasons, files


def _validate_criteria(criteria):
    if not isinstance(criteria, list) or not criteria:
        raise AuditError("intent record needs at least one criterion")
    seen = set()
    output = []
    for item in criteria:
        if not isinstance(item, dict):
            raise AuditError("each criterion must be an object")
        cid = item.get("id")
        text = item.get("text")
        if not isinstance(cid, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{1,40}", cid):
            raise AuditError("criterion id must be a short lowercase slug")
        if cid in seen:
            raise AuditError("criterion ids must be unique")
        seen.add(cid)
        if not isinstance(text, str) or not text.strip() or len(text) > 500:
            raise AuditError("criterion text must be 1-500 characters")
        output.append({"id": cid, "text": text.strip()})
    return output


# The criterion name of a pre-build finding about a fault outside the user's requests.
OTHER_FAULT = "other"
CONFIDENCE = ("proven", "suspected")


def _unmet(item):
    """Whether a finding asks for a change."""
    return item["verdict"] not in ("met", "out of scope") and bool(item["required_change"])


def _harmless(item):
    """Whether a wanted change can wait: no real harm without it, only a suspicion of one, a docs page to correct, or a
    fault that was there before the change (user, 12-31: neither ever holds a release)."""
    return (item.get("harm") == "none" or item.get("confidence") == "suspected"
            or bool(item.get("docs") or item.get("existing")))


OLDER_FAULT = "Was there before this change and is filed as an issue; do not fix it here: "


def _wanted(item):
    """One wanted change as a line for the builder: its harm, how sure the auditor is, and the fix."""
    about = ", ".join(str(item[key]) for key in ("harm", "confidence") if item.get(key) and item[key] != "none")
    if item.get("existing"):
        return OLDER_FAULT + item["required_change"][:1200]
    return item["required_change"][:1200] + (" (" + about + ")" if about else "")


# What an auditor may say about an entry of the issue tracker. Information for the builder, never a wanted change.
ISSUE_RELATIONS = {"seen again": "is still there; not caused by this change", "fixed": "is fixed by this change",
                   "worked on": "is being worked on elsewhere", "related": "is about the same code"}
MAX_KNOWN_ISSUES = 3  # in one verdict: more would turn a review of one change into a list of other work
KNOWN_ISSUES = "Related issues, for information only. Do not fix these in this release:"
DOCS_FAULTS = ("false page", "false security page", "incomplete")


def _validate_known(rows):
    """A finding's known issues: entry number, how it relates and a short note."""
    if not isinstance(rows, list) or not rows:
        raise AuditError("known_issues must be a list of 1-%d issues" % MAX_KNOWN_ISSUES)
    output = []
    for row in rows:
        if not isinstance(row, dict) or set(row) - {"entry", "relation", "note"}:
            raise AuditError("each known issue takes only entry, relation and note")
        if type(row.get("entry")) is not int or row["entry"] < 1:
            raise AuditError("a known issue needs its entry number in the issue tracker")
        if row.get("relation") not in ISSUE_RELATIONS:
            raise AuditError("a known issue's relation must be one of: " + ", ".join(ISSUE_RELATIONS))
        note = row.get("note")
        if not isinstance(note, str) or not 1 <= len(note.strip()) <= 300:
            raise AuditError("a known issue needs a note of 1-300 characters")
        output.append({"entry": row["entry"], "relation": row["relation"], "note": note.strip()})
    return output


def known_issues(findings):
    """The known issues a verdict names, each entry once, in order."""
    return list({row["entry"]: row for item in findings for row in item.get("known_issues") or ()}.values())


def known_issues_text(findings):
    rows = known_issues(findings)
    return "" if not rows else "\n".join([KNOWN_ISSUES] + [
        "- issue #%d %s: %s" % (row["entry"], ISSUE_RELATIONS[row["relation"]], row["note"]) for row in rows])


def _effective(stage, verdict, checked):
    """The verdict as recorded: a pre-build send-back whose wanted changes are all harmless is a pass, and its
    findings are the release's follow-ups."""
    if stage == "pre" and verdict == "revise":
        wanted = [item for item in checked if _unmet(item)]
        if wanted and all(_harmless(item) for item in wanted):
            return "pass"
    return verdict


TEXT_RETIRED = "closed: the post-build stage was removed"


def _automatic(text):
    """The outcome of a card that closed by itself."""
    return _canonical({"choice": None, "text": text, "user_id": None, "automatic": True})


def numbers_text(numbers):
    """finding 3 / findings 3 and 4 / findings 3, 4 and 5"""
    shown = [str(n) for n in numbers]
    if len(shown) == 1:
        return "finding " + shown[0]
    return "findings " + ", ".join(shown[:-1]) + " and " + shown[-1]


def dispute_how(task, local):
    """How the builder contests a finding."""
    if local:
        return 'buildctl.py audit ' + task + ' --dispute N "reason and proof"'
    return ('build_release action=dispute broker_id=' + task
            + ' findings=[{"number":N,"reason":"reason and proof"}]')


def finish_again(task, local, install=False, live_job=False, draft=False):
    """How the builder releases the task again. draft: a check opened the audit, so the task is still open."""
    if install:
        return "run the install again"
    if draft:
        return "tools/broker-cycle.py finish " + task if local else "build_release action=finish"
    again = ("tools/broker-cycle.py reopen " + task + ", then finish" if local
             else "build_release action=reopen, then action=finish")
    # reopen accepts only a release that failed or was cancelled.
    return ("once this release has ended, " if live_job else "") + again


def dispute_claims(findings):
    """The contested findings of one dispute call, reasons stripped: 1-16 of {number, reason}, no number twice."""
    if not isinstance(findings, list) or not 1 <= len(findings) <= 16:
        raise AuditError(D0)
    claims, seen = [], set()
    for item in findings:
        if not isinstance(item, dict) or set(item) != {"number", "reason"}:
            raise AuditError(D0)
        number, reason = item["number"], item["reason"]
        if isinstance(number, bool) or not isinstance(number, int) or number < 1 or number in seen:
            raise AuditError(D0)
        if not isinstance(reason, str) or not 1 <= len(reason.strip()) <= 2000:
            raise AuditError(D0)
        seen.add(number)
        claims.append({"number": number, "reason": reason.strip()})
    return claims


def _barred(text):
    """Quoted text behind bars, so no line of it can read as a section of the message."""
    return "- | " + "\n  | ".join(str(text).splitlines() or [""])


def _stop(text):
    """Text without its final full stop, so one can be added."""
    return str(text or "").strip().rstrip(".")


def _finding_question(template, parts):
    """A finding question: the characters left of FINDING_QUESTION_CHARS are shared equally between the parts."""
    room = (FINDING_QUESTION_CHARS - len(template.format(*[""] * len(parts)))) // len(parts)
    return template.format(*[_clip(_stop(part), max(room, 2)) for part in parts])


def _send_back_question(count, items):
    """The question of a send-back that reaches the user; items are (number, claim)."""
    shown = items[:5]
    head = "This change was sent back %d times. Still open: " % count
    tail = ("; and %d more" % (len(items) - len(shown)) if len(items) > len(shown) else "") + ". What should happen?"
    room = (FINDING_QUESTION_CHARS - len(head) - len(tail)) // len(shown)
    parts = []
    for number, claim in shown:
        lead = "finding %d: " % number
        parts.append(lead + _clip(claim, room - len(lead) - 2).rstrip("."))
    return head + "; ".join(parts) + tail


def _hunk_rows(lines, old_lines):
    """The diff lines without line numbers. A hunk whose old text occurs more than once in the old file also says which
    occurrence it is ("@@#2"), so the same edit moved to another identical block (repeated JSON entries, match arms) is
    a different change, while a rebase that only shifts lines keeps the same rows."""
    out, hunks = [], []
    for line in lines:
        if line.startswith("@@"):
            hunks.append((len(out), int(line.split()[1].lstrip("-").split(",")[0])))
            out.append("@@")
        else:
            out.append(line)
    for n, (at, start) in enumerate(hunks):
        end = hunks[n + 1][0] if n + 1 < len(hunks) else len(out)
        block = [line[1:] for line in out[at + 1:end] if line[:1] in (" ", "-")]
        if not block:
            continue  # pure insertion into an empty file: nothing to tell apart
        size = len(block)
        first = block[0]  # cheap test before the slice: bind_inputs may run while requests wait
        found = [i for i in range(len(old_lines) - size + 1) if old_lines[i] == first and old_lines[i:i + size] == block]
        if len(found) > 1:
            # unified_diff counts from 1 (0 for an empty side); the occurrence is the one starting at that line
            index = max(start - 1, 0)
            out[at] = "@@#%d" % (found.index(index) + 1 if index in found else 0)
    return out


def change_fingerprint(files):
    """A digest of a task's own change that other releases do not move: per file its path, kind, executable bit and
    changed blocks with three lines around them, without line numbers; file hashes when either side is not text."""
    rows = []
    for name, before, after in sorted(files, key=lambda row: row[0]):
        path = name[3:] if name.startswith("v3/") else name
        kind = "added" if before is None else "deleted" if after is None else "changed"
        bits = [None if side is None else bool(side[0] & 0o100) for side in (before, after)]
        try:
            old, new = ("" if side is None else side[1].decode("utf-8") for side in (before, after))
            text = "\0" not in old and "\0" not in new
        except UnicodeDecodeError:
            text = False
        if text:
            old_lines = old.split("\n")
            lines = list(difflib.unified_diff(old_lines, new.split("\n"), n=3, lineterm=""))[2:]
            rows.append([path, kind, *bits, "text", _hunk_rows(lines, old_lines)])
        else:
            rows.append([path, kind, *bits, "binary",
                         *(None if side is None else hashlib.sha256(side[1]).hexdigest() for side in (before, after))])
    return "chg1:" + hashlib.sha256(_canonical(rows).encode("utf-8")).hexdigest()


def _validate_findings(findings, criteria):
    ids = {item["id"] for item in criteria}
    if not isinstance(findings, list) or not findings:
        raise AuditError("a verdict needs at least one finding")
    output = []
    for item in findings:
        if not isinstance(item, dict):
            raise AuditError("each finding must be an object")
        criterion = item.get("criterion")
        if criterion not in ids and criterion != OTHER_FAULT:
            raise AuditError("finding criterion must name a criterion in the frozen intent record, or other")
        if criterion == OTHER_FAULT and (item.get("question") is not None or item.get("user_input_needed")):
            raise AuditError("a question for the user belongs on one of their requests, not on other")
        status = item.get("verdict")
        if status not in CRITERION_VERDICTS:
            raise AuditError("finding verdict must be met, partly, not met, unclear or out of scope")
        evidence = item.get("evidence")
        change = item.get("required_change", "")
        user_input = item.get("user_input_needed", False)
        if not isinstance(evidence, str) or not evidence.strip():
            raise AuditError("a finding needs evidence")
        if not isinstance(change, str):
            raise AuditError("required_change must be text")
        if not isinstance(user_input, bool):
            raise AuditError("user_input_needed must be a boolean")
        row = {
            "criterion": criterion, "verdict": status, "evidence": evidence.strip(),
            "required_change": change.strip(), "user_input_needed": user_input,
        }
        cause, area = item.get("cause"), item.get("area")
        if cause is not None or area is not None:
            if cause not in FEEDBACK_CAUSES:
                raise AuditError("finding cause must be one of: " + ", ".join(FEEDBACK_CAUSES))
            if not isinstance(area, str) or not area.strip() or len(area.strip()) > 120:
                raise AuditError("a finding with a cause needs an area of 1-120 characters")
            row["cause"], row["area"] = cause, area.strip()
        tests = item.get("tests")
        if tests is not None:
            row["tests"] = _validate_tests(tests)
        if item.get("harm") is not None:
            if item["harm"] not in HARMS:
                raise AuditError("finding harm must be one of: " + ", ".join(HARMS))
            row["harm"] = item["harm"]
        if item.get("confidence") is not None:
            if item["confidence"] not in CONFIDENCE:
                raise AuditError("finding confidence must be one of: " + ", ".join(CONFIDENCE))
            row["confidence"] = item["confidence"]
        if item.get("docs") is not None:
            if item["docs"] not in DOCS_FAULTS:
                raise AuditError("finding docs must be one of: " + ", ".join(DOCS_FAULTS))
            if _docs_page(row["required_change"]) is None:
                raise AuditError("a docs finding's required_change starts with the page: In docs/x.md, ...")
            row["docs"] = item["docs"]
        if item.get("existing") is not None:
            if not isinstance(item["existing"], bool):
                raise AuditError("finding existing must be a boolean")
            if item["existing"]:
                row["existing"] = True
        if item.get("known_issues") is not None:
            row["known_issues"] = _validate_known(item["known_issues"])
        question, choices = item.get("question"), item.get("choices")
        if question is not None or choices is not None:
            if not isinstance(question, str) or not 1 <= len(question.strip()) <= 200:
                raise AuditError("a finding's question must be 1-200 characters")
            if (not isinstance(choices, list) or not 2 <= len(choices) <= 3
                    or not all(isinstance(c, str) and 1 <= len(c.strip()) <= 80 for c in choices)):
                raise AuditError("a finding's question needs 2-3 choices of 1-80 characters")
            row["question"], row["choices"] = question.strip(), [c.strip() for c in choices]
        output.append(row)
    if all(row["criterion"] == OTHER_FAULT for row in output):
        raise AuditError("a verdict needs a finding on at least one of the user's requests")
    if len(known_issues(output)) > MAX_KNOWN_ISSUES:
        raise AuditError("a verdict names at most %d known issues; keep those about the same fault or code" % MAX_KNOWN_ISSUES)
    return output


OTHER_CHOICE = "Something else…"


def _clip(text, limit):
    """Text cut to limit characters at a word boundary with an ellipsis, never mid-word."""
    text = " ".join(str(text).split())
    if len(text) <= limit:
        return text
    cut = text[:limit - 1]
    if " " in cut:
        cut = cut.rsplit(" ", 1)[0]
    return cut.rstrip(" ,;:.") + "…"


def _validate_tests(tests):
    """A finding's test review: coverage, and for weak or missing coverage the cases to add."""
    if not isinstance(tests, dict) or set(tests) - {"coverage", "missing_cases"}:
        raise AuditError("finding tests takes coverage and missing_cases")
    coverage = tests.get("coverage")
    if coverage not in TEST_COVERAGE:
        raise AuditError("tests coverage must be one of: " + ", ".join(TEST_COVERAGE))
    cases = tests.get("missing_cases", [])
    if not isinstance(cases, list) or len(cases) > 8 or not all(
            isinstance(case, str) and 1 <= len(case.strip()) <= 300 for case in cases):
        raise AuditError("missing_cases must be up to 8 test cases of 1-300 characters")
    if coverage in ("weak", "missing") and not cases:
        raise AuditError("weak or missing test coverage must name the missing_cases to add")
    return {"coverage": coverage, "missing_cases": [case.strip() for case in cases]}


def _validate_choices(choices):
    if not isinstance(choices, list) or not 1 <= len(choices) <= 4:
        raise AuditError("an audit card needs 1-4 choices")
    output = []
    for choice in choices:
        if not isinstance(choice, str) or not choice.strip() or len(choice) > 80:
            raise AuditError("card choices must be 1-80 characters")
        if choice.strip() in output:
            raise AuditError("card choices must be distinct")
        output.append(choice.strip())
    return output


class AuditStore:
    """Durable audit state shared by broker hooks and the builder's audit view."""

    def __init__(self, path):
        self.path = str(path)
        self.tries_for = lambda audit_id: AUDIT_TRIES  # the host sets its own (Broker._audit_tries)
        # The broker opens the store on first use in one request thread and serves later
        # requests from others, always under its own lock, so the connection is shared.
        self.db = sqlite3.connect(self.path, timeout=30, check_same_thread=False)
        self.db.row_factory = sqlite3.Row
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.executescript(SCHEMA)
        # Which questions and verdicts were already posted on a local operator task's blocker board.
        self.db.execute("CREATE TABLE IF NOT EXISTS operator_notices(key TEXT PRIMARY KEY, posted_at REAL NOT NULL)")
        self.db.execute("CREATE TABLE IF NOT EXISTS docs_follow_ups(audit_id TEXT NOT NULL, page TEXT NOT NULL, "
                        "remarks TEXT NOT NULL, issue_entry INTEGER, created_at REAL NOT NULL, PRIMARY KEY(audit_id,page))")
        # What a live release's audit said about the issue tracker: a known issue seen again or fixed, or an older fault
        # to file. issue_entry is set once the app has written it there.
        self.db.execute("CREATE TABLE IF NOT EXISTS issue_updates(audit_id TEXT NOT NULL, position INTEGER NOT NULL, "
                        "kind TEXT NOT NULL, entry INTEGER, finding TEXT NOT NULL, issue_entry INTEGER, "
                        "created_at REAL NOT NULL, PRIMARY KEY(audit_id,position))")
        # The open issues about a docs page, as the app last reported them (docs_issues_reported).
        self.db.execute("CREATE TABLE IF NOT EXISTS open_docs_issues(entry INTEGER PRIMARY KEY, page TEXT NOT NULL, "
                        "task TEXT NOT NULL, detail TEXT NOT NULL)")
        self.db.execute("CREATE TABLE IF NOT EXISTS docs_names(page TEXT NOT NULL, name TEXT NOT NULL, PRIMARY KEY(page,name))")
        # Each time the audits stopped holding releases (check_pause), and why.
        self.db.execute("CREATE TABLE IF NOT EXISTS audit_pauses(at REAL NOT NULL, reason TEXT NOT NULL)")
        # Added after the first release: the inputs digest the pre-build auditor was given.
        columns = {row[1] for row in self.db.execute("PRAGMA table_info(audits)")}
        if "audited_inputs" not in columns:
            self.db.execute("ALTER TABLE audits ADD COLUMN audited_inputs TEXT")
        # Added for parked releases: the inputs digest that received the latest pre-build revise verdict.
        if "revise_inputs" not in columns:
            self.db.execute("ALTER TABLE audits ADD COLUMN revise_inputs TEXT")
        # Added for request naming: the labels a finish cited, its stage text and the uncited requests.
        # request_source says where the request copy came from; later_messages are user messages sent after it froze.
        for column in ("cited_requests", "part", "other_requests", "request_source", "later_messages"):
            if column not in columns:
                self.db.execute("ALTER TABLE audits ADD COLUMN " + column + " TEXT")
        # Added for send-backs: the decisions the last pre-build launch was shown, auditor wait and the late audit.
        for column, kind in (("decisions", "TEXT"), ("wait_seconds", "REAL"), ("late_audit", "TEXT"),
                             ("asked_commit", "TEXT")):
            if column not in columns:
                self.db.execute("ALTER TABLE audits ADD COLUMN " + column + " " + kind)
        if "launch_id" not in {row[1] for row in self.db.execute("PRAGMA table_info(verdicts)")}:
            self.db.execute("ALTER TABLE verdicts ADD COLUMN launch_id TEXT")
        if "findings" not in {row[1] for row in self.db.execute("PRAGMA table_info(cards)")}:
            self.db.execute("ALTER TABLE cards ADD COLUMN findings TEXT")
        # Added after the first release: the builder session each auditor chat nests under.
        launch_columns = {row[1] for row in self.db.execute("PRAGMA table_info(auditor_launches)")}
        if "builder_session_id" not in launch_columns:
            self.db.execute("ALTER TABLE auditor_launches ADD COLUMN builder_session_id TEXT")
        # Added for retry delays: the earliest time a retry may start.
        if "not_before" not in launch_columns:
            self.db.execute("ALTER TABLE auditor_launches ADD COLUMN not_before REAL")
        # Added 12-29: 1 while the auditor waits for its release to compile and pass its tests (start_waiting).
        if "waits_build" not in launch_columns:
            self.db.execute("ALTER TABLE auditor_launches ADD COLUMN waits_build INTEGER")
        # Extra time: when the app last said the auditor works, the seconds it would get, and its new limit once given.
        for column in ("working_at", "extra_seconds", "extra_until"):
            if column not in launch_columns:
                self.db.execute(f"ALTER TABLE auditor_launches ADD COLUMN {column} REAL")
        self.db.commit()
        self._close_retired()

    def _close_retired(self):
        """Close audits left waiting on the removed post-build stage or second auditor, as supersede does. Safe to repeat;
        no verdict row changes."""
        rows = self.db.execute(
            "SELECT id FROM audits WHERE late_audit IS NULL AND (state IN ('deployed','postbuilding','second_review') OR "
            "(state IN ('revising','awaiting_user') AND (SELECT stage FROM verdicts v WHERE v.audit_id=audits.id ORDER BY "
            "v.created_at DESC,v.rowid DESC LIMIT 1) IN ('post','second')))").fetchall()
        for row in rows:
            self.supersede(row["id"], TEXT_RETIRED)

    def close(self):
        self.db.close()

    def _row(self, table, key, value):
        return self.db.execute(f"SELECT * FROM {table} WHERE {key}=?", (value,)).fetchone()

    def _audit(self, audit_id):
        row = self._row("audits", "id", audit_id)
        if row is None:
            raise AuditError("unknown audit")
        return row

    def _version(self, audit_id, version=None):
        row = self._audit(audit_id)
        number = row["intent_version"] if version is None else version
        if not number:
            raise AuditError("intent record is not frozen yet")
        found = self.db.execute(
            "SELECT * FROM intent_versions WHERE audit_id=? AND version=?", (audit_id, number)
        ).fetchone()
        if found is None:
            raise AuditError("intent version is missing")
        return json.loads(found["criteria"])

    def create_audit(self, task_id, session_id=None, job_id=None, paths=(), title=""):
        """Open an audit with its deterministic starting tier and unfrozen intent draft."""
        if not isinstance(task_id, str) or not task_id.strip():
            raise AuditError("task_id is required")
        existing = self.db.execute(
            "SELECT id FROM audits WHERE task_id=? AND state NOT IN ('complete','stopped') AND asked_commit IS NULL",
            (task_id,),
        ).fetchone()
        if existing:
            return self.snapshot(existing["id"])
        tier, reasons, files = starting_tier(paths)
        audit_id = "aud-" + uuid.uuid4().hex[:16]
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO audits(id,task_id,session_id,job_id,title,state,tier,tier_reasons,"
                "tier_files,intent_version,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                (audit_id, task_id.strip(), session_id, job_id, str(title)[:200], "intent_draft",
                 tier, _canonical(reasons), _canonical(files), 0, now, now),
            )
            self.db.execute(
                "INSERT INTO tier_decisions(id,audit_id,tier,reasons,files,created_at) VALUES(?,?,?,?,?,?)",
                ("tier-" + uuid.uuid4().hex[:12], audit_id, tier, _canonical(reasons),
                 _canonical(files), now),
            )
        return self.snapshot(audit_id)

    def supersede(self, audit_id, text=TEXT_RELEASES_AGAIN):
        """Close an earlier release's audit because its task releases again: unfinished stages count as skipped,
        and its open auditors and questions end. The task's next release gets an audit of its own."""
        now = _now()
        with self.db:
            self.db.execute("UPDATE audits SET state='complete',postbuild_verdict=COALESCE(postbuild_verdict,'skipped'),"
                            "late_audit=CASE WHEN late_audit IN ('waiting','running') THEN 'never' ELSE late_audit END,"
                            "updated_at=? WHERE id=?", (now, audit_id))
            self.db.execute("UPDATE auditor_launches SET status='superseded',finished_at=? WHERE audit_id=? "
                            "AND status IN ('pending','launched')", (now, audit_id))
            self.db.execute(
                "UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND status='open'",
                (_automatic(text), now, audit_id))

    def latest_for_task(self, task_id):
        """The newest audit snapshot for one broker task, or None."""
        row = self.db.execute(
            "SELECT id FROM audits WHERE task_id=? AND asked_commit IS NULL ORDER BY created_at DESC,id DESC LIMIT 1",
            (str(task_id),),
        ).fetchone()
        return self.snapshot(row["id"]) if row is not None else None

    def states(self, task_ids):
        """The newest audit of each of these broker tasks, as {task_id: {state, prebuild, postbuild}}."""
        found = {}
        for task_id in {str(value) for value in task_ids if value}:
            row = self.db.execute(
                "SELECT state,prebuild_verdict,postbuild_verdict FROM audits WHERE task_id=? "
                "AND asked_commit IS NULL ORDER BY created_at DESC,id DESC LIMIT 1", (task_id,),
            ).fetchone()
            if row is not None:
                found[task_id] = {"state": row["state"], "prebuild": row["prebuild_verdict"],
                                  "postbuild": row["postbuild_verdict"]}
        return found

    def recompute_tier(self, audit_id, paths):
        """Recompute the deterministic starting tier while the intent is still a draft."""
        row = self._audit(audit_id)
        if row["state"] != "intent_draft":
            raise AuditError("the starting tier may be recomputed only before intent is frozen")
        tier, reasons, files = starting_tier(paths)
        if tier == row["tier"] and json.loads(row["tier_files"]) == files:
            return self.snapshot(audit_id)
        now = _now()
        with self.db:
            self.db.execute(
                "UPDATE audits SET tier=?,tier_reasons=?,tier_files=?,updated_at=? WHERE id=?",
                (tier, _canonical(reasons), _canonical(files), now, audit_id),
            )
            self.db.execute(
                "INSERT INTO tier_decisions(id,audit_id,tier,reasons,files,created_at) "
                "VALUES(?,?,?,?,?,?)",
                ("tier-" + uuid.uuid4().hex[:12], audit_id, tier, _canonical(reasons),
                 _canonical(files), now),
            )
        return self.snapshot(audit_id)

    def finish_after_check(self, audit_id, paths):
        """Ready an audit that a check before hand-in opened for the finish: a tier the paths now ask for is raised, never
        lowered (the draft may have changed since), and a run that gave no verdict does not count, so the finish asks again."""
        row = self._audit(audit_id)
        tier, reasons, files = starting_tier(paths)
        now = _now()
        with self.db:
            if TIERS.index(tier) > TIERS.index(row["tier"]):
                self.db.execute("UPDATE audits SET tier=?,tier_reasons=?,tier_files=?,updated_at=? WHERE id=?",
                                (tier, _canonical(reasons), _canonical(files), now, audit_id))
                self.db.execute("INSERT INTO tier_decisions(id,audit_id,tier,reasons,files,created_at) VALUES(?,?,?,?,?,?)",
                                ("tier-" + uuid.uuid4().hex[:12], audit_id, tier, _canonical(reasons), _canonical(files), now))
            if row["state"] == "prebuild_passed" and self.unaudited(audit_id):
                # '' differs from every digest, so bind_inputs asks for an auditor.
                self.db.execute("UPDATE audits SET audited_inputs='',updated_at=? WHERE id=?", (now, audit_id))

    def raise_tier(self, audit_id, tier, reason):
        """Pre-build audit may raise the starting tier, never lower it."""
        if tier not in TIERS or not isinstance(reason, str) or not reason.strip():
            raise AuditError("raising a tier needs a valid tier and a reason")
        row = self._audit(audit_id)
        if TIERS.index(tier) < TIERS.index(row["tier"]):
            raise AuditError("pre-build audit may raise the tier, not lower it")
        if tier == row["tier"]:
            return self.snapshot(audit_id)
        now = _now()
        with self.db:
            self.db.execute("UPDATE audits SET tier=?,updated_at=? WHERE id=?", (tier, now, audit_id))
            self.db.execute(
                "INSERT INTO tier_decisions(id,audit_id,tier,reasons,files,created_at) VALUES(?,?,?,?,?,?)",
                ("tier-" + uuid.uuid4().hex[:12], audit_id, tier,
                 _canonical(["raised by pre-build auditor: " + reason.strip()]),
                 row["tier_files"], now),
            )
        return self.snapshot(audit_id)

    def snapshot_intent(self, audit_id, raw_messages, task_list, cited=(), part="", others=(), source="finish"):
        """Save the builder's raw messages, task list, cited labels, stage part, uncited requests and where
        the requests came from (finish, task_list or newest) as the next intent draft."""
        row = self._audit(audit_id)
        if row["state"] != "intent_draft":
            raise AuditError("intent may be snapshotted only before it is frozen")
        if not isinstance(raw_messages, list) or not raw_messages:
            raise AuditError("intent snapshot needs the user's raw messages")
        if not isinstance(task_list, dict):
            raise AuditError("intent snapshot needs the builder task list")
        with self.db:
            self.db.execute(
                "UPDATE audits SET raw_messages=?,task_list=?,cited_requests=?,part=?,other_requests=?,"
                "request_source=?,updated_at=? WHERE id=?",
                (_canonical(raw_messages), _canonical(task_list), _canonical(list(cited or [])),
                 part or "", _canonical(list(others or [])), source, _now(), audit_id),
            )
        return self.snapshot(audit_id)

    def intent_record(self, audit_id):
        """The broker-only intent draft: the user's raw messages and the builder task list."""
        row = self._audit(audit_id)
        return {
            "raw_messages": json.loads(row["raw_messages"]) if row["raw_messages"] else [],
            "task_list": json.loads(row["task_list"]) if row["task_list"] else {},
            "cited_requests": json.loads(row["cited_requests"]) if row["cited_requests"] else [],
            "part": row["part"] or "",
            "other_requests": json.loads(row["other_requests"]) if row["other_requests"] else [],
            "request_source": row["request_source"] or "finish",
            "later_messages": json.loads(row["later_messages"]) if row["later_messages"] else [],
            "decisions": json.loads(row["decisions"]) if row["decisions"] else [],
        }

    def add_later_messages(self, audit_id, messages):
        """Add user messages sent in the builder chat after the intent froze, as later messages the auditor
        reads; the frozen intent never changes. Returns the new ones and, when an ask card is open, the
        auditor role to run again."""
        row = self._audit(audit_id)
        if row["state"] in ("intent_draft", "complete", "stopped") or not isinstance(messages, list):
            return {"added": [], "rejudge": None}
        frozen = self.db.execute(
            "SELECT created_at FROM intent_versions WHERE audit_id=? AND version=1", (audit_id,)
        ).fetchone()
        if frozen is None:
            return {"added": [], "rejudge": None}
        raw = json.loads(row["raw_messages"]) if row["raw_messages"] else []
        later = json.loads(row["later_messages"]) if row["later_messages"] else []
        seen = {(m.get("at"), str(m.get("text") or "").strip()) for m in raw + later if isinstance(m, dict)}
        added = []
        for message in messages[:50]:
            if not isinstance(message, dict) or not isinstance(message.get("text"), str):
                continue
            text, at = message["text"].strip(), message.get("at")
            if not text or not isinstance(at, (int, float)) or isinstance(at, bool):
                continue
            if (at / 1000 if at > 1e11 else at) <= frozen["created_at"] or (at, text) in seen:
                continue
            seen.add((at, text))
            entry = {"role": "user", "text": text[:1500], "at": at}
            if isinstance(message.get("label"), str):
                entry["label"] = message["label"][:8]
            added.append(entry)
        if not added:
            return {"added": [], "rejudge": None}
        self._store_later(audit_id, later + added)
        has_ask = self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND batch='ask' LIMIT 1", (audit_id,)
        ).fetchone()
        return {"added": added, "rejudge": self._ask_role(audit_id) if has_ask else None}

    def open_audit_chats(self):
        """Audits past intent freezing and not finished, with the builder chat whose later messages they take."""
        rows = self.db.execute(
            "SELECT id,session_id FROM audits WHERE state NOT IN ('intent_draft','complete','stopped') "
            "AND session_id IS NOT NULL AND late_audit IS NULL ORDER BY created_at LIMIT 50"
        ).fetchall()
        return [{"audit_id": row["id"], "session_id": row["session_id"]} for row in rows]

    def _store_later(self, audit_id, later):
        with self.db:
            self.db.execute("UPDATE audits SET later_messages=?,updated_at=? WHERE id=?",
                            (_canonical(later[-20:]), _now(), audit_id))

    def _ask_role(self, audit_id):
        """The auditor role whose latest ask verdict holds the audit, to run again on new user input."""
        row = self._audit(audit_id)
        if row["state"] != "awaiting_user":
            return None
        if self.db.execute("SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND batch='finding' LIMIT 1",
                           (audit_id,)).fetchone() is not None:
            return None  # a question about findings is the user's to answer; no auditor judges again
        latest = self.db.execute(
            "SELECT stage FROM verdicts WHERE audit_id=? AND verdict='ask' AND stage='pre' "
            "ORDER BY created_at DESC LIMIT 1", (audit_id,),
        ).fetchone()
        return None if latest is None else "prebuild"

    def freeze_intent(self, audit_id, criteria, approver, reason):
        """Freeze the first intent version with an explicit approver and reason."""
        row = self._audit(audit_id)
        if row["state"] != "intent_draft" or not row["raw_messages"]:
            raise AuditError("snapshot the raw request before freezing intent")
        if not isinstance(approver, str) or not approver.strip():
            raise AuditError("freezing intent needs an approver")
        if not isinstance(reason, str) or not reason.strip():
            raise AuditError("freezing intent needs a reason")
        checked = _validate_criteria(criteria)
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO intent_versions(audit_id,version,criteria,approver,reason,created_at) "
                "VALUES(?,?,?,?,?,?)",
                (audit_id, 1, _canonical(checked), approver.strip(), reason.strip(), now),
            )
            self.db.execute(
                "UPDATE audits SET state='intent_frozen',intent_version=1,updated_at=? WHERE id=?",
                (now, audit_id),
            )
        return self.snapshot(audit_id)

    def request_amendment(self, audit_id, found, why, alternatives, criteria=None):
        """Record the builder's change request to the frozen intent record."""
        row = self._audit(audit_id)
        if not row["intent_version"]:
            raise AuditError("request amendments after the intent record is frozen")
        if row["state"] in ("complete", "stopped"):
            raise AuditError("a finished or stopped audit cannot change its intent")
        if not isinstance(found, str) or not found.strip():
            raise AuditError("an amendment needs what was found")
        if not isinstance(why, str) or not why.strip():
            raise AuditError("an amendment needs why it is needed")
        if (not isinstance(alternatives, list) or not 1 <= len(alternatives) <= 3
                or any(not isinstance(item, str) or not item.strip() for item in alternatives)):
            raise AuditError("an amendment needs 1-3 alternatives")
        checked = _validate_criteria(criteria) if criteria is not None else None
        record = "amd-" + uuid.uuid4().hex[:12]
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO amendments(id,audit_id,found,why,alternatives,criteria,status,"
                "card_id,approver,reason,created_at,decided_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                (record, audit_id, found.strip(), why.strip(),
                 _canonical([item.strip() for item in alternatives]),
                 _canonical(checked) if checked is not None else None,
                 "requested", None, None, None, now, None),
            )
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, audit_id))
        return self.amendment(record)

    def amendment(self, amendment_id):
        row = self._row("amendments", "id", amendment_id)
        if row is None:
            raise AuditError("unknown intent amendment")
        return _amendment_view(row)

    def amendments(self, audit_id):
        rows = self.db.execute(
            "SELECT * FROM amendments WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [_amendment_view(row) for row in rows]

    def intent_versions(self, audit_id):
        rows = self.db.execute(
            "SELECT * FROM intent_versions WHERE audit_id=? ORDER BY version", (audit_id,)
        )
        return [
            {"version": row["version"], "criteria": json.loads(row["criteria"]),
             "approver": row["approver"], "reason": row["reason"],
             "created_at": row["created_at"]}
            for row in rows
        ]

    def _new_intent_version(self, audit_id, criteria, approver, reason):
        checked = _validate_criteria(criteria)
        number = self._audit(audit_id)["intent_version"] + 1
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO intent_versions(audit_id,version,criteria,approver,reason,created_at) "
                "VALUES(?,?,?,?,?,?)",
                (audit_id, number, _canonical(checked), approver.strip(), reason.strip(), now),
            )
            self.db.execute(
                "UPDATE audits SET intent_version=?,updated_at=? WHERE id=?",
                (number, now, audit_id),
            )
        return checked

    def decide_amendment(self, amendment_id, decision, approver, reason, criteria=None):
        """Auditor or broker decides a change request: approve how-only, card the user, or reject."""
        if decision not in ("approve", "user_card", "reject"):
            raise AuditError("amendment decision must be approve, user_card or reject")
        row = self._row("amendments", "id", amendment_id)
        if row is None:
            raise AuditError("unknown intent amendment")
        if row["status"] != "requested":
            raise AuditError("this intent amendment is already decided")
        if not isinstance(approver, str) or not approver.strip():
            raise AuditError("an amendment decision needs an approver")
        if not isinstance(reason, str) or not reason.strip():
            raise AuditError("an amendment decision needs a reason")
        audit_id = row["audit_id"]
        if decision == "reject":
            with self.db:
                self.db.execute(
                    "UPDATE amendments SET status='rejected',approver=?,reason=?,decided_at=? "
                    "WHERE id=?",
                    (approver.strip(), reason.strip(), _now(), amendment_id),
                )
            return self.amendment(amendment_id)
        proposed = criteria if criteria is not None else (
            json.loads(row["criteria"]) if row["criteria"] else None
        )
        if proposed is None:
            raise AuditError("this decision needs the proposed intent criteria")
        checked = _validate_criteria(proposed)
        if decision == "approve":
            current = {item["id"]: item["text"] for item in self._version(audit_id)}
            proposed_map = {item["id"]: item["text"] for item in checked}
            changed = [cid for cid, text in current.items() if proposed_map.get(cid) != text]
            added = [cid for cid in proposed_map if cid not in current]
            if changed or added:
                raise AuditError(
                    "what-changes amendments need the user's decision; the auditor may approve "
                    "how-only changes that keep every criterion"
                )
            self._new_intent_version(audit_id, checked, approver, reason)
            with self.db:
                self.db.execute(
                    "UPDATE amendments SET status='approved',criteria=?,approver=?,reason=?,"
                    "decided_at=? WHERE id=?",
                    (_canonical(checked), approver.strip(), reason.strip(), _now(), amendment_id),
                )
            return self.amendment(amendment_id)
        criterion = self._version(audit_id)[0]["id"]
        card = self.open_card(
            audit_id, criterion, "pre", ("Change the intent: " + row["why"])[:200],
            ["Approve change", "Reject change"], batch="amendment",
        )
        with self.db:
            self.db.execute(
                "UPDATE amendments SET status='awaiting_user',criteria=?,card_id=?,approver=?,"
                "reason=? WHERE id=?",
                (_canonical(checked), card["id"], approver.strip(), reason.strip(), amendment_id),
            )
        return self.amendment(amendment_id)

    def start_build(self, audit_id, inputs=None):
        """Build starts only after the intent record is frozen; inputs is the digest audited."""
        row = self._audit(audit_id)
        if row["state"] != "intent_frozen":
            raise AuditError("build starts once intent is frozen, from intent_frozen only")
        with self.db:
            self.db.execute("UPDATE audits SET state='building',audited_inputs=?,updated_at=? WHERE id=?",
                            (inputs, _now(), audit_id))
        return self.snapshot(audit_id)

    def bind_inputs(self, audit_id, inputs, local=False):
        """Tie the pre-build audit to the exact inputs a release job carries.

        Returns True when the pre-build auditor must run (again) on these inputs: the audit is
        revising, or it was building or had passed on a different digest (the builder reopened
        and changed the task after the verdict). A changed digest sends a passed audit back to
        revising, so the final revision is the one audited."""
        row = self._audit(audit_id)
        state, audited = row["state"], row["audited_inputs"]
        if state == "revising" and inputs and self._revise_key(audit_id, inputs) == (
                row["revise_inputs"] or "").split("#", 1)[0]:
            raise AuditError(self.unchanged_refusal(audit_id, local))
        if state == "revising":
            rerun = True
        elif state in ("building", "prebuild_passed"):
            rerun = bool(inputs) and audited is not None and audited != inputs
        elif state == "awaiting_user" and self._latest_stage(audit_id) in PRE_STAGES:
            # A question about the pre-build audit: a changed draft closes it, and an auditor judges the new version.
            rerun = bool(inputs) and audited != inputs
            if not rerun:
                return False
        else:
            return False
        now = _now()
        with self.db:
            self.db.execute(
                "UPDATE audits SET state=?,audited_inputs=?,updated_at=? WHERE id=?",
                ("revising" if rerun and state in ("prebuild_passed", "awaiting_user") else state,
                 inputs or audited, now, audit_id))
            if rerun:
                self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND "
                                "status='open' AND batch IN ('stage','ask','finding')",
                                (_automatic(TEXT_CHANGED), now, audit_id))
        if rerun:
            # An auditor still judging the earlier inputs may not decide these: its verdict is refused.
            self.finish_launches(audit_id, "prebuild", "superseded")
            self.finish_launches(audit_id, "dispute", "superseded")
        return rerun

    def auditing(self, audit_id, inputs):
        """Whether a pre-build auditor is already judging exactly these inputs."""
        return self._audit(audit_id)["audited_inputs"] == inputs and self.db.execute(
            "SELECT 1 FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND kind='launch' "
            "AND status IN ('pending','launched') LIMIT 1", (audit_id,)).fetchone() is not None

    def mark_deployed(self, audit_id, job_id=None, late=None):
        """Move a passed pre-build audit to deployed. With late ({agent_id,
        message}) the release went live without a pre-build verdict: its late audit waits an hour for its first try
        (docs/build-audit/late-audit.md); an empty message (the draft could not be read) means it is never audited."""
        row = self._audit(audit_id)
        if row["state"] != "prebuild_passed":
            raise AuditError("only a passed pre-build audit may enter deployment")
        now = _now()
        with self.db:
            self._keep_docs_remarks(audit_id)
            self._keep_issue_updates(audit_id)
            if late is None:  # no post-build stage any more: the audit is complete
                self.db.execute("UPDATE audits SET state='complete',postbuild_verdict='skipped',job_id=COALESCE(?,job_id),"
                                "updated_at=? WHERE id=?", (job_id, now, audit_id))
            elif not (late.get("message") or "").strip():
                self.db.execute("UPDATE audits SET state='complete',late_audit='never',job_id=COALESCE(?,job_id),"
                                "updated_at=? WHERE id=?", (job_id, now, audit_id))
            else:
                self.db.execute("UPDATE audits SET state='postbuilding',late_audit='waiting',job_id=COALESCE(?,job_id),"
                                "updated_at=? WHERE id=?", (job_id, now, audit_id))
                self._insert_launch(row, "postbuild", "post", late["agent_id"], late["message"], "launch", None, now,
                                    now + LATE_AUDIT_SECONDS, now + LATE_TRY_SECONDS)
        return self.snapshot(audit_id)

    def _keep_docs_remarks(self, audit_id, stage="pre"):
        """Keep the live release's small remarks on docs pages, one row per page, so pending_feedback files them as
        issues: the builder may leave a remark that held nothing, and the page would stay wrong unnoticed."""
        last = self.db.execute("SELECT findings FROM verdicts WHERE audit_id=? AND stage=? "
                               "ORDER BY created_at DESC,rowid DESC LIMIT 1", (audit_id, stage)).fetchone()
        for item in json.loads(last["findings"]) if last is not None else ():
            page = _docs_page(item["required_change"]) if _unmet(item) and _harmless(item) else None
            if page:
                self._add_docs_remark(audit_id, page, item["required_change"], item.get("evidence") or "", item.get("docs"))

    def _keep_issue_updates(self, audit_id, stage="pre"):
        """What the live release's verdicts say about the tracker: an issue seen again or fixed by it, and each fault that
        was there before and has no entry yet. Only a live release changes the tracker. Every verdict counts, because a
        repeat audit raises nothing twice; the newest one that names an issue, or asks for the same change to an older
        fault, decides."""
        known, older = {}, {}
        for verdict in self.db.execute("SELECT findings FROM verdicts WHERE audit_id=? AND stage=? ORDER BY created_at,rowid",
                                       (audit_id, stage)).fetchall():
            findings = json.loads(verdict["findings"])
            known.update((row["entry"], row) for row in known_issues(findings))
            for item in findings:
                if item.get("existing") and _unmet(item) and _docs_page(item["required_change"]) is None:
                    older[" ".join(item["required_change"].split())] = item
        rows = [(row["relation"], entry, row) for entry, row in known.items() if row["relation"] in ("seen again", "fixed")]
        rows += [("new", None, item) for item in older.values()
                 if not any(row["relation"] == "seen again" for row in item.get("known_issues") or ())]
        start = self.db.execute("SELECT COALESCE(MAX(position)+1,0) FROM issue_updates WHERE audit_id=?",
                                (audit_id,)).fetchone()[0]
        for position, (kind, entry, value) in enumerate(rows, start):
            self.db.execute("INSERT INTO issue_updates(audit_id,position,kind,entry,finding,created_at) "
                            "VALUES(?,?,?,?,?,?)", (audit_id, position, kind, entry, json.dumps(value), _now()))

    def pending_resolutions(self):
        """The issues a live release fixed and the app still has to close."""
        return [{"occurrence_id": row["audit_id"] + "!" + str(row["position"]), "entry": row["entry"],
                 "note": _cut_bytes("Fixed by task " + str(row["task_id"]) + ", release job " + str(row["job_id"] or "")
                                    + ", as its build audit " + row["audit_id"] + " found: "
                                    + json.loads(row["finding"])["note"], 1500)}
                for row in self.db.execute(
                    "SELECT u.*,a.task_id,a.job_id FROM issue_updates u JOIN audits a ON a.id=u.audit_id "
                    "WHERE u.kind='fixed' AND u.issue_entry IS NULL ORDER BY u.created_at,u.position")]

    def docs_issues_reported(self, issues):
        """Replace the open issues about docs pages with the app's list; malformed rows refuse the whole report."""
        if not isinstance(issues, list) or len(issues) > 500:
            raise AuditError("docs_issues takes a list of at most 500 issues")
        rows = []
        for item in issues:
            if (not isinstance(item, dict) or set(item) != {"entry", "page", "task", "detail"}
                    or type(item["entry"]) is not int or item["entry"] < 1
                    or not all(isinstance(item[key], str) for key in ("page", "task", "detail"))
                    or _docs_page(item["page"]) != item["page"]):
                raise AuditError("each docs issue needs entry, page (docs/....md), task and detail")
            rows.append((item["entry"], item["page"], item["task"][:200], _clip(item["detail"], 400)))
        with self.db:
            self.db.execute("DELETE FROM open_docs_issues")
            self.db.executemany("INSERT OR REPLACE INTO open_docs_issues(entry,page,task,detail) VALUES(?,?,?,?)", rows)
        return len(rows)

    def docs_issues(self, paths, docs_root):
        """The open issues about docs pages that describe these paths, or are among them. Reads only pages with an issue."""
        paths = [p.removeprefix("v3/") for p in paths]
        code = [p for p in paths if not p.startswith("docs/")]
        found = []
        for row in self.db.execute("SELECT * FROM open_docs_issues ORDER BY entry DESC").fetchall():
            page = _pathlib.Path(docs_root) / row["page"].removeprefix("docs/")
            if row["page"] in paths or (page.is_file() and any(
                    _fnmatch.fnmatchcase(path, pattern) for pattern in _docs_covers(page) for path in code)):
                found.append(dict(row))
        return found

    def _add_docs_remark(self, audit_id, page, change, evidence, fault=None):
        row = self.db.execute("SELECT remarks FROM docs_follow_ups WHERE audit_id=? AND page=?", (audit_id, page)).fetchone()
        remarks = (json.loads(row["remarks"]) if row else []) + [{"change": change, "evidence": evidence, **({"docs": fault} if fault else {})}]
        self.db.execute("INSERT INTO docs_follow_ups(audit_id,page,remarks,created_at) VALUES(?,?,?,?) "
                        "ON CONFLICT(audit_id,page) DO UPDATE SET remarks=excluded.remarks,issue_entry=NULL",
                        (audit_id, page, json.dumps(remarks), _now()))

    def docs_checked(self, audit_id, found):
        """Add what the broker's own check found on a live release's docs pages ({page: {names, size}}) and let its
        issues be filed. A name is reported once per page, ever: closing the issue settles it."""
        with self.db:
            if self.db.execute("SELECT 1 FROM operator_notices WHERE key=?", ("docs-check:" + audit_id,)).fetchone():
                return  # filed already, or checked before
            for page, item in sorted(found.items()):
                told = {row["name"] for row in self.db.execute("SELECT name FROM docs_names WHERE page=?", (page,))}
                names = [name for name in item.get("names") or () if name not in told][:DOCS_NAMES_SHOWN]
                self.db.executemany("INSERT INTO docs_names(page,name) VALUES(?,?)", [(page, name) for name in names])
                if names:
                    self._add_docs_remark(audit_id, page, "In " + page + ", check the text about these names, which no source "
                                          "file has any more, and correct or remove what is outdated: " + ", ".join("`" + name + "`" for name in names) + ".",
                                          "The broker searched the source for these names and found none. An example, or a "
                                          "name of another product, is no fault.")
                if item.get("size"):
                    self._add_docs_remark(audit_id, page, item["size"], "")
            self.db.execute("INSERT INTO operator_notices(key,posted_at) VALUES(?,?)", ("docs-check:" + audit_id, _now()))

    def _docs_ready(self, audit_id, created_at):
        """Whether an audit's docs remarks are complete: its docs check ended, or a restart lost it."""
        return self.operator_notice_posted("docs-check:" + audit_id) or _now() - created_at > DOCS_CHECK_SECONDS

    def docs_follow_ups(self, audit_id):
        """The docs corrections a live release left, for its builder: {state: checking, filing, filed or none, text}."""
        rows = self.db.execute("SELECT * FROM docs_follow_ups WHERE audit_id=? ORDER BY page", (audit_id,)).fetchall()
        audit = self._audit(audit_id)
        if audit["state"] not in ("complete", "postbuilding"):
            return {"state": "none", "text": ""}
        if not self._docs_ready(audit_id, audit["updated_at"]):
            return {"state": "checking", "text": ""}
        if not rows:
            return {"state": "none", "text": ""}
        if any(row["issue_entry"] is None for row in rows):
            return {"state": "filing", "text": ""}
        lines = ["- issue #%d, %s: %s" % (row["issue_entry"], row["page"], " ".join(
            _clip(" ".join(item["change"].split()), 600) for item in json.loads(row["remarks"]))) for row in rows]
        return {"state": "filed", "text": "\n".join([
            "Your release of task " + str(audit["task_id"]) + " is live. These small docs corrections were filed as issues:",
            *lines, DOCS_FOLLOW_UP_NEXT])}

    def undelivered_docs_notes(self):
        """(audit id, task id, chat, text) of each live release whose docs issues its builder has not been told about."""
        notes = []
        for row in self.db.execute(
                "SELECT DISTINCT d.audit_id,a.task_id,a.session_id FROM docs_follow_ups d JOIN audits a ON a.id=d.audit_id "
                "WHERE NOT EXISTS (SELECT 1 FROM operator_notices n WHERE n.key='docs-note:' || d.audit_id)").fetchall():
            found = self.docs_follow_ups(row["audit_id"])
            if found["state"] == "filed":
                notes.append((row["audit_id"], row["task_id"], row["session_id"], found["text"]))
        return notes

    def late_brief(self, audit_id, message):
        """Store the brief of a waiting late audit; an empty one (unreadable draft) means it is never audited."""
        with self.db:
            if (message or "").strip():
                self.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=? AND role='postbuild' AND "
                                "status='pending' AND message=?", (message.strip(), audit_id, LATE_BRIEF_PENDING))
            elif self.db.execute("UPDATE auditor_launches SET status='expired',finished_at=? WHERE audit_id=? AND "
                                 "role='postbuild' AND status='pending' AND message=?",
                                 (_now(), audit_id, LATE_BRIEF_PENDING)).rowcount:
                # Only while the placeholder is there: a slow failure never undoes a brief another thread wrote.
                self.db.execute("UPDATE audits SET state='complete',late_audit='never',updated_at=? WHERE id=? AND "
                                "late_audit='waiting'", (_now(), audit_id))

    def unaudited(self, audit_id):
        """Whether this audit's release goes live without a pre-build verdict: its newest one timed out. No verdict
        at all (an install let through while the broker could not be reached) is not."""
        row = self.db.execute("SELECT timed_out FROM verdicts WHERE audit_id=? AND stage='pre' ORDER BY created_at DESC,"
                              "rowid DESC LIMIT 1", (audit_id,)).fetchone()
        return row is not None and bool(row["timed_out"])

    def _late_end(self, audit_id):
        """When this audit's late audit is given up: a day after its first try was queued at the release."""
        return self.db.execute("SELECT MIN(created_at) FROM auditor_launches WHERE audit_id=? AND role='postbuild'",
                               (audit_id,)).fetchone()[0] + LATE_AUDIT_SECONDS

    def _late_next(self, row, status, now):
        """End one try of a late audit: the next waits LATE_TRY_SECONDS in a new launch row (the app keys the chat by
        launch id), unless the day is over. No verdict, card or pause count."""
        end = self._late_end(row["audit_id"])
        audit = self._audit(row["audit_id"])
        with self.db:
            self.db.execute("UPDATE auditor_launches SET status=?,finished_at=? WHERE id=?", (status, now, row["id"]))
            if now + LATE_TRY_SECONDS >= end:
                self.db.execute("UPDATE audits SET state='complete',late_audit='never',updated_at=? WHERE id=?",
                                (now, row["audit_id"]))
            else:
                self._insert_launch(audit, "postbuild", "post", row["agent_id"], row["message"], "launch", row["user_id"],
                                    now, end, now + LATE_TRY_SECONDS)
                self.db.execute("UPDATE audits SET late_audit='waiting',updated_at=? WHERE id=?", (now, row["audit_id"]))

    def _late(self, row):
        """Whether a launch row is a try of a late audit."""
        return row["role"] == "postbuild" and self._audit(row["audit_id"])["late_audit"] is not None

    def end_late(self, audit_id):
        """Give up a late audit that waits or runs (its draft is gone)."""
        if self._audit(audit_id)["late_audit"] not in ("waiting", "running"):
            return
        now = _now()
        with self.db:
            self.db.execute("UPDATE audits SET state='complete',late_audit='never',updated_at=? WHERE id=?", (now, audit_id))
            self.db.execute("UPDATE auditor_launches SET status='superseded',finished_at=? WHERE audit_id=? AND "
                            "role='postbuild' AND status IN ('pending','launched')", (now, audit_id))

    def late_due_now(self, now):
        """Audits work again: every waiting late audit may start now. Its end stays."""
        with self.db:
            self.db.execute("UPDATE auditor_launches SET not_before=? WHERE role='postbuild' AND status='pending' AND "
                            "not_before>? AND audit_id IN (SELECT id FROM audits WHERE late_audit='waiting')", (now, now))

    def late_running(self):
        """Whether a late audit's chat runs now."""
        return self.db.execute(
            "SELECT 1 FROM auditor_launches l JOIN audits a ON a.id=l.audit_id WHERE l.role='postbuild' AND "
            "l.status='launched' AND a.late_audit='running' LIMIT 1").fetchone() is not None

    def retarget_launch(self, launch_id, agent_id):
        """Give a pending launch to another agent (the assigned auditor changed)."""
        with self.db:
            self.db.execute("UPDATE auditor_launches SET agent_id=? WHERE id=? AND status='pending'", (agent_id, launch_id))
        return self.launch_view(launch_id)

    def late_marks(self, since):
        """[{job_id, late_audit, asked}] of late audits changed since `since`, for the release's job record: each
        release's newest one, asked when an administrator started it."""
        rows = self.db.execute("SELECT job_id,late_audit,asked_commit FROM audits WHERE late_audit IS NOT NULL AND job_id "
                               "IS NOT NULL AND updated_at>=? ORDER BY created_at,rowid", (since,))
        return list({row["job_id"]: {"job_id": row["job_id"], "late_audit": row["late_audit"],
                                     "asked": row["asked_commit"] is not None} for row in rows}.values())

    def open_asked(self, job, task_id, commit, agent_id, messages, source="summary"):
        """An administrator asks for a late audit of one released job (docs/build-audit/late-audit.md): an audit of its
        own, so the task's other audits and its next release never meet it. It judges the requests the release was
        judged by, else `messages`, and its first try is due at once. Its brief is written after this. An automatic late
        audit that only waits makes room for it: with the auditors off it would wait a day and never run."""
        earlier = self.db.execute("SELECT * FROM audits WHERE id=?", (job.get("audit_id"),)).fetchone()
        under = self.db.execute("SELECT id,late_audit,asked_commit FROM audits WHERE job_id=? AND late_audit IN "
                                "('waiting','running')", (job["job_id"],)).fetchall()
        if any(row["late_audit"] == "running" or row["asked_commit"] is not None for row in under):
            raise AuditError("An audit of this release is already waiting or running.")
        for row in under:
            self.end_late(row["id"])
        with self.db:
            audit_id = self._insert_asked(job, task_id, commit, messages, source, earlier, "waiting")
            now = _now()
            self._insert_launch(self._audit(audit_id), "postbuild", "post", agent_id, LATE_BRIEF_PENDING, "launch", None, now,
                                now + LATE_AUDIT_SECONDS, now)
        return audit_id

    def hand_out(self, job, task_id, commit, messages, source="summary"):
        """The audit of one released job that an agent outside the app does (docs/build-audit/per-build.md): no launch, so
        no auditor of the app starts. Asked for again before its result came, it is the same audit."""
        open_one = self.db.execute("SELECT id FROM audits WHERE job_id=? AND late_audit='handed'", (job["job_id"],)).fetchone()
        if open_one is not None:
            return open_one["id"]
        earlier = self.db.execute("SELECT * FROM audits WHERE id=?", (job.get("audit_id"),)).fetchone()
        with self.db:
            return self._insert_asked(job, task_id, commit, messages, source, earlier, "handed")

    def record_outside(self, audit_id, by, verdict, findings):
        """An outside agent's result of a handed-over audit; it holds nothing, like every audit after release."""
        if not isinstance(by, str) or not re.fullmatch(r"[^\x00-\x1f]{1,80}", by.strip()):
            raise AuditError("by must name the outside agent in 1-80 characters")
        if not isinstance(audit_id, str) or self._audit(audit_id)["late_audit"] != "handed":
            raise AuditError("this audit was not handed over, or already has its result")
        result = self.record_verdict(audit_id, "post", OUTSIDE_AUDITOR + by.strip(), verdict, findings)
        return {"audit_id": audit_id, "result": result["audit"]["late_audit"], "findings": len(result["findings"])}

    def _insert_asked(self, job, task_id, commit, messages, source, earlier, late):
        """Insert the audit of a released job that reads its commit; the caller's transaction holds it."""
        tier, reasons, files = starting_tier(job.get("changed_paths") or [])
        audit_id, now = "aud-" + uuid.uuid4().hex[:16], _now()
        judged = dict(earlier) if earlier is not None and earlier["raw_messages"] and earlier["intent_version"] else None
        if judged is None:
            judged = {"raw_messages": _canonical(messages), "request_source": source, "intent_version": 1}
            versions = [(1, _canonical(intent_criteria(messages)), "broker", "The requests stored with the release", now)]
        else:
            versions = [tuple(row) for row in self.db.execute(
                "SELECT version,criteria,approver,reason,created_at FROM intent_versions WHERE audit_id=?", (earlier["id"],))]
        kept = ("raw_messages", "task_list", "cited_requests", "part", "other_requests", "request_source", "later_messages",
                "decisions", "intent_version", "session_id", "title")
        row = {"id": audit_id, "task_id": task_id, "job_id": job["job_id"], "state": "postbuilding", "tier": tier,
               "tier_reasons": _canonical(reasons), "tier_files": _canonical(files), "late_audit": late,
               "asked_commit": commit, "created_at": now, "updated_at": now,
               **{key: judged[key] for key in kept if judged.get(key) is not None}}
        self.db.execute("INSERT INTO audits(" + ",".join(row) + ") VALUES(" + ",".join("?" * len(row)) + ")", tuple(row.values()))
        self.db.executemany("INSERT INTO intent_versions(audit_id,version,criteria,approver,reason,created_at) "
                            "VALUES(?,?,?,?,?,?)", [(audit_id, *version) for version in versions])
        return audit_id

    def release_audits(self, job_id, audit_ids=()):
        """Every audit of one release for its card, oldest first: before or after it went live, by whom, the result, the
        counts, each auditor's chat and each fault with its issue (docs/build-audit/per-build.md)."""
        ids = list(dict.fromkeys(audit_ids))
        rows = self.db.execute("SELECT * FROM audits WHERE job_id=? OR id IN (" + ",".join("?" * len(ids)) + ") "
                               "ORDER BY created_at,rowid", (job_id, *ids)).fetchall()
        return [part for row in rows for part in (self._audit_part(row, "pre"), self._audit_part(row, "post")) if part]

    def _audit_part(self, row, stage):
        """One audit as its card shows it, or None when it has no such stage."""
        if stage == "post" and row["late_audit"] is None or stage == "pre" and row["asked_commit"] is not None:
            return None
        roles = ("prebuild", "dispute") if stage == "pre" else ("postbuild",)
        launches = [dict(item) for item in self.db.execute(
            "SELECT id,role,session_id,agent_id,status,created_at FROM auditor_launches WHERE audit_id=? AND kind='launch' "
            "ORDER BY created_at,rowid", (row["id"],)).fetchall() if item["role"] in roles]
        verdicts = [v for v in self.verdicts(row["id"]) if v["stage"] == stage]
        real = [v for v in verdicts if not v["timed_out"]]
        if stage == "pre" and not launches and not verdicts and row["prebuild_verdict"] is None:
            return None
        outside = next((v["auditor"][len(OUTSIDE_AUDITOR):] for v in real if v["auditor"].startswith(OUTSIDE_AUDITOR)), None)
        faults = [self._fault_view(item) for item in self.db.execute(
            "SELECT f.number,f.status,f.position,f.issue_entry,v.findings FROM audit_findings f JOIN verdicts v ON "
            "v.id=f.verdict_id WHERE f.audit_id=? AND v.stage=? ORDER BY f.number", (row["id"], stage)).fetchall()]
        return {
            "audit_id": row["id"], "stage": stage, "result": self._part_result(row, stage, launches, verdicts),
            "by": "outside" if outside or row["late_audit"] == "handed" and stage == "post" else "app", "who": outside,
            "asked": row["asked_commit"] is not None, "at": verdicts[-1]["created_at"] if verdicts else None,
            "runs": sum(1 for item in launches if item["role"] != "dispute" and item["session_id"]) + bool(outside),
            "send_backs": self._send_backs(row["id"]) if stage == "pre" else 0,
            "sessions": [{"role": item["role"], "session_id": item["session_id"], "agent_id": item["agent_id"],
                          "status": item["status"], "at": item["created_at"]} for item in launches if item["session_id"]],
            # What an outside agent said, which has no chat in the app.
            "said": "\n".join(_clip(f["evidence"], 400) for f in real[-1]["findings"][:6]) if outside and real else "",
            "faults": faults,
        }

    def _part_result(self, row, stage, launches, verdicts):
        """One word for where an audit stands: passed, faults, sent_back, stopped, asks, no_verdict, skipped, waiting, running,
        handed, allowed or never."""
        if stage == "post":
            return row["late_audit"]
        going = [item["status"] for item in launches if item["status"] in ("pending", "launched")]
        if going:
            return "running" if "launched" in going else "waiting"
        if row["prebuild_verdict"] == "skipped":
            return "skipped"
        if row["state"] in ("awaiting_user", "prebuild_hold"):
            return "asks"
        if row["state"] == "stopped":
            return "stopped"
        if row["state"] == "revising":
            return "sent_back"
        latest = verdicts[-1] if verdicts else None
        if latest is None:
            return "waiting"
        if latest["timed_out"]:
            return "no_verdict"
        return "passed" if latest["verdict"] == "pass" else "allowed"

    @staticmethod
    def _fault_view(row):
        finding = json.loads(row["findings"])[row["position"]]
        return {"number": row["number"], "status": row["status"], "text": _clip(finding.get("evidence") or "", 300),
                "issue": row["issue_entry"]}

    def asked(self, audit_id):
        """{audit_id, task_id, job_id, audit_commit} of an audit an administrator asked for, else None."""
        row = self.db.execute("SELECT task_id,job_id,asked_commit FROM audits WHERE id=? AND asked_commit IS NOT NULL",
                              (audit_id,)).fetchone()
        return row and {"audit_id": audit_id, "task_id": row["task_id"], "job_id": row["job_id"],
                        "audit_commit": row["asked_commit"]}

    def late_faults(self, since):
        """Late audits whose newest post-build verdict since `since` found proven faults, with each fault's entry."""
        found = []
        for row in self.db.execute(
                "SELECT a.id,a.task_id,a.job_id,a.asked_commit,MAX(v.created_at) AS at FROM audits a JOIN verdicts v ON v.audit_id=a.id "
                "AND v.stage='post' WHERE a.late_audit='faults' GROUP BY a.id HAVING MAX(v.created_at)>=? ORDER BY at",
                (since,)).fetchall():
            faults = []
            for item in self.db.execute(
                    "SELECT f.number,f.position,f.issue_entry,v.findings FROM audit_findings f JOIN verdicts v ON "
                    "v.id=f.verdict_id WHERE f.audit_id=? AND v.stage='post' ORDER BY f.number", (row["id"],)):
                finding = json.loads(item["findings"])[item["position"]]
                faults.append({"number": item["number"], "harm": finding.get("harm"), "entry": item["issue_entry"],
                               "text": finding.get("required_change") or ""})
            found.append({"audit_id": row["id"], "task_id": row["task_id"], "job_id": row["job_id"], "at": row["at"],
                          "asked": row["asked_commit"] is not None, "faults": faults})
        return found

    def register_auditor(self, audit_id, role, agent_id, ability, model, family=None):
        """Bind a separate auditor agent to one audit role with its ability and model."""
        if role not in AUDITOR_ROLES:
            raise AuditError("unknown auditor role: " + str(role))
        expected = AUDITOR_ABILITIES[role]
        if ability != expected:
            raise AuditError(role + " auditor must use the " + expected + " ability")
        if not isinstance(agent_id, str) or not agent_id.strip():
            raise AuditError("auditor agent_id is required")
        if not isinstance(model, str) or not model.strip():
            raise AuditError("auditor model is required")
        if family is not None and (not isinstance(family, str) or not family.strip()):
            raise AuditError("auditor family must be text when given")
        self._audit(audit_id)
        now = _now()
        record = "auditor-" + uuid.uuid4().hex[:12]
        with self.db:
            self.db.execute("DELETE FROM auditors WHERE audit_id=? AND role=?", (audit_id, role))
            self.db.execute(
                "INSERT INTO auditors(id,audit_id,role,agent_id,ability,model,family,created_at) "
                "VALUES(?,?,?,?,?,?,?,?)",
                (record, audit_id, role, agent_id.strip(), ability, model.strip(),
                 family.strip() if family else None, now),
            )
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, audit_id))
        return self.auditor(audit_id, role)

    def auditor(self, audit_id, role):
        row = self.db.execute(
            "SELECT * FROM auditors WHERE audit_id=? AND role=?", (audit_id, role)
        ).fetchone()
        if row is None:
            raise AuditError("no " + role + " auditor registered for this audit")
        return _auditor_view(row)

    def auditors(self, audit_id):
        rows = self.db.execute(
            "SELECT * FROM auditors WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [_auditor_view(row) for row in rows]

    def submit_evidence(self, audit_id, criterion, evidence, checks=None):
        """Attach the builder's verification evidence for one frozen criterion."""
        row = self._audit(audit_id)
        criteria = self._version(audit_id)
        if criterion not in {item["id"] for item in criteria}:
            raise AuditError("evidence criterion must be in the frozen intent record")
        if not isinstance(evidence, str) or not evidence.strip() or len(evidence) > 4000:
            raise AuditError("evidence must be 1-4000 characters")
        if checks is not None and not isinstance(checks, (list, dict)):
            raise AuditError("checks must be a list or object")
        if checks is not None and len(_canonical(checks)) > 8000:
            raise AuditError("checks evidence is too large")
        if row["state"] not in (
            "building", "prebuild_passed", "deployed", "postbuilding", "revising"
        ):
            raise AuditError("evidence is submitted after build work starts")
        record = "ev-" + uuid.uuid4().hex[:12]
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO evidence(id,audit_id,criterion,evidence,checks,created_at) "
                "VALUES(?,?,?,?,?,?)",
                (record, audit_id, criterion, evidence.strip(),
                 _canonical(checks) if checks is not None else None, now),
            )
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, audit_id))
        return _evidence_view(self._row("evidence", "id", record))

    def _latest_stage(self, audit_id):
        """The stage of the audit's newest verdict, or None."""
        row = self.db.execute("SELECT stage FROM verdicts WHERE audit_id=? ORDER BY created_at DESC,rowid DESC LIMIT 1",
                              (audit_id,)).fetchone()
        return row["stage"] if row is not None else None

    def sent_back(self, audit_id):
        """Whether this exact draft was sent back: the inputs of the last send-back are the audited ones."""
        row = self._audit(audit_id)
        return bool(row["revise_inputs"]) and row["revise_inputs"].rsplit("#", 1)[0] == (row["audited_inputs"] or "")

    def _send_backs(self, audit_id):
        """How often the pre-build auditor sent this audit back; a launch's correction counts once."""
        row = self.db.execute(
            "SELECT COUNT(DISTINCT launch_id) + SUM(launch_id IS NULL) FROM verdicts WHERE audit_id=? AND stage='pre' "
            "AND verdict='revise' AND timed_out=0", (audit_id,)).fetchone()
        return row[0] or 0

    def needs_verdict(self, audit_id):
        """Whether only an auditor or the user may let this release go: a high-tier change, or one this audit sent back
        before (issue 1091: such a fix once went live unchecked)."""
        return self._audit(audit_id)["tier"] == "high" or self._send_backs(audit_id) > 0

    def _insert_card(self, row, criterion, stage, question, choices, batch, now, findings=None):
        """Insert one card of the audit row and return its id. Opens no transaction: the caller's holds it."""
        card_id = "card-" + uuid.uuid4().hex[:12]
        self.db.execute(
            "INSERT INTO cards(id,audit_id,session_id,criterion,stage,question,choices,status,batch,created_at,"
            "findings) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            (card_id, row["id"], row["session_id"], criterion, stage, question.strip(), _canonical(choices), "open",
             batch, now, _canonical(findings) if findings is not None else None))
        return card_id

    def _settle_send_back(self, audit_id, now):
        """Set the state after a send-back's findings were decided, inside the caller's transaction: a question still
        open waits for the user, a finding that still blocks sends it back, else it passes."""
        last = self.db.execute(
            "SELECT id FROM verdicts WHERE audit_id=? AND stage='pre' AND verdict='revise' AND timed_out=0 "
            "ORDER BY created_at DESC,rowid DESC LIMIT 1", (audit_id,)).fetchone()
        statuses = [r["status"] for r in self.db.execute(
            "SELECT status FROM audit_findings WHERE audit_id=? AND verdict_id=?", (audit_id, last["id"] if last else ""))]
        asking = self.db.execute("SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND batch='finding' LIMIT 1",
                                 (audit_id,)).fetchone()
        if asking is not None or "user decides" in statuses:
            state = "awaiting_user"
        elif any(status in BLOCKING_FINDINGS for status in statuses):
            state = "revising"
        else:
            state = "prebuild_passed"
        self.db.execute("UPDATE audits SET state=?,updated_at=? WHERE id=?", (state, now, audit_id))

    # ---- Disputes of a send-back ----------------------------------------------------------
    def send_back(self, audit_id):
        """The newest pre-build verdict when it is a send-back: its numbered findings with what the builder, the
        dispute check and the user made of them, and its findings without a number that ask for something."""
        last = self.db.execute("SELECT id,verdict,findings FROM verdicts WHERE audit_id=? AND stage='pre' "
                               "ORDER BY created_at DESC,rowid DESC LIMIT 1", (audit_id,)).fetchone()
        if last is None or last["verdict"] != "revise":
            return None
        items = json.loads(last["findings"])
        findings, numbered = [], set()
        for row in self.db.execute("SELECT * FROM audit_findings WHERE audit_id=? AND verdict_id=? AND status<>? "
                                   "ORDER BY number",
                                   (audit_id, last["id"], DOCS_REMARK)):
            item = items[row["position"]]
            numbered.add(row["position"])
            findings.append({
                "number": row["number"], "status": row["status"], "criterion": item["criterion"],
                "verdict": item["verdict"], "harm": item.get("harm"), "text": item.get("evidence") or "",
                "change": _wanted(item), "required_change": item.get("required_change") or "", "claim": row["claim"],
                "contested_at": row["contested_at"], "evidence": row["evidence"], "quote_from": row["quote_from"],
                "quote": row["quote"]})
        follow_ups = [item for position, item in enumerate(items)
                      if position not in numbered and item["verdict"] not in ("met", "out of scope")]
        return {"verdict_id": last["id"], "findings": findings, "follow_ups": follow_ups}

    def open_launch(self, audit_id, role):
        """The open (pending or launched) launch of that role, or None."""
        row = self.db.execute("SELECT * FROM auditor_launches WHERE audit_id=? AND role=? AND kind='launch' AND status "
                              "IN ('pending','launched') ORDER BY created_at DESC,rowid DESC LIMIT 1",
                              (audit_id, role)).fetchone()
        return self._launch_view(row) if row is not None else None

    def dispute_row(self, launch_id):
        """The dispute verdict this launch gave, or None."""
        row = self.db.execute("SELECT * FROM verdicts WHERE launch_id=? AND stage='dispute' ORDER BY created_at DESC,"
                              "rowid DESC LIMIT 1", (launch_id,)).fetchone()
        if row is None:
            return None
        return {"id": row["id"], "verdict": row["verdict"], "timed_out": bool(row["timed_out"]),
                "findings": json.loads(row["findings"]), "auditor": row["auditor"]}

    def check_dispute(self, audit_id, claims):
        """Refuse a dispute that may not be made now with what to do instead; else "first" for a dispute check, or
        "again" when every contested finding already stood, which asks the user."""
        row = self._audit(audit_id)
        state = row["state"]
        card = self.db.execute("SELECT id FROM cards WHERE audit_id=? AND status='open' ORDER BY created_at,rowid "
                               "LIMIT 1", (audit_id,)).fetchone()
        if card is not None or state in ("awaiting_user", "prebuild_hold"):
            raise AuditError("Not disputed: a question about this release waits for the user ("
                             + (card["id"] if card else "no card yet") + "). The answer decides.")
        checking = self.open_launch(audit_id, "dispute")
        if checking is not None:
            raise AuditError("Not disputed: a dispute of this send-back is still being checked, until "
                             + time.strftime("%H:%M", time.localtime(checking["deadline_at"]))
                             + ". Wait for its answer.")
        if state == "revising" and self.open_launch(audit_id, "prebuild") is not None:
            raise AuditError("Not disputed: an auditor is judging the changed version now. Wait for its answer.")
        sent = self.send_back(audit_id)
        by = {item["number"]: item for item in (sent or {}).get("findings", [])}
        if state == "revising" and any(item["contested_at"] for item in by.values()):
            open_number = next((c["number"] for c in claims if by.get(c["number"], {}).get("status") == "open"), None)
            if open_number is not None:
                raise AuditError("Not disputed: this send-back was already disputed once. Fix finding "
                                 + str(open_number) + ", then finish again.")
        if state != "revising" or sent is None:
            raise AuditError("Not disputed: nothing is sent back. The build audit is in state " + state + ".")
        holding = ", ".join(str(n) for n, item in by.items() if item["status"] in BLOCKING_FINDINGS)
        holding = holding or "none with a number"
        known = {r[0] for r in self.db.execute("SELECT number FROM audit_findings WHERE audit_id=?", (audit_id,))}
        for claim in claims:
            number = claim["number"]
            if number not in by:
                raise AuditError(("Not disputed: finding %d is from an earlier send-back." if number in known else
                                  "Not disputed: this audit has no finding %d.") % number
                                 + " The findings that hold this release are " + holding + ".")
            status = by[number]["status"]
            if status in SETTLED_FINDINGS:
                raise AuditError("Not disputed: finding %d is already settled (%s)." % (number, status))
            if status == "fix first":
                raise AuditError("Not disputed: the user chose Fix it first for finding %d. Fix it, then finish again."
                                 % number)
        return "again" if all(by[c["number"]]["status"] in ("stands", "disputed") for c in claims) else "first"

    def open_dispute(self, audit_id, claims, agent_id, message, timeout_seconds, user_id=None):
        """Contest the findings and queue one dispute check that must answer within timeout_seconds."""
        row = self._audit(audit_id)
        now = _now()
        with self.db:
            for claim in claims:
                self.db.execute("UPDATE audit_findings SET status='disputed',claim=?,contested_at=? WHERE audit_id=? "
                                "AND number=?", (claim["reason"], now, audit_id, claim["number"]))
            launch_id = self._insert_launch(row, "dispute", "dispute", agent_id, message, "launch", user_id, now,
                                            now + timeout_seconds)
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, audit_id))
        return self.launch_view(launch_id)

    def _finding_criterion(self, audit_id, finding):
        """The criterion a finding's question is filed under: its own, or the audit's first for one under other."""
        if finding["criterion"] != OTHER_FAULT:
            return finding["criterion"]
        return self._version(audit_id)[0]["id"]

    def ask_about_findings(self, audit_id, claims):
        """Contested again after they stood: each finding becomes the user's question."""
        row = self._audit(audit_id)
        by = {item["number"]: item for item in self.send_back(audit_id)["findings"]}
        now = _now()
        with self.db:
            for claim in claims:
                finding, number = by[claim["number"]], claim["number"]
                self.db.execute("UPDATE audit_findings SET status='user decides',claim=?,contested_at=? WHERE "
                                "audit_id=? AND number=?", (claim["reason"], now, audit_id, number))
                question = _finding_question(
                    "The build auditor and the builder disagree about finding %d. The finding: {}. The check said it "
                    "stands: {}. The builder says: {}. What should happen?" % number,
                    [finding["text"], finding["evidence"] or "it gave no answer", claim["reason"]])
                self._insert_card(row, self._finding_criterion(audit_id, finding), "pre", question, FINDING_CHOICES,
                                  "finding", now, [number])
            self._settle_send_back(audit_id, now)
        return self.snapshot(audit_id)

    def check_results(self, launch, results):
        """A dispute check's results, stripped, or the refusal that says what is wrong."""
        if not isinstance(results, list) or not 1 <= len(results) <= 16:
            raise AuditError(V0)
        checked = []
        for item in results:
            if not isinstance(item, dict) or not {"number", "result", "evidence"} <= set(item) or not set(item) <= {
                    "number", "result", "evidence", "quote_from", "quote", "question"}:
                raise AuditError(V0)
            number = item["number"]
            if isinstance(number, bool) or not isinstance(number, int) or item["result"] not in DISPUTE_RESULTS:
                raise AuditError(V0)
            clean = {"number": number, "result": item["result"]}
            for key, most in (("evidence", 4000), ("quote_from", 400), ("quote", 500), ("question", 200)):
                if key in item:
                    if not isinstance(item[key], str) or not 1 <= len(item[key].strip()) <= most:
                        raise AuditError(V0)
                    clean[key] = item[key].strip()
            checked.append(clean)
        sent = self.send_back(launch["audit_id"]) or {"findings": []}
        disputed = sorted(item["number"] for item in sent["findings"] if item["status"] == "disputed")
        if sorted(item["number"] for item in checked) != disputed:
            raise AuditError("Not recorded: give one result for each disputed finding and no other: "
                             + (", ".join(map(str, disputed)) or "none") + ".")
        for item in checked:
            number, result = item["number"], item["result"]
            needs = ["quote_from", "quote"] if result == "withdrawn" else []
            if result == "user decides":
                needs.append("question")
            for field in needs:
                if field not in item:
                    raise AuditError("Not recorded: finding %d needs %s for the result %s." % (number, field, result))
            if result != "user decides" and "question" in item:
                raise AuditError("Not recorded: finding %d takes no question for the result %s." % (number, result))
            if ("quote_from" in item) != ("quote" in item):
                raise AuditError("Not recorded: finding %d needs %s for the result %s."
                                 % (number, "quote" if "quote_from" in item else "quote_from", result))
            if "quote" in item and len(re.sub(r"\s", "", item["quote"])) < QUOTE_MIN_CHARS:
                raise AuditError(V12 % number)  # a trivial quote is found anywhere and proves nothing
        return checked

    def record_dispute(self, launch_id, results):
        """Apply a dispute check's results: each finding gets its status, a question opens for each the user decides,
        and the send-back settles. The pre-build verdict itself stays as it was."""
        launch = self.launch_view(launch_id)
        audit_id = launch["audit_id"]
        checked = self.check_results(launch, results)
        row = self._audit(audit_id)
        by = {item["number"]: item for item in self.send_back(audit_id)["findings"]}
        now = _now()
        with self.db:
            for item in checked:
                number, finding = item["number"], by[item["number"]]
                status, question = item["result"], None
                if status == "unproven" and finding["harm"] in GRAVE_HARMS:
                    status = "user decides"
                    question = _finding_question(
                        "Nobody could prove or rule out finding %d (%s): {}. The builder's answer: {}. What should "
                        "happen?" % (number, finding["harm"]), [finding["text"], finding["claim"] or ""])
                elif status == "user decides":
                    question = _finding_question(
                        "Finding %d of the build audit depends on you. {} The finding: {}. The builder's answer: {}."
                        % number, [item["question"], finding["text"], finding["claim"] or ""])
                self.db.execute("UPDATE audit_findings SET status=?,evidence=?,quote_from=?,quote=?,decided_at=? WHERE "
                                "audit_id=? AND number=?", (status, item["evidence"], item.get("quote_from"),
                                                            item.get("quote"), now, audit_id, number))
                if question:
                    self._insert_card(row, self._finding_criterion(audit_id, finding), "pre", question,
                                      FINDING_CHOICES, "finding", now, [number])
            self.db.execute("UPDATE auditor_launches SET status='finished',finished_at=? WHERE id=?", (now, launch_id))
            self._settle_send_back(audit_id, now)
            state = self.db.execute("SELECT state FROM audits WHERE id=?", (audit_id,)).fetchone()[0]
            verdict = {"prebuild_passed": "pass", "awaiting_user": "ask"}.get(state, "revise")
            verdict_id = "ver-" + uuid.uuid4().hex[:12]
            self.db.execute("INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at,"
                            "launch_id) VALUES(?,?,?,?,?,?,0,?,?)",
                            (verdict_id, audit_id, "dispute", launch["agent_id"], verdict, _canonical(checked), now,
                             launch_id))
        return self.dispute_answer(launch_id)

    def dispute_answer(self, launch_id):
        """What a recorded dispute decided, in the shape the dispute check's tool returns."""
        launch = self.launch_view(launch_id)
        stored = self.dispute_row(launch_id)
        statuses = {r["number"]: r["status"] for r in self.db.execute(
            "SELECT number,status FROM audit_findings WHERE audit_id=?", (launch["audit_id"],))}
        return {"verdict_id": stored["id"], "verdict": stored["verdict"],
                "state": self._audit(launch["audit_id"])["state"],
                "findings": [{"number": item["number"], "status": statuses.get(item["number"])}
                             for item in stored["findings"]]}

    def settle_dispute(self, launch_id, status, reason):
        """A dispute check gave no answer (status timed_out) or could not run (failed): the contested findings
        stand. Nothing happens for a check that already answered or was ended."""
        row = self._row("auditor_launches", "id", launch_id)
        if row is None or row["status"] in ("finished", "superseded") or self.dispute_row(launch_id) is not None:
            return None
        audit_id = row["audit_id"]
        sent = self.send_back(audit_id) or {"verdict_id": "", "findings": []}
        numbers = [item["number"] for item in sent["findings"] if item["status"] == "disputed"]
        now = _now()
        with self.db:
            self.db.execute("UPDATE audit_findings SET status='stands',decided_at=? WHERE audit_id=? AND verdict_id=? "
                            "AND status='disputed'", (now, audit_id, sent["verdict_id"]))
            self.db.execute("UPDATE auditor_launches SET status=?,finished_at=? WHERE id=?", (status, now, launch_id))
            self.db.execute("INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at,"
                            "launch_id) VALUES(?,?,'dispute',?,'revise',?,1,?,?)",
                            ("ver-" + uuid.uuid4().hex[:12], audit_id, row["agent_id"],
                             _canonical([{"number": n, "result": "stands", "evidence": reason} for n in numbers]), now,
                             launch_id))
            self._settle_send_back(audit_id, now)
        return {"audit_id": audit_id, "stands": numbers}

    def end_dispute(self, audit_id):
        """The draft changed while its dispute was checked: the check ends and the contested findings stand."""
        now = _now()
        with self.db:
            self.db.execute("UPDATE auditor_launches SET status='superseded',finished_at=? WHERE audit_id=? AND "
                            "role='dispute' AND status IN ('pending','launched')", (now, audit_id))
            self.db.execute("UPDATE audit_findings SET status='stands',decided_at=? WHERE audit_id=? AND "
                            "status='disputed'", (now, audit_id))

    def _finding_answer(self, audit_id, number):
        """The choice and text of the user's newest answer about this finding, or (None, "")."""
        for row in self.db.execute("SELECT findings,outcome FROM cards WHERE audit_id=? AND batch='finding' AND "
                                   "status='answered' ORDER BY answered_at DESC,rowid DESC", (audit_id,)):
            outcome = json.loads(row["outcome"]) if row["outcome"] else {}
            if number in json.loads(row["findings"] or "[]") and not outcome.get("automatic"):
                return outcome.get("choice"), str(outcome.get("text") or "").strip()
        return None, ""

    def _finding_lines(self, sent, cut):
        """The send-back's findings that hold the release and its follow-ups, as lines; cut is None for the usual
        limits, or the characters each evidence and change keeps."""
        def evidence(text):
            return str(text or "")[:600] if cut is None else _clip(text or "", cut)

        def change(item, wanted):
            if cut is None:
                return wanted
            return (OLDER_FAULT if item.get("existing") else "") + _clip(item.get("required_change") or "", cut)

        holding = [item for item in sent["findings"] if item["status"] in BLOCKING_FINDINGS]
        if not sent["findings"]:
            # A send-back from before the findings had numbers: all its findings hold it.
            lines = ["- [" + str(item.get("criterion")) + "] " + str(item.get("verdict")) + ": "
                     + evidence(item.get("evidence")) + (" Required change: " + change(item, _wanted(item))
                                                         if item.get("required_change") else "")
                     for item in sent["follow_ups"]]
            return lines, []
        lines = ["- finding %d [%s] %s: %s Required change: %s" % (
            item["number"], item["criterion"], item["verdict"], evidence(item["text"]),
            change(item, item["change"])) for item in holding]
        follow = ["- [" + str(item.get("criterion")) + "] " + str(item.get("verdict")) + ": "
                  + evidence(item.get("evidence")) + (" Required change: " + change(item, _wanted(item))
                                                      if item.get("required_change") else "")
                  for item in sent["follow_ups"]]
        return lines, follow

    def builder_text(self, audit_id, *, limit=None, **how):
        """The send-back's text (_send_back_text), then the known issues its verdict names, when they still fit."""
        text = self._send_back_text(audit_id, limit=limit, **how)
        last = next((v for v in reversed(self.verdicts(audit_id)) if v["stage"] == "pre"), None) if text else None
        about = known_issues_text(last["findings"]) if last and last["verdict"] == "revise" else ""
        return text + "\n" + about if about and (limit is None or len(text) + len(about) < limit) else text

    def _send_back_text(self, audit_id, *, local=False, install=False, live_job=False, draft=False, limit=None):
        """What the builder should do next about this audit's send-back, or "" when it holds nothing.

        limit None keeps the usual cuts; a limit shortens evidence and changes, then drops findings, until it fits.
        The commands (HOW, AGAIN) and the last line are never cut."""
        row = self._audit(audit_id)
        state, task = row["state"], row["task_id"]
        sent = self.send_back(audit_id)
        if sent is None:
            return ""
        how = dispute_how(task, local)
        latest = self.db.execute("SELECT stage,timed_out,findings FROM verdicts WHERE audit_id=? AND verdict<>'skipped' "
                                 "ORDER BY created_at DESC,rowid DESC LIMIT 1", (audit_id,)).fetchone()
        findings = sent["findings"]
        settled = [item for item in findings if item["status"] in SETTLED_FINDINGS]
        holding = [item for item in findings if item["status"] in BLOCKING_FINDINGS]
        cuts = [None] if limit is None else [600, 200, 80, 30]

        def fits(text):
            return limit is None or len(text) <= limit

        def again(job=live_job):
            return finish_again(task, local, install, job, draft)

        def ev(item, cut):
            text = item["evidence"] or ""
            return _stop(text if cut is None else _clip(text, cut))

        if state == "prebuild_passed" and settled:
            text = ("The build audit no longer holds this release (" + "; ".join(
                "finding %d: %s" % (item["number"], item["status"]) for item in settled) + "). ")
            return text + ("The release goes on by itself." if live_job
                           else "Change nothing and finish again: " + again(False) + ".")
        if state not in ("revising", "awaiting_user"):
            return ""
        them = len(holding) > 1
        if state == "revising" and any(item["status"] == "fix first" for item in findings):
            first = [item["number"] for item in findings if item["status"] == "fix first"]
            others = [item["number"] for item in holding if item["number"] not in first]
            words = " ".join(self._finding_answer(audit_id, n)[1] for n in first[:1]).strip()
            for cut in cuts:
                text = ('The user chose "Fix it first" for ' + numbers_text(first) + "."
                        + (" " + (words if cut is None else _clip(words, cut)) if words else "")
                        + (" Also still to fix: " + numbers_text(others) + "." if others else "")
                        + " Fix " + ("them" if them else "it") + ", then finish again: " + again() + ".")
                if fits(text):
                    return text
            return text
        if state == "revising" and latest is not None and latest["stage"] == "dispute" and latest["timed_out"]:
            stood = [item["number"] for item in json.loads(latest["findings"])]
            several = len(stood) > 1
            return ("The dispute check gave no answer in time, so " + numbers_text(stood)
                    + (" stand. Fix them" if several else " stands. Fix it") + ", then finish again: " + again()
                    + ". Contesting " + ("them" if several else "it") + " again asks the user.")
        if state == "revising" and latest is not None and latest["stage"] == "dispute":
            contested = [item for item in findings if item["contested_at"]]
            stands = [item for item in contested if item["status"] == "stands"]
            untouched = [item["number"] for item in holding if not item["contested_at"]]
            for cut in cuts:
                text = "The build audit's dispute check is done."
                text += "".join(" Finding %d stands: %s." % (item["number"], ev(item, cut)) for item in stands)
                if untouched:
                    text += " Not disputed, still to fix: " + numbers_text(untouched) + "."
                text += " Fix " + ("them" if them else "it") + ", then finish again: " + again() + "."
                if stands:
                    text += " Contesting " + ("them" if len(stands) > 1 else "it") + " again asks the user."
                for item in contested:
                    if item["status"] == "allowed":
                        text += "\nFinding %d allowed by the user." % item["number"]
                    elif item["status"] in ("withdrawn", "unproven"):
                        text += "\nFinding %d %s: %s" % (item["number"], item["status"], ev(item, cut))
                if fits(text):
                    return text
            return text
        asking = state == "awaiting_user"
        if asking:
            count = self._send_backs(audit_id)
            tail = ("This change was sent back %d times, so the user is asked what to do. " % count
                    if count >= SEND_BACKS_BEFORE_USER else "The user is asked what to do about this change. ")
            tail += "Change nothing until the user answers."
        else:
            offer = bool(findings) and not any(item["contested_at"] for item in findings) and self.db.execute(
                "SELECT 1 FROM cards WHERE audit_id=? AND status='open' LIMIT 1", (audit_id,)).fetchone() is None
            tail = ("Fix what they name" + (", or dispute a finding you can prove wrong: " + how if offer else "")
                    + ". Then finish again: " + again() + ".")
        for cut in cuts:
            lines, follow = self._finding_lines(sent, cut)
            body = lines + (["Follow-ups that do not hold the release:"] + follow if follow else [])
            text = "\n".join([SENT_BACK + "Findings:"] + body + [tail])
            if fits(text):
                return text
        # Still too long: keep the findings that fit and say how to read the rest.
        lines, follow = self._finding_lines(sent, 30)
        body = lines + (["Follow-ups that do not hold the release:"] + follow if follow else [])
        for kept in range(len(body) - 1, -1, -1):
            more = "- and %d more; run: buildctl.py audit %s" % (len(body) - kept, task)
            text = "\n".join([SENT_BACK + "Findings:"] + body[:kept] + [more, tail])
            if len(text) <= limit:
                return text
        return text

    def unchanged_refusal(self, audit_id, local=False):
        """Why a finish that changed nothing since the send-back is refused, and what to do instead."""
        row = self._audit(audit_id)
        checking = self.open_launch(audit_id, "dispute")
        if checking is not None:
            return ("No changes since the send-back, and its dispute is still being checked, until "
                    + time.strftime("%H:%M", time.localtime(checking["deadline_at"]))
                    + ". Wait for its answer, or fix what the findings name and finish again.")
        sent = self.send_back(audit_id) or {"findings": []}
        if any(item["contested_at"] for item in sent["findings"]):
            return "No changes since the send-back. Fix what the findings name, then finish again."
        return ("No changes since the send-back. Fix what the findings name, or dispute a finding you can prove "
                "wrong: " + dispute_how(row["task_id"], local) + ". Then finish again.")

    def undelivered_notes(self):
        """Send-backs, dispute results and the user's answers about findings not yet told to the builder, oldest
        first."""
        notes = [{"id": row["id"], "kind": "verdict", "audit_id": row["audit_id"], "stage": row["stage"],
                  "verdict": row["verdict"], "session_id": row["session_id"], "at": row["created_at"]}
                 for row in self.db.execute(
                     "SELECT v.id,v.audit_id,v.stage,v.verdict,v.created_at,a.session_id FROM verdicts v JOIN audits a "
                     "ON a.id=v.audit_id LEFT JOIN verdict_deliveries d ON d.verdict_id=v.id WHERE d.verdict_id IS NULL "
                     "AND v.launch_id IS NOT NULL AND ((v.stage='pre' AND v.verdict='revise') OR v.stage='dispute')")]
        for row in self.db.execute(
                "SELECT c.id,c.audit_id,c.outcome,c.answered_at,a.session_id FROM cards c JOIN audits a ON a.id=c.audit_id "
                "WHERE c.batch='finding' AND c.status='answered' AND NOT EXISTS (SELECT 1 FROM operator_notices n WHERE "
                "n.key='card-note:' || c.id)"):
            outcome = json.loads(row["outcome"]) if row["outcome"] else {}
            if outcome.get("user_id") and not outcome.get("automatic"):
                notes.append({"id": row["id"], "kind": "card", "audit_id": row["audit_id"], "stage": "pre",
                              "verdict": outcome.get("choice"), "session_id": row["session_id"],
                              "at": row["answered_at"]})
        return sorted(notes, key=lambda note: (note["at"], note["id"]))

    def note_delivered(self, note):
        """Mark one builder note delivered."""
        if note["kind"] == "card":
            self.record_operator_notice("card-note:" + note["id"])
        else:
            with self.db:
                self.db.execute("INSERT OR IGNORE INTO verdict_deliveries(verdict_id,delivered_at) VALUES(?,?)",
                                (note["id"], _now()))

    def add_wait(self, audit_id, seconds):
        """Count time a release waited for this audit."""
        with self.db:
            self.db.execute("UPDATE audits SET wait_seconds=COALESCE(wait_seconds,0)+? WHERE id=?",
                            (max(0.0, seconds), audit_id))

    def settled_findings(self, audit_id, still_true=None):
        """Findings of this audit no longer holding it, for an auditor's second look: (number, status, evidence,
        quote_from, quote, the user's text). still_true(quote_from, quote) drops a withdrawal whose quote is gone."""
        settled = []
        for row in self.db.execute("SELECT * FROM audit_findings WHERE audit_id=? AND status IN ('withdrawn','unproven',"
                                   "'allowed') ORDER BY number", (audit_id,)):
            if row["status"] == "withdrawn" and still_true is not None and not still_true(row["quote_from"], row["quote"]):
                continue
            settled.append({"number": row["number"], "status": row["status"], "evidence": row["evidence"] or "",
                            "quote_from": row["quote_from"], "quote": row["quote"],
                            "answer": self._finding_answer(audit_id, row["number"])[1]})
        return settled

    def repeated_verdict(self, launch_id, verdict, findings):
        """The stored result when this launch sends the same verdict and findings again, else None. Writes nothing."""
        row = self.db.execute("SELECT * FROM verdicts WHERE launch_id=? ORDER BY created_at DESC,rowid DESC LIMIT 1",
                              (launch_id,)).fetchone() if launch_id else None
        if row is None:
            return None
        try:
            checked = _validate_findings(findings, self._version(row["audit_id"]))
        except AuditError:
            return None
        if row["verdict"] == _effective(row["stage"], verdict, checked) and row["findings"] == _canonical(checked):
            return {"audit": self.snapshot(row["audit_id"]), "cards_for_user": [], "findings": checked}
        return None

    def verdict_settled(self, launch):
        """Whether this launch gave the newest pre-build verdict and the builder contested one of its findings or
        the user was asked about them: then that auditor may not change it."""
        last = self.db.execute(
            "SELECT id,launch_id FROM verdicts WHERE audit_id=? AND stage='pre' ORDER BY created_at DESC,rowid DESC "
            "LIMIT 1", (launch["audit_id"],)).fetchone()
        if last is None or last["launch_id"] != launch["id"]:
            return False
        return self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND batch='finding' UNION ALL SELECT 1 FROM "
            "audit_findings WHERE audit_id=? AND verdict_id=? AND (status<>'open' OR contested_at IS NOT NULL) LIMIT 1",
            (launch["audit_id"], launch["audit_id"], last["id"])).fetchone() is not None

    def closed_cards(self, now=None):
        """App questions that closed by themselves within the last hour, for the app to settle in their chats."""
        now = _now() if now is None else now
        rows = self.db.execute(
            "SELECT c.id,c.audit_id,c.session_id,c.outcome,a.task_id FROM cards c JOIN audits a ON a.id=c.audit_id "
            "WHERE c.status='answered' AND c.answered_at>=? AND c.session_id IS NOT NULL ORDER BY c.answered_at,c.id",
            (now - 3600,)).fetchall()
        closed = []
        for row in rows:
            outcome = json.loads(row["outcome"]) if row["outcome"] else {}
            if not outcome.get("automatic"):
                continue
            reason = str(outcome.get("text") or "").removeprefix("closed: ").rstrip(".")
            closed.append({"id": row["id"], "audit_id": row["audit_id"], "task_id": row["task_id"],
                           "session_id": row["session_id"], "note": "No answer is needed any more: " + reason + "."})
        return closed

    def _revise_key(self, audit_id, inputs):
        """The inputs a send-back judged. Only a changed task counts as a change; evidence does not. Values stored
        before 12-24 carry an evidence count after #, which comparisons cut off."""
        return inputs or ""

    def revise_findings(self, audit_id):
        """The latest pre-build revise verdict's findings that hold the release, then its follow-ups, as text for the
        builder; settled findings are left out."""
        sent = self.send_back(audit_id)
        if sent is not None and sent["findings"]:
            lines, follow = self._finding_lines(sent, None)
            return "\n".join((lines + (["Follow-ups that do not hold the release:"] + follow if follow else []))[:20])
        row = self.db.execute(
            "SELECT findings FROM verdicts WHERE audit_id=? AND stage='pre' AND verdict='revise' "
            "ORDER BY created_at DESC, rowid DESC LIMIT 1", (audit_id,),
        ).fetchone()
        if row is None:
            return ""
        lines = []
        for item in json.loads(row[0]):
            if item.get("verdict") == "met":
                continue
            line = "- [" + str(item.get("criterion")) + "] " + str(item.get("verdict")) + ": " + str(item.get("evidence") or "")[:600]
            if item.get("required_change"):
                line += " Required change: " + _wanted(item)
            lines.append(line)
        return "\n".join(lines[:20])

    def evidence(self, audit_id):
        rows = self.db.execute(
            "SELECT * FROM evidence WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [_evidence_view(row) for row in rows]

    def second_auditor_plan(self, audit_id):
        """The latest recorded second auditor model choice and any fallback warning."""
        self._audit(audit_id)
        row = self.db.execute(
            "SELECT * FROM second_auditor_plans WHERE audit_id=? "
            "ORDER BY created_at DESC,id DESC LIMIT 1", (audit_id,)
        ).fetchone()
        return _second_plan_view(row) if row is not None else None

    def _launch_view(self, row):
        audit = self._row("audits", "id", row["audit_id"])
        return {
            "id": row["id"], "audit_id": row["audit_id"], "role": row["role"],
            "task_id": audit["task_id"] if audit is not None else "",
            "stage": row["stage"], "agent_id": row["agent_id"], "user_id": row["user_id"],
            "kind": row["kind"], "message": row["message"], "status": row["status"],
            "session_id": row["session_id"], "model": row["model"], "family": row["family"],
            "created_at": row["created_at"], "deadline_at": row["deadline_at"], "extra_until": row["extra_until"],
            "acknowledged_at": row["acknowledged_at"], "finished_at": row["finished_at"],
            "builder_session_id": row["builder_session_id"],
            "mode": LAUNCH_MODES.get(row["role"]) if row["kind"] == "launch" else None,
        }

    def enqueue_launch(self, audit_id, role, agent_id, message, *, kind="launch",
                       user_id=None, timeout_seconds=None, deadline_at=None, not_before=None, decisions=None,
                       waits_build=False):
        """Queue one auditor session launch (or register-only lookup) for the app to deliver. With waits_build it is
        not handed out and has no deadline until start_waiting."""
        row = self._audit(audit_id)
        if role not in AUDITOR_ROLES:
            raise AuditError("unknown auditor role: " + str(role))
        if kind not in ("launch", "register"):
            raise AuditError("launch kind must be launch or register")
        if not isinstance(agent_id, str) or not agent_id.strip():
            raise AuditError("a launch needs the assigned auditor agent id")
        if kind == "launch" and (not isinstance(message, str) or not message.strip()):
            raise AuditError("a launch needs the auditor message")
        existing = self.db.execute(
            "SELECT id FROM auditor_launches WHERE audit_id=? AND role=? "
            "AND status IN ('pending','launched')", (audit_id, role),
        ).fetchone()
        if existing:
            return self.launch_view(existing["id"])
        stage = {"prebuild": "pre", "postbuild": "post", "dispute": "dispute"}[role]
        timeout = AUDITOR_TIMEOUT_SECONDS[row["tier"]] if timeout_seconds is None else timeout_seconds
        now = _now()
        if kind != "launch":
            deadline_at = None
        elif waits_build:
            deadline_at = None
        elif deadline_at is None:
            deadline_at = now + timeout
        with self.db:
            launch_id = self._insert_launch(row, role, stage, agent_id, message, kind, user_id, now, deadline_at,
                                            not_before)
            if waits_build:
                self.db.execute("UPDATE auditor_launches SET waits_build=1 WHERE id=?", (launch_id,))
            if role == "prebuild" and kind == "launch" and decisions is not None:
                self.db.execute("UPDATE audits SET decisions=? WHERE id=?", (_canonical(list(decisions)), audit_id))
        return self.launch_view(launch_id)

    def _insert_launch(self, row, role, stage, agent_id, message, kind, user_id, now, deadline_at, not_before=None):
        """Insert one launch row of the audit row and return its id. Opens no transaction: the caller's holds it."""
        launch_id = "launch-" + uuid.uuid4().hex[:12]
        self.db.execute(
            "INSERT INTO auditor_launches(id,audit_id,role,stage,agent_id,user_id,kind,message,status,created_at,"
            "deadline_at,builder_session_id,not_before) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (launch_id, row["id"], role, stage, agent_id.strip(), user_id, kind, (message or "").strip(), "pending", now,
             deadline_at, row["session_id"], not_before),
        )
        return launch_id

    def launch_view(self, launch_id):
        row = self._row("auditor_launches", "id", launch_id)
        if row is None:
            raise AuditError("unknown auditor launch")
        return self._launch_view(row)

    def waiting_for_build(self, audit_id):
        """The pre-build auditor of this audit that waits for its release to compile, or None."""
        row = self.db.execute("SELECT * FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND status='pending' "
                              "AND waits_build=1 LIMIT 1", (audit_id,)).fetchone()
        return self._launch_view(row) if row is not None else None

    def start_waiting(self, audit_id, timeout_seconds, message=None):
        """Let the auditor that waited for the build start now; its time limit counts from here. None when none waits."""
        waiting = self.waiting_for_build(audit_id)
        if waiting is None:
            return None
        now = _now()
        with self.db:  # not_before: the wait for a free auditor (_pipeline) counts from here, not from the finish
            self.db.execute("UPDATE auditor_launches SET waits_build=0,deadline_at=?,not_before=?,"
                            "message=COALESCE(?,message) WHERE id=?", (now + timeout_seconds, now, message, waiting["id"]))
        return self.launch_view(waiting["id"])

    def open_prebuild_launches(self):
        """(audit id, opened at) of every pre-build auditor that waits or works."""
        return [(row["audit_id"], row["created_at"]) for row in self.db.execute(
            "SELECT audit_id,created_at FROM auditor_launches WHERE role='prebuild' AND kind='launch' "
            "AND status IN ('pending','launched')").fetchall()]

    def end_prebuild(self, audit_id):
        """The release ended before its auditor decided: the auditor ends too, and the next finish is judged again, also
        when its change is the same. A send-back's findings stay."""
        last = next((v for v in reversed(self.verdicts(audit_id)) if v["stage"] == "pre"), None)
        now = _now()
        with self.db:
            self.db.execute("UPDATE auditor_launches SET status='superseded',finished_at=? WHERE audit_id=? AND "
                            "role='prebuild' AND status IN ('pending','launched')", (now, audit_id))
            # '' differs from every digest, so bind_inputs asks for an auditor.
            self.db.execute("UPDATE audits SET audited_inputs='',state=CASE WHEN state='revising' AND ? THEN 'building' "
                            "ELSE state END,updated_at=? WHERE id=? AND state IN ('building','revising')",
                            (last is None or last["verdict"] != "revise", now, audit_id))

    def prebuild_ended(self, audit_id):
        """Whether end_prebuild ended this audit's auditor and none was opened since."""
        row = self._audit(audit_id)
        return row["state"] == "building" and row["audited_inputs"] == ""

    def ended_chats(self, now=None):
        """Chats of auditors whose verdict no longer counts, for the app to stop: ended in the last STOP_CHAT_SECONDS and
        not in use again by a later auditor. One that ran out of time counts until a later auditor replaces it, and its chat
        is never used again (resume_chat); a late audit's next try that only waits replaces nobody (newest_launch). Its
        STOP_CHAT_SECONDS count from that replacement: a late audit's next try starts LATE_TRY_SECONDS after the old one,
        or ends before it started (newest_launch refuses the old verdict from then on)."""
        now = _now() if now is None else now
        rows = self.db.execute(
            "SELECT DISTINCT session_id FROM auditor_launches l WHERE (status='superseded' AND finished_at>? OR status='timed_out' AND EXISTS ("
            "SELECT 1 FROM auditor_launches r WHERE r.audit_id=l.audit_id AND r.role=l.role AND r.kind='launch' AND "
            "r.rowid>l.rowid AND COALESCE(r.acknowledged_at,CASE WHEN r.role<>'postbuild' THEN r.created_at "
            "WHEN r.status<>'finished' THEN r.finished_at END)>?)) AND "
            "kind='launch' AND session_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM auditor_launches n WHERE "
            "n.audit_id=l.audit_id AND n.rowid>l.rowid AND n.kind='launch' AND (n.session_id=l.session_id OR "
            "(l.status='superseded' AND n.role=l.role AND n.status='pending' AND COALESCE(n.waits_build,0)=0)))",
            (now - STOP_CHAT_SECONDS, now - STOP_CHAT_SECONDS))
        return [row["session_id"] for row in rows.fetchall()]

    def resume_chat(self, launch):
        """{resume_session_id, resume_model} of the chat a repeat pre-build audit goes on in: its audit's previous
        auditor, when it has the same agent and neither crashed nor ran out of time. Else {}."""
        if launch["role"] != "prebuild" or launch["kind"] != "launch":
            return {}
        row = self.db.execute(
            "SELECT * FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND kind='launch' AND session_id IS NOT NULL "
            "AND id<>? ORDER BY created_at DESC,rowid DESC LIMIT 1", (launch["audit_id"], launch["id"])).fetchone()
        if row is None or row["status"] not in ("finished", "superseded") or row["agent_id"] != launch["agent_id"]:
            return {}
        # reopen_unanswered relabels a run that gave no verdict as superseded; its no-verdict record still tells.
        if self.db.execute("SELECT 1 FROM verdicts WHERE audit_id=? AND stage='pre' AND timed_out=1 AND created_at>=? LIMIT 1",
                           (launch["audit_id"], row["created_at"])).fetchone() is not None:
            return {}
        return {"resume_session_id": row["session_id"], "resume_model": row["model"]}

    def pending_launches(self, now=None):
        """Auditor launches the app still has to deliver and may start now: disputes, then pre-build audits, then the
        rest; inside a role by deadline, so a retry keeps its place ahead of newer finishes. A retry waits until
        its not_before."""
        rows = self.db.execute(
            "SELECT * FROM auditor_launches WHERE status='pending' AND COALESCE(waits_build,0)=0 AND (not_before IS NULL OR not_before<=?) ORDER BY "
            "CASE role WHEN 'dispute' THEN 0 WHEN 'prebuild' THEN 1 ELSE 2 END,deadline_at IS NULL,deadline_at,created_at,id",
            (_now() if now is None else now,))
        return [{**view, **self.resume_chat(view)} for view in map(self._launch_view, rows.fetchall())]

    def running_launches(self, ask=False, now=None):
        """Started auditor chats that still owe a verdict, oldest first, for the app to check their runs. With ask, a
        pre-build auditor close to its limit carries ask_working: the app answers with launch_working."""
        now = _now() if now is None else now
        rows = self.db.execute("SELECT id,session_id,role,deadline_at,extra_until FROM auditor_launches "
                               "WHERE status='launched' AND kind='launch' ORDER BY created_at,id")
        return [{"id": row["id"], "session_id": row["session_id"], **({"ask_working": True} if (
            ask and row["role"] == "prebuild" and row["extra_until"] is None and row["deadline_at"] is not None
            and row["deadline_at"] - EXTRA_ASK_SECONDS <= now) else {})} for row in rows]

    def report_working(self, launch_id, working, extra_seconds, now=None):
        """The app's word whether a started auditor's chat still works, and the extra time it would get at its limit."""
        if self._row("auditor_launches", "id", launch_id) is None:
            raise AuditError("unknown auditor launch")
        if not isinstance(working, bool):
            raise AuditError("working is true or false")
        with self.db:
            self.db.execute("UPDATE auditor_launches SET working_at=?,extra_seconds=? WHERE id=? AND role='prebuild' "
                            "AND status='launched' AND extra_until IS NULL",
                            ((_now() if now is None else now) if working else None, extra_seconds, launch_id))
        return self.launch_view(launch_id)

    def _extend(self, row, now):
        """Give a started auditor at its limit its extra time, once, when the app last said it still works. A broker that
        was down at the limit decides the same afterwards, unless the extra time is over too."""
        if (row["role"] != "prebuild" or row["status"] != "launched" or row["extra_until"] is not None
                or not row["extra_seconds"] or row["working_at"] is None
                or row["working_at"] < row["deadline_at"] - EXTRA_ASK_SECONDS
                or row["deadline_at"] + row["extra_seconds"] <= now):
            return False
        until = row["deadline_at"] + row["extra_seconds"]
        with self.db:
            self.db.execute("UPDATE auditor_launches SET deadline_at=?,extra_until=? WHERE id=?", (until, until, row["id"]))
        return True

    def extra_time(self, audit_id):
        """(until, seconds) of this audit's auditor that works in its extra time, or None."""
        row = self.db.execute("SELECT extra_until,extra_seconds FROM auditor_launches WHERE audit_id=? AND role='prebuild' "
                              "AND status='launched' AND extra_until IS NOT NULL LIMIT 1", (audit_id,)).fetchone()
        return (row["extra_until"], row["extra_seconds"]) if row is not None else None

    def _extra_text(self, audit_id):
        """What a waiting session reads about the extra time, after the gate's reason; empty without it."""
        extra = self.extra_time(audit_id)
        return "" if extra is None else ". The auditor was still working at its limit, so it got %d extra minutes, until %s" % (
            round(extra[1] / 60), time.strftime("%H:%M", time.localtime(extra[0])))

    def waits_until(self, audit_id):
        """When the auditor this audit waits for reaches its limit, when that may be later than its first one's: it is in
        its extra time, or follows one that gave no verdict. Else None."""
        row = self.db.execute("SELECT * FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND kind='launch' AND "
                              "status IN ('pending','launched') AND deadline_at IS NOT NULL ORDER BY created_at DESC,rowid "
                              "DESC LIMIT 1", (audit_id,)).fetchone()
        if row is None or (row["extra_until"] is None and not self._lost_runs(row)):
            return None
        return row["deadline_at"]

    def _lost_runs(self, row):
        """How many runs in a row ended without a verdict, up to and with this launch when it has ended too. A verdict, or
        a launch ended for another reason (a new finish, a repeat somebody asked for), starts the count again."""
        last = self.db.execute("SELECT MAX(created_at) FROM verdicts WHERE audit_id=? AND stage=?",
                               (row["audit_id"], row["stage"])).fetchone()[0]
        lost = 0
        for run in self.db.execute("SELECT id,status FROM auditor_launches WHERE audit_id=? AND role=? AND kind='launch' AND "
                                   "created_at>=? ORDER BY created_at DESC,rowid DESC",
                                   (row["audit_id"], row["role"], last or 0)).fetchall():
            if run["status"] in ("failed", "timed_out"):
                lost += 1
            elif run["id"] != row["id"]:
                break
        return lost

    def _try_again(self, row, now, tries, wait=True):
        """Start the auditor of an ended run again with a time limit of its own; False once the build's tries are used up.
        The caller reads tries_for before it saves the run as ended: an error there then leaves the run open."""
        lost = max(1, self._lost_runs(row))
        if lost >= tries:
            return False
        start = now + (AUDITOR_RETRY_DELAYS[min(lost, len(AUDITOR_RETRY_DELAYS)) - 1] if wait else 0)
        self.enqueue_launch(row["audit_id"], row["role"], row["agent_id"], row["message"], user_id=row["user_id"],
                            deadline_at=start + AUDITOR_TIMEOUT_SECONDS[self._audit(row["audit_id"])["tier"]],
                            not_before=start if wait else None)
        return True

    def fail_launch(self, launch_id, reason, wait=True):
        """An auditor's run ended without a verdict, or its launch could not start: start it again until `tries_for` runs
        in a row gave none, then settle it under the timeout policy with the reason, which asks the user only when
        needs_verdict says so. A launch that could not start (still pending) settles at once. The next run waits AUDITOR_RETRY_DELAYS,
        without wait (report-only audits) it starts at once."""
        row = self._row("auditor_launches", "id", launch_id)
        if row is None:
            raise AuditError("unknown auditor launch")
        if not isinstance(reason, str) or not reason.strip():
            raise AuditError("a failed launch needs a reason")
        if row["status"] not in ("pending", "launched") or row["kind"] != "launch":
            return self._launch_view(row)
        now = _now()
        if self._late(row):
            # A late try that crashed or could not start: the next waits an hour, no short retries.
            self._late_next(row, "failed", now)
            return self._launch_view(self._row("auditor_launches", "id", launch_id))
        tries = self.tries_for(row["audit_id"])
        with self.db:
            self.db.execute("UPDATE auditor_launches SET status='failed',finished_at=? WHERE id=?", (now, launch_id))
        if row["status"] == "launched" and self._try_again(row, now, tries, wait):
            return self.launch_view(launch_id)
        if row["role"] == "dispute":
            self.settle_dispute(launch_id, "failed", "the dispute check could not run (" + _clip(reason, 300) + ")")
            return self.launch_view(launch_id)
        self.record_timeout(row["audit_id"], row["stage"], row["agent_id"], reason=_clip(reason, 300),
                            unstarted=launch_id if row["status"] == "pending" else None)
        return self.launch_view(launch_id)

    def reopen_unanswered(self, audit_id, limit=AUDIT_RERUNS):
        """Take an audit back from the question opened because its auditor gave no verdict, so the stage can run
        again. Returns the role to launch. A question an auditor asked itself stays the user's to answer."""
        refusal = self._rerun_refusal(audit_id, limit)
        if refusal is not None:
            raise AuditError(refusal)
        state, role = "building", "prebuild"  # only the pre-build stage asks when its auditor gave no verdict
        now = _now()
        with self.db:
            self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND status='open'",
                            (_canonical({"choice": None, "text": "closed: the auditor runs again", "user_id": None,
                                         "automatic": True}), now, audit_id))
            self.db.execute("UPDATE audits SET state=?,updated_at=? WHERE id=?", (state, now, audit_id))
            # The runs before this one no longer count, so the new one has all its tries.
            self.db.execute("UPDATE auditor_launches SET status='superseded' WHERE audit_id=? AND role=? AND status IN "
                            "('failed','timed_out')", (audit_id, role))
        return role

    def _rerun_refusal(self, audit_id, limit, automatic=False):
        """Why this audit cannot run again after its auditor gave no verdict, or None when it can. An auditor that never
        started uses up no repeat somebody asks for; the broker's own repeats count it, so they end while the fault lasts."""
        row = self._audit(audit_id)
        last = (self.verdicts(audit_id) or [None])[-1]
        cards = self.cards(audit_id, "open")
        if row["state"] != "awaiting_user" or last is None or not last["timed_out"] or not cards or any(
                card["batch"] != "stage" or not card["question"].startswith(NO_VERDICT_QUESTIONS) for card in cards):
            return ("only an audit whose auditor failed or was too slow can run again; this one is in state "
                    + row["state"] + (" with a question for the user" if cards else ""))
        count = ("SELECT COUNT(*) FROM verdicts v WHERE v.audit_id=? AND v.stage=? AND v.timed_out=1" + (
            "" if automatic else " AND NOT EXISTS (SELECT 1 FROM auditor_launches l WHERE l.id=v.launch_id AND "
                                 "l.acknowledged_at IS NULL)"))
        if self.db.execute(count, (audit_id, last["stage"])).fetchone()[0] > limit:
            return ("this stage's auditor gave no verdict more than " + str(limit) + " times, so it cannot "
                    "run again; its open question is the user's to answer")
        return None

    def unanswered_audits(self, limit=AUDIT_RERUNS):
        """Audits that wait for the user only because their auditor gave no verdict and may run again."""
        rows = self.db.execute("SELECT id FROM audits WHERE state='awaiting_user' ORDER BY updated_at,id")
        return [row["id"] for row in rows.fetchall() if self.needs_verdict(row["id"])
                and self._rerun_refusal(row["id"], limit, automatic=True) is None]

    def operator_notice_posted(self, key):
        """Whether this board notice was already posted."""
        return self.db.execute("SELECT 1 FROM operator_notices WHERE key=?", (key,)).fetchone() is not None

    def record_operator_notice(self, key):
        """Remember that this board notice was posted."""
        with self.db:
            self.db.execute("INSERT OR IGNORE INTO operator_notices(key,posted_at) VALUES(?,?)", (key, _now()))

    def verdicts(self, audit_id):
        """Every verdict of one audit with its findings, oldest first."""
        rows = self.db.execute("SELECT * FROM verdicts WHERE audit_id=? ORDER BY created_at,rowid", (audit_id,))
        return [{"id": row["id"], "stage": row["stage"], "verdict": row["verdict"], "timed_out": bool(row["timed_out"]),
                 "findings": json.loads(row["findings"]), "created_at": row["created_at"], "auditor": row["auditor"]} for row in rows]

    def launch_for_session(self, session_id):
        """The newest launched auditor session with this id, or None."""
        if not isinstance(session_id, str) or not session_id:
            return None
        row = self.db.execute(
            "SELECT * FROM auditor_launches WHERE session_id=? AND kind='launch' "
            "ORDER BY acknowledged_at DESC,id DESC LIMIT 1", (session_id,),
        ).fetchone()
        return self._launch_view(row) if row is not None else None

    def acknowledge_launch(self, launch_id, session_id, model, family=None, agent_id=None):
        """Record the delivered auditor session and bind the auditor role to its agent and model."""
        row = self._row("auditor_launches", "id", launch_id)
        if row is None:
            raise AuditError("unknown auditor launch")
        if row["status"] != "pending":
            return self._launch_view(row)
        if not isinstance(model, str) or not model.strip():
            raise AuditError("acknowledging a launch needs the auditor agent model")
        if family is not None and (not isinstance(family, str) or not family.strip()):
            raise AuditError("auditor family must be text when given")
        if row["kind"] == "launch" and (not isinstance(session_id, str) or not session_id.strip()):
            raise AuditError("acknowledging a launch needs the app session id")
        chosen = agent_id if isinstance(agent_id, str) and agent_id.strip() else row["agent_id"]
        self.register_auditor(
            row["audit_id"], row["role"], chosen, AUDITOR_ABILITIES[row["role"]],
            model, family,
        )
        now = _now()
        status = "launched" if row["kind"] == "launch" else "done"
        audit = self._audit(row["audit_id"])
        with self.db:
            self.db.execute(
                "UPDATE auditor_launches SET status=?,session_id=?,model=?,family=?,"
                "acknowledged_at=?,finished_at=? WHERE id=?",
                (status, session_id, model.strip(), family.strip() if family else None,
                 now, now if status == "done" else None, launch_id),
            )
            if row["role"] == "postbuild" and audit["late_audit"] == "waiting":
                # A started late try has the auditors' ordinary time.
                self.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?",
                                (now + AUDITOR_TIMEOUT_SECONDS[audit["tier"]], launch_id))
                self.db.execute("UPDATE audits SET late_audit='running',updated_at=? WHERE id=?", (now, row["audit_id"]))
        return self.launch_view(launch_id)

    def newest_launch(self, launch):
        """Whether no later auditor of the same role was opened for this audit."""
        # A late audit's next try only waits: a slow auditor's verdict still counts meanwhile.
        waiting = " AND status<>'pending'" if launch["role"] == "postbuild" else ""
        return self.db.execute(
            "SELECT id FROM auditor_launches WHERE audit_id=? AND role=? AND kind='launch'" + waiting + " ORDER BY "
            "created_at DESC,rowid DESC LIMIT 1", (launch["audit_id"], launch["role"])).fetchone()["id"] == launch["id"]

    def finish_launches(self, audit_id, role, status="finished"):
        """Close the open launch of an auditor role once its verdict arrived or the stage is over."""
        with self.db:
            self.db.execute(
                "UPDATE auditor_launches SET status=?,finished_at=? WHERE audit_id=? AND role=? "
                "AND status IN ('pending','launched')",
                (status, _now(), audit_id, role),
            )

    def _open_ask_cards(self, audit_id, stage, checked):
        """Open one card per criterion the auditor could not judge or needs the user to decide."""
        checked = [item for item in checked if item["criterion"] != OTHER_FAULT]
        asked = ([item for item in checked if item.get("question")]
                 or [item for item in checked if item["verdict"] == "unclear" or item.get("user_input_needed")]
                 or checked[:1])
        opened = []
        for item in asked:
            if item.get("question"):
                # The auditor's own short question and choices; free text always stays possible.
                question = item["question"]
                choices = [c for c in item["choices"] if c != OTHER_CHOICE][:3] + [OTHER_CHOICE]
            else:
                question = _clip(item.get("evidence") or item.get("required_change")
                                 or "The auditor needs your answer on this request.", 200)
                choices = ["Proceed on best guess", "Revise", "Stop this change"]
            self.open_card(audit_id, item["criterion"], stage, question, choices, batch="ask")
            opened.append(item["criterion"])
        return opened

    def _recover_asks(self):
        """Give an audit left awaiting the user without an open card the cards its latest ask verdict needed."""
        recovered = []
        rows = self.db.execute(
            "SELECT id FROM audits WHERE state='awaiting_user' AND NOT EXISTS "
            "(SELECT 1 FROM cards WHERE cards.audit_id=audits.id AND cards.status='open') AND NOT EXISTS "
            "(SELECT 1 FROM auditor_launches l WHERE l.audit_id=audits.id AND l.kind='launch' "
            "AND l.status IN ('pending','launched'))"
        ).fetchall()
        for row in rows:
            latest = self.db.execute(
                "SELECT stage,findings FROM verdicts WHERE audit_id=? AND verdict='ask' "
                "AND stage='pre' ORDER BY created_at DESC LIMIT 1",
                (row["id"],),
            ).fetchone()
            if latest is None:
                continue
            if self.unaudited(row["id"]):
                # Still nobody checked it (the user typed a text instead of choosing): the same question again, so a
                # repeat audit can close it and silence cannot answer it.
                asked = [card for card in self.cards(row["id"]) if card["batch"] == "stage"
                         and card["question"].startswith(NO_VERDICT_QUESTIONS)]
                criterion = json.loads(latest["findings"])[0]["criterion"]
                self._ask_without_verdict(row["id"], criterion, asked[-1]["question"] if asked else None)
                recovered.append({"audit_id": row["id"], "criterion": criterion})
                continue
            for criterion in self._open_ask_cards(row["id"], "pre", json.loads(latest["findings"])):
                recovered.append({"audit_id": row["id"], "criterion": criterion})
        return recovered

    def sweep_timeouts(self, now=None):
        """Deal with auditor launches past their deadline: a pre-build one that still works gets its extra time; one that
        ran out of time starts again while its build has tries left; else the timeout policy applies."""
        now = _now() if now is None else now
        rows = self.db.execute(
            "SELECT * FROM auditor_launches WHERE kind='launch' "
            "AND status IN ('pending','launched') AND deadline_at IS NOT NULL AND deadline_at<=?",
            (now,),
        ).fetchall()
        expired = []
        for row in rows:
            if self._extend(row, now):
                continue
            if row["role"] == "dispute":
                # A dispute check without an answer in time: the findings stand. Never the timeout policy.
                result = self.settle_dispute(row["id"], "timed_out", "the dispute check gave no answer in time")
                expired.append({"id": row["id"], "audit_id": row["audit_id"], "result": result})
                continue
            if self._late(row):
                if row["status"] == "launched":
                    self._late_next(row, "timed_out", now)
                else:  # still waiting when the day is over
                    with self.db:
                        self.db.execute("UPDATE auditor_launches SET status='expired',finished_at=? WHERE id=?",
                                        (now, row["id"]))
                        self.db.execute("UPDATE audits SET state='complete',late_audit='never',updated_at=? WHERE id=?",
                                        (now, row["audit_id"]))
                expired.append({"id": row["id"], "audit_id": row["audit_id"],
                                "late_audit": self._audit(row["audit_id"])["late_audit"]})
                continue
            if row["status"] == "launched":
                tries = self.tries_for(row["audit_id"])
                with self.db:
                    self.db.execute("UPDATE auditor_launches SET status='timed_out',finished_at=? WHERE id=?", (now, row["id"]))
                if self._try_again(row, now, tries, wait=False):
                    expired.append({"id": row["id"], "audit_id": row["audit_id"], "again": True})
                    continue
            try:
                if row["status"] == "pending" and not self._lost_runs(row):
                    # Handed out and never acknowledged, or the app did not poll: an ordinary no-verdict of its agent.
                    result = self.record_timeout(row["audit_id"], row["stage"], row["agent_id"], reason=NOT_STARTED_REASON,
                                                 unstarted=row["id"])
                else:
                    result = self.record_timeout(row["audit_id"], row["stage"], row["agent_id"])
            except AuditError as error:
                with self.db:
                    self.db.execute(
                        "UPDATE auditor_launches SET status='expired',finished_at=? WHERE id=?",
                        (now, row["id"]),
                    )
                expired.append({"id": row["id"], "audit_id": row["audit_id"], "error": str(error)})
                continue
            with self.db:
                self.db.execute(
                    "UPDATE auditor_launches SET status='timed_out',finished_at=? WHERE id=?",
                    (now, row["id"]),
                )
            expired.append({"id": row["id"], "audit_id": row["audit_id"], "result": result})
        expired.extend(self._sweep_cards(now))
        expired.extend(self._recover_asks())
        return expired

    def _proven_harm(self, audit_id):
        """Whether the newest pre-build verdict proves a harmful finding (an ask may sit beside one)."""
        row = self.db.execute("SELECT findings FROM verdicts WHERE audit_id=? AND stage='pre' ORDER BY created_at DESC,"
                              "rowid DESC LIMIT 1", (audit_id,)).fetchone()
        return row is not None and any(_unmet(f) and not _harmless(f) and f.get("confidence") == "proven"
                                       for f in json.loads(row["findings"]))

    def _sweep_cards(self, now):
        """Expire unanswered cards on the low tier; normal and high keep holding deployment."""
        rows = self.db.execute(
            "SELECT c.*, a.tier FROM cards c JOIN audits a ON a.id=c.audit_id "
            "WHERE c.status='open' ORDER BY c.created_at,c.id"
        ).fetchall()
        expired = []
        for row in rows:
            deadline = row["created_at"] + AUDITOR_TIMEOUT_SECONDS.get(row["tier"], 1800)
            if deadline > now or row["tier"] != "low":
                continue
            # Only the no-verdict question and an auditor's own question answer themselves; a finding never does.
            if not (row["batch"] in ("ask", "amendment") or (
                    row["batch"] == "stage" and row["question"].startswith(NO_VERDICT_QUESTIONS))):
                continue
            if row["batch"] == "ask" and self._proven_harm(row["audit_id"]):
                continue
            if row["batch"] in ("stage", "ask") and self.needs_verdict(row["audit_id"]) and (
                    row["batch"] == "stage" or self.unaudited(row["audit_id"])):
                continue  # silence never releases a fix nobody checked; an auditor's own question keeps its rule
            proceeds = row["batch"] in ("stage", "ask")
            chosen = "Proceed on best guess" if proceeds else None
            note = (
                "low tier proceeded on its best guess without a user answer"
                if proceeds
                else "low tier kept the frozen intent without a user answer"
            )
            outcome = _canonical({"choice": chosen, "text": note, "user_id": None, "automatic": True})
            with self.db:
                self.db.execute(
                    "UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                    (outcome, now, row["id"]),
                )
                if row["batch"] == "amendment":
                    self.db.execute(
                        "UPDATE amendments SET status='rejected',approver='broker',reason=?,"
                        "decided_at=? WHERE card_id=? AND status='awaiting_user'",
                        ("low tier proceeded on its best guess without an answer; "
                         "the frozen intent is kept", now, row["id"]),
                    )
            if proceeds:
                self._apply_stage_card_answer(row, chosen)
                with self.db:
                    self.db.execute(
                        "INSERT INTO audit_gaps(id,audit_id,card_id,criterion,stage,note,created_at) "
                        "VALUES(?,?,?,?,?,?,?)",
                        ("gap-" + uuid.uuid4().hex[:12], row["audit_id"], row["id"],
                         row["criterion"], row["stage"], note, now),
                    )
            expired.append({
                "id": row["id"], "audit_id": row["audit_id"], "card_id": row["id"],
                "result": {"criterion": row["criterion"], "stage": row["stage"], "note": note},
            })
        return expired

    def record_verdict(self, audit_id, stage, auditor, verdict, findings, *, timed_out=False, correction=False,
                       launch_id=None):
        """Apply a pre-build verdict, or a late audit's post-build one, mapped to frozen criteria. With correction, the
        auditor that passed the pre-build stage may take its pass back until the release is live."""
        if stage not in ("pre", "post"):
            raise AuditError("stage must be pre, or post for a late audit")
        if verdict not in VERDICTS:
            raise AuditError("verdict must be pass, revise, ask or stop")
        if not isinstance(auditor, str) or not auditor.strip():
            raise AuditError("a verdict needs an auditor")
        row = self._audit(audit_id)
        late = stage == "post" and row["late_audit"] in ("waiting", "running", "handed")
        if stage == "post" and not late:
            raise AuditError("post-build verdict is only for a late audit")
        if late and verdict in ("ask", "stop"):
            raise AuditError(LATE_REFUSAL)
        criteria = self._version(audit_id)
        checked = _validate_findings(findings, criteria)
        round_counts = json.loads(row["rounds"])
        withdraws = correction and row["state"] == "prebuild_passed" and verdict != "pass"
        if stage == "pre" and not withdraws and row["state"] not in (
                "intent_frozen", "building", "revising", "awaiting_user", "prebuild_hold"):
            raise AuditError("pre-build verdict is not valid in state " + row["state"])
        if timed_out:
            verdict = "ask" if self.needs_verdict(audit_id) else "pass"
        else:
            verdict = _effective(stage, verdict, checked)  # no proven harm: the findings are follow-ups
        opened_cards = []
        state = row["state"]
        if late:
            if state != "postbuilding":
                raise AuditError("post-build verdict is not valid in state " + state)
            state = "complete"  # nothing waits for a late audit: no card, send-back or fix round
        elif verdict == "pass":
            state = "prebuild_passed"
        elif verdict == "stop":
            state = "stopped"
        elif verdict == "ask":
            state = "awaiting_user"
        else:
            for item in checked:
                if item["verdict"] == "not met" and item["required_change"] and item["criterion"] != OTHER_FAULT:
                    cid = item["criterion"]
                    round_counts[cid] = round_counts.get(cid, 0) + 1
                    if round_counts[cid] > MAX_FIX_ROUNDS and stage != "pre":
                        opened_cards.append(cid)  # the pre-build stage asks at the third send-back instead
            state = "revising"
        now = _now()
        with self.db:
            # A new verdict re-judged the open question: its ask cards close, and an ask opens fresh ones.
            self.db.execute(
                "UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? "
                "AND status='open' AND batch='ask'",
                (_canonical({"choice": None, "text": "closed: the auditor judged again with the user's later "
                             "messages", "user_id": None, "automatic": True}), now, audit_id),
            )
            if not timed_out:
                # A real answer makes "nobody has checked this" untrue.
                for card in self.db.execute("SELECT id,question FROM cards WHERE audit_id=? AND status='open' AND "
                                            "batch='stage'", (audit_id,)).fetchall():
                    if card["question"].startswith(NO_VERDICT_QUESTIONS):
                        self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                                        (_canonical({"choice": None, "text": "closed: the auditor answered",
                                                     "user_id": None, "automatic": True}), now, card["id"]))
            if stage == "pre" and verdict == "revise":
                self.db.execute("UPDATE audits SET revise_inputs=? WHERE id=?",
                                (self._revise_key(audit_id, row["audited_inputs"]), audit_id))
            verdict_id = "ver-" + uuid.uuid4().hex[:12]
            self.db.execute(
                "INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at,launch_id) "
                "VALUES(?,?,?,?,?,?,?,?,?)",
                (verdict_id, audit_id, stage, auditor.strip(), verdict,
                 _canonical(checked), int(bool(timed_out)), now, launch_id),
            )
            numbered, finding_cards = [], []
            if late:
                # Each proven fault gets the audit's next number and becomes one tracker entry (pending_feedback).
                number = self.db.execute("SELECT COALESCE(MAX(number),0) FROM audit_findings WHERE audit_id=?",
                                         (audit_id,)).fetchone()[0]
                faults = 0
                for position, item in enumerate(checked):
                    if _unmet(item) and not _harmless(item) and item.get("confidence") == "proven":
                        number, faults = number + 1, faults + 1
                        self.db.execute("INSERT INTO audit_findings(audit_id,number,verdict_id,position,status) "
                                        "VALUES(?,?,?,?,'open')", (audit_id, number, verdict_id, position))
                self.db.execute("UPDATE audits SET late_audit=? WHERE id=?", ("faults" if faults else "passed", audit_id))
                self._keep_docs_remarks(audit_id, "post")  # the release is live already
                self._keep_issue_updates(audit_id, "post")
            elif stage == "pre" and verdict == "revise" and not timed_out:
                # Each harmful wanted change gets the audit's next number; numbers are never reused.
                number = self.db.execute("SELECT COALESCE(MAX(number),0) FROM audit_findings WHERE audit_id=?",
                                         (audit_id,)).fetchone()[0]
                for position, item in enumerate(checked):
                    if _unmet(item) and not _harmless(item):
                        number += 1
                        numbered.append((number, item))
                        self.db.execute("INSERT INTO audit_findings(audit_id,number,verdict_id,position,status) "
                                        "VALUES(?,?,?,?,'open')", (audit_id, number, verdict_id, position))
                count = self._send_backs(audit_id) if numbered else 0
                if count >= SEND_BACKS_BEFORE_USER:
                    # The third send-back asks the user, whatever the finding.
                    first = numbered[0][1]["criterion"]
                    criterion = first if first != OTHER_FAULT else criteria[0]["id"]
                    self._insert_card(row, criterion, "pre", _send_back_question(
                        count, [(n, item.get("evidence") or "") for n, item in numbered]),
                        FINDING_CHOICES, "finding", now, [n for n, _ in numbered])
                    state = "awaiting_user"
                    finding_cards.append(criterion)
            self.db.execute(
                "UPDATE audits SET state=?,rounds=?,updated_at=?,prebuild_verdict=CASE WHEN ?='pre' "
                "THEN ? ELSE prebuild_verdict END,postbuild_verdict=CASE WHEN ?='post' THEN ? ELSE "
                "postbuild_verdict END WHERE id=?",
                (state, _canonical(round_counts), now, stage, verdict, stage, verdict, audit_id),
            )
        card_stage = stage
        for cid in opened_cards:
            self.open_card(audit_id, cid, card_stage,
                           "The builder tried to fix this " + str(MAX_FIX_ROUNDS) + " times and the auditor "
                           "still finds it unmet. Continue anyway, or stop this change?",
                           ["Proceed on best guess", "Stop this change"])
        ask_cards = self._open_ask_cards(audit_id, card_stage, checked) if verdict == "ask" and not timed_out else []
        return {"audit": self.snapshot(audit_id), "cards_for_user": opened_cards + finding_cards + ask_cards,
                "findings": checked}

    # Pass over an audit stage with no auditor assigned: no verdict row, so nothing is delivered or shown.
    def skip_stage(self, audit_id, stage):
        """Skip the pre-build stage with no auditor: advance the state without storing a verdict."""
        row = self._audit(audit_id)
        allowed = {"pre": ("intent_frozen", "building", "revising")}
        if stage not in allowed:
            raise AuditError("stage must be pre")
        asking = stage == "pre" and row["state"] == "awaiting_user" and self._latest_stage(audit_id) in PRE_STAGES
        if row["state"] not in allowed[stage] and not asking:
            raise AuditError(stage + " stage cannot be skipped in state " + row["state"])
        state = "prebuild_passed"
        now = _now()
        with self.db:
            self.db.execute(
                "UPDATE audits SET state=?,updated_at=?,prebuild_verdict=CASE WHEN ?='pre' THEN 'skipped' "
                "ELSE prebuild_verdict END,postbuild_verdict=CASE WHEN ?='post' THEN 'skipped' ELSE "
                "postbuild_verdict END WHERE id=?",
                (state, now, stage, stage, audit_id),
            )
            self.db.execute(
                "UPDATE auditor_launches SET status='finished' WHERE audit_id=? AND role=? "
                "AND status IN ('pending','launched')",
                (audit_id, "prebuild"),
            )
            if stage == "pre":
                self.db.execute("UPDATE auditor_launches SET status='superseded',finished_at=? WHERE audit_id=? AND "
                                "role='dispute' AND status IN ('pending','launched')", (now, audit_id))
            if asking:
                self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND "
                                "status='open'", (_automatic(TEXT_OFF), now, audit_id))
        return self.snapshot(audit_id)

    def record_timeout(self, audit_id, stage, auditor, reason="", unstarted=None):
        """Apply the auditor timeout policy: the release goes on marked not audited; the high tier (access, payment,
        deletion, tool permission, broker authority) and a release this audit sent back before hold for the user.
        reason says why an auditor whose run failed gives no verdict; empty means it was only too slow.
        unstarted is the launch of an auditor that never started, which uses up no repeat (_rerun_refusal).
        A send-back stands when a second look at the same draft crashes or is too slow: nothing is recorded."""
        row = self._audit(audit_id)
        if stage == "pre" and row["state"] == "revising" and self.sent_back(audit_id):
            return {"audit": self.snapshot(audit_id), "cards_for_user": [], "findings": []}
        criteria = self._version(audit_id)
        holds = self.needs_verdict(audit_id)
        findings = [{
            "criterion": criteria[0]["id"], "verdict": "unclear",
            "evidence": ("the auditor could not run (" + reason + "); " if reason else "auditor timed out; ") + (
                "the release goes on without this check" if not holds else "a high-tier change waits for the user"
                if row["tier"] == "high" else "a release that was sent back before waits for the user"
            ),
            "required_change": "", "user_input_needed": holds,
        }]
        result = self.record_verdict(
            audit_id, stage, auditor, "ask" if holds else "pass", findings, timed_out=True, launch_id=unstarted
        )
        if holds:
            # Held for the user: give them a card to answer.
            self._ask_without_verdict(audit_id, criteria[0]["id"], reason=reason)
            result["audit"] = self.snapshot(audit_id)
        return result

    def _ask_without_verdict(self, audit_id, criterion, question=None, reason=""):
        """Ask the user about a release that waits because its auditor gave no verdict."""
        self.open_card(audit_id, criterion, "pre", question or (
            ("The auditor could not run (" + _clip(reason, 60) + ")" if reason else "The auditor did not reply in time")
            + ", so nobody has checked this change against your request. Continue without that check, or stop this change?"),
            ["Proceed on best guess", "Stop this change"])

    def open_card(self, audit_id, criterion, stage, question, choices, *, batch="stage"):
        """Queue a question visibly from the auditor, tied to one frozen criterion."""
        row = self._audit(audit_id)
        criteria = self._version(audit_id)
        if criterion not in {item["id"] for item in criteria}:
            raise AuditError("card criterion must be in the frozen intent record")
        if stage not in ("pre", "post"):
            raise AuditError("card stage must be pre or post")
        if not isinstance(question, str) or not question.strip() or len(question) > 200:
            raise AuditError("card question must be 1-200 characters")
        checked = _validate_choices(choices)
        with self.db:
            card_id = self._insert_card(row, criterion, stage, question, checked, batch, _now())
        return self.card(card_id)

    def answer_card(self, card_id, answer, user_id=None):
        """Record the user's choice and optional free text; unanswered cards stay open."""
        row = self._row("cards", "id", card_id)
        if row is None:
            raise AuditError("unknown audit card")
        if row["status"] != "open":
            raise AuditError("this audit card is already answered")
        choices = json.loads(row["choices"])
        if not isinstance(answer, dict):
            raise AuditError("card answer must contain choice and optional text")
        choice = answer.get("choice")
        text = answer.get("text", "")
        if choice is not None and choice not in choices:
            raise AuditError("card answer must be one of the displayed choices")
        if not isinstance(text, str) or len(text) > 2000:
            raise AuditError("card text must be at most 2000 characters")
        if not choice and not text.strip():
            raise AuditError("choose an option or write an answer")
        if row["batch"] == "finding":
            if choice is None:
                raise AuditError(TEXT_CHOICE)
            return self._answer_finding_card(row, choice, text.strip(), user_id)
        outcome = _canonical({"choice": choice, "text": text.strip(), "user_id": user_id})
        now = _now()
        with self.db:
            self.db.execute(
                "UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                (outcome, now, card_id),
            )
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, row["audit_id"]))
            pending = self.db.execute(
                "SELECT * FROM amendments WHERE card_id=? AND status='awaiting_user'", (card_id,)
            ).fetchone()
        if pending is not None:
            approver = user_id if isinstance(user_id, str) and user_id.strip() else "user"
            if choice == "Approve change" and pending["criteria"]:
                reason = "user approved the change request on audit card " + card_id
                if text.strip():
                    reason += ": " + text.strip()
                reason = reason[:500]
                self._new_intent_version(
                    row["audit_id"], json.loads(pending["criteria"]), approver, reason
                )
                status = "approved"
            else:
                reason = "user declined the change request on audit card " + card_id
                if text.strip():
                    reason += ": " + text.strip()
                reason = reason[:500]
                status = "rejected"
            with self.db:
                self.db.execute(
                    "UPDATE amendments SET status=?,approver=?,reason=?,decided_at=? WHERE id=?",
                    (status, approver, reason, _now(), pending["id"]),
                )
        if row["batch"] == "stage" or (row["batch"] == "ask"
                                        and choice in ("Proceed on best guess", "Stop this change")):
            self._apply_stage_card_answer(row, choice)
        elif row["batch"] == "ask":
            # Any other answer goes back to the auditor as a later user message, and it judges again.
            reply = (choice + ". " if choice and choice != OTHER_CHOICE else "") + text.strip()
            later = self.intent_record(row["audit_id"])["later_messages"]
            self._store_later(row["audit_id"], later + [{
                "role": "user", "at": now, "card": card_id,
                "text": _clip("Answer to the auditor's question \"" + row["question"] + "\": " + reply, 1500),
            }])
            view = self.card(card_id)
            view["rejudge"] = self._ask_role(row["audit_id"])
            return view
        return self.card(card_id)

    def _answer_finding_card(self, row, choice, text, user_id):
        """Apply the user's answer to a send-back question: its findings are allowed or must be fixed first, or the
        change stops and every other question of the audit closes."""
        audit_id, now = row["audit_id"], _now()
        numbers = json.loads(row["findings"]) if row["findings"] else []
        marks = ",".join("?" * len(numbers))
        with self.db:
            self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                            (_canonical({"choice": choice, "text": text, "user_id": user_id}), now, row["id"]))
            if choice == "Stop this change":
                self.db.execute("UPDATE audits SET state='stopped',updated_at=? WHERE id=?", (now, audit_id))
                self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND "
                                "status='open'", (_automatic(TEXT_STOPPED), now, audit_id))
            else:
                status = "allowed" if choice == "Proceed anyway" else "fix first"
                if numbers:
                    self.db.execute("UPDATE audit_findings SET status=?,decided_at=? WHERE audit_id=? AND number IN ("
                                    + marks + ")", (status, now, audit_id, *numbers))
                self._settle_send_back(audit_id, now)
        about = ", ".join(str(n) for n in numbers)
        if choice == "Proceed anyway":
            self.record_accuracy(audit_id, "user_override", _clip(("The user let finding " + about + " go live. "
                                                                   + text).strip(), 2000), criterion=row["criterion"])
        if text:
            later = self.intent_record(audit_id)["later_messages"]
            self._store_later(audit_id, later + [{"role": "user", "at": now, "card": row["id"], "text": _clip(
                "The user answered \"" + choice + "\" about finding " + about + ": " + text, 1500)}])
        return self.card(row["id"])

    def _apply_stage_card_answer(self, row, choice):
        """Apply a round-limit card answer: proceed to deploy or stop the change."""
        audit_id = row["audit_id"]
        now = _now()
        if choice == "Stop this change":
            with self.db:
                self.db.execute(
                    "UPDATE audits SET state='stopped',updated_at=? WHERE id=?", (now, audit_id)
                )
                # deploy_gate looks at open cards first: one left open would hold the stopped release forever.
                self.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE audit_id=? AND "
                                "status='open' AND id<>?", (_automatic(TEXT_STOPPED), now, audit_id, row["id"]))
            return
        if choice != "Proceed on best guess":
            return
        others = self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND id<>? LIMIT 1",
            (audit_id, row["id"]),
        ).fetchone()
        if others is not None:
            return
        state = "prebuild_passed"  # every stage card left is a pre-build one (_close_retired closed the rest)
        with self.db:
            self.db.execute(
                "UPDATE audits SET state=?,updated_at=? WHERE id=?", (state, now, audit_id)
            )

    def card(self, card_id):
        row = self._row("cards", "id", card_id)
        if row is None:
            raise AuditError("unknown audit card")
        return _card_view(row)

    def cards(self, audit_id, status=None):
        query = "SELECT * FROM cards WHERE audit_id=?"
        args = [audit_id]
        if status:
            query += " AND status=?"
            args.append(status)
        query += " ORDER BY created_at,id"
        return [_card_view(row) for row in self.db.execute(query, args)]

    def open_cards(self):
        """Every open audit card across audits, oldest first, for delivery to builder chats."""
        rows = self.db.execute("SELECT * FROM cards WHERE status='open' ORDER BY created_at,id")
        return [_card_view(row) for row in rows]

    def close_forgotten(self, audit_ids):
        """Close the audits among these that still have an open question; their tasks ended and are forgotten.
        Returns the ids closed."""
        closed = {card["audit_id"] for card in self.open_cards()} & set(audit_ids)
        for audit_id in sorted(closed):
            self.supersede(audit_id, TEXT_FORGOTTEN)
        return closed

    def deploy_gate(self, audit_id, *, local=False, install=False, draft=False, limit=None):
        """Broker decision before deployment: allow, hold, revise in place or cancel the job."""
        self._audit(audit_id)
        if self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' LIMIT 1", (audit_id,)
        ).fetchone() is not None:
            return {
                "decision": "hold", "deploy": False, "cancel_job": False,
                "reason": "build audit is waiting for the user's answer on an audit card; deployment held",
            }
        state = self._audit(audit_id)["state"]
        if state in ("building", "revising") and self.waiting_for_build(audit_id) is not None:
            return {"decision": "hold", "deploy": False, "cancel_job": False, "reason": WAITS_BUILD}
        if state == "prebuild_passed" and self._audit(audit_id)["prebuild_verdict"] == "skipped":
            return {"decision": "allow", "deploy": True, "cancel_job": False, "skipped": True,
                    "reason": "not audited: the pre-build audit was skipped"}
        if state == "prebuild_passed":
            return {
                "decision": "allow", "deploy": True, "cancel_job": False,
                "reason": self.pass_note(audit_id) or "pre-build audit passed",
            }
        if state == "stopped":
            return {
                "decision": "cancel", "deploy": False, "cancel_job": True,
                "reason": "pre-build audit stopped the change before deployment",
            }
        if state == "revising" and self.db.execute(
            "SELECT 1 FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND kind='launch' "
            "AND status IN ('pending','launched') LIMIT 1", (audit_id,)
        ).fetchone() is not None:
            # A re-audit is owed or running (changed inputs or a fix round): wait for its verdict
            # instead of failing the job as if the auditor had already asked for changes.
            return {
                "decision": "hold", "deploy": False, "cancel_job": False,
                "reason": "pre-build auditor is reviewing the latest inputs; deployment held" + self._extra_text(audit_id),
            }
        if state == "revising" and self.open_launch(audit_id, "dispute") is not None:
            return {"decision": "hold", "deploy": False, "cancel_job": False, "reason": DISPUTE_HOLD}
        if state == "revising":
            reason = self.builder_text(audit_id, local=local, install=install, draft=draft, limit=limit)
            # The app shows a job's whole reason only when it starts with these words.
            if not reason.startswith(SENT_BACK.strip()):
                reason = SENT_BACK + reason
            return {"decision": "revise", "deploy": False, "cancel_job": False, "reason": reason.strip()}
        if state in ("awaiting_user", "prebuild_hold"):
            return {
                "decision": "hold", "deploy": False, "cancel_job": False,
                "reason": "pre-build audit is waiting for the user; deployment held",
            }
        return {
            "decision": "hold", "deploy": False, "cancel_job": False,
            "reason": "pre-build audit has not passed (state " + state + "); deployment held" + self._extra_text(audit_id),
        }

    def restart_deadline(self, launch_id, seconds):
        """Count a launch's time limit from now, for one that waited its turn to start."""
        with self.db:
            self.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?", (_now() + seconds, launch_id))
        return self.launch_view(launch_id)

    def judges(self, audit_id, inputs):
        """Whether this audit is, or was, about exactly these inputs."""
        return self._audit(audit_id)["audited_inputs"] == inputs

    def report(self, since=0):
        """What the pre-build audits opened since then found: one row per audit, newest first, and the totals."""
        rows = []
        for audit in self.db.execute("SELECT * FROM audits WHERE created_at>=? ORDER BY created_at DESC", (since,)).fetchall():
            runs = self.db.execute("SELECT status,created_at,acknowledged_at FROM auditor_launches WHERE audit_id=? ORDER BY created_at,rowid",
                                   (audit["id"],)).fetchall()
            verdict = ([v for v in self.verdicts(audit["id"]) if v["stage"] == "pre"] or [None])[-1]
            if verdict is None:
                outcome = "judging" if any(r["status"] in ("pending", "launched") for r in runs) else "superseded"
            elif verdict["timed_out"]:
                outcome = "no verdict" if any(r["acknowledged_at"] for r in runs) else "never started"
            else:
                outcome = verdict["verdict"]
            rows.append({
                "task_id": audit["task_id"], "title": audit["title"], "tier": audit["tier"], "outcome": outcome,
                "opened_at": audit["created_at"], "failed_runs": sum(
                    r["status"] in ("failed", "timed_out") and r["acknowledged_at"] is not None for r in runs),
                "seconds": round(verdict["created_at"] - (runs[0]["acknowledged_at"] or runs[0]["created_at"])) if verdict and runs else None,
                "findings": [{key: item.get(key) for key in ("criterion", "verdict", "harm", "confidence", "required_change", "evidence")}
                             for item in (verdict or {}).get("findings", []) if item["verdict"] not in ("met", "out of scope")]})
        totals = {}
        for row in rows:
            totals[row["outcome"]] = totals.get(row["outcome"], 0) + 1
        return {"audits": rows, "totals": totals, "failed_runs": sum(row["failed_runs"] for row in rows)}

    def pass_note(self, audit_id):
        """What the user should know about a passed pre-build audit: nobody judged it, or its follow-ups; else ""."""
        latest = next((v for v in reversed(self.verdicts(audit_id)) if v["stage"] == "pre"), None)
        if latest is not None and latest["verdict"] == "revise" and self._audit(audit_id)["state"] == "prebuild_passed":
            sent = self.send_back(audit_id)
            allowed = [item["number"] for item in sent["findings"] if item["status"] == "allowed"]
            lines = ["released by the user's decision on " + numbers_text(allowed)] if allowed else []
            later = ["- [" + str(item.get("criterion")) + "] " + _wanted(item) for item in sent["follow_ups"]
                     if _unmet(item)] + ["- finding %d [%s] unproven: %s" % (item["number"], item["criterion"],
                                                                         _clip(item["evidence"] or item["text"], 600))
                                         for item in sent["findings"] if item["status"] == "unproven"]
            if later:
                lines += [FOLLOW_UPS] + later[:20]
            about = known_issues_text(latest["findings"])
            return "\n".join(lines + ([about] if about else []))
        if latest is not None and latest["verdict"] == "ask" and latest["timed_out"]:
            return "not audited: the auditor gave no verdict and the user let the release go"
        if latest is None or latest["verdict"] != "pass":
            return ""
        if latest["timed_out"]:
            return "not audited: " + latest["findings"][0]["evidence"]
        about = known_issues_text(latest["findings"])
        # A suspected harm comes first, so it is seen.
        wanted = sorted((item for item in latest["findings"] if _unmet(item)), key=lambda item: item.get("harm") in (None, "none"))
        follow = [] if not wanted else ["pre-build audit passed with follow-ups that do not hold the release:\n" + "\n".join(
            "- [" + item["criterion"] + "] " + _wanted(item) for item in wanted[:20])]
        return "\n".join(follow + ([about] if about else []))

    def pause(self, now=None):
        """The active pause {at, reason, until}: while it lasts, only the audits of needs_verdict hold a release."""
        row = self.db.execute("SELECT at,reason FROM audit_pauses ORDER BY at DESC LIMIT 1").fetchone()
        if row is None or row["at"] + AUDIT_PAUSE_SECONDS <= (_now() if now is None else now):
            return None
        return {"at": row["at"], "reason": row["reason"], "until": row["at"] + AUDIT_PAUSE_SECONDS}

    def check_pause(self, waiting, limit=None, now=None):
        """Start a pause when the last `limit` audits were given up without a verdict, or that many releases are kept waiting
        and no auditor has answered for one auditor's time; the active one or None. Any verdict starts the count again."""
        limit = limit or AUDIT_PAUSE_FAILURES
        now = _now() if now is None else now
        active = self.pause(now)
        if active:
            return active
        # Failures from before or during the last pause were already answered by it.
        last = self.db.execute("SELECT MAX(at) FROM audit_pauses").fetchone()[0]
        answered = self.db.execute("SELECT MAX(created_at) FROM verdicts WHERE timed_out=0 AND stage IN ('pre','dispute')"
                                   ).fetchone()[0] or 0
        since = max(now - AUDIT_PAUSE_SECONDS, (last or 0) + AUDIT_PAUSE_SECONDS, answered)
        if answered > now - AUDITOR_TIMEOUT_SECONDS["normal"]:
            waiting = 0
        failed = self.db.execute("SELECT COUNT(DISTINCT audit_id) FROM verdicts WHERE timed_out=1 AND stage='pre' "
                                 "AND auditor<>? AND created_at>?", (PAUSED_AUDITOR, since)).fetchone()[0]
        if failed < limit and waiting < limit:
            return None
        reason = (str(failed) + " audits in a row ended without a verdict" if failed >= limit
                  else str(waiting) + " releases were kept waiting past their audits' deadlines")
        with self.db:
            self.db.execute("INSERT INTO audit_pauses(at,reason) VALUES(?,?)", (now, reason))
        return self.pause(now)

    def overdue(self, audit_id, now=None):
        """Whether an undecided pre-build audit is past the deadline its first auditor had: that run failed or was never
        picked up or ran out of time, and a later one is still owed. An audit that is only slow, in its extra time, or whose
        next auditor works after a crash, is not."""
        if self.extra_time(audit_id) is not None:
            return False
        last = self.db.execute("SELECT MAX(created_at) FROM verdicts WHERE audit_id=? AND stage='pre'", (audit_id,)).fetchone()[0]
        return self.db.execute(
            "SELECT 1 FROM auditor_launches WHERE audit_id=? AND role='prebuild' AND kind='launch' AND deadline_at<? "
            "AND created_at>? AND (status IN ('pending','launched','timed_out') OR status='failed' AND NOT EXISTS (SELECT 1 "
            "FROM auditor_launches l WHERE l.audit_id=? AND l.role='prebuild' AND l.status='launched')) LIMIT 1",
            (audit_id, _now() if now is None else now, last or 0, audit_id)).fetchone() is not None

    def settle_paused(self, audit_id, reason):
        """Let one release go on unjudged during a pause. Its newest auditor may still send a verdict until it is live."""
        self.finish_launches(audit_id, "prebuild", "failed")
        return self.record_timeout(audit_id, "pre", PAUSED_AUDITOR, reason="audits are paused: " + reason)

    def deployment_allowed(self, audit_id):
        """Deploy only after a pre-build pass; an open ask, revise or card holds it."""
        row = self._audit(audit_id)
        if row["state"] != "prebuild_passed":
            return False
        return self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' LIMIT 1", (audit_id,)
        ).fetchone() is None

    def gaps(self, audit_id):
        """Gaps flagged for the release notes, such as low-tier cards left unanswered."""
        rows = self.db.execute(
            "SELECT * FROM audit_gaps WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [{
            "id": row["id"], "audit_id": row["audit_id"], "card_id": row["card_id"],
            "criterion": row["criterion"], "stage": row["stage"], "note": row["note"],
            "created_at": row["created_at"],
        } for row in rows]

    def before_deploy(self, audit_id):
        """Broker gate: refuse deployment until the persisted pre-build verdict is pass."""
        if not self.deployment_allowed(audit_id):
            state = self._audit(audit_id)["state"]
            raise AuditError("pre-build audit has not passed (state " + state + "); deployment held")

    def tier_log(self, audit_id):
        """Every starting-tier and auditor-raised tier decision with its reasons and files."""
        self._audit(audit_id)
        rows = self.db.execute(
            "SELECT * FROM tier_decisions WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [{
            "id": row["id"], "tier": row["tier"], "reasons": json.loads(row["reasons"]),
            "files": json.loads(row["files"]), "created_at": row["created_at"],
        } for row in rows]

    def record_audit_feedback(self, audit_id, criterion, cause, area, note=""):
        """Count one finding under its root cause and area; pending_feedback decides when that becomes an Issue."""
        self._audit(audit_id)
        criteria = self._version(audit_id)
        if criterion != OTHER_FAULT and criterion not in {item["id"] for item in criteria}:
            raise AuditError("feedback criterion must be in the frozen intent record")
        if cause not in FEEDBACK_CAUSES:
            raise AuditError("feedback cause must be one of: " + ", ".join(FEEDBACK_CAUSES))
        if not isinstance(area, str) or not area.strip() or len(area.strip()) > 120:
            raise AuditError("feedback area must be 1-120 characters")
        if not isinstance(note, str) or len(note) > 2000:
            raise AuditError("feedback note must be at most 2000 characters")
        area = area.strip()
        note = note.strip()
        now = _now()
        found = self.db.execute(
            "SELECT * FROM feedback WHERE cause=? AND area=?", (cause, area)
        ).fetchone()
        if found is None:
            feedback_id = "fb-" + uuid.uuid4().hex[:12]
            title = ("Audit feedback (" + cause + "): " + area)[:200]
            with self.db:
                self.db.execute(
                    "INSERT INTO feedback(id,cause,area,title,occurrences,issue_entry,status,"
                    "created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)",
                    (feedback_id, cause, area, title, 1, None, "open", now, now),
                )
                self._insert_occurrence(feedback_id, audit_id, criterion, note, now)
        else:
            feedback_id = found["id"]
            with self.db:
                self.db.execute(
                    "UPDATE feedback SET occurrences=occurrences+1,updated_at=? WHERE id=?",
                    (now, feedback_id),
                )
                self._insert_occurrence(feedback_id, audit_id, criterion, note, now)
        return {"feedback": self.feedback_item(feedback_id)}

    def _insert_occurrence(self, feedback_id, audit_id, criterion, note, now):
        self.db.execute(
            "INSERT INTO feedback_occurrences(id,feedback_id,audit_id,criterion,note,created_at) "
            "VALUES(?,?,?,?,?,?)",
            ("fbo-" + uuid.uuid4().hex[:12], feedback_id, audit_id, criterion, note, now),
        )

    def link_feedback(self, feedback_id, issue_entry):
        """Attach the filed issue tracker entry to a grouped feedback record."""
        row = self._row("feedback", "id", feedback_id)
        if row is None:
            raise AuditError("unknown audit feedback")
        if not isinstance(issue_entry, int) or isinstance(issue_entry, bool) or issue_entry < 1:
            raise AuditError("issue_entry must be a positive tracker entry number")
        with self.db:
            self.db.execute(
                "UPDATE feedback SET issue_entry=?,updated_at=? WHERE id=?",
                (issue_entry, _now(), feedback_id),
            )
        return self.feedback_item(feedback_id)

    def record_verdict_feedback(self, audit_id, findings):
        """Group every finding that names a root cause (all but `met`) and the change it needs into audit
        feedback. One without a change stays in the verdict only: nobody could act on an Issue from it."""
        recorded = []
        task_id = self._audit(audit_id)["task_id"]
        for item in findings:
            if item.get("cause") and item.get("verdict") != "met" and item.get("required_change"):
                note = ("task " + str(task_id) + ", " + item["criterion"] + ": " + item["required_change"][:900]
                        + "\nEvidence: " + item.get("evidence", ""))
                recorded.append(self.record_audit_feedback(
                    audit_id, item["criterion"], item["cause"], item["area"], note[:2000],
                ))
        return recorded

    def pending_feedback(self):
        """Feedback the app still has to file: one Issue per cause and area found in FEEDBACK_MIN_AUDITS
        different audits, listing those findings, then one Issue occurrence for each further one."""
        rows = self.db.execute(
            "SELECT o.id AS occurrence_id, o.note, o.created_at, f.* FROM feedback_occurrences o "
            "JOIN feedback f ON f.id=o.feedback_id "
            "LEFT JOIN feedback_deliveries d ON d.occurrence_id=o.id "
            "WHERE d.occurrence_id IS NULL AND f.cause NOT IN (" + ",".join("?" * len(UNFILED_CAUSES)) + ") "
            "AND (SELECT COUNT(DISTINCT audit_id) FROM feedback_occurrences WHERE feedback_id=f.id)>=? "
            "ORDER BY o.created_at,o.id", (*UNFILED_CAUSES, FEEDBACK_MIN_AUDITS)
        ).fetchall()
        pending, submitting = [], set()
        for row in rows:
            signature = "audit-feedback:" + row["cause"] + ":" + row["area"]
            if row["issue_entry"]:
                request = {
                    "action": "occurrence", "entry": row["issue_entry"],
                    "note": (row["cause"] + " / " + row["area"]
                             + (": " + row["note"] if row["note"] else ""))[:2000],
                    "error_signature": signature,
                }
            elif row["id"] in submitting:
                continue  # later occurrences wait until the first one has filed the Issue
            else:
                submitting.add(row["id"])
                request = {
                    "action": "submit", "kind": "improvement", "feature": row["area"],
                    "title": row["title"],
                    **self._feedback_text(row["id"], row["cause"], row["area"]),
                    "error_signature": signature,
                }
            pending.append({
                "feedback_id": row["id"], "occurrence_id": row["occurrence_id"],
                "labels": [FEEDBACK_LABEL], "issue_request": request,
            })
        for row in self.db.execute(
                "SELECT f.audit_id,f.number,f.position,v.findings,a.task_id,a.job_id,a.asked_commit FROM audit_findings f "
                "JOIN verdicts v "
                "ON v.id=f.verdict_id JOIN audits a ON a.id=f.audit_id WHERE a.late_audit='faults' AND v.stage='post' AND "
                "f.issue_entry IS NULL ORDER BY v.created_at,f.number").fetchall():
            pending.append({"feedback_id": None, "occurrence_id": row["audit_id"] + "#" + str(row["number"]),
                            "labels": [FEEDBACK_LABEL], "issue_request": _late_issue(row)})
        for row in self.db.execute(
                "SELECT d.*,a.task_id,a.job_id FROM docs_follow_ups d JOIN audits a ON a.id=d.audit_id "
                "WHERE d.issue_entry IS NULL ORDER BY d.created_at,d.page").fetchall():
            if self._docs_ready(row["audit_id"], row["created_at"]):
                pending.append({"feedback_id": None, "occurrence_id": row["audit_id"] + "#" + row["page"],
                                "labels": [FEEDBACK_LABEL], "issue_request": _docs_issue(row)})
        for row in self.db.execute(
                "SELECT u.*,a.task_id,a.job_id FROM issue_updates u JOIN audits a ON a.id=u.audit_id "
                "WHERE u.kind IN ('seen again','new') AND u.issue_entry IS NULL ORDER BY u.created_at,u.position").fetchall():
            pending.append({"feedback_id": None, "occurrence_id": row["audit_id"] + "!" + str(row["position"]),
                            "labels": [FEEDBACK_LABEL], "issue_request": _issue_update(row)})
        return pending

    def _feedback_text(self, feedback_id, cause, area):
        """The text of an audit-feedback Issue: what each audit found, with its task and job, and what is asked for."""
        rows = self.db.execute(
            "SELECT o.note, a.job_id FROM feedback_occurrences o JOIN audits a ON a.id=o.audit_id "
            "WHERE o.feedback_id=? ORDER BY o.created_at DESC,o.id LIMIT 8", (feedback_id,)
        ).fetchall()
        findings = ["- " + ("job " + row["job_id"][:8] + ", " if row["job_id"] else "")
                    + _clip(" ".join(str(row["note"]).split("\nEvidence: ")[0].split()), 400) for row in rows]
        return {
            "proposed_change": "Separate audits keep finding '" + cause + "' in " + area + ". Name one change that prevents "
                               "it: an instruction for the auditors, a doc, or a rule of the audit brief.\n"
                               "Findings, newest first:\n" + "\n".join(findings),
            "benefit": "Releases stop being sent back for '" + cause + "' in " + area + ".",
        }

    def feedback_filed(self, occurrence_id, issue_entry):
        """The app filed one pending occurrence as Issue entry `issue_entry`: link the record
        on its first filing and mark the occurrence delivered. A numbered finding (AUDIT#NUMBER) keeps its entry."""
        if not isinstance(issue_entry, int) or isinstance(issue_entry, bool) or issue_entry < 1:
            raise AuditError("issue_entry must be a positive tracker entry number")
        update = re.match(r"^(aud-[0-9a-f]+)!([0-9]+)$", occurrence_id) if isinstance(occurrence_id, str) else None
        if update:
            with self.db:
                changed = self.db.execute("UPDATE issue_updates SET issue_entry=COALESCE(issue_entry,?) WHERE audit_id=? "
                                          "AND position=?", (issue_entry, *update.groups())).rowcount
            if not changed:
                raise AuditError("unknown audit feedback occurrence")
            return {"id": occurrence_id, "issue_entry": issue_entry}
        page = re.match(r"^(aud-[0-9a-f]+)#(docs/.+)$", occurrence_id) if isinstance(occurrence_id, str) else None
        if page:
            with self.db:
                self.db.execute("UPDATE docs_follow_ups SET issue_entry=COALESCE(issue_entry,?) WHERE audit_id=? AND page=?",
                                (issue_entry, *page.groups()))
            stored = self.db.execute("SELECT issue_entry FROM docs_follow_ups WHERE audit_id=? AND page=?",
                                     page.groups()).fetchone()
            if stored is None:
                raise AuditError("unknown audit feedback occurrence")
            return {"id": occurrence_id, "issue_entry": stored[0]}
        late = re.match(r"^(aud-[0-9a-f]+)#([1-9][0-9]*)$", occurrence_id) if isinstance(occurrence_id, str) else None
        if late:
            key = (late.group(1), int(late.group(2)))
            if self.db.execute("SELECT 1 FROM audit_findings WHERE audit_id=? AND number=?", key).fetchone() is None:
                raise AuditError("unknown audit feedback occurrence")
            with self.db:
                self.db.execute("UPDATE audit_findings SET issue_entry=? WHERE audit_id=? AND number=? AND "
                                "issue_entry IS NULL", (issue_entry,) + key)
            stored = self.db.execute("SELECT issue_entry FROM audit_findings WHERE audit_id=? AND number=?", key).fetchone()
            return {"id": occurrence_id, "issue_entry": stored[0]}
        row = self._row("feedback_occurrences", "id", occurrence_id)
        if row is None:
            raise AuditError("unknown audit feedback occurrence")
        if not self.feedback_item(row["feedback_id"])["issue_entry"]:
            self.link_feedback(row["feedback_id"], issue_entry)
        with self.db:
            self.db.execute(
                "INSERT OR IGNORE INTO feedback_deliveries(occurrence_id,issue_entry,delivered_at) "
                "VALUES(?,?,?)", (occurrence_id, issue_entry, _now()),
            )
        return self.feedback_item(row["feedback_id"])

    def verdict_delivered(self, verdict_id):
        """Mark one verdict, or the user's answer about a finding (a card-... id), delivered to the builder; repeats
        are no-ops."""
        if isinstance(verdict_id, str) and verdict_id.startswith("card-"):
            card = self._row("cards", "id", verdict_id)
            if card is None or card["batch"] != "finding":
                raise AuditError("unknown post-build verdict")
            # verdict_deliveries refers to verdicts, so an answer is remembered as a notice.
            self.record_operator_notice("card-note:" + verdict_id)
            return {"id": verdict_id, "delivered": True}
        if isinstance(verdict_id, str) and verdict_id.startswith("docs-aud-"):  # the note about a release's docs issues
            self._audit(verdict_id.removeprefix("docs-"))
            self.record_operator_notice("docs-note:" + verdict_id.removeprefix("docs-"))
            return {"id": verdict_id, "delivered": True}
        row = self._row("verdicts", "id", verdict_id)
        if row is None or row["stage"] not in ("pre", "dispute"):  # builder_notes only; post and second are retired
            raise AuditError("unknown post-build verdict")
        with self.db:
            self.db.execute(
                "INSERT OR IGNORE INTO verdict_deliveries(verdict_id,delivered_at) VALUES(?,?)",
                (verdict_id, _now()),
            )
        return {"id": verdict_id, "delivered": True}

    def feedback_item(self, feedback_id):
        row = self._row("feedback", "id", feedback_id)
        if row is None:
            raise AuditError("unknown audit feedback")
        return _feedback_view(row)

    def feedback(self):
        """All grouped audit feedback records, one per root cause and area."""
        rows = self.db.execute("SELECT * FROM feedback ORDER BY created_at,id")
        return [_feedback_view(row) for row in rows]

    def feedback_occurrences(self, feedback_id):
        rows = self.db.execute(
            "SELECT * FROM feedback_occurrences WHERE feedback_id=? ORDER BY created_at,id",
            (feedback_id,),
        )
        return [{
            "id": row["id"], "feedback_id": row["feedback_id"], "audit_id": row["audit_id"],
            "criterion": row["criterion"], "note": row["note"], "created_at": row["created_at"],
        } for row in rows]

    def record_accuracy(self, audit_id, kind, note, criterion=None):
        """Record a user override or a bug found after a pass to track auditor accuracy."""
        self._audit(audit_id)
        if kind not in ACCURACY_KINDS:
            raise AuditError("accuracy kind must be user_override or bug_after_pass")
        if criterion is not None and criterion not in {item["id"] for item in self._version(audit_id)}:
            raise AuditError("accuracy criterion must be in the frozen intent record")
        if not isinstance(note, str) or not note.strip() or len(note) > 2000:
            raise AuditError("accuracy note must be 1-2000 characters")
        record = "acc-" + uuid.uuid4().hex[:12]
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO accuracy(id,audit_id,kind,criterion,note,created_at) VALUES(?,?,?,?,?,?)",
                (record, audit_id, kind, criterion, note.strip(), now),
            )
        return {
            "id": record, "audit_id": audit_id, "kind": kind, "criterion": criterion,
            "note": note.strip(), "created_at": now,
        }

    def accuracy(self, audit_id=None):
        """Accuracy events, for one audit or all of them."""
        query = "SELECT * FROM accuracy"
        args = ()
        if audit_id is not None:
            self._audit(audit_id)
            query += " WHERE audit_id=?"
            args = (audit_id,)
        query += " ORDER BY created_at,id"
        return [{
            "id": row["id"], "audit_id": row["audit_id"], "kind": row["kind"],
            "criterion": row["criterion"], "note": row["note"], "created_at": row["created_at"],
        } for row in self.db.execute(query, args)]

    def accuracy_stats(self):
        """Auditor accuracy counters: passes, user overrides and bugs found after a pass."""
        def count(sql):
            return self.db.execute(sql).fetchone()[0]
        verdicts = count("SELECT COUNT(*) FROM verdicts WHERE stage<>'dispute'")
        passes = count("SELECT COUNT(*) FROM verdicts WHERE verdict='pass' AND stage<>'dispute'")
        overrides = count("SELECT COUNT(*) FROM accuracy WHERE kind='user_override'")
        bugs = count("SELECT COUNT(*) FROM accuracy WHERE kind='bug_after_pass'")
        return {
            "verdicts": verdicts, "passes": passes, "user_overrides": overrides,
            "bugs_after_pass": bugs,
            "pass_accuracy": None if not passes else round(max(0, passes - bugs) / passes, 4),
        }

    def record_shadow(self, audit_id, change, auditor_verdict):
        """Record each deterministic control's shadow flag and whether it agreed with the auditor verdict."""
        row = self._audit(audit_id)
        if auditor_verdict not in VERDICTS:
            raise AuditError("auditor verdict must be pass, revise, ask or stop")
        if not isinstance(change, dict):
            raise AuditError("shadow change must be an object")
        paths = change.get("paths")
        if paths is None:
            paths = json.loads(row["tier_files"])
        elif not isinstance(paths, list):
            raise AuditError("change paths must be a list")
        evaluated = evaluate_shadow_controls(paths, change)
        flagged = auditor_verdict in ("revise", "ask", "stop")
        now = _now()
        recorded = []
        with self.db:
            for item in evaluated:
                agreed = item["triggered"] == flagged
                record = {
                    "id": "shd-" + uuid.uuid4().hex[:12], "audit_id": audit_id,
                    "control": item["control"], "triggered": item["triggered"],
                    "detail": item["detail"], "auditor_verdict": auditor_verdict,
                    "agreed": agreed, "created_at": now,
                }
                self.db.execute(
                    "INSERT INTO shadow_controls(id,audit_id,control,triggered,detail,"
                    "auditor_verdict,agreed,created_at) VALUES(?,?,?,?,?,?,?,?)",
                    (record["id"], audit_id, record["control"], int(record["triggered"]),
                     record["detail"], auditor_verdict, int(agreed), now),
                )
                recorded.append(record)
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (now, audit_id))
        agreed_count = sum(1 for item in recorded if item["agreed"])
        return {
            "audit_id": audit_id, "auditor_verdict": auditor_verdict,
            "controls": recorded, "agreed": agreed_count, "total": len(recorded),
        }

    def shadow_controls(self, audit_id):
        """Shadow control records: what each deterministic control flagged and whether it agreed."""
        self._audit(audit_id)
        rows = self.db.execute(
            "SELECT * FROM shadow_controls WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [_shadow_view(row) for row in rows]

    def _latest_verdict(self, audit_id, stage):
        row = self.db.execute(
            "SELECT verdict FROM verdicts WHERE audit_id=? AND stage=? "
            "ORDER BY created_at DESC,id DESC LIMIT 1", (audit_id, stage)
        ).fetchone()
        return row["verdict"] if row is not None else None

    def snapshot(self, audit_id):
        """Return the builder-visible audit record without auditor wording for cards."""
        row = self._audit(audit_id)
        criteria = []
        if row["intent_version"]:
            criteria = self._version(audit_id)
        held = [c["criterion"] for c in self.cards(audit_id, "open")]
        return {
            "id": row["id"], "task_id": row["task_id"], "session_id": row["session_id"],
            "job_id": row["job_id"], "title": row["title"], "state": row["state"],
            "tier": row["tier"], "tier_reasons": json.loads(row["tier_reasons"]),
            "tier_files": json.loads(row["tier_files"]), "intent_version": row["intent_version"],
            "criteria": criteria, "held_criteria": held,
            "prebuild_verdict": row["prebuild_verdict"],
            "postbuild_verdict": row["postbuild_verdict"],
            "audited_inputs": row["audited_inputs"],
            "rounds": json.loads(row["rounds"]),
            "auditors": self.auditors(audit_id), "evidence": self.evidence(audit_id),
            "intent_versions": self.intent_versions(audit_id), "amendments": self.amendments(audit_id),
            "tier_decisions": self.tier_log(audit_id), "accuracy": self.accuracy(audit_id),
            "second_verdict": self._latest_verdict(audit_id, "second"),
            "dispute_verdict": self._latest_verdict(audit_id, "dispute"), "late_audit": row["late_audit"],
            "second_auditor_plan": self.second_auditor_plan(audit_id),
            "shadow_controls": self.shadow_controls(audit_id),
            "gaps": self.gaps(audit_id),
            "launch_sessions": [
                {"role": row["role"], "session_id": row["session_id"], "status": row["status"],
                 **({"extra_until": row["extra_until"]} if row["extra_until"] else {})}
                for row in self.db.execute(
                    "SELECT role,session_id,status,extra_until FROM auditor_launches "
                    "WHERE audit_id=? AND kind='launch' ORDER BY created_at,id", (audit_id,),
                ).fetchall()
            ],
            "created_at": row["created_at"], "updated_at": row["updated_at"],
        }

    # ---- Performance tracker -------------------------------------------------------------
    def metrics(self, window_days=30, now=None):
        """Deterministic builder and auditor performance over the last window_days.

        Every number is counted from the stored audits, launches, verdicts, cards, evidence and
        accuracy records; nothing here is model-written. Builder rows are keyed by the builder
        chat's session id (the app adds each chat's agent and model)."""
        if window_days not in TRACKER_WINDOWS:
            raise AuditError("window_days must be one of " + ", ".join(map(str, TRACKER_WINDOWS)))
        now = _now() if now is None else now
        since = now - window_days * 86400
        audits = self.db.execute(
            "SELECT * FROM audits WHERE created_at>=? ORDER BY created_at DESC", (since,)).fetchall()
        ids = [row["id"] for row in audits]
        marks = ",".join("?" * len(ids)) or "''"

        def rows(sql):
            return self.db.execute(sql.replace("{ids}", marks), ids).fetchall() if ids else []

        # Stages skipped before 12-18 left a "skipped" row from no auditor (#602); skip_stage writes none now.
        verdicts = rows("SELECT * FROM verdicts WHERE audit_id IN ({ids}) AND verdict<>'skipped' ORDER BY created_at")
        launches = rows("SELECT * FROM auditor_launches WHERE audit_id IN ({ids}) AND kind='launch'")
        cards = rows("SELECT * FROM cards WHERE audit_id IN ({ids})")
        accuracy = rows("SELECT * FROM accuracy WHERE audit_id IN ({ids})")
        evidence = rows("SELECT audit_id,criterion FROM evidence WHERE audit_id IN ({ids})")
        by_audit = {row["id"]: row for row in audits}
        launch_by = {(row["audit_id"], row["agent_id"], row["stage"]): row for row in launches}
        stage_role = {"pre": "prebuild", "post": "postbuild", "second": "second", "dispute": "dispute"}

        def counter(keys):
            return {key: 0 for key in keys}

        auditors, problems = {}, {"total": 0, "fixable": 0, "model_limitation": 0,
                                  "auditor_false_positive": 0, "unclassified": 0,
                                  "by_cause": counter(FEEDBACK_CAUSES), "by_area": {}}
        tests = counter(TEST_COVERAGE)
        tests["unreviewed"] = 0
        missing_cases = 0
        per_audit = {aid: {"not_met": 0, "tests_missing": 0, "rounds": 0, "verdicts": []} for aid in ids}
        first_pre, last_post = {}, {}
        for verdict in verdicts:
            launch = launch_by.get((verdict["audit_id"], verdict["auditor"], verdict["stage"]))
            model = (launch["model"] if launch and launch["model"] else "unknown")
            key = (stage_role[verdict["stage"]], model)
            entry = auditors.setdefault(key, {
                "role": key[0], "model": model, "launches": 0, "verdicts": counter(VERDICTS),
                "timeouts": 0, "seconds": [], "findings": counter(CRITERION_VERDICTS),
                "tests": {**counter(TEST_COVERAGE), "unreviewed": 0}, "missed_by_later_stage": 0,
            })
            entry["verdicts"][verdict["verdict"]] += 1
            entry["timeouts"] += int(bool(verdict["timed_out"]))
            start = launch and ((launch["acknowledged_at"] if verdict["stage"] == "post" else None) or launch["created_at"])
            if start:
                entry["seconds"].append(max(0.0, verdict["created_at"] - start))
            findings = json.loads(verdict["findings"] or "[]")
            per_audit[verdict["audit_id"]]["verdicts"].append(verdict["stage"] + ":" + verdict["verdict"])
            if verdict["stage"] == "dispute":
                continue  # its items are results about numbered findings, not criteria
            for finding in findings:
                entry["findings"][finding.get("verdict", "unclear")] = entry["findings"].get(finding.get("verdict", "unclear"), 0) + 1
                review = finding.get("tests")
                coverage = review["coverage"] if isinstance(review, dict) else "unreviewed"
                entry["tests"][coverage] += 1
                tests[coverage] += 1
                if isinstance(review, dict):
                    missing_cases += len(review.get("missing_cases") or [])
                    if coverage in ("weak", "missing"):
                        per_audit[verdict["audit_id"]]["tests_missing"] += 1
                if finding.get("verdict") in ("not met", "partly"):
                    per_audit[verdict["audit_id"]]["not_met"] += 1
                    problems["total"] += 1
                    cause = finding.get("cause")
                    if cause in FIXABLE_CAUSES:
                        problems["fixable"] += 1
                    elif cause == "model limitation":
                        problems["model_limitation"] += 1
                    elif cause == "auditor false positive":
                        problems["auditor_false_positive"] += 1
                    else:
                        problems["unclassified"] += 1
                    if cause in problems["by_cause"]:
                        problems["by_cause"][cause] += 1
                    if finding.get("area"):
                        problems["by_area"][finding["area"]] = problems["by_area"].get(finding["area"], 0) + 1
                if verdict["stage"] == "pre":
                    first_pre.setdefault((verdict["audit_id"], finding["criterion"]), (finding.get("verdict"), model))
                if verdict["stage"] in ("post", "second"):
                    last_post[(verdict["audit_id"], finding["criterion"])] = finding.get("verdict")
        for launch in launches:
            if launch["status"] in ("launched", "finished", "expired", "done") and launch["model"]:
                key = (launch["role"], launch["model"])
                if key in auditors:
                    auditors[key]["launches"] += 1
        # A criterion the pre-build auditor called met that a later stage found not met.
        for (aid, criterion), (pre_verdict, model) in first_pre.items():
            if pre_verdict == "met" and last_post.get((aid, criterion)) in ("not met", "partly"):
                auditors[("prebuild", model)]["missed_by_later_stage"] += 1
        for audit in audits:
            per_audit[audit["id"]]["rounds"] = sum(json.loads(audit["rounds"] or "{}").values())
        resolved = 0
        for aid in ids:
            # A criterion found not met that ended met: the builder fixed it.
            seen = {}
            for verdict in (v for v in verdicts if v["audit_id"] == aid and v["stage"] != "dispute"):
                for finding in json.loads(verdict["findings"] or "[]"):
                    before = seen.get(finding["criterion"])
                    if before in ("not met", "partly") and finding.get("verdict") == "met":
                        resolved += 1
                    seen[finding["criterion"]] = finding.get("verdict")
        builders = {}
        for audit in audits:
            sid = audit["session_id"] or "unknown"
            entry = builders.setdefault(sid, {"session_id": audit["session_id"], "audits": 0,
                                              "complete": 0, "stopped": 0, "fix_rounds": 0,
                                              "not_met": 0, "tests_missing": 0, "cards": 0,
                                              "evidence_given": 0, "states": {}})
            entry["audits"] += 1
            entry["complete"] += int(audit["state"] == "complete")
            entry["stopped"] += int(audit["state"] == "stopped")
            entry["fix_rounds"] += per_audit[audit["id"]]["rounds"]
            entry["not_met"] += per_audit[audit["id"]]["not_met"]
            entry["tests_missing"] += per_audit[audit["id"]]["tests_missing"]
            entry["states"][audit["state"]] = entry["states"].get(audit["state"], 0) + 1
        for card in cards:
            sid = by_audit[card["audit_id"]]["session_id"] or "unknown"
            builders[sid]["cards"] += 1
        for row in evidence:
            sid = by_audit[row["audit_id"]]["session_id"] or "unknown"
            builders[sid]["evidence_given"] += 1

        def median(values):
            values = sorted(values)
            if not values:
                return None
            mid = len(values) // 2
            return round(values[mid] if len(values) % 2 else (values[mid - 1] + values[mid]) / 2, 1)

        auditor_rows = []
        for entry in auditors.values():
            seconds = entry.pop("seconds")
            entry["median_seconds"] = median(seconds)
            entry["verdict_count"] = sum(entry["verdicts"].values())
            auditor_rows.append(entry)
        # Old rows may name the retired second role: a fixed order, never AUDITOR_ROLES.index.
        order = ("prebuild", "dispute", "postbuild", "second")
        auditor_rows.sort(key=lambda row: (order.index(row["role"]) if row["role"] in order else len(order), row["model"]))
        states = {}
        tiers = {}
        for audit in audits:
            states[audit["state"]] = states.get(audit["state"], 0) + 1
            tiers[audit["tier"]] = tiers.get(audit["tier"], 0) + 1
        recent = [{
            "id": audit["id"], "task_id": audit["task_id"], "session_id": audit["session_id"],
            "title": audit["title"][:160], "tier": audit["tier"], "state": audit["state"],
            "prebuild": audit["prebuild_verdict"], "postbuild": audit["postbuild_verdict"],
            "verdicts": per_audit[audit["id"]]["verdicts"], "fix_rounds": per_audit[audit["id"]]["rounds"],
            "problems": per_audit[audit["id"]]["not_met"], "tests_missing": per_audit[audit["id"]]["tests_missing"],
            "created_at": audit["created_at"],
        } for audit in audits[:50]]
        result = {
            "window_days": window_days, "generated_at": now,
            "totals": {"audits": len(audits), "states": states, "tiers": tiers,
                       "cards": len(cards), "cards_open": sum(1 for c in cards if c["status"] == "open"),
                       "user_overrides": sum(1 for a in accuracy if a["kind"] == "user_override"),
                       "bugs_after_pass": sum(1 for a in accuracy if a["kind"] == "bug_after_pass"),
                       "resolved_by_builder": resolved},
            "problems": problems,
            "tests": {**tests, "missing_cases": missing_cases},
            "auditors": auditor_rows,
            "builders": sorted(builders.values(), key=lambda row: -row["audits"]),
            "audits": recent,
            "pipeline": self._pipeline(audits, verdicts, launches, since, median),
        }
        # The digest names the data, not when it was read: the same records give the same digest.
        result["digest"] = hashlib.sha256(_canonical({k: v for k, v in result.items() if k != "generated_at"}).encode()).hexdigest()
        result["summary"] = self.latest_summary(window_days)
        return result

    def _pipeline(self, audits, verdicts, launches, since, median):
        """How send-backs, disputes and waiting went for the audits of one window."""
        ids = [row["id"] for row in audits]
        marks = ",".join("?" * len(ids)) or "''"
        found = self.db.execute("SELECT f.verdict_id,f.contested_at,v.stage FROM audit_findings f JOIN verdicts v ON "
                                "v.id=f.verdict_id WHERE f.status<>? AND f.audit_id IN (" + marks + ")",
                                [DOCS_REMARK, *ids]).fetchall() if ids else []
        disputes = {"opened": len({row["verdict_id"] for row in found if row["contested_at"] is not None}),
                    **{result: 0 for result in DISPUTE_RESULTS}, "no answer": 0}
        for verdict in verdicts:
            if verdict["stage"] == "dispute":
                for item in json.loads(verdict["findings"] or "[]"):
                    key = "no answer" if verdict["timed_out"] else item.get("result")
                    if key in disputes:
                        disputes[key] += 1

        def spread(values):
            values = sorted(values)
            return {"count": len(values), "median": median(values), "p90": p90(values)}

        waits = [row["wait_seconds"] for row in audits if row["wait_seconds"] is not None]
        slot = [row["acknowledged_at"] - max(row["created_at"], row["not_before"] or 0) for row in launches
                if row["role"] in ("prebuild", "dispute") and row["acknowledged_at"] is not None]
        finish = []
        for verdict in verdicts:
            if verdict["stage"] == "pre" and verdict["launch_id"] and not verdict["timed_out"]:
                launch = next((row for row in launches if row["id"] == verdict["launch_id"]), None)
                if launch is None:
                    continue
                # Runs that gave no verdict right before this one belong to the same wait.
                first = launch["created_at"]
                for row in sorted((row for row in launches if row["audit_id"] == launch["audit_id"] and row["role"] == "prebuild"
                                   and row["created_at"] < first), key=lambda row: row["created_at"], reverse=True):
                    if row["status"] not in ("failed", "timed_out"):
                        break
                    first = row["created_at"]
                finish.append(verdict["created_at"] - first)
        newest_pre = {}
        for verdict in verdicts:
            if verdict["stage"] == "pre":
                newest_pre[verdict["audit_id"]] = verdict
        audits = [row for row in audits if row["asked_commit"] is None]  # "Audit now" is no release of its own
        released = [row for row in audits if row["job_id"] is not None]
        late = {key: 0 for key in ("waiting", "running", "passed", "faults", "never")}
        for row in audits:
            if row["late_audit"] in late:
                late[row["late_audit"]] += 1
        return {
            "send_backs": len({v["launch_id"] for v in verdicts if v["stage"] == "pre" and v["verdict"] == "revise"
                               and v["launch_id"]}),
            "blocking_findings": sum(1 for row in found if row["stage"] == "pre"),
            "disputes": disputes,
            "wait_seconds": {**spread(waits), "over_600": sum(1 for value in waits if value > 600)},
            "slot_wait_seconds": spread(slot),
            "finish_to_verdict_seconds": spread(finish),
            "released": len(released),
            "not_audited": sum(1 for row in released if newest_pre.get(row["id"]) is not None
                               and newest_pre[row["id"]]["timed_out"]),
            "pauses": self.db.execute("SELECT COUNT(*) FROM audit_pauses WHERE at>=?", (since,)).fetchone()[0],
            "late": late,
        }

    def record_summary(self, session_id, agent_id, window_days, metrics_digest):
        """Remember the chat that writes the model summary of one metrics snapshot."""
        if not isinstance(session_id, str) or not session_id.strip():
            raise AuditError("summary needs a session_id")
        if window_days not in TRACKER_WINDOWS:
            raise AuditError("window_days must be one of " + ", ".join(map(str, TRACKER_WINDOWS)))
        if not isinstance(metrics_digest, str) or not re.fullmatch(r"[0-9a-f]{64}", metrics_digest):
            raise AuditError("metrics_digest must be the snapshot's digest")
        record = {"id": "sum-" + uuid.uuid4().hex[:12], "session_id": session_id.strip(),
                  "agent_id": agent_id, "window_days": window_days,
                  "metrics_digest": metrics_digest, "created_at": _now()}
        with self.db:
            self.db.execute(
                "INSERT INTO tracker_summaries(id,session_id,agent_id,window_days,metrics_digest,created_at) "
                "VALUES(:id,:session_id,:agent_id,:window_days,:metrics_digest,:created_at)", record)
        return record

    def latest_summary(self, window_days):
        row = self.db.execute(
            "SELECT * FROM tracker_summaries WHERE window_days=? ORDER BY created_at DESC LIMIT 1",
            (window_days,)).fetchone()
        return dict(row) if row else None


def evaluate_shadow_controls(paths, change=None):
    """Evaluate in shadow each deterministic control the change has a reading for, and report what it would flag."""
    if change is None:
        change = {}
    if not isinstance(change, dict):
        raise AuditError("shadow change must be an object")
    tier, _reasons, files = starting_tier(normalize_paths(paths))
    diff_text = change.get("diff_text")
    if diff_text is not None and not isinstance(diff_text, str):
        raise AuditError("diff_text must be text")
    diff_lines = change.get("diff_lines")
    if diff_lines is not None and (
        isinstance(diff_lines, bool) or not isinstance(diff_lines, int) or diff_lines < 0
    ):
        raise AuditError("diff_lines must be a non-negative integer")
    coverage = change.get("coverage")
    if coverage is not None and (
        isinstance(coverage, bool) or not isinstance(coverage, (int, float))
        or not 0 <= coverage <= 1
    ):
        raise AuditError("coverage must be between 0 and 1")
    found = [
        {
            "control": "path_rules", "triggered": tier == "high",
            "detail": ("high-tier paths: " + ", ".join(files)) if tier == "high"
            else ("paths start at tier " + tier),
        },
    ]
    # A control without its reading says nothing about the change, so it is left out (#899).
    if diff_text is not None:
        hits = sorted({match.group(0) for pattern in PERMISSION_PATTERNS for match in pattern.finditer(diff_text)})
        found.append({
            "control": "permission_detectors", "triggered": bool(hits),
            "detail": ("permission code: " + ", ".join(hits)) if hits else "no permission code detected",
        })
    if coverage is not None:
        low = coverage < SHADOW_COVERAGE_MIN
        found.append({
            "control": "coverage_gate", "triggered": low,
            "detail": "coverage " + str(coverage) + (" below " if low else " meets ") + str(SHADOW_COVERAGE_MIN),
        })
    if diff_lines is not None:
        big = diff_lines > SHADOW_DIFF_LIMIT
        found.append({
            "control": "diff_size_limit", "triggered": big,
            "detail": str(diff_lines) + " changed lines " + ("exceed the " + str(SHADOW_DIFF_LIMIT) + " line limit" if big
                                                            else "within the limit"),
        })
    return found


def _feedback_view(row):
    return {
        "id": row["id"], "cause": row["cause"], "area": row["area"], "title": row["title"],
        "occurrences": row["occurrences"], "issue_entry": row["issue_entry"],
        "status": "filed" if row["issue_entry"] else row["status"],
        "created_at": row["created_at"], "updated_at": row["updated_at"],
    }


def _amendment_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "found": row["found"], "why": row["why"],
        "alternatives": json.loads(row["alternatives"]),
        "criteria": json.loads(row["criteria"]) if row["criteria"] else None,
        "status": row["status"], "card_id": row["card_id"], "approver": row["approver"],
        "reason": row["reason"], "created_at": row["created_at"], "decided_at": row["decided_at"],
    }


def _card_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "session_id": row["session_id"],
        "criterion": row["criterion"], "stage": row["stage"], "question": row["question"],
        "choices": json.loads(row["choices"]), "status": row["status"],
        "batch": row["batch"], "outcome": json.loads(row["outcome"]) if row["outcome"] else None,
        "created_at": row["created_at"], "answered_at": row["answered_at"],
        "findings": json.loads(row["findings"]) if row["findings"] else [],
    }


def _auditor_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "role": row["role"],
        "agent_id": row["agent_id"], "ability": row["ability"], "model": row["model"],
        "family": row["family"], "created_at": row["created_at"],
    }


def _evidence_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "criterion": row["criterion"],
        "evidence": row["evidence"],
        "checks": json.loads(row["checks"]) if row["checks"] else None,
        "created_at": row["created_at"],
    }


def _second_plan_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "model": row["model"],
        "family": row["family"], "same_family": bool(row["same_family"]),
        "warning": row["warning"], "created_at": row["created_at"],
    }


def _shadow_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "control": row["control"],
        "triggered": bool(row["triggered"]), "detail": row["detail"],
        "auditor_verdict": row["auditor_verdict"], "agreed": bool(row["agreed"]),
        "created_at": row["created_at"],
    }


_AUDITOR_DETAILS = {
    "prebuild": {
        "name": "Pre-build Auditor",
        "description": "Separate auditor agent that validates the frozen intent record and planned change before deployment.",
        # How to judge is the agent's prebuild mode (docs/build-audit-modes.md); the message holds only facts.
        "instructions": "",
        "tools": ["prebuild_audit_verdict"],
    },
    "postbuild": {
        "name": "Post-build Auditor",
        "description": "Separate auditor agent that judges the deployed change against the frozen intent record.",
        # A late audit: the Build Auditor's postbuild mode says how to judge (docs/build-audit/late-audit.md).
        "instructions": "",
        "tools": ["prebuild_audit_verdict"],
    },
}


def auditor_spec(role, model=None, family=None):
    """Describe the separate auditor agent for a role: identity, prompt and read-only tools."""
    if role not in _AUDITOR_DETAILS:  # a dispute check has no agent of its own: it runs on the pre-build auditor
        raise AuditError("unknown auditor role: " + str(role))
    details = _AUDITOR_DETAILS[role]
    return {
        "role": role, "name": details["name"],
        "ability": AUDITOR_ABILITIES[role],
        "description": details["description"],
        "model": model, "family": family, "instructions": details["instructions"],
        "tools": list(details["tools"]), "write_tools": [],
        "read_only": True,
    }


# The audit stages, in pipeline order; each has one auditor role in the live setting.
AUDIT_STAGES = ("prebuild",)  # postbuild, second and docs are retired: ignored in the settings file


def assignments(path):
    """Read the live auditor assignment setting as role-to-agent ids, or None when no role is assigned."""
    try:
        with open(path, encoding="utf-8") as stream:
            value = json.load(stream)
    except (OSError, ValueError):
        return None
    if not isinstance(value, dict):
        return None
    picked = {}
    for role in AUDIT_STAGES:
        agent = value.get(role, "")
        if not isinstance(agent, str):
            return None
        picked[role] = agent.strip()
    if not any(picked.values()):
        return None
    return {role: (agent or None) for role, agent in picked.items()}


def steward_agent(path, role="steward"):
    """The agent assigned to Broker Steward runs in the same live setting, or None: no run starts without one. With role
    "report", the report-only auditor's agent: that role is no audit stage, so nothing waits for it."""
    try:
        with open(path, encoding="utf-8") as stream:
            value = json.load(stream)
    except (OSError, ValueError):
        return None
    agent = value.get(role) if isinstance(value, dict) else None
    return agent.strip() or None if isinstance(agent, str) else None


def stage_switches(path):
    """Which audit stages run, read live at each audit step: a stage runs while an auditor is assigned to it."""
    roles = assignments(path) or {}
    return {stage: bool(roles.get(stage)) for stage in AUDIT_STAGES}


NO_CRITERIA = ("No user request to freeze as build audit criteria, so the audit was not started. "
               "State the request in the builder chat as a user message, then finish again.")


def messages_since(raw_messages, closed_at):
    """Only the messages sent after the session's previous task closed; all of them when none closed.

    Message times may be seconds or milliseconds; a message without a time is kept."""
    if closed_at is None:
        return list(raw_messages)
    kept = []
    for message in raw_messages:
        at = message.get("at") if isinstance(message, dict) else None
        if isinstance(at, (int, float)) and not isinstance(at, bool):
            if (at / 1000 if at > 1e11 else at) <= closed_at:
                continue
        kept.append(message)
    return kept


def cited_messages(raw_messages, labels):
    """The messages a finish cites by request label (u7), in citation order; an unknown label refuses.

    raw_messages are the chat's own user messages only (operator, agent and after-stop messages
    never carry a label), so a label not among them is not a user request of this chat."""
    by_label = {m.get("label"): m for m in raw_messages if isinstance(m, dict) and m.get("label")}
    unknown = [label for label in labels if label not in by_label]
    if unknown:
        raise AuditError("finish requests " + ", ".join(unknown) + " are not user requests in this chat "
                         "(operator, agent and notice messages cannot be cited). Cite the u labels of the "
                         "user messages this task delivers, as the task list shows them.")
    return [by_label[label] for label in dict.fromkeys(labels)]


def task_list_requests(task_list):
    """The request labels (u7) the task list's open sections and their steps cite, in order; the newest
    section's when none is open."""
    sections = task_list.get("sections") if isinstance(task_list, dict) else task_list
    sections = [s for s in sections or [] if isinstance(s, dict)] if isinstance(sections, list) else []
    chosen = [s for s in sections if s.get("status") not in ("done", "cancelled")] or sections[-1:]
    labels = []
    for section in chosen:
        cited = list(section.get("requests") or [])
        for step in section.get("steps") or []:
            if isinstance(step, dict) and step.get("status") != "cancelled":
                cited.extend(step.get("requests") or [])
        labels.extend(label for label in cited if isinstance(label, str) and label not in labels)
    return labels


def select_requests(raw_messages, finish_labels, task_list, since):
    """The user messages an audit judges: those the finish cites, else those the task list's steps and
    sections cite, else only the newest. Returns (cited, labels, other recent requests, source)."""
    recent = messages_since(raw_messages, since)
    if finish_labels:
        labels, source = list(finish_labels), "finish"
    else:
        known = {m.get("label") for m in raw_messages if isinstance(m, dict)}
        labels = [label for label in task_list_requests(task_list) if label in known]
        source = "task_list" if labels else "newest"
    cited = cited_messages(raw_messages, labels) if labels else recent[-1:]
    others = [m for m in recent if m not in cited]
    return cited, labels, others, source


def operator_requests(texts, summary):
    """The requests a local operator's audit judges: the user's words it recorded with buildctl audit --request,
    else the task summary without its provenance block. Same result shape as select_requests."""
    texts = [text for text in texts or [] if isinstance(text, str) and text.strip()]
    source = "operator" if texts else "summary"
    if not texts:
        texts = [re.sub(r"\s*\[[^\]]*\]\s*$", "", str(summary or "")).strip()]
    messages = [{"role": "user", "text": text, "label": "u" + str(n)} for n, text in enumerate(texts, 1) if text]
    return messages, [m["label"] for m in messages], [], source


def intent_criteria(raw_messages, part=""):
    """Frozen intent criteria: one per user message, plus the task's stage part; operator steering never becomes a criterion."""
    criteria = []
    if isinstance(part, str) and part.strip():
        criteria.append({"id": "part", "text": ("This task delivers only this stage of a staged plan: "
                                                  + part.strip())[:500]})
    for index, message in enumerate(raw_messages[:12] if isinstance(raw_messages, list) else []):
        if isinstance(message, dict) and message.get("role", "user") != "user":
            continue
        text = message.get("text") if isinstance(message, dict) else message
        if isinstance(text, str) and text.strip():
            label = message.get("label") if isinstance(message, dict) else None
            suffix = label if isinstance(label, str) and re.fullmatch(r"u[1-9][0-9]{0,5}", label) else str(index + 1)
            criteria.append({"id": "request-" + suffix, "text": text.strip()[:500]})
    if not any(item["id"] != "part" for item in criteria):
        raise AuditError(NO_CRITERIA)
    return _validate_criteria(criteria)


def _task_list_lines(task_list):
    """The builder's task list as short bullet lines: section titles and their status."""
    if isinstance(task_list, str):
        try:
            task_list = json.loads(task_list)
        except ValueError:
            return []
    if isinstance(task_list, dict):
        task_list = task_list.get("sections")
    if not isinstance(task_list, list):
        return []
    rows = [item for item in task_list if isinstance(item, dict) and isinstance(item.get("title"), str)]
    return ["- " + item["title"][:200] + " (" + str(item.get("status") or "open") + ")" for item in rows[:40]]


_SKILLS = "abilities/Administrator/codebase_admin/skills/"
# What an auditor should have read before it judges: (test on a changed path, guide).
REVIEW_GUIDES = (
    (lambda p: not p.endswith(".md"), _SKILLS + "code_verification.skill.md"),
    (lambda p: not p.endswith((".md", ".css")), _SKILLS + "security_practices.skill.md"),
    (lambda p: p.endswith(".rs"), _SKILLS + "rust_quality.skill.md"),
    (lambda p: p.startswith(("web/", "ui/")), _SKILLS + "ui_design.skill.md"),
    (lambda p: p.startswith("config/"), _SKILLS + "configuration_settings.skill.md"),
    (lambda p: p.startswith("abilities/"), "docs/tool-policy.md"),
    (lambda p: starting_tier([p])[0] == "high", "docs/build-protocol.md"),
)


def review_guides(changed_paths):
    """The project guides that fit a change, as checkout paths."""
    paths = [p[3:] if p.startswith("v3/") else p for p in changed_paths or [] if isinstance(p, str)]
    return [guide for fits, guide in REVIEW_GUIDES if any(fits(path) for path in paths)]


DOCS_SHOWN = 15  # Covering pages named in one brief; pages the change leaves alone come first.


def docs_section(changed_paths, docs, issues=()):
    """The brief's lines on the docs pages covering a change, each with its open issues; none for a docs-only change or
    when the pages could not be listed (docs is None)."""
    known = {}
    for item in issues:
        known.setdefault(item["page"], []).append("open issue #%d" % item["entry"])
    paths = {p[3:] if p.startswith("v3/") else p for p in changed_paths or [] if isinstance(p, str)}
    if docs is None or all(path.endswith(".md") for path in paths):
        return []
    pages = sorted(docs, key=lambda page: page in paths)
    lines = ["", "## Docs that describe the changed code"]
    lines.extend("- " + page + (" (edited by this change)" if page in paths else " (not edited)")
                 + ("; " + ", ".join(known[page]) if page in known else "")
                 for page in pages[:DOCS_SHOWN])
    if len(pages) > DOCS_SHOWN:
        lines.append("- and %d more pages" % (len(pages) - DOCS_SHOWN))
    if not pages:
        lines.append("- No page names the changed files under `covers`. When back-end behaviour changes, search docs/ for it.")
    return lines


def session_link(record, session_name=""):
    """The builder chat a task belongs to, as a markdown link; none for an audit with no app chat."""
    session_id = record.get("session_id")
    if not isinstance(session_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", session_id):
        return ""
    label = " ".join(str(session_name or "").split())[:80] or str(record.get("task_id") or "")
    label = label.replace("[", "(").replace("]", ")")
    return "[" + label + "](/app?session_id=" + session_id + ")"


def auditor_message(role, audit_snapshot, raw_messages, criteria, *, changed_paths=(), evidence=None, note="",
                    other_requests=(), request_source="finish", later_messages=(), earlier=None, guides=(), docs=None, docs_issues=(),
                    decisions=(), settled=(), late=None, session_name="", lessons=()):
    """The opening message for an auditor session: the role's instructions (none for a role whose agent has a mode),
    intent, change and evidence, then the raw request."""
    spec = auditor_spec(role)
    if not criteria:
        raise AuditError(NO_CRITERIA)
    record = audit_snapshot
    lines = [spec["instructions"], ""] if spec["instructions"] else []
    link = session_link(record, session_name)
    lines.append("Role: " + spec["name"] + " (" + role + "). Audit " + record["id"]
                 + " for task " + record["task_id"] + (" " + link if link else "") + ".")
    lines.append("Starting tier: " + record["tier"] + " ("
                 + "; ".join(record.get("tier_reasons") or []) + ").")
    if late:
        about = (ASKED_ABOUT if late.get("asked") else LATE_ABOUT).format(job=str(late["job_id"])[:8], why=late["why"])
        lines.extend(["", LATE_SECTION.format(about=about)])
    lines.append("")
    lines.append("## Frozen intent record v" + str(record.get("intent_version") or 1))
    for item in criteria or []:
        lines.append("- [" + item["id"] + "] " + item["text"])
    if request_source == "task_list":
        lines.append("These are the user requests the builder's task list cites for this change.")
    elif request_source == "newest":
        lines.append("Nothing cited a request for this change, so only the user's newest message was used; "
                     "read the other recent requests before judging intent.")
    elif request_source == "operator":
        lines.append("The builder works outside the app and copied these requests from its own chat with the user; "
                     "you cannot open that chat.")
    elif request_source == "summary":
        lines.append("The builder works outside the app and recorded no user request, so this is its own task "
                     "summary, not the user's words. Judge whether the change does what the summary says; do not "
                     "fail it only for the missing request.")
    later = [m.get("text") if isinstance(m, dict) else m for m in later_messages or []]
    later = [text.strip()[:1500] for text in later if isinstance(text, str) and text.strip()][-20:]
    if later:
        lines.append("")
        lines.append("## Later user messages (sent after the intent froze, oldest first)")
        lines.append("Not criteria. They may answer your open question or change what the user wants; "
                     "when one settles a doubt, judge on it instead of asking again.")
        lines.extend("- " + text for text in later)
    if decisions:
        lines.extend(["", "## Decisions already made (written by the builder)",
                      "Not criteria and not the user's words. Each says who decided; the builder's word for that is all you have, "
                      "so look up an issue it names. A decision explains a choice: do not report that choice as a fault, "
                      "but say when the change does more or less than the decision. It never excuses lost data, a security "
                      "hole or a break of the user's request: report those as if it were not here."])
        # Each further line sits behind a bar, so a decision's text can never read as a section of this brief.
        lines.extend(_barred(text) for text in decisions)
    others = [m.get("text") if isinstance(m, dict) else m for m in other_requests or []]
    others = [text.strip()[:500] for text in others if isinstance(text, str) and text.strip()][:12]
    if others:
        lines.append("")
        lines.append("## Other recent requests, not claimed by this task")
        lines.append("Not criteria. If one looks like a requirement this change forgot, say so as a finding; "
                     "it is not a failure by itself.")
        lines.extend("- " + text for text in others)
    if earlier is not None:
        # A second look: {"findings": text, "changed": paths} since the version an auditor last judged.
        lines.extend(["", "## Second look",
                      "An auditor already judged an earlier version of this change."])
        if earlier["findings"]:
            lines.extend(["It asked for:", earlier["findings"]])
        lines.append("Files changed since: " + (", ".join(
            p[3:] if p.startswith("v3/") else p for p in earlier["changed"][:60]) or "none (new evidence only)") + ".")
    if settled:
        # Findings of this audit a dispute or the user settled: {number, status, evidence, quote_from, quote, answer}.
        lines.extend(["", "## Settled earlier"])
        for item in settled:
            if item["status"] == "withdrawn":
                line = "- finding %d withdrawn: %s Settled by %s: %s" % (
                    item["number"], item["evidence"], item["quote_from"], item["quote"])
            elif item["status"] == "allowed":
                line = "- finding %d allowed by the user: %s" % (item["number"], item["answer"] or "Proceed anyway")
            else:
                line = "- finding %d unproven, a follow-up: %s" % (item["number"], item["evidence"])
            lines.append(_clip(line, 600))
    lines.append("")
    lines.append("## Changed paths")
    # Broker archives name files under a virtual v3/ prefix; auditors read checkout paths.
    paths = [path[3:] if isinstance(path, str) and path.startswith("v3/") else path
             for path in changed_paths or []]
    lines.extend("- " + path for path in paths)
    if not paths:
        lines.append("- (none reported)")
    if lessons:
        lines.extend(["", "## Known mistakes in these files",
                      "Hints from earlier failures in these files. Check for them; a lesson is not a request, "
                      "so a missed one is a fault only with proven harm, as today."])
        for item in list(lessons)[:5]:
            if isinstance(item, dict) and item.get("id") and item.get("hint"):
                lines.append("- [" + str(item["id"]) + "] " + str(item["hint"]))
    if guides:
        lines.extend(["", "## Guides for this change", "Read these with file_read before you judge; the change must follow them."])
        lines.extend("- " + guide for guide in guides)
    lines.extend(docs_section(paths, docs, docs_issues))
    if evidence:
        lines.append("")
        lines.append("## Builder verification evidence")
        for item in evidence:
            lines.append("- [" + item["criterion"] + "] " + item["evidence"])
            if item.get("checks"):
                lines.append("  checks: " + json.dumps(item["checks"], sort_keys=True)[:500])
    tasks = _task_list_lines(record.get("task_list"))
    if tasks:
        lines.extend(["", "## Builder task list"])
        lines.extend(tasks)
    # The diff follows paths, criteria, evidence and tasks; bounded_diff already gave each file its share.
    before, lines = "\n".join(lines), []
    note = note.strip()[:2 * AUDIT_DIFF_BYTES] if isinstance(note, str) else ""
    lines.extend(["", "Record your verdict with " + spec["tools"][0] + ".", ""])
    # The raw request comes last, each message capped, and keeps AUDIT_REQUEST_CHARS; past the message limit the diff is
    # cut first (the auditor reads each file with its task view), so criteria, paths and evidence always arrive whole.
    raw = ["## Raw user request (authoritative, each message capped at 1500 characters)"]
    for message in raw_messages or []:
        text = message.get("text") if isinstance(message, dict) else message
        if isinstance(text, str) and text.strip():
            raw.append("- " + text.strip()[:1500])
    raw, tail = "\n".join(raw), "\n".join(lines)
    room = AUDIT_MESSAGE_BYTES - len((before + tail).encode()) - 200
    raw = _cut_bytes(raw, max(AUDIT_REQUEST_CHARS, min(2 * AUDIT_REQUEST_CHARS, room - len(note.encode()))))
    shown = _cut_bytes(note, max(0, room - len(raw.encode())))
    if note:
        before += "\n\n## Diff summary\n" + shown + (
            "" if shown == note else "\n... trimmed: read the other changed files with prebuild_audit_task_view")
    return before + "\n" + tail + raw


def dispute_message(audit, findings, record, decisions, changes, session_name=""):
    """The message for a dispute check: the contested findings with both sides, the user's requests, the decisions
    made before the send-back, and the change. Facts only: how to judge is the agent's dispute mode."""
    def cut(text, limit):
        text = str(text or "")
        shown = _cut_bytes(text, limit - 6)
        return text if len(text.encode()) <= limit else shown + " [cut]"

    link = session_link(audit, session_name)
    lines = ["Audit %s for task %s%s: %d disputed finding(s)." % (
                 audit["id"], audit["task_id"], " " + link if link else "", len(findings)),
             "", "## Disputed findings"]
    share = 36000 // max(1, len(findings))
    for item in findings:
        # Never the auditor's confidence: the check judges the evidence, not how sure the first auditor was.
        lines.append("### Finding %d [%s] %s" % (item["number"], item["criterion"], item.get("harm") or "harm not named"))
        lines.extend(["Evidence:", _barred(cut(item["text"], share * 2 // 5)),
                      "Required change:", _barred(cut(item["required_change"], share // 5)),
                      "The builder's answer:", _barred(cut(item["claim"], share * 2 // 5))])
    requests = []
    if record.get("request_source") == "summary":
        requests.append("The builder recorded no user request. This is its own task summary, not the user's words.")
    texts = [m.get("text") if isinstance(m, dict) else m for m in record.get("raw_messages") or []]
    requests.extend(_barred(text.strip()) for text in texts if isinstance(text, str) and text.strip())
    later = [m.get("text") if isinstance(m, dict) else m for m in record.get("later_messages") or []]
    later = [text.strip() for text in later if isinstance(text, str) and text.strip()]
    if later:
        requests.append("Sent later:")
        requests.extend(_barred(text) for text in later)
    lines.extend(["", "## The user's requests", cut("\n".join(requests) or "- (none)", AUDIT_REQUEST_CHARS)])
    lines.extend(["", "## Decisions made before the send-back",
                  cut("\n".join(_barred(text) for text in decisions or []) or "- (none)", 6000)])
    paths = [name[3:] if name.startswith("v3/") else name for name, _old, _new in changes]
    lines.extend(["", "## Changed paths", cut("\n".join("- " + path for path in paths) or "- (none)", 2000),
                  "", "## Diff"])
    before = "\n".join(lines) + "\n"
    diff = bounded_diff(changes)
    room = AUDIT_MESSAGE_BYTES - 200 - len(before.encode())
    shown = _cut_bytes(diff, max(0, room))
    if shown != diff:
        shown += "\n... trimmed: read the other changed files with prebuild_audit_task_view"
    return before + shown


def p90(values):
    """The nearest-rank 90th percentile, rounded to one decimal; None when empty."""
    values = sorted(values)
    if not values:
        return None
    return round(values[math.ceil(0.9 * len(values)) - 1], 1)


def _late_issue(row):
    """The tracker request for one proven fault of a late audit, each field inside the tracker's byte limits."""
    item = json.loads(row["findings"])[row["position"]]
    key = row["audit_id"] + "#" + str(row["number"])
    job, task, change = str(row["job_id"] or ""), str(row["task_id"]), item.get("required_change") or ""
    harm = item.get("harm") or "unknown"
    tail = ("\nAudit " + key + ", release job " + job + ". If this is not a fault, close the entry as not a fault and name "
            "the code line or request that proves it.")
    request = {
        "action": "submit", "kind": "bug", "feature": _cut_bytes(item.get("area") or "General", 120),
        "title": _cut_bytes("Late audit of " + task + ": " + " ".join(change.split()), 200),
        "symptom": _cut_bytes("Release " + job[:8] + " of task " + task + (
            " is live. An audit an administrator asked for " if row["asked_commit"] is not None else
            " went live without an audit. A later audit ") + "found proven harm (" + harm + ").\nWhat must change: " + change, 8000),
        "evidence": _cut_bytes(item.get("evidence") or "", 8000 - len(tail.encode())) + tail,
        "error_signature": "late-audit:" + key,
    }
    if harm in ("security", "data loss"):
        request["priority"] = "high"
    return request


def _docs_page(change):
    """The docs page a wanted change is about: the first file it names, when that is a page under docs/; else None."""
    first = re.search(r"(?<![\w./-])(?:[\w.*-]+/)+[\w*-][\w.*-]*", change)
    name = first.group(0).removeprefix("v3/").rstrip(".") if first else ""
    return name if name.startswith("docs/") and name.endswith(".md") else None


def _issue_update(row):
    """The tracker request for a known issue seen again, or for a fault that was there before a live change."""
    item = json.loads(row["finding"])
    where = "Audit " + row["audit_id"] + " of task " + str(row["task_id"]) + ", release job " + str(row["job_id"] or "")
    if row["kind"] == "seen again":
        return {"action": "occurrence", "entry": row["entry"], "note": _cut_bytes(where + ": " + item["note"], 2000)}
    change = item["required_change"]
    request = {
        "action": "submit", "kind": "bug", "feature": _cut_bytes(item.get("area") or "General", 120),
        "title": _cut_bytes(" ".join(change.split()), 200),
        "symptom": _cut_bytes("A build audit found this fault; it was there before the audited change, which left it as it "
                              "was.\nWhat must change: " + change, 8000),
        "evidence": _cut_bytes(item.get("evidence") or "", 7600) + "\n" + where + ".",
        "error_signature": "audit-existing:" + row["audit_id"] + ":" + str(row["position"]),
    }
    if item.get("harm") in ("security", "data loss"):
        request["priority"] = "high"
    return request


def _docs_issue(row):
    """The tracker request for one page's docs remarks of a live release, each field inside the tracker's byte limits.
    The signature names the page, so a page has one open issue and later remarks are added to it."""
    remarks, page, job = json.loads(row["remarks"]), row["page"], str(row["job_id"] or "")
    faults = {item.get("docs") for item in remarks}
    priority = "high" if "false security page" in faults else "normal" if "false page" in faults else "low"
    tail = "\nAudit " + row["audit_id"] + ", release job " + job + ". If the page is right by now, close the entry and say so."
    evidence = "\n".join("- " + item["evidence"] for item in remarks if item["evidence"])
    return {
        "action": "submit", "kind": "bug", "feature": "docs", "priority": priority,
        "title": _cut_bytes("Docs page needs a correction: " + page, 200),
        "symptom": _cut_bytes("Task " + str(row["task_id"]) + " went live with these remarks on the page, none of which held "
                              "it.\nWhat must change:\n" + "\n".join("- " + item["change"] for item in remarks), 8000),
        "evidence": _cut_bytes(evidence, 8000 - len(tail.encode())) + tail,
        "error_signature": "docs-page:" + page,
    }


def _cut_bytes(text, limit):
    """Text cut to at most limit UTF-8 bytes, never inside a character."""
    return text if len(text.encode()) <= limit else text.encode()[:max(0, limit)].decode("utf-8", "ignore")


# The audited change as unified diffs for an auditor: every changed file gets an even share of the budget.
def bounded_diff(files, budget=AUDIT_DIFF_BYTES, *, path=None):
    """files is (path, old text, new text) per changed file. A patch longer than its share keeps its
    first lines and ends with a trimmed marker saying how to read the rest; path returns only that
    file's whole patch, capped at AUDIT_FULL_DIFF_BYTES."""
    patches = []
    for name, old, new in files:
        shown = name[3:] if name.startswith("v3/") else name
        if path is not None and path not in (name, shown):
            continue
        patches.append((shown, list(difflib.unified_diff(
            old.splitlines(True), new.splitlines(True), fromfile="a/" + shown, tofile="b/" + shown))))
    if path is not None:
        if not patches:
            return "(this task does not change " + path + ")\n"
        text = "".join(patches[0][1])
        if len(text) > AUDIT_FULL_DIFF_BYTES:
            text = (text[:AUDIT_FULL_DIFF_BYTES] + "\n... trimmed at " + str(AUDIT_FULL_DIFF_BYTES)
                    + " characters; read the rest of " + patches[0][0] + " in the checkout\n")
        return text
    share = max(AUDIT_FILE_DIFF_FLOOR, budget // max(1, len(patches)))
    out = []
    for shown, lines in patches:
        size = 0
        for count, line in enumerate(lines):
            if size + len(line) > share:
                if out and not out[-1].endswith("\n"):
                    out.append("\n")
                out.append("... trimmed: " + str(len(lines) - count) + " more diff lines of " + shown
                           + "; read its whole diff with prebuild_audit_task_view path \"" + shown
                           + "\"\n")
                break
            out.append(line)
            size += len(line)
        if out and not out[-1].endswith("\n"):
            out.append("\n")
    return "".join(out)


SCHEMA = """
CREATE TABLE IF NOT EXISTS audits (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL,
  session_id TEXT,
  job_id TEXT,
  title TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL,
  tier TEXT NOT NULL,
  tier_reasons TEXT NOT NULL,
  tier_files TEXT NOT NULL,
  intent_version INTEGER NOT NULL DEFAULT 0,
  raw_messages TEXT,
  task_list TEXT,
  prebuild_verdict TEXT,
  revise_inputs TEXT,
  cited_requests TEXT,
  part TEXT,
  other_requests TEXT,
  request_source TEXT,
  later_messages TEXT,
  postbuild_verdict TEXT,
  rounds TEXT NOT NULL DEFAULT '{}',
  created_at REAL NOT NULL,
  updated_at REAL NOT NULL,
  decisions TEXT,
  wait_seconds REAL,
  late_audit TEXT,
  asked_commit TEXT
);
CREATE TABLE IF NOT EXISTS intent_versions (
  audit_id TEXT NOT NULL REFERENCES audits(id),
  version INTEGER NOT NULL,
  criteria TEXT NOT NULL,
  approver TEXT NOT NULL,
  reason TEXT NOT NULL,
  created_at REAL NOT NULL,
  PRIMARY KEY (audit_id, version)
);
CREATE TABLE IF NOT EXISTS verdicts (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  stage TEXT NOT NULL,
  auditor TEXT NOT NULL,
  verdict TEXT NOT NULL,
  findings TEXT NOT NULL,
  timed_out INTEGER NOT NULL,
  created_at REAL NOT NULL,
  launch_id TEXT
);
CREATE TABLE IF NOT EXISTS audit_findings (
  audit_id TEXT NOT NULL, number INTEGER NOT NULL, verdict_id TEXT NOT NULL, position INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'open', claim TEXT, contested_at REAL, evidence TEXT, quote_from TEXT, quote TEXT,
  decided_at REAL, issue_entry INTEGER, PRIMARY KEY (audit_id, number));
CREATE TABLE IF NOT EXISTS cards (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  session_id TEXT,
  criterion TEXT NOT NULL,
  stage TEXT NOT NULL,
  question TEXT NOT NULL,
  choices TEXT NOT NULL,
  status TEXT NOT NULL,
  batch TEXT NOT NULL,
  outcome TEXT,
  created_at REAL NOT NULL,
  answered_at REAL,
  findings TEXT
);
CREATE TABLE IF NOT EXISTS audit_gaps (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  card_id TEXT NOT NULL,
  criterion TEXT NOT NULL,
  stage TEXT NOT NULL,
  note TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_gaps_audit ON audit_gaps(audit_id);
CREATE TABLE IF NOT EXISTS tier_decisions (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  tier TEXT NOT NULL,
  reasons TEXT NOT NULL,
  files TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS auditors (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  role TEXT NOT NULL,
  agent_id TEXT NOT NULL,
  ability TEXT NOT NULL,
  model TEXT NOT NULL,
  family TEXT,
  created_at REAL NOT NULL,
  UNIQUE(audit_id, role)
);
CREATE TABLE IF NOT EXISTS evidence (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  criterion TEXT NOT NULL,
  evidence TEXT NOT NULL,
  checks TEXT,
  created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS amendments (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  found TEXT NOT NULL,
  why TEXT NOT NULL,
  alternatives TEXT NOT NULL,
  criteria TEXT,
  status TEXT NOT NULL,
  card_id TEXT,
  approver TEXT,
  reason TEXT,
  created_at REAL NOT NULL,
  decided_at REAL
);
CREATE INDEX IF NOT EXISTS audits_task ON audits(task_id);
CREATE INDEX IF NOT EXISTS amendments_audit ON amendments(audit_id);
CREATE INDEX IF NOT EXISTS amendments_card ON amendments(card_id);
CREATE INDEX IF NOT EXISTS cards_audit ON cards(audit_id,status);
CREATE TABLE IF NOT EXISTS feedback (
  id TEXT PRIMARY KEY,
  cause TEXT NOT NULL,
  area TEXT NOT NULL,
  title TEXT NOT NULL,
  occurrences INTEGER NOT NULL,
  issue_entry INTEGER,
  status TEXT NOT NULL,
  created_at REAL NOT NULL,
  updated_at REAL NOT NULL,
  UNIQUE(cause, area)
);
CREATE TABLE IF NOT EXISTS feedback_occurrences (
  id TEXT PRIMARY KEY,
  feedback_id TEXT NOT NULL REFERENCES feedback(id),
  audit_id TEXT NOT NULL REFERENCES audits(id),
  criterion TEXT NOT NULL,
  note TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS tracker_summaries (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL,
  agent_id TEXT,
  window_days INTEGER NOT NULL,
  metrics_digest TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS feedback_deliveries (
  occurrence_id TEXT PRIMARY KEY REFERENCES feedback_occurrences(id),
  issue_entry INTEGER NOT NULL,
  delivered_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS verdict_deliveries (
  verdict_id TEXT PRIMARY KEY REFERENCES verdicts(id),
  delivered_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS accuracy (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  kind TEXT NOT NULL,
  criterion TEXT,
  note TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS evidence_audit ON evidence(audit_id,criterion);
CREATE INDEX IF NOT EXISTS feedback_occurrences_feedback ON feedback_occurrences(feedback_id);
CREATE INDEX IF NOT EXISTS accuracy_audit ON accuracy(audit_id);
CREATE TABLE IF NOT EXISTS second_auditor_plans (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  model TEXT NOT NULL,
  family TEXT NOT NULL,
  same_family INTEGER NOT NULL,
  warning TEXT,
  created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS second_auditor_plans_audit ON second_auditor_plans(audit_id);
CREATE TABLE IF NOT EXISTS shadow_controls (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  control TEXT NOT NULL,
  triggered INTEGER NOT NULL,
  detail TEXT NOT NULL,
  auditor_verdict TEXT NOT NULL,
  agreed INTEGER NOT NULL,
  created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS shadow_controls_audit ON shadow_controls(audit_id);
CREATE TABLE IF NOT EXISTS auditor_launches (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  role TEXT NOT NULL,
  stage TEXT NOT NULL,
  agent_id TEXT NOT NULL,
  user_id TEXT,
  kind TEXT NOT NULL,
  message TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  session_id TEXT,
  model TEXT,
  family TEXT,
  created_at REAL NOT NULL,
  deadline_at REAL,
  acknowledged_at REAL,
  finished_at REAL,
  builder_session_id TEXT,
  not_before REAL,
  waits_build INTEGER
);
CREATE INDEX IF NOT EXISTS auditor_launches_status ON auditor_launches(status);
"""


# The docs pages that describe a change, for the auditor's brief.
import fnmatch as _fnmatch
import pathlib as _pathlib


def _docs_covers(page):
    """The covers patterns in a docs page's front matter, or an empty list."""
    try:
        text = page.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return []
    if not text.startswith("---\n"):
        return []
    head = text[4:].split("\n---", 1)[0]
    for line in head.splitlines():
        if line.startswith("covers:"):
            return [item.strip() for item in line[7:].split(",") if item.strip()]
    return []


def docs_covering(changed_paths, docs_root):
    """The docs pages whose covers front matter matches a changed code path (docs paths never match)."""
    paths = [p[3:] if p.startswith("v3/") else p for p in changed_paths if isinstance(p, str)]
    paths = [p for p in paths if not p.startswith("docs/")]
    root = _pathlib.Path(docs_root)
    found = []
    for page in sorted(root.rglob("*.md")):
        patterns = _docs_covers(page)
        if any(_fnmatch.fnmatchcase(path, pattern) for path in paths for pattern in patterns):
            found.append("docs/" + page.relative_to(root).as_posix())
    return found
