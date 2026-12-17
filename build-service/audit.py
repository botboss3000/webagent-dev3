"""Broker-owned build audit state: versioned intent, verdicts, cards and starting tier.

The broker is the only writer. Auditors supply findings and verdicts; builders supply
intent snapshots and card answers through the app. Nothing here calls a model.
"""
import hashlib
import json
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
AUDITOR_ROLES = ("prebuild", "postbuild", "second")
AUDITOR_ABILITIES = {
    "prebuild": "prebuild_audit", "postbuild": "postbuild_audit", "second": "postbuild_audit",
}
# Every tier gives an auditor the same time: the broker's park_after_minutes (default 15). The host
# sets these before each launch (Broker._audit_enqueue_launch); this is the default until then.
AUDITOR_TIMEOUT_SECONDS = dict.fromkeys(TIERS, 900)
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
TRACKER_WINDOWS = (7, 30, 90, 365)
ACCURACY_KINDS = ("user_override", "bug_after_pass")
SHADOW_CONTROLS = ("path_rules", "permission_detectors", "coverage_gate", "diff_size_limit")
SHADOW_DIFF_LIMIT = 400
SHADOW_COVERAGE_MIN = 0.6
PERMISSION_PATTERNS = (
    re.compile(r"\bis_admin\b"), re.compile(r"\bcan_manage\b"),
    re.compile(r"\bhas_permission\b"), re.compile(r"\bcheck_access\b"),
    re.compile(r"\brequire_auth\b"), re.compile(r"\bPermission::"),
    re.compile(r"\b(?:allowed_)?roles?\b"),
)
PREBUILD_AUDITOR_INSTRUCTIONS = (
    "You are the pre-build auditor for WebAgent v3. You read and judge only: never edit source, "
    "tests, prompts, task lists or files, and never run write commands. The broker gives you the "
    "raw user request, the builder's task list and the frozen intent criteria before the change "
    "is deployed. Validate every criterion against the raw user request; the raw request wins. "
    "Judge whether the planned change and the build's verification steps will satisfy each "
    "criterion. You may raise the starting tier with a reason, never lower it. Call "
    "prebuild_audit_verdict with the criteria, your verdict (pass, revise, ask or stop) and "
    "findings. Each finding names one criterion id and gives its verdict (met, partly, not met, "
    "unclear or out of scope), evidence, required_change and user_input_needed. Never talk to "
    "the builder and never relay card wording; the broker routes audit cards to the user."
)
POSTBUILD_AUDITOR_INSTRUCTIONS = (
    "You are the post-build auditor for WebAgent v3. You read and judge only: never edit source, "
    "tests, prompts, task lists or files, and never run write commands. The broker gives you the "
    "frozen intent criteria, the builder's evidence and the deployed change. Judge every criterion "
    "independently; the raw user request wins over the builder's summary. When the builder's "
    "evidence is weak, run your own read-only checks. Call postbuild_audit_verdict with the "
    "criteria, your verdict (pass, revise, ask or stop) and findings. Each finding names one "
    "criterion id and gives its verdict (met, partly, not met, unclear or out of scope), evidence, "
    "required_change and user_input_needed. Never talk to the builder and never relay card "
    "wording; the broker routes audit cards to the user."
)
SECOND_AUDITOR_INSTRUCTIONS = (
    "You are the second auditor for WebAgent v3, used only on high-tier builds. You read and "
    "judge only: never edit source, tests, prompts, task lists or files, and never run write "
    "commands. Check the running deployed result black-box: exercise the running app or staging "
    "with read-only checks and judge what a user would observe, not the diff. Judge every "
    "criterion in the frozen intent record independently; the raw user request wins over the "
    "builder's summary and the first auditor's findings. Call postbuild_audit_verdict with the "
    "criteria, your verdict (pass, revise, ask or stop) and findings. Each finding names one "
    "criterion id and gives its verdict (met, partly, not met, unclear or out of scope), "
    "evidence, required_change and user_input_needed. Never talk to the builder and never "
    "relay card wording; the broker routes audit cards to the user."
)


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


