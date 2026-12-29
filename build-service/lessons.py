"""Build lessons: hints shown to building sessions, their flags and suggested candidates.

A live settings file (`config/system/build-lessons.json`) holds lessons; the broker reads it on
each use.  This module has no broker state: `load`, `match`, the store and the candidate scan are
pure helpers, so a fault here can never fail a build.  The plan and terms are in
`docs/build-lessons.md`.
"""
from __future__ import annotations

import contextlib
import hashlib
import importlib.util
import json
import re
import sqlite3
import time
from pathlib import Path

MAX_ACTIVE = 60
MAX_HINT = 240
MAX_PATH = 240
MAX_PATTERN = 300
EDIT_LIMIT = 3
FAILURE_LIMIT = 2
REPLY_BYTES = 900
SHOWN_DAYS = 90
FLAG_AFTER_LESSON_DAYS = 90
CANDIDATE_DAYS = 180
CANDIDATE_WINDOW_SECONDS = 30 * 86400
EXCLUDED_FAILURE_KINDS = frozenset({"input-drift", "authority", "dependency"})
MOMENTS = ("edit", "failure")
STATES = ("active", "retired")
FLAG_STATES = ("open", "upheld", "rejected")
CANDIDATE_STATES = ("new", "lesson", "fixed", "ignored")

LESSONS_NOTE = ("Wrong or misleading? Flag it with build_work action=lesson_flag "
                "(or buildctl lessons --flag ID --reason \"...\" --proof job:ID).")
FLAGGED_TEXT = "reported as possibly wrong; check it before relying on it"

# The obvious ways a hint could weaken a check, audit, approval or safeguard.  The page and
# both validators refuse these; the user still reads every hint before it is active.
SKIP_PHRASES = (
    "skip the check", "skip a check", "skip checks",     "skip the test", "skip the tests", "skip tests",
    "skip testing", "skip the audit", "skip audit", "skip the review", "skip approval",
    "skip verification", "bypass the check", "bypass checks", "bypass the audit",
    "bypass approval", "bypass the review", "ignore the check", "ignore checks",
    "ignore the audit", "ignore the failure", "ignore failing tests", "disable the check",
    "disable checks", "disable the audit", "turn off the audit", "don't run the tests",
    "do not run the tests", "don't run tests", "do not run tests", "no need to test",
    "no need to run tests", "without running tests", "without tests", "waive the check",
)
SKIP_RE = re.compile(r"\b(?:" + "|".join(re.escape(phrase) for phrase in SKIP_PHRASES) + r")\b", re.I)
ID_RE = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
TOP_LEVEL = {"abilities", "brand", "build-service", "config", "crates", "docs", "plugins",
             "src", "tests", "tools", "web", "ui"}
LESSON_KEYS = frozenset({"id", "hint", "moments", "paths", "tests", "errors", "evidence",
                         "state", "retired_reason", "approved_by", "approved_at", "review_after"})
DOCUMENT_KEYS = frozenset({"_instructions", "enabled", "lessons"})


class LessonError(ValueError):
    """A lesson file or one of its entries breaks a rule."""


def hint_digest(hint):
    """Digest of the exact wording, so numbers for an old wording never count for a new one."""
    return hashlib.sha256(str(hint).encode("utf-8")).hexdigest()


def _skip_phrase(hint):
    found = SKIP_RE.search(hint or "")
    return found.group(0) if found else ""


def _broad_path(pattern):
    """Whether a glob is too broad to name the place where a mistake can happen."""
    p = pattern.strip()
    if not p or p.startswith("/") or ".." in p.split("/"):
        return True
    segments = p.split("/")
    if p in ("*", "**", "**/*", "*/*", "/*"):
        return True
    if segments[0] in ("*", "**") or segments[0].startswith("**"):
        return True
    if len(segments) == 1 and any(ch in p for ch in "*?["):
        return True
    # crates/**, config/* and similar pure top-level catch-alls.
    if len(segments) == 2 and segments[1] in ("*", "**") and not any(ch in segments[0] for ch in "*?["):
        return True
    return False


def _strings(value, name, limit, max_items=64):
    if not isinstance(value, list) or len(value) > max_items:
        raise LessonError(name + " must be a list of at most %d texts" % max_items)
    out = []
    for item in value:
        if not isinstance(item, str) or not item.strip() or len(item) > limit or "\x00" in item:
            raise LessonError(name + " entries must be non-empty texts of at most %d characters" % limit)
        out.append(item.strip())
    return out


