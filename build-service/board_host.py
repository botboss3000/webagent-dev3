"""Blocker board: a small host service where sessions leave notes on each other's broker tasks.

It runs apart from the broker so notes still work while the broker is down, restarting or
being installed. Callers connect to one Unix socket; the kernel names their Linux user
(SO_PEERCRED), which decides who they are: root is the broker, the app's user is the app
(it names the signed-in administrator), and the checkout owner and the release login are
local operators. Everyone else is refused. Notes are coordination text only: they never
change ownership, claims or jobs.

A note is open until it is retracted by its author, resolved, cleared as stale (with a
reason), archived because its task or its author's task ended, or archived by the backstop after
backstop_seconds. Archived notes keep who removed them and why, are never returned by a
default read, and are deleted archive_seconds after archiving. A note cleared by someone
else leaves its author a one-time notice on their next read.

Delivery: the broker reports each task's owning chat (owner kind "app" for in-app chats, with
its session ID). The app reads open notes to app-owned tasks it has not delivered yet, shows each
in its owning chat, and marks it delivered with an outcome. When the chat could not take it
(stopped by the user, inactive, gone), the board posts an automatic reply back to the sender's
task; automatic replies never get replies of their own. A note is delivered at most once.
"""
import errno
import json
import os
import pwd
import re
import socket
import sqlite3
import stat
import struct
import sys
import threading
import time
import uuid
from pathlib import Path

LIMIT = 64 * 1024
MAX_TEXT = 1000
MAX_REASON = 300
# Fallbacks for an installed config written before the "board" settings existed;
# the values live in scheduler-defaults.json -> board.
LIMITS = {"session_notes_per_task": 20, "automatic_notes_per_task": 8, "max_open": 500}
# Automatic notes: written by the broker itself (no sending task) or the board's own replies.
AUTOMATIC = "(auto=1 OR (author='broker' AND from_task IS NULL))"
DEFAULT_LIMIT = 10
BACKSTOP_SECONDS = 30 * 86400
ARCHIVE_SECONDS = 30 * 86400
LABEL_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")
HARNESSES = {"claude-code", "codex", "opencode"}


def label_ok(value):
    return isinstance(value, str) and 8 <= len(value) <= 80 and set(value) <= LABEL_CHARS


def text_ok(value, limit):
    return isinstance(value, str) and value.strip() and len(value) <= limit and "\0" not in value


# Credential shapes masked in every note and in build output (host.scrub calls this too): the
# password of a URL (scheme://user:password@host keeps scheme, user and host) and a private-key
# block, also one cut by an excerpt (no footer: masked to the end; no header: the key lines
# before the footer are masked).
# A token used alone as an http(s) URL's user (https://TOKEN@host, usual for Git hosts) is masked
# too; git@host:path and ssh://user@host stay as they are.
# A password with an unencoded "/": the text after ":" up to the first "/" is not all digits, so it
# is no port, and an "@" follows before whitespace, a quote, "?" or "#". IPv6 hosts ("[") never match.
URL_SLASH_PASSWORD = re.compile(r"(?i)\b([a-z][a-z0-9+.-]*://[^\s/@:\[\]]*:)(?=[^/\s@]*[^\d/\s@])[^\s@\"'?#]+@")
URL_TOKEN_USER = re.compile(r"(?i)\b(https?://)[^\s/@:\[\]]+@")
URL_PASSWORD = re.compile(r"(?i)\b([a-z][a-z0-9+.-]*://[^\s/@:]*:)[^\s/@]+@")
KEY_BLOCK = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|\Z)", re.S)
KEY_TAIL = re.compile(r"(?m)(?:^[A-Za-z0-9+/=]+\r?\n)*^[A-Za-z0-9+/=]*-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----")
KEY_HEADER = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----")
KEY_FOOTER = re.compile(r"-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----")


def mask_credentials(text):
    text = URL_PASSWORD.sub(r"\1[redacted]@", text)
    text = URL_SLASH_PASSWORD.sub(r"\1[redacted]@", text)
    text = URL_TOKEN_USER.sub(r"\1[redacted]@", text)
    text = KEY_BLOCK.sub("[redacted private key]", text)
    return KEY_TAIL.sub("[redacted private key]", text)


