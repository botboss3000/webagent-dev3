"""Broker-owned build audit state: versioned intent, verdicts, cards and starting tier.

The broker is the only writer. Auditors supply findings and verdicts; builders supply
intent snapshots and card answers through the app. Nothing here calls a model.
"""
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
    "awaiting_user", "prebuild_hold", "stopped", "deployed", "postbuilding", "complete",
)
MAX_FIX_ROUNDS = 3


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
        output.append({
            "criterion": criterion, "verdict": status, "evidence": evidence.strip(),
            "required_change": change.strip(), "user_input_needed": user_input,
        })
    return output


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
        self.db = sqlite3.connect(self.path, timeout=30)
        self.db.row_factory = sqlite3.Row
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.executescript(SCHEMA)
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

    def snapshot_intent(self, audit_id, raw_messages, task_list):
        """Save the builder's raw messages and task list as the next intent draft."""
        row = self._audit(audit_id)
        if row["state"] != "intent_draft":
            raise AuditError("intent may be snapshotted only before it is frozen")
        if not isinstance(raw_messages, list) or not raw_messages:
            raise AuditError("intent snapshot needs the user's raw messages")
        if not isinstance(task_list, dict):
            raise AuditError("intent snapshot needs the builder task list")
        with self.db:
            self.db.execute(
                "UPDATE audits SET raw_messages=?,task_list=?,updated_at=? WHERE id=?",
                (_canonical(raw_messages), _canonical(task_list), _now(), audit_id),
            )
        return self.snapshot(audit_id)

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

    def start_build(self, audit_id):
        """Build starts only after the intent record is frozen."""
        row = self._audit(audit_id)
        if row["state"] != "intent_frozen":
            raise AuditError("build starts once intent is frozen, from intent_frozen only")
        with self.db:
            self.db.execute("UPDATE audits SET state='building',updated_at=? WHERE id=?", (_now(), audit_id))
        return self.snapshot(audit_id)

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

    def record_verdict(self, audit_id, stage, auditor, verdict, findings, *, timed_out=False):
        """Apply a pre-build or post-build verdict mapped to frozen criteria."""
        if stage not in ("pre", "post"):
            raise AuditError("stage must be pre or post")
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
            state = "prebuild_passed" if stage == "pre" else "complete"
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
        for cid in opened_cards:
            self.open_card(audit_id, cid, stage, "Maximum fix rounds reached; decide how to continue.",
                           ["Proceed on best guess", "Stop this change"])
        return {"audit": self.snapshot(audit_id), "cards_for_user": opened_cards}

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
        with self.db:
            self.db.execute(
                "UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                (outcome, _now(), card_id),
            )
            self.db.execute("UPDATE audits SET updated_at=? WHERE id=?", (_now(), row["audit_id"]))
        return self.card(card_id)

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

    def deployment_allowed(self, audit_id):
        """Deploy only after a pre-build pass; an open ask or revise holds it."""
        row = self._audit(audit_id)
        return row["state"] == "prebuild_passed"

    def before_deploy(self, audit_id):
        """Broker gate: refuse deployment until the persisted pre-build verdict is pass."""
        if not self.deployment_allowed(audit_id):
            state = self._audit(audit_id)["state"]
            raise AuditError("pre-build audit has not passed (state " + state + "); deployment held")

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
            "rounds": json.loads(row["rounds"]),
            "created_at": row["created_at"], "updated_at": row["updated_at"],
        }


def _card_view(row):
    return {
        "id": row["id"], "audit_id": row["audit_id"], "session_id": row["session_id"],
        "criterion": row["criterion"], "stage": row["stage"], "question": row["question"],
        "choices": json.loads(row["choices"]), "status": row["status"],
        "batch": row["batch"], "outcome": json.loads(row["outcome"]) if row["outcome"] else None,
        "created_at": row["created_at"], "answered_at": row["answered_at"],
    }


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
CREATE TABLE IF NOT EXISTS tier_decisions (
  id TEXT PRIMARY KEY,
  audit_id TEXT NOT NULL REFERENCES audits(id),
  tier TEXT NOT NULL,
  reasons TEXT NOT NULL,
  files TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS audits_task ON audits(task_id);
CREATE INDEX IF NOT EXISTS cards_audit ON cards(audit_id,status);
"""