def validate_lesson(entry, index=None):
    """Return a clean lesson entry, or raise LessonError naming the problem."""
    where = "lesson %s" % (index + 1 if index is not None else "entry")
    if not isinstance(entry, dict):
        raise LessonError(where + " must be an object")
    extra = set(entry) - LESSON_KEYS
    if extra:
        raise LessonError(where + " has unknown fields: " + ", ".join(sorted(map(str, extra))))
    lesson_id = entry.get("id")
    if not isinstance(lesson_id, str) or len(lesson_id) > 80 or not ID_RE.fullmatch(lesson_id):
        raise LessonError(where + ": id must be lowercase words with hyphens (a-z, 0-9 and -)")
    where = "lesson " + lesson_id
    hint = entry.get("hint")
    if not isinstance(hint, str) or not hint.strip():
        raise LessonError(where + ": hint must be a non-empty text")
    hint = hint.strip()
    if len(hint) > MAX_HINT:
        raise LessonError(where + ": hint is longer than %d characters" % MAX_HINT)
    if "\x00" in hint:
        raise LessonError(where + ": hint contains a NUL character")
    phrase = _skip_phrase(hint)
    if phrase:
        raise LessonError(where + ": hint must not tell a session to skip a check, audit, approval or safeguard (%r)" % phrase)
    state = entry.get("state", "active")
    if state not in STATES:
        raise LessonError(where + ": state must be active or retired")
    moments = entry.get("moments", ["failure"])
    if not isinstance(moments, list) or not 1 <= len(moments) <= len(MOMENTS) \
            or any(not isinstance(m, str) or m not in MOMENTS for m in moments) \
            or len(set(moments)) != len(moments):
        raise LessonError(where + ": moments must be a non-empty list from edit, failure")
    paths = _strings(entry.get("paths", []), where + ".paths", MAX_PATH)
    for pattern in paths:
        if _broad_path(pattern):
            raise LessonError(where + ": path %r is too broad (name a folder and a file type, not * or crates/**)" % pattern)
    tests = _strings(entry.get("tests", []), where + ".tests", MAX_PATTERN)
    errors = _strings(entry.get("errors", []), where + ".errors", MAX_PATTERN)
    if state == "active" and not (paths or tests or errors):
        raise LessonError(where + ": needs at least one of paths, tests or errors")
    evidence = _strings(entry.get("evidence", []), where + ".evidence", 300, 50)
    retired_reason = entry.get("retired_reason", "")
    if state == "retired":
        if not isinstance(retired_reason, str) or not 3 <= len(retired_reason.strip()) <= 500:
            raise LessonError(where + ": a retired lesson needs retired_reason (3-500 characters)")
        retired_reason = retired_reason.strip()
    elif retired_reason not in (None, ""):
        raise LessonError(where + ": an active lesson must not have retired_reason")
    clean = {"id": lesson_id, "hint": hint, "moments": moments,
             "paths": paths, "tests": tests, "errors": errors, "evidence": evidence, "state": state}
    if retired_reason:
        clean["retired_reason"] = retired_reason
    for key in ("approved_by", "approved_at", "review_after"):
        value = entry.get(key)
        if value is not None:
            if not isinstance(value, str) or len(value) > 80:
                raise LessonError(where + ": " + key + " must be a text of at most 80 characters")
            if key != "approved_by" and value and not DATE_RE.fullmatch(value):
                raise LessonError(where + ": " + key + " must be a date (YYYY-MM-DD)")
            if value:
                clean[key] = value
    return clean


def validate_document(value):
    """Validate a whole lesson file and return its clean form (used before saving)."""
    if not isinstance(value, dict):
        raise LessonError("Configuration must be an object")
    extra = set(value) - DOCUMENT_KEYS
    if extra:
        raise LessonError("Unknown build-lessons setting: " + ", ".join(sorted(map(str, extra))))
    if not isinstance(value.get("enabled", False), bool):
        raise LessonError("enabled must be true or false")
    if "_instructions" in value and not isinstance(value["_instructions"], str):
        raise LessonError("_instructions must be a text")
    lessons = value.get("lessons", [])
    if not isinstance(lessons, list):
        raise LessonError("lessons must be a list")
    clean, seen, active = [], set(), 0
    for index, entry in enumerate(lessons):
        item = validate_lesson(entry, index)
        if item["id"] in seen:
            raise LessonError("lesson id %r is repeated; ids are never reused" % item["id"])
        seen.add(item["id"])
        if item["state"] == "active":
            active += 1
            if active > MAX_ACTIVE:
                raise LessonError("At most %d active lessons; retire one first" % MAX_ACTIVE)
        clean.append(item)
    out = {"enabled": bool(value.get("enabled", False)), "lessons": clean}
    if "_instructions" in value:
        out = {"_instructions": value["_instructions"], **out}
    return out