class Board:
    """The store and every rule; the socket loop below only authenticates and frames requests."""

    def __init__(self, path, clock=time.time, backstop=BACKSTOP_SECONDS, archive=ARCHIVE_SECONDS, limits=None):
        self.clock, self.backstop, self.archive = clock, backstop, archive
        self.limits = {**LIMITS, **(limits or {})}
        self.lock = threading.Lock()
        self.db = sqlite3.connect(str(path), check_same_thread=False, isolation_level=None)
        self.db.row_factory = sqlite3.Row
        self.db.executescript("""
            PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS notes(id TEXT PRIMARY KEY, to_task TEXT NOT NULL, from_task TEXT,
                author TEXT NOT NULL, session TEXT, verified INTEGER NOT NULL, text TEXT NOT NULL, at REAL NOT NULL,
                archived_at REAL, removed_by TEXT, removal TEXT, reason TEXT);
            CREATE INDEX IF NOT EXISTS notes_open ON notes(to_task) WHERE archived_at IS NULL;
            CREATE TABLE IF NOT EXISTS notices(id TEXT PRIMARY KEY, task TEXT NOT NULL, text TEXT NOT NULL, at REAL NOT NULL);
            CREATE TABLE IF NOT EXISTS tasks(label TEXT PRIMARY KEY, session TEXT, seen REAL NOT NULL);
        """)
        # Columns added after the first release; ALTER keeps existing notes.
        for table, column in (("notes", "delivered_at REAL"), ("notes", "outcome TEXT"), ("notes", "auto INTEGER NOT NULL DEFAULT 0"),
                              ("notes", "passive INTEGER NOT NULL DEFAULT 0"),
                              ("tasks", "owner_kind TEXT"), ("tasks", "owner_session TEXT")):
            if column.split()[0] not in {row[1] for row in self.db.execute(f"PRAGMA table_info({table})")}:
                self.db.execute(f"ALTER TABLE {table} ADD COLUMN {column}")

    @staticmethod
    def view(row, archived=False):
        keys = ["id", "to_task", "from_task", "author", "session", "verified", "text", "at", "delivered_at", "outcome", "auto", "passive"]
        if archived:
            keys += ["archived_at", "removed_by", "removal", "reason"]
        value = {key: row[key] for key in keys}
        value["verified"], value["auto"], value["passive"] = bool(value["verified"]), bool(value["auto"]), bool(value["passive"])
        return value

    def known(self, label):
        return self.db.execute("SELECT 1 FROM tasks WHERE label=?", (label,)).fetchone() is not None

    # Post a note; a passive (informational) note is listed by reads but never delivered as a chat wake.
    def post(self, author, request, trusted_task=False, auto=False, passive=False):
        to_task, text = request.get("to_task"), request.get("text")
        from_task = request.get("from_task")
        if not label_ok(to_task):
            raise ValueError("to_task must be a broker task label")
        if from_task is not None and not label_ok(from_task):
            raise ValueError("from_task must be a broker task label")
        if not text_ok(text, MAX_TEXT):
            raise ValueError(f"Note text is 1-{MAX_TEXT} characters")
        text = mask_credentials(text)
        session = request.get("session") if isinstance(request.get("session"), str) else None
        # Automatic broker notes (overlaps, releases that changed shared crates, lost heartbeats) repeat for the
        # whole life of a long task and nobody clears them, so they never use up the places meant for notes
        # sessions write: an automatic note replaces an open one with the same text, and past
        # automatic_notes_per_task the oldest informational (passive) ones go first, an action note
        # only when no passive one is left; they are archived as superseded. Session notes are never dropped:
        # past their own limits the post is refused with the reason.
        auto = bool(auto) or (author == "broker" and from_task is None)
        with self.lock:
            if auto:
                same = self.db.execute(f"SELECT * FROM notes WHERE archived_at IS NULL AND to_task=? AND {AUTOMATIC} AND text=?",
                                       (to_task, text.strip())).fetchall()
                for row in same:
                    self.archive_note(row, "board", "superseded", "the same automatic note was posted again")
                keep = self.limits["automatic_notes_per_task"] - 1
                old = self.db.execute(f"SELECT * FROM notes WHERE archived_at IS NULL AND to_task=? AND {AUTOMATIC} ORDER BY passive ASC, at DESC LIMIT -1 OFFSET ?",
                                      (to_task, keep)).fetchall()
                for row in old:
                    self.archive_note(row, "board", "superseded", f"only the newest {keep + 1} automatic notes stay open")
            else:
                cap = self.limits["session_notes_per_task"]
                if self.db.execute(f"SELECT count(*) FROM notes WHERE archived_at IS NULL AND to_task=? AND NOT {AUTOMATIC}",
                                   (to_task,)).fetchone()[0] >= cap:
                    raise ValueError(f"{to_task} already has {cap} open notes from sessions; clear stale ones first")
                if self.db.execute(f"SELECT count(*) FROM notes WHERE archived_at IS NULL AND NOT {AUTOMATIC}").fetchone()[0] >= self.limits["max_open"]:
                    raise ValueError("The board is full; clear stale notes first")
            verified = trusted_task or (from_task is not None and self.known(from_task))
            note = {"id": uuid.uuid4().hex[:12], "to_task": to_task, "from_task": from_task, "author": author,
                    "session": (session or "")[:80] or None, "verified": int(verified), "text": text.strip(), "at": self.clock()}
            self.db.execute("INSERT INTO notes(id,to_task,from_task,author,session,verified,text,at,auto,passive) VALUES(?,?,?,?,?,?,?,?,?,?)",
                            tuple(note.values()) + (int(auto), int(passive)))
        return {**note, "verified": bool(verified), "auto": auto, "passive": bool(passive)}

    def undelivered(self, request):
        """Open notes on app-owned tasks the app has not delivered yet, oldest first, with the owning chat.
        Passive notes are left out: they never wake a chat and show only in reads."""
        limit = request.get("limit", 50)
        if not isinstance(limit, int) or not 1 <= limit <= 200:
            raise ValueError("limit is 1-200")
        with self.lock:
            rows = self.db.execute("""SELECT notes.*, tasks.owner_session FROM notes JOIN tasks ON tasks.label=notes.to_task
                WHERE notes.archived_at IS NULL AND notes.delivered_at IS NULL AND notes.passive=0 AND tasks.owner_kind='app'
                AND tasks.owner_session IS NOT NULL ORDER BY notes.at LIMIT ?""", (limit,)).fetchall()
        return {"notes": [{**self.view(row), "owner_session": row["owner_session"]} for row in rows]}

    REPLIES = {"stopped": "was stopped by its user; the note is shown there but no agent is running",
               "inactive": "is not active, so nobody is reading it",
               "archived": "was archived, so nobody is reading it",
               "deleted": "was deleted",
               "gone": "no longer exists"}

    def delivered(self, request):
        """Mark notes delivered: [{id, outcome}], outcome delivered, stopped, inactive, archived, deleted or gone. Every outcome
        but delivered posts one automatic reply to the sender's task (never for an automatic note)."""
        items = request.get("notes")
        if not isinstance(items, list) or len(items) > 200 or not all(isinstance(i, dict) and isinstance(i.get("id"), str)
                                                                    and i.get("outcome") in {"delivered", *self.REPLIES} for i in items):
            raise ValueError("delivered takes notes: [{id, outcome: delivered|stopped|inactive|archived|deleted|gone}]")
        marked, replies = [], []
        with self.lock:
            for item in items:
                row = self.db.execute("SELECT * FROM notes WHERE id=? AND delivered_at IS NULL", (item["id"],)).fetchone()
                if row is None:
                    continue
                self.db.execute("UPDATE notes SET delivered_at=?, outcome=? WHERE id=?", (self.clock(), item["outcome"], row["id"]))
                marked.append(row["id"])
                if item["outcome"] != "delivered" and row["from_task"] and not row["auto"] and row["from_task"] != row["to_task"]:
                    replies.append((row, item["outcome"]))
        for row, outcome in replies:
            text = (f"Automatic reply: the chat that owns {row['to_task']} {self.REPLIES[outcome]}. "
                    f"Your note {row['id']} was not read by an agent.")
            try:
                self.post("board", {"to_task": row["from_task"], "from_task": row["to_task"], "text": text}, True, auto=True)
            except ValueError:
                pass
        return {"marked": marked, "replies": len(replies)}

    def list(self, request):
        """Open notes on `task` (newest `limit`, with a count of the rest); with `notices`, also that task's
        one-time notices, which the read consumes. Without `task`, open notes on every task. `archived`
        reads the archive instead."""
        task, limit = request.get("task"), request.get("limit", DEFAULT_LIMIT)
        if task is not None and not label_ok(task):
            raise ValueError("task must be a broker task label")
        if not isinstance(limit, int) or not 1 <= limit <= 200:
            raise ValueError("limit is 1-200")
        archived = request.get("archived") is True
        where = "archived_at IS NOT NULL" if archived else "archived_at IS NULL"
        args = ()
        if task:
            where += " AND (to_task=? OR from_task=?)" if archived else " AND to_task=?"
            args = (task, task) if archived else (task,)
        with self.lock:
            rows = self.db.execute(f"SELECT * FROM notes WHERE {where} ORDER BY at DESC LIMIT ?", args + (limit,)).fetchall()
            total = self.db.execute(f"SELECT count(*) FROM notes WHERE {where}", args).fetchone()[0]
            notices = []
            if task and not archived and request.get("notices") is True:
                notices = [row["text"] for row in self.db.execute("SELECT text FROM notices WHERE task=? ORDER BY at", (task,))]
                self.db.execute("DELETE FROM notices WHERE task=?", (task,))
        return {"notes": [self.view(row, archived) for row in reversed(rows)], "more": max(0, total - len(rows)), "notices": notices}

    def remove(self, caller, request):
        """retract (the author), resolve, or clear (anyone allowed, with a reason): the note moves to the archive."""
        note_id, kind, reason = request.get("id"), request.get("kind"), request.get("reason")
        if not isinstance(note_id, str) or kind not in {"retract", "resolve", "clear"}:
            raise ValueError("remove takes id and kind retract, resolve or clear")
        if kind == "clear" and not text_ok(reason, MAX_REASON):
            raise ValueError(f"Clearing someone's note needs a reason of 1-{MAX_REASON} characters")
        if reason is not None and not text_ok(reason, MAX_REASON):
            raise ValueError(f"reason is 1-{MAX_REASON} characters")
        with self.lock:
            row = self.db.execute("SELECT * FROM notes WHERE id=? AND archived_at IS NULL", (note_id,)).fetchone()
            if row is None:
                raise ValueError("No open note " + note_id)
            if kind == "retract" and row["author"] != caller:
                raise PermissionError("Only the note's author can retract it; clear it with a reason instead")
            self.archive_note(row, caller, kind, reason)
        return {"archived": note_id, "kind": kind}

    def archive_note(self, row, by, kind, reason):
        self.db.execute("UPDATE notes SET archived_at=?, removed_by=?, removal=?, reason=? WHERE id=?",
                        (self.clock(), by, kind, reason, row["id"]))
        # The author hears once when someone else removed their note, on their next read.
        if row["from_task"] and by != row["author"] and kind not in {"retract", "author-ended"}:
            text = f"Your note to {row['to_task']} was {'resolved' if kind == 'resolve' else 'cleared'} by {by}" + (f": {reason}" if reason else "")
            self.db.execute("INSERT INTO notices VALUES(?,?,?,?)", (uuid.uuid4().hex[:12], row["from_task"], text[:500], self.clock()))

    def tasks(self, request):
        """The broker's open task labels (and sessions): notes on any other task are archived as ended."""
        live = request.get("live")
        # Owner fields are optional: owner_kind "app" (in-app chat, owner_session its session ID) or t480/<harness>.
        if not isinstance(live, list) or len(live) > 5000 or not all(isinstance(item, dict) and label_ok(item.get("label")) for item in live):
            raise ValueError("tasks takes live: [{label, session}]")
        now = self.clock()
        with self.lock:
            self.db.execute("DELETE FROM tasks")
            self.db.executemany("INSERT OR REPLACE INTO tasks(label,session,seen,owner_kind,owner_session) VALUES(?,?,?,?,?)",
                                [(item["label"], str(item.get("session") or "")[:80] or None, now,
                                  str(item.get("owner_kind") or "")[:40] or None, str(item.get("owner_session") or "")[:80] or None)
                                 for item in live])
            labels = {item["label"] for item in live}
            ended = [row for row in self.db.execute("SELECT * FROM notes WHERE archived_at IS NULL") if row["to_task"] not in labels]
            for row in ended:
                self.archive_note(row, "broker", "task-ended", "its task completed or was abandoned")
            # A note describes its author's state ("releasing now"); once the author's task ends it is stale.
            stale = [row for row in self.db.execute("SELECT * FROM notes WHERE archived_at IS NULL")
                     if row["from_task"] and row["from_task"] not in labels]
            for row in stale:
                self.archive_note(row, "broker", "author-ended", "the task that wrote it completed or was abandoned")
        return {"archived": len(ended) + len(stale), "tasks": len(labels)}

    def prune(self):
        """Backstop open notes into the archive, then delete archived notes past their keep time."""
        now = self.clock()
        with self.lock:
            old = self.db.execute("SELECT * FROM notes WHERE archived_at IS NULL AND at<?", (now - self.backstop,)).fetchall()
            for row in old:
                self.archive_note(row, "board", "expired", f"open for {self.backstop // 86400} days")
            deleted = self.db.execute("DELETE FROM notes WHERE archived_at IS NOT NULL AND archived_at<?", (now - self.archive,)).rowcount
            self.db.execute("DELETE FROM notices WHERE at<?", (now - self.archive,))
        return {"expired": len(old), "deleted": deleted}

    def import_legacy(self, path):
        """Notes the broker kept in its own board.json move here once; the file is renamed after."""
        path = Path(path)
        if not path.is_file():
            return 0
        try:
            notes = json.loads(path.read_text()).get("notes", [])
        except (OSError, ValueError):
            notes = []
        moved = 0
        with self.lock:
            for note in notes:
                if not label_ok(note.get("to_label")) or not text_ok(note.get("text"), MAX_TEXT):
                    continue
                origin = note.get("origin") or "broker"
                self.db.execute("INSERT OR IGNORE INTO notes(id,to_task,from_task,author,session,verified,text,at) VALUES(?,?,?,?,?,?,?,?)",
                                (str(note.get("id") or uuid.uuid4().hex[:12]), note["to_label"], note.get("from_label"),
                                 origin, note.get("from_session"), 1, note["text"], float(note.get("at") or self.clock())))
                moved += 1
        path.rename(path.with_name(path.name + ".imported"))
        return moved