def _validate_findings(findings, criteria):
    ids = {item["id"] for item in criteria}
    if not isinstance(findings, list) or not findings:
        raise AuditError("a verdict needs at least one finding")
    output = []
    for item in findings:
        if not isinstance(item, dict):
            raise AuditError("each finding must be an object")
        criterion = item.get("criterion")
        if criterion not in ids:
            raise AuditError("finding criterion must name a criterion in the frozen intent record")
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
        output.append(row)
    return output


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
        # The broker opens the store on first use in one request thread and serves later
        # requests from others, always under its own lock, so the connection is shared.
        self.db = sqlite3.connect(self.path, timeout=30, check_same_thread=False)
        self.db.row_factory = sqlite3.Row
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.executescript(SCHEMA)
        # Added after the first release: the inputs digest the pre-build auditor was given.
        columns = {row[1] for row in self.db.execute("PRAGMA table_info(audits)")}
        if "audited_inputs" not in columns:
            self.db.execute("ALTER TABLE audits ADD COLUMN audited_inputs TEXT")
        # Added for parked releases: the inputs digest that received the latest pre-build revise verdict.
        if "revise_inputs" not in columns:
            self.db.execute("ALTER TABLE audits ADD COLUMN revise_inputs TEXT")
        # Added for request naming: the labels a finish cited, its stage text and the uncited requests.
        for column in ("cited_requests", "part", "other_requests"):
            if column not in columns:
                self.db.execute("ALTER TABLE audits ADD COLUMN " + column + " TEXT")
        # Added after the first release: the builder session each auditor chat nests under.
        launch_columns = {row[1] for row in self.db.execute("PRAGMA table_info(auditor_launches)")}
        if "builder_session_id" not in launch_columns:
            self.db.execute("ALTER TABLE auditor_launches ADD COLUMN builder_session_id TEXT")
        self.db.commit()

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
            "SELECT id FROM audits WHERE task_id=? AND state NOT IN ('complete','stopped')",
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

    def latest_for_task(self, task_id):
        """The newest audit snapshot for one broker task, or None."""
        row = self.db.execute(
            "SELECT id FROM audits WHERE task_id=? ORDER BY created_at DESC,id DESC LIMIT 1",
            (str(task_id),),
        ).fetchone()
        return self.snapshot(row["id"]) if row is not None else None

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

    def snapshot_intent(self, audit_id, raw_messages, task_list, cited=(), part="", others=()):
        """Save the builder's raw messages, task list, cited labels, stage part and uncited requests as the next intent draft."""
        row = self._audit(audit_id)
        if row["state"] != "intent_draft":
            raise AuditError("intent may be snapshotted only before it is frozen")
        if not isinstance(raw_messages, list) or not raw_messages:
            raise AuditError("intent snapshot needs the user's raw messages")
        if not isinstance(task_list, dict):
            raise AuditError("intent snapshot needs the builder task list")
        with self.db:
            self.db.execute(
                "UPDATE audits SET raw_messages=?,task_list=?,cited_requests=?,part=?,other_requests=?,updated_at=? WHERE id=?",
                (_canonical(raw_messages), _canonical(task_list), _canonical(list(cited or [])),
                 part or "", _canonical(list(others or [])), _now(), audit_id),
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
        }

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

    def bind_inputs(self, audit_id, inputs):
        """Tie the pre-build audit to the exact inputs a release job carries.

        Returns True when the pre-build auditor must run (again) on these inputs: the audit is
        revising, or it was building or had passed on a different digest (the builder reopened
        and changed the task after the verdict). A changed digest sends a passed audit back to
        revising, so the final revision is the one audited."""
        row = self._audit(audit_id)
        state, audited = row["state"], row["audited_inputs"]
        if state == "revising" and inputs and self._revise_key(audit_id, inputs) == row["revise_inputs"]:
            raise AuditError("No changes since the revise verdict; address its findings first: change the "
                             "task, or record new evidence with build_work action=evidence, then finish again")
        if state == "revising":
            rerun = True
        elif state in ("building", "prebuild_passed"):
            rerun = bool(inputs) and audited is not None and audited != inputs
        else:
            return False
        with self.db:
            self.db.execute(
                "UPDATE audits SET state=?,audited_inputs=?,updated_at=? WHERE id=?",
                ("revising" if rerun and state == "prebuild_passed" else state,
                 inputs or audited, _now(), audit_id))
        return rerun

    def mark_deployed(self, audit_id, job_id=None):
        """Move a pre-build-passed audit to deployed, where post-build auditing applies."""
        row = self._audit(audit_id)
        if row["state"] != "prebuild_passed":
            raise AuditError("only a passed pre-build audit may enter deployment")
        with self.db:
            self.db.execute(
                "UPDATE audits SET state='deployed',job_id=COALESCE(?,job_id),updated_at=? WHERE id=?",
                (job_id, _now(), audit_id),
            )
        return self.snapshot(audit_id)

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

    def _revise_key(self, audit_id, inputs):
        """The inputs digest plus the builder's evidence count, so new evidence after a revise counts as a change."""
        count = self.db.execute("SELECT COUNT(*) FROM evidence WHERE audit_id=?", (audit_id,)).fetchone()[0]
        return (inputs or "") + "#" + str(count)

    def revise_findings(self, audit_id):
        """The latest pre-build revise verdict's unmet findings and required changes, as text for the builder."""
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
                line += " Required change: " + str(item["required_change"])[:600]
            lines.append(line)
        return "\n".join(lines[:20])

    def evidence(self, audit_id):
        rows = self.db.execute(
            "SELECT * FROM evidence WHERE audit_id=? ORDER BY created_at,id", (audit_id,)
        )
        return [_evidence_view(row) for row in rows]

    def start_postbuild(self, audit_id):
        """Open post-build audit once every criterion has evidence and an auditor is bound."""
        row = self._audit(audit_id)
        if row["state"] != "deployed":
            raise AuditError("post-build audit starts after deployment, from deployed only")
        if not any(item["role"] == "postbuild" for item in self.auditors(audit_id)):
            raise AuditError("register the postbuild auditor before starting post-build audit")
        if row["tier"] == "high" and not any(
            item["role"] == "second" for item in self.auditors(audit_id)
        ):
            raise AuditError(
                "register the second auditor for the high tier before starting post-build audit"
            )
        criteria = [item["id"] for item in self._version(audit_id)]
        have = {item["criterion"] for item in self.evidence(audit_id)}
        missing = [cid for cid in criteria if cid not in have]
        if missing:
            raise AuditError("builder evidence is missing for criteria: " + ", ".join(missing))
        with self.db:
            self.db.execute(
                "UPDATE audits SET state='postbuilding',updated_at=? WHERE id=?", (_now(), audit_id)
            )
        return self.snapshot(audit_id)

    def plan_second_auditor(self, audit_id, candidates):
        """Pick the high tier's second auditor model from another family, or fall back with a warning."""
        row = self._audit(audit_id)
        if row["tier"] != "high":
            raise AuditError("the second auditor is required only for the high tier")
        if not isinstance(candidates, list) or not candidates:
            raise AuditError("second auditor planning needs frontier model candidates")
        checked = []
        for item in candidates:
            if not isinstance(item, dict):
                raise AuditError("each second auditor candidate must be an object")
            model = item.get("model")
            family = item.get("family")
            if not isinstance(model, str) or not model.strip():
                raise AuditError("a second auditor candidate needs a model")
            if not isinstance(family, str) or not family.strip():
                raise AuditError("a second auditor candidate needs a model family")
            checked.append({"model": model.strip(), "family": family.strip()})
        primary = None
        for role in ("postbuild", "prebuild"):
            found = self.db.execute(
                "SELECT * FROM auditors WHERE audit_id=? AND role=?", (audit_id, role)
            ).fetchone()
            if found is not None:
                primary = _auditor_view(found)
                break
        primary_family = primary["family"] if primary and primary["family"] else None
        if primary_family is None:
            chosen = checked[0]
            same_family = False
            warning = None
        else:
            other = next((c for c in checked if c["family"] != primary_family), None)
            if other is not None:
                chosen = other
                same_family = False
                warning = None
            else:
                chosen = next(
                    (c for c in checked if primary is None or c["model"] != primary["model"]),
                    checked[0],
                )
                same_family = True
                warning = (
                    "only one frontier model family is connected (" + primary_family
                    + "); the second auditor falls back to " + chosen["model"]
                    + " in the same family"
                )
        plan = {
            "id": "plan-" + uuid.uuid4().hex[:12], "audit_id": audit_id,
            "model": chosen["model"], "family": chosen["family"],
            "same_family": same_family, "warning": warning, "created_at": _now(),
        }
        with self.db:
            self.db.execute(
                "INSERT INTO second_auditor_plans(id,audit_id,model,family,same_family,"
                "warning,created_at) VALUES(?,?,?,?,?,?,?)",
                (plan["id"], audit_id, plan["model"], plan["family"],
                 int(same_family), warning, plan["created_at"]),
            )
        return plan

    def second_auditor_plan(self, audit_id):
        """The latest recorded second auditor model choice and any fallback warning."""
        self._audit(audit_id)
        row = self.db.execute(
            "SELECT * FROM second_auditor_plans WHERE audit_id=? "
            "ORDER BY created_at DESC,id DESC LIMIT 1", (audit_id,)
        ).fetchone()
        return _second_plan_view(row) if row is not None else None

    def _launch_view(self, row):
        return {
            "id": row["id"], "audit_id": row["audit_id"], "role": row["role"],
            "stage": row["stage"], "agent_id": row["agent_id"], "user_id": row["user_id"],
            "kind": row["kind"], "message": row["message"], "status": row["status"],
            "session_id": row["session_id"], "model": row["model"], "family": row["family"],
            "created_at": row["created_at"], "deadline_at": row["deadline_at"],
            "acknowledged_at": row["acknowledged_at"], "finished_at": row["finished_at"],
            "builder_session_id": row["builder_session_id"],
        }

    def enqueue_launch(self, audit_id, role, agent_id, message, *, kind="launch",
                       user_id=None, timeout_seconds=None):
        """Queue one auditor session launch (or register-only lookup) for the app to deliver."""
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
        stage = {"prebuild": "pre", "postbuild": "post", "second": "second"}[role]
        timeout = AUDITOR_TIMEOUT_SECONDS[row["tier"]] if timeout_seconds is None else timeout_seconds
        now = _now()
        launch_id = "launch-" + uuid.uuid4().hex[:12]
        with self.db:
            self.db.execute(
                "INSERT INTO auditor_launches(id,audit_id,role,stage,agent_id,user_id,kind,"
                "message,status,created_at,deadline_at,builder_session_id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                (launch_id, audit_id, role, stage, agent_id.strip(), user_id, kind,
                 (message or "").strip(), "pending", now,
                 now + timeout if kind == "launch" else None, row["session_id"]),
            )
        return self.launch_view(launch_id)

    def launch_view(self, launch_id):
        row = self._row("auditor_launches", "id", launch_id)
        if row is None:
            raise AuditError("unknown auditor launch")
        return self._launch_view(row)

    def pending_launches(self):
        """Auditor launches the app still has to deliver, oldest first."""
        rows = self.db.execute(
            "SELECT * FROM auditor_launches WHERE status='pending' ORDER BY created_at,id"
        )
        return [self._launch_view(row) for row in rows]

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
        if row["role"] == "second" and self._audit(row["audit_id"])["tier"] == "high":
            self.plan_second_auditor(
                row["audit_id"], [{"model": model.strip(), "family": (family or model).strip()}]
            )
        now = _now()
        status = "launched" if row["kind"] == "launch" else "done"
        with self.db:
            self.db.execute(
                "UPDATE auditor_launches SET status=?,session_id=?,model=?,family=?,"
                "acknowledged_at=?,finished_at=? WHERE id=?",
                (status, session_id, model.strip(), family.strip() if family else None,
                 now, now if status == "done" else None, launch_id),
            )
        return self.launch_view(launch_id)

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
        asked = ([item for item in checked if item["verdict"] == "unclear" or item.get("user_input_needed")]
                 or checked[:1])
        opened = []
        for item in asked:
            question = (item.get("evidence") or item.get("required_change")
                        or "The auditor needs your answer on this criterion.")
            self.open_card(audit_id, item["criterion"], stage, question[:200],
                           ["Proceed on best guess", "Revise", "Stop this change"])
            opened.append(item["criterion"])
        return opened

    def _recover_asks(self):
        """Give an audit left awaiting the user without an open card the cards its latest ask verdict needed."""
        recovered = []
        rows = self.db.execute(
            "SELECT id FROM audits WHERE state='awaiting_user' AND NOT EXISTS "
            "(SELECT 1 FROM cards WHERE cards.audit_id=audits.id AND cards.status='open')"
        ).fetchall()
        for row in rows:
            latest = self.db.execute(
                "SELECT stage,findings FROM verdicts WHERE audit_id=? AND verdict='ask' "
                "ORDER BY created_at DESC LIMIT 1",
                (row["id"],),
            ).fetchone()
            if latest is None:
                continue
            stage = "post" if latest["stage"] in ("post", "second") else "pre"
            for criterion in self._open_ask_cards(row["id"], stage, json.loads(latest["findings"])):
                recovered.append({"audit_id": row["id"], "criterion": criterion})
        return recovered

    def sweep_timeouts(self, now=None):
        """Apply the timeout policy to auditor launches past their deadline."""
        now = _now() if now is None else now
        rows = self.db.execute(
            "SELECT * FROM auditor_launches WHERE kind='launch' "
            "AND status IN ('pending','launched') AND deadline_at IS NOT NULL AND deadline_at<=?",
            (now,),
        ).fetchall()
        expired = []
        for row in rows:
            try:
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
            chosen = "Proceed on best guess" if row["batch"] == "stage" else None
            note = (
                "low tier proceeded on its best guess without a user answer"
                if row["batch"] == "stage"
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
            if row["batch"] == "stage":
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

    def record_verdict(self, audit_id, stage, auditor, verdict, findings, *, timed_out=False):
        """Apply a pre-build, post-build or second-auditor verdict mapped to frozen criteria."""
        if stage not in ("pre", "post", "second"):
            raise AuditError("stage must be pre, post or second")
        if verdict not in VERDICTS:
            raise AuditError("verdict must be pass, revise, ask or stop")
        if not isinstance(auditor, str) or not auditor.strip():
            raise AuditError("a verdict needs an auditor")
        row = self._audit(audit_id)
        criteria = self._version(audit_id)
        checked = _validate_findings(findings, criteria)
        round_counts = json.loads(row["rounds"])
        if stage == "pre" and row["state"] not in ("intent_frozen", "building", "revising", "awaiting_user", "prebuild_hold"):
            raise AuditError("pre-build verdict is not valid in state " + row["state"])
        if stage == "post" and row["state"] not in ("deployed", "postbuilding", "revising"):
            raise AuditError("post-build verdict is not valid in state " + row["state"])
        if stage == "second" and row["state"] != "second_review":
            raise AuditError(
                "second auditor verdict is valid only after the post-build auditor passes on the high tier"
            )
        if timed_out:
            if row["tier"] == "low":
                verdict = "pass"
                checked = [{
                    "criterion": criteria[0]["id"], "verdict": "unclear",
                    "evidence": "auditor timed out; low tier proceeds on the timeout policy",
                    "required_change": "", "user_input_needed": False,
                }]
            else:
                verdict = "ask"
        opened_cards = []
        state = row["state"]
        if verdict == "pass":
            if stage == "pre":
                state = "prebuild_passed"
            elif stage == "post" and row["tier"] == "high":
                state = "second_review"
            else:
                state = "complete"
        elif verdict == "stop":
            state = "stopped"
        elif verdict == "ask":
            state = "awaiting_user"
        else:
            for item in checked:
                if item["verdict"] == "not met" and item["required_change"]:
                    cid = item["criterion"]
                    round_counts[cid] = round_counts.get(cid, 0) + 1
                    if round_counts[cid] > MAX_FIX_ROUNDS:
                        opened_cards.append(cid)
            state = "revising"
        now = _now()
        with self.db:
            if stage == "pre" and verdict == "revise":
                self.db.execute("UPDATE audits SET revise_inputs=? WHERE id=?",
                                (self._revise_key(audit_id, row["audited_inputs"]), audit_id))
            self.db.execute(
                "INSERT INTO verdicts(id,audit_id,stage,auditor,verdict,findings,timed_out,created_at) "
                "VALUES(?,?,?,?,?,?,?,?)",
                ("ver-" + uuid.uuid4().hex[:12], audit_id, stage, auditor.strip(), verdict,
                 _canonical(checked), int(bool(timed_out)), now),
            )
            self.db.execute(
                "UPDATE audits SET state=?,rounds=?,updated_at=?,prebuild_verdict=CASE WHEN ?='pre' "
                "THEN ? ELSE prebuild_verdict END,postbuild_verdict=CASE WHEN ?='post' THEN ? ELSE "
                "postbuild_verdict END WHERE id=?",
                (state, _canonical(round_counts), now, stage, verdict, stage, verdict, audit_id),
            )
        card_stage = "post" if stage == "second" else stage
        for cid in opened_cards:
            self.open_card(audit_id, cid, card_stage,
                           "Maximum fix rounds reached; decide how to continue.",
                           ["Proceed on best guess", "Stop this change"])
        ask_cards = self._open_ask_cards(audit_id, card_stage, checked) if verdict == "ask" and not timed_out else []
        return {"audit": self.snapshot(audit_id), "cards_for_user": opened_cards + ask_cards,
                "findings": checked}

    def record_timeout(self, audit_id, stage, auditor):
        """Apply the auditor timeout policy: low tier passes, normal and high hold for the user."""
        row = self._audit(audit_id)
        criteria = self._version(audit_id)
        low = row["tier"] == "low"
        findings = [{
            "criterion": criteria[0]["id"], "verdict": "unclear",
            "evidence": "auditor timed out; " + (
                "low tier proceeds on the timeout policy" if low
                else "normal or high tier holds the verdict"
            ),
            "required_change": "", "user_input_needed": not low,
        }]
        result = self.record_verdict(
            audit_id, stage, auditor, "pass" if low else "ask", findings, timed_out=True
        )
        if not low:
            # Normal and high tier hold for the user: give them a card to answer.
            self.open_card(audit_id, criteria[0]["id"], "pre" if stage == "pre" else "post",
                           "The auditor did not answer in time; decide how to continue.",
                           ["Proceed on best guess", "Stop this change"])
            result["audit"] = self.snapshot(audit_id)
        return result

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
        card_id = "card-" + uuid.uuid4().hex[:12]
        now = _now()
        with self.db:
            self.db.execute(
                "INSERT INTO cards(id,audit_id,session_id,criterion,stage,question,choices,status,"
                "batch,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                (card_id, audit_id, row["session_id"], criterion, stage, question.strip(),
                 _canonical(checked), "open", batch, now),
            )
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
        if row["batch"] == "stage":
            self._apply_stage_card_answer(row, choice)
        return self.card(card_id)

    def _apply_stage_card_answer(self, row, choice):
        """Apply a round-limit card answer: proceed to deploy or stop the change."""
        audit_id = row["audit_id"]
        now = _now()
        if choice == "Stop this change":
            with self.db:
                self.db.execute(
                    "UPDATE audits SET state='stopped',updated_at=? WHERE id=?", (now, audit_id)
                )
            return
        if choice != "Proceed on best guess":
            return
        others = self.db.execute(
            "SELECT 1 FROM cards WHERE audit_id=? AND status='open' AND id<>? LIMIT 1",
            (audit_id, row["id"]),
        ).fetchone()
        if others is not None:
            return
        state = "prebuild_passed" if row["stage"] == "pre" else "complete"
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

    def deploy_gate(self, audit_id):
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
        if state == "prebuild_passed":
            return {
                "decision": "allow", "deploy": True, "cancel_job": False,
                "reason": "pre-build audit passed",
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
            # A re-audit is running (changed inputs or a fix round): wait for its verdict
            # instead of failing the job as if the auditor had already asked for changes.
            return {
                "decision": "hold", "deploy": False, "cancel_job": False,
                "reason": "pre-build auditor is reviewing the latest inputs; deployment held",
            }
        if state == "revising":
            findings = self.revise_findings(audit_id)
            reason = "pre-build audit asked for changes; let the compile finish and reuse it"
            if findings:
                reason += (". Findings:\n" + findings + "\nAddress them (change the task, or record evidence "
                           "with build_work action=evidence), then finish again.")
            return {"decision": "revise", "deploy": False, "cancel_job": False, "reason": reason}
        if state in ("awaiting_user", "prebuild_hold"):
            return {
                "decision": "hold", "deploy": False, "cancel_job": False,
                "reason": "pre-build audit is waiting for the user; deployment held",
            }
        return {
            "decision": "hold", "deploy": False, "cancel_job": False,
            "reason": "pre-build audit has not passed (state " + state + "); deployment held",
        }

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
        """Group a finding's root cause and area into one Issue draft or add an occurrence."""
        self._audit(audit_id)
        criteria = self._version(audit_id)
        if criterion not in {item["id"] for item in criteria}:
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
        item = self.feedback_item(feedback_id)
        if item["issue_entry"]:
            request = {
                "action": "occurrence", "entry": item["issue_entry"],
                "note": (cause + " / " + area + (": " + note if note else ""))[:2000],
            }
            action = "occurrence"
        else:
            request = {
                "action": "submit", "kind": "improvement", "feature": area, "title": item["title"],
                "proposed_change": "Fix the recurring audit root cause '" + cause + "' in " + area + ".",
                "benefit": "A finding with root cause '" + cause + "' in " + area + " stops recurring.",
            }
            action = "submit"
        return {
            "feedback": item, "action": action, "issue_request": request,
            "labels": [FEEDBACK_LABEL],
        }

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
        """Group every finding that names a root cause (all but `met`) into audit feedback."""
        recorded = []
        for item in findings:
            if item.get("cause") and item.get("verdict") != "met":
                recorded.append(self.record_audit_feedback(
                    audit_id, item["criterion"], item["cause"], item["area"],
                    item.get("evidence", "")[:2000],
                ))
        return recorded

    def pending_feedback(self):
        """Feedback the app still has to file: one Issue per unlinked record (from its first
        occurrence) and one Issue occurrence for each later occurrence once the record is linked."""
        rows = self.db.execute(
            "SELECT o.id AS occurrence_id, o.note, o.created_at, f.* FROM feedback_occurrences o "
            "JOIN feedback f ON f.id=o.feedback_id "
            "LEFT JOIN feedback_deliveries d ON d.occurrence_id=o.id "
            "WHERE d.occurrence_id IS NULL ORDER BY o.created_at,o.id"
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
                    "proposed_change": "Fix the recurring audit root cause '" + row["cause"]
                                       + "' in " + row["area"] + ".",
                    "benefit": "A finding with root cause '" + row["cause"] + "' in "
                               + row["area"] + " stops recurring.",
                    "error_signature": signature,
                }
            pending.append({
                "feedback_id": row["id"], "occurrence_id": row["occurrence_id"],
                "labels": [FEEDBACK_LABEL], "issue_request": request,
            })
        return pending

    def feedback_filed(self, occurrence_id, issue_entry):
        """The app filed one pending occurrence as Issue entry `issue_entry`: link the record
        on its first filing and mark the occurrence delivered."""
        row = self._row("feedback_occurrences", "id", occurrence_id)
        if row is None:
            raise AuditError("unknown audit feedback occurrence")
        if not isinstance(issue_entry, int) or isinstance(issue_entry, bool) or issue_entry < 1:
            raise AuditError("issue_entry must be a positive tracker entry number")
        if not self.feedback_item(row["feedback_id"])["issue_entry"]:
            self.link_feedback(row["feedback_id"], issue_entry)
        with self.db:
            self.db.execute(
                "INSERT OR IGNORE INTO feedback_deliveries(occurrence_id,issue_entry,delivered_at) "
                "VALUES(?,?,?)", (occurrence_id, issue_entry, _now()),
            )
        return self.feedback_item(row["feedback_id"])

    def pending_verdicts(self):
        """Post-build and second-auditor verdicts not yet delivered to the builder chat, oldest
        first, each with a short summary of its unmet or unclear findings."""
        rows = self.db.execute(
            "SELECT v.id, v.audit_id, v.stage, v.verdict, v.findings, a.session_id, a.state "
            "FROM verdicts v JOIN audits a ON a.id=v.audit_id "
            "LEFT JOIN verdict_deliveries d ON d.verdict_id=v.id "
            "WHERE v.stage IN ('post','second') AND d.verdict_id IS NULL "
            "AND a.session_id IS NOT NULL AND a.session_id<>'' ORDER BY v.created_at,v.id"
        ).fetchall()
        pending = []
        for row in rows:
            notes = []
            for item in json.loads(row["findings"] or "[]"):
                if item.get("verdict") != "met":
                    change = item.get("required_change") or item.get("evidence") or ""
                    notes.append(str(item.get("criterion")) + " " + str(item.get("verdict"))
                                 + (": " + change if change else ""))
            pending.append({
                "id": row["id"], "audit_id": row["audit_id"], "stage": row["stage"],
                "verdict": row["verdict"], "state": row["state"], "session_id": row["session_id"],
                "summary": "; ".join(notes)[:1200],
            })
        return pending

    def verdict_delivered(self, verdict_id):
        """Mark one post-build or second-auditor verdict delivered to the builder; repeats are no-ops."""
        row = self._row("verdicts", "id", verdict_id)
        if row is None or row["stage"] not in ("post", "second"):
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
        verdicts = count("SELECT COUNT(*) FROM verdicts")
        passes = count("SELECT COUNT(*) FROM verdicts WHERE verdict='pass'")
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
            "second_auditor_plan": self.second_auditor_plan(audit_id),
            "shadow_controls": self.shadow_controls(audit_id),
            "gaps": self.gaps(audit_id),
            "launch_sessions": [
                {"role": row["role"], "session_id": row["session_id"], "status": row["status"]}
                for row in self.db.execute(
                    "SELECT role,session_id,status FROM auditor_launches "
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

        verdicts = rows("SELECT * FROM verdicts WHERE audit_id IN ({ids}) ORDER BY created_at")
        launches = rows("SELECT * FROM auditor_launches WHERE audit_id IN ({ids}) AND kind='launch'")
        cards = rows("SELECT * FROM cards WHERE audit_id IN ({ids})")
        accuracy = rows("SELECT * FROM accuracy WHERE audit_id IN ({ids})")
        evidence = rows("SELECT audit_id,criterion FROM evidence WHERE audit_id IN ({ids})")
        by_audit = {row["id"]: row for row in audits}
        launch_by = {(row["audit_id"], row["agent_id"], row["stage"]): row for row in launches}
        stage_role = {"pre": "prebuild", "post": "postbuild", "second": "second"}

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
            if launch and launch["created_at"]:
                entry["seconds"].append(max(0.0, verdict["created_at"] - launch["created_at"]))
            findings = json.loads(verdict["findings"] or "[]")
            per_audit[verdict["audit_id"]]["verdicts"].append(verdict["stage"] + ":" + verdict["verdict"])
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
            for verdict in (v for v in verdicts if v["audit_id"] == aid):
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
        auditor_rows.sort(key=lambda row: (AUDITOR_ROLES.index(row["role"]), row["model"]))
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
        }
        # The digest names the data, not when it was read: the same records give the same digest.
        result["digest"] = hashlib.sha256(_canonical({k: v for k, v in result.items() if k != "generated_at"}).encode()).hexdigest()
        result["summary"] = self.latest_summary(window_days)
        return result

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
    """Evaluate the deterministic controls in shadow and report what each would flag."""
    if change is None:
        change = {}
    if not isinstance(change, dict):
        raise AuditError("shadow change must be an object")
    tier, _reasons, files = starting_tier(normalize_paths(paths))
    diff_text = change.get("diff_text", "")
    if not isinstance(diff_text, str):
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
    hits = []
    for pattern in PERMISSION_PATTERNS:
        hits.extend(match.group(0) for match in pattern.finditer(diff_text))
    permission_hits = sorted(set(hits))
    if diff_lines is None:
        size_detail = "no diff size reported"
    elif diff_lines > SHADOW_DIFF_LIMIT:
        size_detail = (
            str(diff_lines) + " changed lines exceed the " + str(SHADOW_DIFF_LIMIT)
            + " line limit"
        )
    else:
        size_detail = str(diff_lines) + " changed lines within the limit"
    if coverage is None:
        coverage_detail = "no coverage reported"
    elif coverage < SHADOW_COVERAGE_MIN:
        coverage_detail = "coverage " + str(coverage) + " below " + str(SHADOW_COVERAGE_MIN)
    else:
        coverage_detail = "coverage " + str(coverage) + " meets " + str(SHADOW_COVERAGE_MIN)
    return [
        {
            "control": "path_rules", "triggered": tier == "high",
            "detail": ("high-tier paths: " + ", ".join(files)) if tier == "high"
            else ("paths start at tier " + tier),
        },
        {
            "control": "permission_detectors", "triggered": bool(permission_hits),
            "detail": ("permission code: " + ", ".join(permission_hits)) if permission_hits
            else "no permission code detected",
        },
        {
            "control": "coverage_gate",
            "triggered": coverage is None or coverage < SHADOW_COVERAGE_MIN,
            "detail": coverage_detail,
        },
        {
            "control": "diff_size_limit",
            "triggered": diff_lines is None or diff_lines > SHADOW_DIFF_LIMIT,
            "detail": size_detail,
        },
    ]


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
        "instructions": PREBUILD_AUDITOR_INSTRUCTIONS,
        "tools": ["prebuild_audit_verdict"],
    },
    "postbuild": {
        "name": "Post-build Auditor",
        "description": "Separate auditor agent that judges the deployed change against the frozen intent record.",
        "instructions": POSTBUILD_AUDITOR_INSTRUCTIONS,
        "tools": ["postbuild_audit_verdict"],
    },
    "second": {
        "name": "Second Auditor",
        "description": "Second read-only auditor for high-tier builds that judges the running result black-box.",
        "instructions": SECOND_AUDITOR_INSTRUCTIONS,
        "tools": ["postbuild_audit_verdict"],
    },
}