def load(path):
    """Read the live lesson file without raising.

    A missing, unreadable or broken file means no hints (`enabled` false, `file_error` set).
    A broken entry is skipped and kept in `broken` so the Builds page can name it.
    """
    source = Path(path)
    result = {"enabled": False, "lessons": [], "broken": [], "file_error": None}
    try:
        raw = source.read_bytes()
    except FileNotFoundError:
        result["file_error"] = "Lesson file is missing"
        return result
    except OSError as error:
        result["file_error"] = "Lesson file is unreadable: " + error.__class__.__name__
        return result
    try:
        value = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        result["file_error"] = "Lesson file is not valid JSON"
        return result
    if not isinstance(value, dict):
        result["file_error"] = "Lesson file must hold a JSON object"
        return result
    extra = set(value) - DOCUMENT_KEYS
    if extra:
        result["file_error"] = "Unknown build-lessons setting: " + ", ".join(sorted(map(str, extra)))
        return result
    if not isinstance(value.get("enabled", False), bool):
        result["file_error"] = "enabled must be true or false"
        return result
    lessons = value.get("lessons", [])
    if not isinstance(lessons, list):
        result["file_error"] = "lessons must be a list"
        return result
    seen, active = set(), 0
    for index, entry in enumerate(lessons):
        try:
            item = validate_lesson(entry, index)
        except LessonError as error:
            result["broken"].append({"index": index,
                                     "id": str(entry.get("id"))[:80] if isinstance(entry, dict) and isinstance(entry.get("id"), str) else "",
                                     "error": str(error)})
            continue
        if item["id"] in seen:
            result["broken"].append({"index": index, "id": item["id"],
                                     "error": "lesson id is repeated; ids are never reused"})
            continue
        if item["state"] == "active":
            active += 1
            if active > MAX_ACTIVE:
                result["broken"].append({"index": index, "id": item["id"],
                                         "error": "over the limit of %d active lessons" % MAX_ACTIVE})
                continue
        seen.add(item["id"])
        result["lessons"].append(item)
    result["enabled"] = bool(value.get("enabled", False))
    return result


def _glob_regex(pattern):
    out, i = [], 0
    while i < len(pattern):
        if pattern.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif pattern.startswith("**", i):
            out.append(".*")
            i += 2
        elif pattern[i] == "*":
            out.append("[^/]*")
            i += 1
        elif pattern[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(pattern[i]))
            i += 1
    return re.compile("^" + "".join(out) + "$")


def path_matches(pattern, path):
    p = str(path or "").replace("\\", "/")
    if p.startswith("v3/"):
        p = p[3:]
    if p.startswith("./"):
        p = p[2:]
    return bool(_glob_regex(pattern).match(p))


def _specificity(pattern):
    return sum(1 for ch in pattern if ch not in "*?[]")


def match(lessons, moment, paths=(), tests=(), error="", helped=None):
    """Lessons that apply at `moment`, best first.

    At `edit` only path globs match.  At `failure` failing test names match first, then the
    error line; ties go to the more specific pattern and then the lesson that helped more
    tasks (`helped`: lesson id -> count, optional).
    """
    if moment not in MOMENTS:
        return []
    helped = helped or {}
    paths = [str(p) for p in paths or () if p]
    tests = [str(t) for t in tests or () if t]
    error = str(error or "")
    ranked = []
    for lesson in lessons or ():
        if not isinstance(lesson, dict) or lesson.get("state", "active") != "active" \
                or moment not in (lesson.get("moments") or ["failure"]):
            continue
        rank = spec = None
        if moment == "edit":
            if paths:
                hits = [(_specificity(pattern), pattern) for pattern in lesson.get("paths") or ()
                        for p in paths if path_matches(pattern, p)]
                if hits:
                    rank, spec = 2, max(hits)[0]
        else:
            tests_hit = [len(t) for t in lesson.get("tests") or () for failed in tests
                         if t and failed and t in failed]
            error_hit = [len(e) for e in lesson.get("errors") or () if e and error and e in error]
            if tests_hit:
                rank, spec = 0, max(tests_hit)
            elif error_hit:
                rank, spec = 1, max(error_hit)
        if rank is not None:
            ranked.append((rank, -spec, -int(helped.get(lesson.get("id"), 0)), str(lesson.get("id")), lesson))
    ranked.sort(key=lambda row: (row[0], row[1], row[2], row[3]))
    return [row[4] for row in ranked]