def broker_child(pid):
    """The broker drops its request handling to the checkout owner's user, so that user's peer is the broker
    when its parent is root running an installed broker release's bootstrap.py."""
    try:
        parent = int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1])
        if Path(f"/proc/{parent}").stat().st_uid != 0:
            return False
        argv = Path(f"/proc/{parent}/cmdline").read_bytes().split(b"\0")
    except (OSError, ValueError, IndexError):
        return False
    return any(arg.startswith(b"/var/lib/webagent/") and b"/build-service/releases/" in arg and arg.endswith(b"/bootstrap.py")
               for arg in argv)


def roles(cfg):
    """Linux user ID to caller kind: root is the broker, the app's user the app, the checkout owner and the
    release login local operators."""
    value = {0: "broker", cfg["app_uid"]: "app"}
    for name in (cfg.get("source_owner"), "webagent-ops"):
        try:
            value[pwd.getpwnam(name).pw_uid] = "operator"
        except (KeyError, TypeError):
            pass
    return value


def handle(board, kind, request):
    """One authenticated request. The caller's kind decides how its author is written and what it may do."""
    if not isinstance(request, dict):
        raise ValueError("Request must be an object")
    action = request.get("action")
    if kind == "broker":
        # The broker vouches for the author it names: a task it owns and its session.
        author = str(request.get("author") or "broker")[:80]
        trusted_task = request.get("verified") is True
    elif kind == "app":
        user = request.get("user")
        if not isinstance(user, str) or not 1 <= len(user) <= 64 or not set(user) <= LABEL_CHARS | {"."}:
            raise PermissionError("The app must name the signed-in administrator")
        author, trusted_task = "app/" + user, False
    else:
        origin = request.get("origin")
        author, trusted_task = "t480/" + origin if origin in HARNESSES else "t480", False
    if action == "post":
        # Only the broker marks its own informational notices passive.
        return board.post(author, request, trusted_task, passive=kind == "broker" and request.get("passive") is True)
    if action == "list":
        return board.list(request)
    if action == "remove":
        return board.remove(author, request)
    if action in {"undelivered", "delivered"}:
        if kind != "app":
            raise PermissionError("Only the app delivers notes into chats")
        return board.undelivered(request) if action == "undelivered" else board.delivered(request)
    if action == "tasks":
        if kind != "broker":
            raise PermissionError("Only the broker reports its tasks")
        return board.tasks(request)
    raise ValueError("Unknown board action")