def auditor_spec(role, model=None, family=None):
    """Describe the separate auditor agent for a role: identity, prompt and read-only tools."""
    if role not in AUDITOR_ROLES:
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


def assignments(path):
    """Read the live auditor assignment setting as role-to-agent ids, or None when the pipeline is off."""
    try:
        with open(path, encoding="utf-8") as stream:
            value = json.load(stream)
    except (OSError, ValueError):
        return None
    if not isinstance(value, dict):
        return None
    picked = {}
    for role in AUDITOR_ROLES:
        agent = value.get(role, "")
        if not isinstance(agent, str):
            return None
        picked[role] = agent.strip()
    if not picked["prebuild"]:
        return None
    return {role: (agent or None) for role, agent in picked.items()}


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
    if not isinstance(task_list, list):
        return []
    rows = [item for item in task_list if isinstance(item, dict) and isinstance(item.get("title"), str)]
    return ["- " + item["title"][:200] + " (" + str(item.get("status") or "open") + ")" for item in rows[:40]]


def auditor_message(role, audit_snapshot, raw_messages, criteria, *, changed_paths=(), evidence=None, note="",
                    other_requests=()):
    """The opening message for an auditor session: instructions, intent, change and evidence, then the raw request."""
    spec = auditor_spec(role)
    if not criteria:
        raise AuditError(NO_CRITERIA)
    record = audit_snapshot
    lines = [spec["instructions"], ""]
    lines.append("Role: " + spec["name"] + " (" + role + "). Audit " + record["id"]
                 + " for task " + record["task_id"] + ".")
    lines.append("Starting tier: " + record["tier"] + " ("
                 + "; ".join(record.get("tier_reasons") or []) + ").")
    lines.append("")
    lines.append("## Frozen intent record v" + str(record.get("intent_version") or 1))
    for item in criteria or []:
        lines.append("- [" + item["id"] + "] " + item["text"])
    others = [m.get("text") if isinstance(m, dict) else m for m in other_requests or []]
    others = [text.strip()[:500] for text in others if isinstance(text, str) and text.strip()][:12]
    if others:
        lines.append("")
        lines.append("## Other recent requests, not claimed by this task")
        lines.append("Not criteria. If one looks like a requirement this change forgot, say so as a finding; "
                     "it is not a failure by itself.")
        lines.extend("- " + text for text in others)
    lines.append("")
    lines.append("## Changed paths")
    # Broker archives name files under a virtual v3/ prefix; auditors read checkout paths.
    paths = [path[3:] if isinstance(path, str) and path.startswith("v3/") else path
             for path in changed_paths or []]
    lines.extend("- " + path for path in paths[:80])
    if not paths:
        lines.append("- (none reported)")
    if evidence:
        lines.append("")
        lines.append("## Builder verification evidence")
        for item in evidence:
            lines.append("- [" + item["criterion"] + "] " + item["evidence"])
            if item.get("checks"):
                lines.append("  checks: " + json.dumps(item["checks"], sort_keys=True)[:500])
    if isinstance(note, str) and note.strip():
        lines.extend(["", "## Diff summary", note.strip()[:6000]])
    tasks = _task_list_lines(record.get("task_list"))
    if tasks:
        lines.extend(["", "## Builder task list"])
        lines.extend(tasks)
    lines.extend(["", "Write your verdict by calling the " + spec["tools"][0]
                  + " tool with the criteria, verdict and findings.", ""])
    # The raw request comes last, each message capped, and only it is cut to fit the message limit,
    # so criteria, changed paths and evidence always reach the auditor whole.
    raw = ["## Raw user request (authoritative, each message capped at 1500 characters)"]
    for message in raw_messages or []:
        text = message.get("text") if isinstance(message, dict) else message
        if isinstance(text, str) and text.strip():
            raw.append("- " + text.strip()[:1500])
    head = "\n".join(lines)
    return head + "\n".join(raw)[:max(0, 20000 - len(head))]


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
  postbuild_verdict TEXT,
  rounds TEXT NOT NULL DEFAULT '{}',
  created_at REAL NOT NULL,
  updated_at REAL NOT NULL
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
  created_at REAL NOT NULL
);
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
  answered_at REAL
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
  builder_session_id TEXT
);
CREATE INDEX IF NOT EXISTS auditor_launches_status ON auditor_launches(status);
"""


# Docs reviewer launches: a queue beside the audit tables that is tied to no audit and never holds a build.
import fnmatch as _fnmatch
import json as _json
import pathlib as _pathlib
import sqlite3 as _sqlite3

DOCS_LAUNCH_KINDS = ("release", "daily")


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


def docs_review_message(kind, docs, paths, key):
    """The first message for a docs reviewer chat: after a release, or the daily follow-up run."""
    if kind == "daily":
        return (
            "You are the docs reviewer for WebAgent v3, on its daily run (" + key + "). Search the issue "
            "tracker for open follow-up issues in the docs feature. Fix each in one docs-only broker task "
            "(Markdown under docs/ only, never source, tests or prompts) and release it, then resolve the "
            "issues it fixed. Follow the docs_audit skill: say what the feature does, why, its limits and "
            "where the code is; no line numbers, pasted code or history. Do nothing when none are open."
        )
    return (
        "You are the docs reviewer for WebAgent v3. Release " + key + " has completed and changed: "
        + ", ".join(paths[:40]) + ". These docs cover those paths: " + ", ".join(docs) + ". You never "
        "hold or block a build and you edit nothing in this chat. For each doc, read it and the changed "
        "code, then call docs_audit_verdict. File one follow-up issue (feature docs) listing stale or "
        "missing text and every file and symbol pointer in 'Where the code is' that no longer exists."
    )


class DocsLaunchStore:
    """Queue of docs reviewer launches the app delivers; one row per release job or day."""

    def __init__(self, path):
        self.db = _sqlite3.connect(str(path), check_same_thread=False)
        self.db.row_factory = _sqlite3.Row
        with self.db:
            self.db.execute(
                "CREATE TABLE IF NOT EXISTS docs_launches ("
                "id TEXT PRIMARY KEY, kind TEXT NOT NULL, key TEXT NOT NULL, agent_id TEXT NOT NULL, "
                "docs TEXT NOT NULL, paths TEXT NOT NULL, message TEXT NOT NULL, status TEXT NOT NULL, "
                "session_id TEXT, model TEXT, created_at REAL NOT NULL, acknowledged_at REAL, "
                "UNIQUE(kind, key))"
            )

    @staticmethod
    def _view(row):
        return {
            "id": row["id"], "kind": row["kind"], "key": row["key"], "agent_id": row["agent_id"],
            "docs": _json.loads(row["docs"]), "paths": _json.loads(row["paths"]),
            "message": row["message"], "status": row["status"], "session_id": row["session_id"],
            "model": row["model"], "created_at": row["created_at"],
        }

    def enqueue(self, kind, key, agent_id, docs, paths, message):
        """Queue one launch; the same kind and key returns the existing row."""
        if kind not in DOCS_LAUNCH_KINDS:
            raise AuditError("docs launch kind must be release or daily")
        if not isinstance(key, str) or not key or not isinstance(agent_id, str) or not agent_id.strip():
            raise AuditError("a docs launch needs a key and the assigned docs agent id")
        if not isinstance(message, str) or not message.strip():
            raise AuditError("a docs launch needs the reviewer message")
        row = self.db.execute("SELECT * FROM docs_launches WHERE kind=? AND key=?", (kind, key)).fetchone()
        if row is None:
            with self.db:
                self.db.execute(
                    "INSERT INTO docs_launches(id,kind,key,agent_id,docs,paths,message,status,created_at) "
                    "VALUES(?,?,?,?,?,?,?,?,?)",
                    ("docs-" + uuid.uuid4().hex[:12], kind, key, agent_id.strip(),
                     _json.dumps(list(docs)), _json.dumps(list(paths)), message.strip(), "pending", _now()),
                )
            row = self.db.execute("SELECT * FROM docs_launches WHERE kind=? AND key=?", (kind, key)).fetchone()
        return self._view(row)

    def pending(self):
        """Docs launches the app has not delivered yet, oldest first."""
        rows = self.db.execute("SELECT * FROM docs_launches WHERE status='pending' ORDER BY created_at,id")
        return [self._view(row) for row in rows]

    def acknowledge(self, launch_id, session_id, model):
        """Record the chat the app started for a pending launch."""
        if not isinstance(session_id, str) or not session_id or not isinstance(model, str) or not model:
            raise AuditError("a docs launch acknowledgement needs session_id and model")
        with self.db:
            changed = self.db.execute(
                "UPDATE docs_launches SET status='launched',session_id=?,model=?,acknowledged_at=? "
                "WHERE id=? AND status='pending'", (session_id, model, _now(), launch_id),
            ).rowcount
        row = self.db.execute("SELECT * FROM docs_launches WHERE id=?", (launch_id,)).fetchone()
        if row is None or (not changed and row["status"] != "launched"):
            raise AuditError("unknown or unacknowledgeable docs launch")
        return self._view(row)