def reply_entry(lesson, flagged=False):
    entry = {"id": lesson["id"], "hint": lesson["hint"], "flagged": bool(flagged)}
    if flagged:
        entry["flagged_text"] = FLAGGED_TEXT
    return entry


def select(matched, moment, flagged_ids=(), limit=None, max_bytes=REPLY_BYTES):
    """Bound one reply's hints: at most 3 at edit and 2 at failure, together under 900 bytes."""
    cap = EDIT_LIMIT if moment == "edit" else FAILURE_LIMIT
    if limit is not None:
        cap = min(cap, int(limit))
    flagged_ids = set(flagged_ids or ())
    entries = [reply_entry(lesson, lesson.get("id") in flagged_ids) for lesson in matched[:cap]]
    while entries and len(json.dumps(entries, ensure_ascii=False, separators=(",", ":")).encode("utf-8")) >= max_bytes:
        entries.pop()
    return entries


def _audit_rows(db_path, now=None):
    """The revise findings for candidates, from the audit database read-only."""
    path = Path(db_path)
    if not path.is_file():
        return []
    try:
        with contextlib.closing(sqlite3.connect("file:" + str(path.resolve()) + "?mode=ro", uri=True, timeout=5)) as db:
            db.row_factory = sqlite3.Row
            rows = db.execute(
                "SELECT v.id AS verdict_id, v.audit_id, v.verdict, v.findings, v.created_at, a.task_id "
                "FROM verdicts v JOIN audits a ON a.id = v.audit_id WHERE v.verdict = ?", ("revise",)).fetchall()
            output = []
            for row in rows:
                try:
                    findings = json.loads(row["findings"])
                except (TypeError, ValueError):
                    continue
                if isinstance(findings, dict):
                    findings = [findings]
                if not isinstance(findings, list):
                    continue
                for pos, finding in enumerate(findings):
                    if not isinstance(finding, dict):
                        continue
                    state = db.execute(
                        "SELECT status FROM audit_findings WHERE audit_id=? AND verdict_id=? AND position=?",
                        (row["audit_id"], row["verdict_id"], pos)).fetchone()
                    status = state["status"] if state else None
                    output.append({"audit_id": row["audit_id"], "task_id": row["task_id"],
                                   "verdict_id": row["verdict_id"], "position": pos,
                                   "at": row["created_at"], "status": status, "finding": finding})
            return output
    except sqlite3.Error:
        return []


def read_audit_findings(db_path):
    """All revise findings with their audit-opening/dispute state, read-only."""
    return _audit_rows(db_path)


# ---- Candidate keys (PLAN.md section 4.6) ----

ERROR_PATH_RE = re.compile(
    r"(?<![A-Za-z0-9_./-])((?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:"
    r"rs|py|js|mjs|cjs|ts|tsx|jsx|json|md|toml|yml|yaml|css|html|sh|sql|txt|cfg|ini|lock|service|jsonc))")


def normalize_error_line(line):
    """Replace hashes, quoted names and numbers so equal problem shapes group."""
    text = (line or "").strip()
    if not text:
        return ""
    text = re.sub(r"(?<![0-9A-Za-z])[0-9a-f]{8,}(?![0-9A-Za-z])", "<hash>", text)
    text = re.sub(r"`[^`]*`", "<q>", text)
    text = re.sub(r"'[^']*'", "<q>", text)
    text = re.sub(r'"[^"]*"', "<q>", text)
    text = re.sub(r"(?<![0-9A-Za-z])\d+(?![0-9A-Za-z])", "<n>", text)
    text = re.sub(r"\s+", " ", text)
    return text[:300]


def first_file(text):
    match_obj = ERROR_PATH_RE.search(text or "")
    if not match_obj:
        return ""
    path = match_obj.group(1)
    return path[3:] if path.startswith("v3/") else path