def limits(cfg):
    """The board limits from the installed config's scheduler.board (scheduler-defaults.json -> board)."""
    value = (cfg.get("scheduler") or {}).get("board") or {}
    return {key: value[key] for key in LIMITS if type(value.get(key)) is int and value[key] >= 1}


# The same text stands in host_helper.py, host_files.py and board_host.py: each is installed as one file of its own
# (tests/test_service_sockets.py compares them).
def socket_folder(folder, name):
    """A handle on the folder that holds a root service's socket `name`, safe to use although other accounts can change
    the folder above it (#438). It is reached one name at a time, never through a link, and every step after this goes
    through the handle. Trusted means: this account owns it, nobody else may write in it, everyone may pass through it.
    One that is not trusted is put right, never a reason to stay down: with nothing in it but an old socket it is taken
    over where it is, so containers that mount it keep it; anything else at that name is set aside, never opened up or
    deleted, and a new folder is made."""
    folder = Path(folder)
    if not folder.is_absolute() or len(folder.parts) < 2 or ".." in folder.parts:
        raise ValueError("an absolute folder is needed for the socket: " + str(folder))
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC

    def step(parent, part):
        try:
            return os.open(part, flags, dir_fd=parent)
        except FileNotFoundError:
            os.mkdir(part, 0o755, dir_fd=parent)
            made = os.open(part, flags, dir_fd=parent)
            if not os.listdir(made):  # the one just made: undo what the service's umask took away
                os.fchmod(made, 0o755)
            return made

    parent = os.open("/", flags)
    try:
        for part in folder.parts[1:-1]:
            child = step(parent, part)
            os.close(parent)
            parent = child
        for _ in range(3):
            try:
                child = step(parent, folder.name)
            except OSError as error:
                if error.errno not in (errno.ELOOP, errno.ENOTDIR):
                    raise
                child = None  # a link or a file has the folder's name
            if child is not None:
                info = os.fstat(child)
                if info.st_uid == os.geteuid() and stat.S_IMODE(info.st_mode) & 0o023 == 0o001:
                    return child
                if set(os.listdir(child)) <= {name}:
                    os.fchown(child, os.geteuid(), os.getegid())
                    os.fchmod(child, 0o755)
                    print(f"WARNING: {folder} belonged to uid {info.st_uid} with mode {stat.S_IMODE(info.st_mode):o}; "
                          "this service took it over", file=sys.stderr, flush=True)
                    return child
                os.close(child)
            aside = folder.name + ".set-aside-" + os.urandom(4).hex()
            os.rename(folder.name, aside, src_dir_fd=parent, dst_dir_fd=parent)
            print(f"WARNING: {folder} was not this service's own folder; it is now {aside} beside it and a new folder "
                  "was made. Containers that mount it reach this service again once they are created anew",
                  file=sys.stderr, flush=True)
        raise PermissionError(errno.EPERM, "another account keeps changing " + str(folder))
    finally:
        os.close(parent)