def top_folders(path):
    if not path:
        return "no-file"
    folders = path.split("/")[:-1]
    if not folders:
        return "(root)"
    return "/".join(folders[:2])


def audit_key(finding):
    path = first_file(finding.get("required_change") or "")
    cause = finding.get("cause") or "(no cause)"
    return "audit:%s:%s" % (cause, top_folders(path))


def fault_lists(job):
    """The tests the change did not cause, from the receipt's own fields (as host test_fault_lists)."""
    tests = [name for name in job.get("failing_tests") or [] if isinstance(name, str)][:20]

    def outcome(record, name):
        found = (record or {}).get("tests") if isinstance(record, dict) else None
        if not isinstance(found, dict):
            return None
        if name in found:
            return found[name]
        return next((value for key, value in found.items()
                     if isinstance(key, str) and key[:160] == name), None)

    lists = {
        "failing_on_published": [name for name in tests if outcome(job.get("rust_test_base"), name) == "failed"],
        "passed_alone": [name for name in tests if outcome(job.get("rust_test_rerun"), name) == "passed"],
    }
    for key in ("failing_on_published", "passed_alone"):
        stored = job.get(key)
        if isinstance(stored, list):
            lists[key] = sorted(set(lists[key]) | {x for x in stored if isinstance(x, str)})
    return lists


def failure_keys(job):
    """Candidate keys for one failed job receipt; [] when not the change's fault or unkeyed."""
    if not isinstance(job, dict) or job.get("status") != "failed":
        return []
    kind = job.get("failure_kind")
    if kind in EXCLUDED_FAILURE_KINDS:
        return []
    faults = fault_lists(job)
    excluded = set(faults["passed_alone"]) | set(faults["failing_on_published"])
    failing = [name for name in job.get("failing_tests") or [] if isinstance(name, str) and name not in excluded]
    if failing:
        return ["test:" + name[:300] for name in failing[:20]]
    line = job.get("failure_line")
    if kind in ("compile", "contract") and isinstance(line, str) and line.strip():
        return ["error:%s:%s" % (kind, normalize_error_line(line))]
    return []


# ---- Store ----

SCHEMA = """
CREATE TABLE IF NOT EXISTS shown (
  lesson_id TEXT NOT NULL, hint_digest TEXT NOT NULL, task_id TEXT NOT NULL,
  moment TEXT NOT NULL, job_id TEXT, at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS shown_task ON shown(task_id, moment);
CREATE UNIQUE INDEX IF NOT EXISTS shown_once ON shown(task_id, moment, lesson_id, hint_digest);
CREATE TABLE IF NOT EXISTS flags (
  id TEXT PRIMARY KEY, lesson_id TEXT NOT NULL, hint_digest TEXT NOT NULL, task_id TEXT NOT NULL,
  session TEXT, reason TEXT NOT NULL, proof TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'open',
  decided_by TEXT, decided_at REAL, at REAL NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS flags_once ON flags(lesson_id, task_id);
CREATE TABLE IF NOT EXISTS candidates (
  key TEXT PRIMARY KEY, source TEXT NOT NULL, example TEXT, task_count INTEGER NOT NULL DEFAULT 0,
  first_at REAL NOT NULL, last_at REAL NOT NULL, state TEXT NOT NULL DEFAULT 'new', note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS candidate_seen (
  key TEXT NOT NULL, task_id TEXT NOT NULL, example TEXT, at REAL NOT NULL,
  PRIMARY KEY (key, task_id)
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"""


class Store:
    """Small SQLite store in `build-jobs/coordination/lessons.sqlite`.

    Every call opens its own short-lived connection, so a locked store or an abandoned store
    object cannot break the broker; callers catch sqlite errors and answer without hints.
    """

    def __init__(self, path, timeout=5.0):
        self.path = str(path)
        self.timeout = timeout

    def _db(self):
        db = sqlite3.connect(self.path, timeout=self.timeout)
        db.row_factory = sqlite3.Row
        return db

    def init(self):
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            db.commit()

    def _write(self, sql, params=()):
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            db.execute(sql, params)
            db.commit()

    def was_shown(self, task_id, lesson_id):
        with contextlib.closing(self._db()) as db:
            row = db.execute("SELECT 1 FROM shown WHERE task_id=? AND lesson_id=? LIMIT 1",
                             (task_id, lesson_id)).fetchone()
            return row is not None

    def shown_digest(self, task_id, lesson_id):
        with contextlib.closing(self._db()) as db:
            row = db.execute("SELECT hint_digest FROM shown WHERE task_id=? AND lesson_id=? "
                             "ORDER BY at DESC LIMIT 1", (task_id, lesson_id)).fetchone()
            return row["hint_digest"] if row else None

    def shown_once(self, task_id, moment):
        """The (lesson_id, hint_digest) pairs this task already saw at this moment."""
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            return {(row["lesson_id"], row["hint_digest"]) for row in db.execute(
                "SELECT DISTINCT lesson_id, hint_digest FROM shown WHERE task_id=? AND moment=?", (task_id, moment))}

    def open_flag_ids(self):
        try:
            with contextlib.closing(self._db()) as db:
                db.executescript(SCHEMA)
                return {row["lesson_id"] for row in db.execute(
                    "SELECT DISTINCT lesson_id FROM flags WHERE state='open'")}
        except sqlite3.Error:
            raise

    def record_shown(self, lesson_id, hint_digest_value, task_id, moment, job_id=None, at=None):
        now = time.time() if at is None else float(at)
        self._write("INSERT OR IGNORE INTO shown(lesson_id,hint_digest,task_id,moment,job_id,at) "
                    "VALUES(?,?,?,?,?,?)", (lesson_id, hint_digest_value, task_id, moment, job_id, now))

    def flag(self, task_id, lesson_id, hint_digest_value, session, reason, proof, at=None):
        now = time.time() if at is None else float(at)
        flag_id = "flag-" + hashlib.sha256(("%s\0%s\0%s" % (task_id, lesson_id, now)).encode()).hexdigest()[:12]
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            try:
                db.execute("INSERT INTO flags(id,lesson_id,hint_digest,task_id,session,reason,proof,state,at) "
                           "VALUES(?,?,?,?,?,?,?,?,?)",
                           (flag_id, lesson_id, hint_digest_value, task_id, session or "", reason, proof, "open", now))
                db.commit()
            except sqlite3.IntegrityError:
                raise LessonError("This task already flagged that lesson")
        return {"id": flag_id, "lesson_id": lesson_id, "task_id": task_id, "state": "open",
                "hint_digest": hint_digest_value, "session": session or "", "reason": reason,
                "proof": proof, "at": now}

    def flags(self, open_only=True):
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            sql = "SELECT * FROM flags" + (" WHERE state='open'" if open_only else "") + " ORDER BY at, id"
            return [dict(row) for row in db.execute(sql)]

    def decide_flag(self, flag_id, decision, decided_by, at=None):
        if decision not in ("retire", "change", "keep"):
            raise LessonError("decision must be retire, change or keep")
        state = "rejected" if decision == "keep" else "upheld"
        now = time.time() if at is None else float(at)
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            row = db.execute("SELECT * FROM flags WHERE id=?", (flag_id,)).fetchone()
            if row is None:
                raise LessonError("Unknown flag")
            if row["state"] != "open":
                raise LessonError("This flag was already decided")
            db.execute("UPDATE flags SET state=?, decided_by=?, decided_at=? WHERE id=?",
                       (state, decided_by or "", now, flag_id))
            db.commit()
            out = dict(row)
            out.update(state=state, decided_by=decided_by or "", decided_at=now)
            return out

    def set_candidate_state(self, key, state, note=""):
        if state not in ("lesson", "fixed", "ignored"):
            raise LessonError("candidate state must be lesson, fixed or ignored")
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            row = db.execute("SELECT * FROM candidates WHERE key=?", (key,)).fetchone()
            if row is None:
                raise LessonError("Unknown candidate")
            db.execute("UPDATE candidates SET state=?, note=? WHERE key=?", (state, (note or "")[:500], key))
            db.commit()
            out = dict(row)
            out.update(state=state, note=(note or "")[:500])
            return out

    def stats(self, lesson_ids=(), now=None):
        """Per lesson: shown rows, distinct tasks shown, and open flags."""
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            ids = list(lesson_ids)
            out = {lesson_id: {"shown": 0, "tasks": 0, "flags": 0} for lesson_id in ids}
            rows = db.execute("SELECT lesson_id, COUNT(*) AS shown, COUNT(DISTINCT task_id) AS tasks "
                              "FROM shown GROUP BY lesson_id").fetchall()
            for row in rows:
                out.setdefault(row["lesson_id"], {"shown": 0, "tasks": 0, "flags": 0})
                out[row["lesson_id"]]["shown"] = row["shown"]
                out[row["lesson_id"]]["tasks"] = row["tasks"]
            for row in db.execute("SELECT lesson_id, COUNT(*) AS flags FROM flags WHERE state='open' "
                                  "GROUP BY lesson_id"):
                out.setdefault(row["lesson_id"], {"shown": 0, "tasks": 0, "flags": 0})
                out[row["lesson_id"]]["flags"] = row["flags"]
            return out

    def shown_rows(self, lesson_id=None):
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            sql = "SELECT * FROM shown" + (" WHERE lesson_id=?" if lesson_id else "")
            params = (lesson_id,) if lesson_id else ()
            return [dict(row) for row in db.execute(sql, params)]

    def candidates(self, min_tasks=None, now=None, state=None):
        now = time.time() if now is None else float(now)
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            rows = db.execute("SELECT * FROM candidates ORDER BY last_at DESC, key").fetchall()
            out = []
            for row in rows:
                item = dict(row)
                if item["state"] not in CANDIDATE_STATES:
                    item["state"] = "new"
                recent = item["last_at"] >= now - CANDIDATE_WINDOW_SECONDS
                if state is not None and item["state"] != state:
                    continue
                if min_tasks is not None and (not recent or item["task_count"] < min_tasks):
                    continue
                examples = [r["example"] for r in db.execute(
                    "SELECT example FROM candidate_seen WHERE key=? AND example IS NOT NULL "
                    "ORDER BY at DESC LIMIT 2", (item["key"],))]
                item["examples"] = [e for e in examples if e]
                out.append(item)
            return out

    def meta(self, key, default=None):
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            row = db.execute("SELECT value FROM meta WHERE key=?", (key,)).fetchone()
            if row is None:
                return default
            try:
                return json.loads(row["value"])
            except ValueError:
                return row["value"]

    def set_meta(self, key, value):
        self._write("INSERT INTO meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    (key, json.dumps(value)))

    def prune(self, now=None, lesson_ids=None):
        """Retention: shown 90 days; flags with the lesson then 90 days; candidates 180 days."""
        now = time.time() if now is None else float(now)
        keep_all = lesson_ids is None
        kept = set(lesson_ids or ())
        counts = {"shown": 0, "flags": 0, "candidates": 0, "candidate_seen": 0}
        with contextlib.closing(self._db()) as db:
            db.executescript(SCHEMA)
            counts["shown"] = db.execute("DELETE FROM shown WHERE at < ?",
                                         (now - SHOWN_DAYS * 86400,)).rowcount
            for row in db.execute("SELECT id, lesson_id, at FROM flags").fetchall():
                if keep_all or row["lesson_id"] in kept:
                    continue
                if row["at"] < now - FLAG_AFTER_LESSON_DAYS * 86400:
                    db.execute("DELETE FROM flags WHERE id=?", (row["id"],))
                    counts["flags"] += 1
            counts["candidates"] = db.execute("DELETE FROM candidates WHERE last_at < ?",
                                              (now - CANDIDATE_DAYS * 86400,)).rowcount
            counts["candidate_seen"] = db.execute("DELETE FROM candidate_seen WHERE at < ?",
                                                  (now - CANDIDATE_DAYS * 86400,)).rowcount
            db.commit()
        return counts


def _seen_task(store, key, source, task_id, example, at, scrub):
    """Count one distinct task for a key, keeping only the 30-day task count."""
    with contextlib.closing(store._db()) as db:
        db.executescript(SCHEMA)
        row = db.execute("SELECT * FROM candidates WHERE key=?", (key,)).fetchone()
        clean = scrub or (lambda value: value)
        example = clean(str(example))[:200] if example else ""
        if row:
            db.execute("INSERT OR IGNORE INTO candidate_seen(key,task_id,example,at) VALUES(?,?,?,?)",
                       (key, task_id, example, at))
            fresh = db.execute("SELECT COUNT(*) AS n FROM candidate_seen WHERE key=? AND at >= ?",
                               (key, at - CANDIDATE_WINDOW_SECONDS)).fetchone()["n"]
            db.execute("UPDATE candidates SET task_count=?, first_at=MIN(first_at, ?), last_at=MAX(last_at, ?) "
                       "WHERE key=?", (fresh, at, at, key))
        else:
            db.execute("INSERT INTO candidate_seen(key,task_id,example,at) VALUES(?,?,?,?)",
                       (key, task_id, example, at))
            db.execute("INSERT INTO candidates(key,source,example,task_count,first_at,last_at,state,note) "
                       "VALUES(?,?,?,?,?,?,?,?)", (key, source, example, 1, at, at, "new", ""))
        db.commit()


def collect_candidates(store, receipts=(), findings=(), now=None, scrub=None, candidate_tasks=3):
    """Add failed-job and audit-send-back keys seen since the last run.

    `receipts`: job receipt dicts (top-level receipts only, read by the caller; never folders).
    `findings`: rows from `read_audit_findings`.  A candidate shows on the page after
    `candidate_tasks` different tasks within 30 days.  Returns the number of keys touched.
    """
    now = time.time() if now is None else float(now)
    clean = scrub or (lambda value: value)
    touched = {}
    for job in receipts or ():
        if not isinstance(job, dict) or job.get("status") != "failed":
            continue
        at = job.get("finished_at") or job.get("created_at") or now
        if not isinstance(at, (int, float)) or at < now - CANDIDATE_WINDOW_SECONDS:
            continue
        task_id = job.get("task_id") or job.get("ownership_id") or job.get("job_id")
        if not task_id:
            continue
        example = "job:" + str(job.get("job_id") or "")[:80]
        for key in failure_keys(job):
            key = clean(key)[:300]
            touched[key] = touched.get(key, 0) + 1
            _seen_task(store, key, "failure", str(task_id)[:120], example, float(at), scrub)
    for row in findings or ():
        if not isinstance(row, dict):
            continue
        if row.get("status") == "withdrawn":
            continue
        finding = row.get("finding") if isinstance(row.get("finding"), dict) else {}
        if finding.get("verdict") in ("met", "out of scope"):
            continue
        if not finding.get("required_change"):
            continue
        harm = finding.get("harm")
        if harm in (None, "none", ""):
            continue
        at = row.get("at") or now
        if not isinstance(at, (int, float)) or at < now - CANDIDATE_WINDOW_SECONDS:
            continue
        task_id = row.get("task_id")
        if not task_id:
            continue
        key = clean(audit_key(finding))[:300]
        example = "audit:" + str(row.get("audit_id") or "")[:80]
        touched[key] = touched.get(key, 0) + 1
        _seen_task(store, key, "audit", str(task_id)[:120], example, float(at), scrub)
    store.set_meta("last_candidates_at", now)
    return {"keys": len(touched), "candidate_tasks": candidate_tasks}


def outdated_lesson_names(lesson, root):
    """Names in a lesson's hint or tests that no source file has any more (docs_index rules)."""
    try:
        file = Path(__file__).with_name("docs_index.py")
        spec = importlib.util.spec_from_file_location("v3_build_docs_index_for_lessons", file)
        docs_index = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(docs_index)
        return docs_index.missing_names(root, lesson.get("hint") or "", lesson.get("tests") or ())
    except Exception:
        return []


def validate_proof_shape(proof):
    """Check the proof form; return a normalized text.  Job ownership is checked by the broker."""
    if not isinstance(proof, str):
        raise LessonError("proof must name a job, a file and line, or a quoted error")
    text = proof.strip()
    if not 1 <= len(text) <= 500:
        raise LessonError("proof must be 1-500 characters")
    if text.startswith("job:"):
        job_id = text[4:].strip()
        if not re.fullmatch(r"[A-Za-z0-9_-]{4,80}", job_id):
            raise LessonError("proof job:<id> needs a job id")
        return "job:" + job_id
    if text.startswith("file:"):
        match_obj = re.fullmatch(r"file:([A-Za-z0-9_./-]{1,300}):(\d+)", text)
        if not match_obj or ".." in match_obj.group(1).split("/") or int(match_obj.group(2)) < 1:
            raise LessonError("proof file:<path>:<line> needs a relative path and a line number")
        return text
    if text.startswith("error:"):
        content = text[6:].strip()
        if len(content) < 3:
            raise LessonError("proof error:<text> needs the error text")
        return "error:" + content
    if len(text) >= 3 and text[0] in "\"'`" and text[-1] == text[0]:
        return "error:" + text
    raise LessonError("proof must be job:<id>, file:<path>:<line> or error:<text>")