def listen_at(path, wait=time.sleep):
    """The listening socket at `path`. Anyone may connect: each server checks its caller's uid. When it cannot be made
    the reason goes to the service log and it is tried again, so the service neither stops nor stays silently deaf."""
    path = Path(path)
    while True:
        try:
            folder = socket_folder(path.parent, path.name)
            try:
                try:
                    os.unlink(path.name, dir_fd=folder)
                except FileNotFoundError:
                    pass
                except IsADirectoryError:
                    os.rename(path.name, path.name + ".set-aside-" + os.urandom(4).hex(), src_dir_fd=folder, dst_dir_fd=folder)
                listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                try:
                    # Through the handle: a folder swapped in at the path meanwhile is never touched.
                    inside = f"/proc/self/fd/{folder}/{path.name}"
                    listener.bind(inside)
                    os.chmod(inside, 0o666)
                    listener.listen(16)
                except BaseException:
                    listener.close()
                    raise
                return listener
            finally:
                os.close(folder)
        except OSError as error:
            print(f"WARNING: no socket at {path}, so nobody can reach this service: {error}. Trying again in 30 s",
                  file=sys.stderr, flush=True)
            wait(30)


def serve(cfg, home, socket_path, legacy=None):
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    board = Board(home / "board.sqlite", limits=limits(cfg))
    if legacy:
        board.import_legacy(legacy)
    kinds = roles(cfg)
    listener = listen_at(socket_path)

    def pruning():
        while True:
            try:
                board.prune()
            except sqlite3.Error:
                pass
            time.sleep(3600)

    threading.Thread(target=pruning, daemon=True).start()

    def answer(connection):
        try:
            pid, uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            kind = kinds.get(uid)
            if kind == "operator" and broker_child(pid):
                kind = "broker"
            if kind is None:
                raise PermissionError("This user may not use the board")
            raw = connection.makefile("rb").readline(LIMIT + 1)
            if len(raw) > LIMIT or not raw.endswith(b"\n"):
                raise ValueError("Request too large or unterminated")
            reply = {"status": "success", "output": handle(board, kind, json.loads(raw))}
        except (ValueError, PermissionError, KeyError, sqlite3.Error) as error:
            reply = {"status": "error", "error": str(error)[:300]}
        try:
            connection.sendall(json.dumps(reply).encode() + b"\n")
        except OSError:
            pass
        finally:
            connection.close()

    while True:
        connection, _ = listener.accept()
        connection.settimeout(5)
        threading.Thread(target=answer, args=(connection,), daemon=True).start()


def call(socket_path, request, timeout=5):
    """Client side: one request to the board socket; returns its output or raises its error."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(timeout)
        connection.connect(str(socket_path))
        # The path alone proves nothing: another account can swap the folder the socket lies in (#438).
        _, uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if uid != 0:
            raise PermissionError(f"{socket_path} is not served by root, so it is not the board; nothing was sent")
        connection.sendall(json.dumps(request).encode() + b"\n")
        reply = json.loads(connection.makefile("rb").readline(LIMIT + 1) or b"{}")
    if reply.get("status") != "success":
        raise ValueError(reply.get("error") or "Board refused the request")
    return reply["output"]


def paths(cfg):
    """The board's home (its database), socket and the broker's former notes file for one installation.
    The socket sits beside the broker's runtime folder, in the runtime tree the app container mounts."""
    instance = cfg.get("instance", "development")
    return (Path("/var/lib/webagent") / instance / "board", Path(cfg["runtime_root"]).parent / "board" / "board.sock",
            Path(cfg["state_root"]) / "coordination" / "board.json")


if __name__ == "__main__":
    # Self-contained: the installed broker settings file is read directly, so a broker install that
    # changes config.py never restarts or breaks the board.
    settings = json.loads(Path(os.environ.get("WEBAGENT_BUILD_CONFIG", "/etc/webagent/development/build-service.json")).read_text())
    home, sock, legacy = paths(settings)
    serve(settings, home, sock, legacy=legacy)
