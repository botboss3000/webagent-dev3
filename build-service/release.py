"""Frozen task contexts and versioned development release mounts."""
import concurrent.futures
import difflib
import fnmatch
import io
import hashlib
import json
import os
import posixpath
import re
import shutil
from pathlib import Path, PurePosixPath
import stat
import subprocess
import tarfile
import tempfile
import uuid


# Task-only troubleshooting data; never part of an image/release candidate.
INSPECTION_CONTEXT = ("v3/data/user_data/admin", "v3/data/agent_data/shared_default")
MAX_INSPECTION_FILE = 256 * 1024 * 1024
# Changed source files in one release (a whole-folder move touches every file in it).
MAX_CHANGED_PATHS = 1024
# Gate settings moved to crates/modules/engine/gates (2026-10-29). Stored task baselines
# and the release deployed before then still carry these copies: they stay readable,
# are never snapshotted again and are dropped from every new candidate.
# Removed inputs that open tasks' stored baselines may still hold; startup re-reads them.
RETIRED_CONTEXT = ("v3/data/config/gates/message_visibility_v1.json",
                   "v3/data/config/gates/closing_status_v1.json",
                   "v3/launch.py", "v3/ability_plugin_worker.py", "v3/worker.py",
                   "v3/promote.py", "v3/ui-baseline.json",
                   "v3/gate_worker.py", "v3/gate.Dockerfile", "v3/gate-deploy.sh")


def retired(name):
    """A retired source name: shared UI shipped as ui/ until it moved into v3/ui/."""
    return name in RETIRED_CONTEXT or name.startswith("ui/")


def inspection_path(name):
    return any(name == prefix or name.startswith(prefix + "/")
               for prefix in INSPECTION_CONTEXT)


# Live files are edited in place in the checkout (by hand or by the app) and
# committed by the broker. A release keeps their last released bytes; a task may
# still change one, checked against the task's own base bytes (never the stale
# released copy) at admission and promotion, so an in-place edit is never lost.
LIVE_MANIFEST = "v3/live-files.json"
LIVE_DENIED = ("build-service/", "tests/", "data/", "build-jobs/", "workspaces/", "runtime/", "target/", ".")


# Broker copy of the app's Git credential guard (crates/modules/worker/src/git/guard.rs): the
# broker never executes task-editable app code; both test the same shared samples.
_DUMMY_CREDENTIALS = {
    b"SECRET_CANARY",
    b"abcdefghijklmnop12345", b"another-secret", b"discovery-key", b"first-secret",
    b"fixture-audio-key", b"fixture-no-network-key", b"fixture-only",
    b"fixture-password", b"fixture-token", b"isolated-key", b"must-not-project",
    b"never-forward", b"never-leak-key", b"second-secret", b"test-key-no-network",
    b"test-password-only", b"valid-fixture-secret",
}
_DUMMY_URLS = {b"https://u:p@example.test", b"https://user:password@example.invalid", b"https://user:password@deb.debian.org"}


_KEY = re.compile(rb"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----|(?<![A-Za-z0-9_-])(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[A-Z0-9]{16})", re.I)
_URL = re.compile(rb"""(?:https?|ssh)://[^\s/@:"\']+:[^\s/@"\']+@[^\s/"']+""", re.I)
_ASSIGNMENT = re.compile(rb"""(?<![A-Za-z0-9_-])(?:api[_-]?key|access[_-]?token|password|secret)["']?\s*[:=]\s*(?:["']([A-Za-z0-9_./+!=-]{12,})["']|([A-Za-z0-9_./+!=-]{12,})(?=[\t ]*(?:\r?$|["'])))""", re.I | re.M)


def credential_finding(data):
    """The first credential-shaped match as (line, kind), or None. Key prefixes count only at a
    word start, so a hyphenated label containing one mid-word passes; never returns matched bytes."""
    data = re.sub(rb"sk-1234567890abcdef(?![A-Za-z0-9_-])", b"<public-redaction-fixture>", data)
    found = []
    match = _KEY.search(data)
    if match:
        found.append((match.start(), "private key" if match.group().startswith(b"-") else "API key or token"))
    for match in _URL.finditer(data):
        if match.group().lower() not in _DUMMY_URLS:
            found.append((match.start(), "URL with a password"))
            break
    for match in _ASSIGNMENT.finditer(data):
        if (match.group(1) or match.group(2)) not in _DUMMY_CREDENTIALS:
            found.append((match.start(), "password or key assignment"))
            break
    if not found:
        return None
    start, kind = min(found)
    return data.count(b"\n", 0, start) + 1, kind


def possible_credentials(data):
    """True when bytes hold a private key, provider token, credential URL or credential-shaped literal."""
    return credential_finding(data) is not None


def live_patterns(files):
    """Validated `v3/` patterns from a snapshot's live-files.json. The last segment may hold
    `*` anywhere; a folder segment may be `*` alone (any one folder), never the first. Files
    are .json or .md, and ability icons (.svg under abilities/), which the app checks on read."""
    item = files.get(LIVE_MANIFEST)
    if item is None:
        return ()
    try:
        value = json.loads(item[1])
    except ValueError:
        raise ValueError("invalid live-files.json") from None
    names = value.get("files") if isinstance(value, dict) and value.get("version") == 1 and set(value) <= {"version", "files", "_instructions"} else None
    if not isinstance(names, list) or len(names) > 256:
        raise ValueError("invalid live-files.json")
    for name in names:
        parts = name.split("/") if isinstance(name, str) else []
        if (not parts or len(name) > 200 or any(part in ("", ".", "..") for part in parts)
                or any("*" in part and part != "*" for part in parts[:-1]) or parts[0] == "*"
                or not (name.endswith((".json", ".md")) or name.startswith("abilities/") and name.endswith(".svg"))
                or name.startswith(LIVE_DENIED) or name == "live-files.json"
                or any(not (c.isalnum() or c in "._-*/") for c in name)):
            raise ValueError("invalid live-files.json entry")
    return tuple(sorted({"v3/" + name for name in names}))


def is_live(name, patterns):
    parts = name.split("/")
    return any(len(parts) == len(shape) and fnmatch.fnmatchcase(parts[-1], shape[-1])
               and all(want in ("*", part) for want, part in zip(shape[:-1], parts[:-1]))
               for shape in (pattern.split("/") for pattern in patterns))


def _live_folders(root, folder):
    """Checkout folders matching a pattern's folder part (`*` segments), never through a link."""
    found = [root]
    for part in folder.split("/") if folder else ():
        if part == "*":
            found = [child for parent in found for child in sorted(parent.iterdir())
                     if child.is_dir() and not child.is_symlink()]
        else:
            found = [parent / part for parent in found
                     if (parent / part).is_dir() and not (parent / part).is_symlink()]
    return found


def _live_target(root, relative):
    """Resolve a live file under the checkout without following any link."""
    path = Path(root)
    for part in relative.split("/"):
        if part in ("", ".", ".."):
            raise ValueError("invalid live file path")
        path = path / part
        if path.is_symlink():
            raise ValueError("live file path link forbidden")
    return path


def expose_live(root, patterns):
    """Make listed files and their folders readable by the app's distinct UID (the owner keeps writing)."""
    root = Path(root)
    for pattern in patterns:
        folder, _, leaf = pattern.removeprefix("v3/").rpartition("/")
        for path in (path for directory in _live_folders(root, folder) for path in directory.iterdir()):
            if path.is_symlink() or not path.is_file() or not fnmatch.fnmatchcase(path.name, leaf):
                continue
            mode = path.stat().st_mode & 0o777
            if mode & 0o044 != 0o044:
                path.chmod(mode | 0o044)
            for parent in path.parents:
                if parent == root.parent:
                    break
                mode = parent.stat().st_mode & 0o777
                if mode & 0o005 != 0o005:
                    parent.chmod(mode | 0o005)


def write_live(root, relative, body, expected):
    """Atomically replace a live file, or delete it when `body` is None, while its current
    bytes still match `expected` (None: absent). Returns the new digest (None once deleted)."""
    path = _live_target(root, relative)
    try:
        current = hashlib.sha256(path.read_bytes()).hexdigest()
    except FileNotFoundError:
        current = None
    if current != expected:
        raise ValueError("live file changed; reload before saving")
    if body is None:
        path.unlink(missing_ok=True)
        return None
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name("." + path.name + ".live-" + uuid.uuid4().hex)
    try:
        with temporary.open("xb") as output:
            output.write(body)
            output.flush()
            os.fsync(output.fileno())
        temporary.chmod(0o664)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)
    return hashlib.sha256(body).hexdigest()


# File Manager checkout edits (stream D2, BUILD-4). The app never writes the checkout itself: the
# broker makes these changes as the checkout owner, with the rules the worker's File Manager used
# (crates/modules/worker/src/manager.rs): protected folders refused, no link followed, a save only
# over the bytes the page loaded, a rename never replacing, a delete of at most 2000 entries.
CHECKOUT_VIRTUAL = "/live-checkout"
CHECKOUT_HIDDEN = (".git", "data", "target", "workspaces", "rollback", "runtime", "gate-runtime",
                   "host-build-service", "deployment-secrets", ".cache", "build-jobs")
CHECKOUT_MAX_FILE = 1024 * 1024
CHECKOUT_MAX_ENTRIES = 2000
_DIRECTORY = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC


def checkout_parts(raw, directory=False):
    """The checkout-relative parts of `raw` (relative, or under /live-checkout)."""
    if not isinstance(raw, str) or len(raw) > 1024 or "\0" in raw or "\\" in raw:
        raise ValueError("Invalid File Manager path")
    raw = "" if raw == CHECKOUT_VIRTUAL else raw.removeprefix(CHECKOUT_VIRTUAL + "/")
    if not raw:
        if directory:
            return []
        raise ValueError("A file path is required")
    items = raw.split("/")
    if raw.startswith("/") or any(item in ("", ".", "..") for item in items):
        raise ValueError("Path must stay inside the development checkout")
    if any(item in CHECKOUT_HIDDEN or item.startswith(".v3-") for item in items):
        raise ValueError("Protected checkout path")
    return items


def checkout_display(items):
    return CHECKOUT_VIRTUAL + ("/" + "/".join(items) if items else "")


def _checkout_directory(root, items, create=False):
    fd = os.open(root, _DIRECTORY)
    try:
        for item in items:
            if create:
                try:
                    os.mkdir(item, 0o2775, dir_fd=fd)
                except FileExistsError:
                    pass
            child = os.open(item, _DIRECTORY, dir_fd=fd)
            os.close(fd)
            fd = child
    except BaseException:
        os.close(fd)
        raise
    return fd


def _checkout_parent(root, raw, create=False):
    items = checkout_parts(raw)
    return _checkout_directory(root, items[:-1], create), items[-1], items


def _identity(info):
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns


def _checkout_bytes(parent, name):
    """The bounded regular file `name` and its status; None when it does not exist."""
    try:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=parent)
    except FileNotFoundError:
        return None
    except OSError as error:
        raise ValueError("Only bounded regular files are available") from error
    with os.fdopen(fd, "rb") as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_size > CHECKOUT_MAX_FILE:
            raise ValueError("Only bounded regular files are available")
        data = stream.read(CHECKOUT_MAX_FILE + 1)
        if len(data) > CHECKOUT_MAX_FILE or _identity(os.fstat(stream.fileno())) != _identity(before):
            raise ValueError("File changed during read")
    return data, before


def _rename_noreplace(source, old, target, new):
    import ctypes
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.renameat2(source, old.encode(), target, new.encode(), 1) != 0:  # RENAME_NOREPLACE
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def _walk_delete(parent, name, budget, remove):
    info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    if stat.S_ISLNK(info.st_mode) and remove:
        raise ValueError("Symlink entries unavailable")
    if stat.S_ISREG(info.st_mode) or stat.S_ISLNK(info.st_mode):
        if remove:
            os.unlink(name, dir_fd=parent)
        return budget
    if not stat.S_ISDIR(info.st_mode):
        raise ValueError("Only ordinary files and directories can be deleted")
    fd = os.open(name, _DIRECTORY, dir_fd=parent)
    try:
        for child in sorted(os.listdir(fd)):
            budget -= 1
            if budget < 0 or child in CHECKOUT_HIDDEN or child.startswith(".v3-"):
                raise ValueError("Directory contains protected or too many entries")
            budget = _walk_delete(fd, child, budget, remove)
    finally:
        os.close(fd)
    if remove:
        os.rmdir(name, dir_fd=parent)
    return budget


def checkout_write(root, args):
    """One File Manager change in the checkout at `root`: `write` (only over `expected_sha256`, empty
    for a new file, whose missing folders are created), `create` (`kind` file or dir), `rename` (never replacing) or `delete`. Returns
    (result for the page, changed paths as (checkout-relative path, sha256 or None, whole tree))."""
    action = args.get("action")
    known = {"write": {"action", "path", "content", "encoding", "expected_sha256"},
             "create": {"action", "path", "kind"}, "rename": {"action", "path", "new_path"},
             "delete": {"action", "path"}}.get(action)
    if known is None or set(args) != known:
        raise ValueError("Unsupported File Manager action")
    if action == "write":
        content, encoding, expected = args["content"], args["encoding"], args["expected_sha256"]
        if not isinstance(content, str) or encoding not in ("utf-8", "base64"):
            raise ValueError("Invalid file content")
        if encoding == "utf-8":
            data = content.encode()
        else:
            import base64, binascii
            try:
                data = base64.b64decode(content, validate=True)
            except (binascii.Error, ValueError):
                raise ValueError("Invalid file encoding") from None
        if len(data) > CHECKOUT_MAX_FILE:
            raise ValueError("File exceeds the one MiB editor limit")
        if not isinstance(expected, str) or not (expected == "" or re.fullmatch(r"[0-9a-f]{64}", expected)):
            raise ValueError("Expected file digest required")
        parent, name, items = _checkout_parent(root, args["path"], create=expected == "")
        temporary = ".v3-file-" + uuid.uuid4().hex
        try:
            old = _checkout_bytes(parent, name)
            if old is None and expected:
                raise ValueError("File disappeared; reload before saving")
            if old is not None and hashlib.sha256(old[0]).hexdigest() != expected:
                raise ValueError("File changed; reload before saving")
            mode = 0o664 if old is None else stat.S_IMODE(old[1].st_mode)
            fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=parent)
            with os.fdopen(fd, "wb") as output:
                output.write(data)
                output.flush()
                os.fchmod(output.fileno(), mode)
                os.fsync(output.fileno())
            if old is None:
                # A link never replaces a file that appeared meanwhile.
                os.link(temporary, name, src_dir_fd=parent, dst_dir_fd=parent, follow_symlinks=False)
            else:
                if _identity(os.stat(name, dir_fd=parent, follow_symlinks=False)) != _identity(old[1]):
                    raise ValueError("File changed during save")
                os.rename(temporary, name, src_dir_fd=parent, dst_dir_fd=parent)
            os.fsync(parent)
        finally:
            try:
                os.unlink(temporary, dir_fd=parent)
            except FileNotFoundError:
                pass
            os.close(parent)
        digest = hashlib.sha256(data).hexdigest()
        return ({"path": checkout_display(items), "size": len(data), "status": "ok", "sha256": digest},
                [("/".join(items), digest, False)])
    if action == "create":
        if args["kind"] not in ("file", "dir"):
            raise ValueError("Invalid entry kind")
        parent, name, items = _checkout_parent(root, args["path"])
        try:
            if args["kind"] == "dir":
                os.mkdir(name, 0o2775, dir_fd=parent)
            else:
                os.close(os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o664, dir_fd=parent))
            os.fsync(parent)
        finally:
            os.close(parent)
        empty = None if args["kind"] == "dir" else hashlib.sha256(b"").hexdigest()
        return ({"path": checkout_display(items), "kind": args["kind"], "status": "ok"},
                [("/".join(items), empty, args["kind"] == "dir")])
    if action == "rename":
        source, old_name, old_items = _checkout_parent(root, args["path"])
        try:
            target, new_name, new_items = _checkout_parent(root, args["new_path"])
            try:
                if stat.S_ISLNK(os.stat(old_name, dir_fd=source, follow_symlinks=False).st_mode):
                    raise ValueError("Symlink entries unavailable")
                _rename_noreplace(source, old_name, target, new_name)
                os.fsync(source)
                os.fsync(target)
            finally:
                os.close(target)
        finally:
            os.close(source)
        return ({"from": checkout_display(old_items), "to": checkout_display(new_items), "status": "ok"},
                [("/".join(old_items), None, True), ("/".join(new_items), None, True)])
    parent, name, items = _checkout_parent(root, args["path"])
    try:
        _walk_delete(parent, name, CHECKOUT_MAX_ENTRIES, False)
        _walk_delete(parent, name, CHECKOUT_MAX_ENTRIES, True)
        os.fsync(parent)
    finally:
        os.close(parent)
    return ({"path": checkout_display(items), "status": "deleted"}, [("/".join(items), None, True)])


_ENTRIES = {}


def entries(blob, validate):
    """The archive's files as {path: (mode, bytes)}. The same bytes are parsed once (keyed by their hash, so a changed
    blob never hits): a preflight parses its candidate several times, and since 12-21 (group J) the broker parses it
    once before taking its lock, so the locked part finds it here. Callers get their own dict."""
    validate(blob)
    key = hashlib.blake2b(blob, digest_size=32).digest()
    found = _ENTRIES.pop(key, None)
    if found is not None:
        _ENTRIES[key] = found  # used again: kept longest (group L)
    else:
        found = {}
        with tarfile.open(fileobj=io.BytesIO(blob), mode="r:") as archive:
            for member in archive:
                if member.isfile():
                    found[member.name.removeprefix("./")] = (
                        member.mode & 0o777, archive.extractfile(member).read())
        _ENTRIES[key] = found
        # Four archives (base, task, live, candidate: one preflight's set) of ~35 MB each stay parsed.
        while len(_ENTRIES) > 4:
            try:
                _ENTRIES.pop(next(iter(_ENTRIES)), None)
            except (RuntimeError, StopIteration):  # another thread changed it meanwhile
                break
    return dict(found)


def archive(files, validate):
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w") as stream:
        for name, (mode, body) in sorted(files.items()):
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(body), mode
            stream.addfile(info, io.BytesIO(body))
    blob = output.getvalue()
    validate(blob)
    return blob


def _fsync_path(path, flags=os.O_RDONLY):
    fd = os.open(path, flags | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def extract(root, blob, validate):
    if root.exists():
        raise ValueError("release snapshot already exists")
    root.mkdir(parents=True, mode=0o700)
    written = []
    for name, (mode, body) in entries(blob, validate).items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as output:
            output.write(body)
        path.chmod(mode)
        written.append(path)
    directories = [p for p in root.rglob("*") if p.is_dir()]
    # Every file, then every directory, is fsynced before return, as before. Issued together, the
    # journal commits them in groups: ~1,600 files one at a time took ~16 s (2026-11-03).
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        list(pool.map(_fsync_path, written))
        # Persist staged source directories before any release pointer selects them.
        list(pool.map(lambda directory: _fsync_path(directory, os.O_RDONLY | os.O_DIRECTORY), directories))
    _fsync_path(root, os.O_RDONLY | os.O_DIRECTORY)


# Root-installed executable plugin folders inside the source tree; never source inputs.
INSTALLED_PACKAGES = ("abilities/Core/mcp/package",)


def installed_package(name):
    return any(("/" + package + "/") in ("/" + name) for package in INSTALLED_PACKAGES)


def snapshot(root, allowlist, validate):
    files = {}
    for allowed in allowlist:
        path = root / allowed
        if not path.exists():
            continue
        paths = [path] if path.is_file() else path.rglob("*")
        for entry in paths:
            if entry.is_symlink():
                raise ValueError("source workspace symlink forbidden")
            if entry.is_dir():
                continue
            if not entry.is_file():
                raise ValueError("source workspace special file forbidden")
            name = entry.relative_to(root).as_posix()
            if "__pycache__" in entry.parts or name.endswith((".pyc", ".pyo")) or installed_package(name):
                continue
            info = entry.stat()
            if info.st_size > (MAX_INSPECTION_FILE if inspection_path(name) else 16 * 1024 * 1024) or len(files) > 20000:
                raise ValueError("source workspace input bound exceeded")
            files[name] = (info.st_mode & 0o777, entry.read_bytes())
    return archive(files, validate)


def candidate_entries(blob,validate):
    """Validate every member while retaining source bytes and only streamed inspection attestations."""
    validate(blob);source={};inspection={};seen=set()
    with tarfile.open(fileobj=io.BytesIO(blob),mode="r:")as archive:
        for member in archive:
            if not member.isfile():continue
            name=member.name.removeprefix("./")
            if name in seen:raise ValueError("Duplicate candidate input")
            seen.add(name)
            with archive.extractfile(member)as body:
                if inspection_path(name):
                    if member.size>MAX_INSPECTION_FILE:raise ValueError("Inspection input exceeds bound")
                    digest=hashlib.sha256();size=0
                    while chunk:=body.read(1024*1024):digest.update(chunk);size+=len(chunk)
                    if size!=member.size:raise ValueError("Incomplete inspection input")
                    inspection[name]=(member.mode&0o777,size,digest.hexdigest())
                else:source[name]=(member.mode&0o777,body.read())
    return source,inspection


def source_differs(before, after):
    """Compare (mode, bytes) entries by bytes and executable bit, the only mode receipts bind."""
    # A private-tree mode rewrite (for example 0664 -> 0600) is not a source change.
    if before is None or after is None:return before is not after
    return before[1] != after[1] or (before[0] ^ after[0]) & 0o100 != 0


_CANDIDATE_ENTRIES = {}


def _parsed_once(blob, validate):
    """candidate() only reads its parsed inputs, and finish/preflight pass the same few blobs repeatedly."""
    key = (hashlib.blake2b(blob, digest_size=32).digest(), validate)
    found = _CANDIDATE_ENTRIES.get(key)
    if found is None:
        found = _CANDIDATE_ENTRIES[key] = candidate_entries(blob, validate)
        while len(_CANDIDATE_ENTRIES) > 4:  # each holds one context's source bytes (~20 MB)
            try:
                _CANDIDATE_ENTRIES.pop(next(iter(_CANDIDATE_ENTRIES)), None)
            except (RuntimeError, StopIteration):  # another thread changed it meanwhile (as in entries)
                break
    return found


class SourceConflict(ValueError):
    """A checked merge refused because live source changed the same path as the task.

    The structured rows carry only paths, kinds and content hashes; source bytes never
    enter a receipt, log or reply."""

    def __init__(self, conflicts):
        self.conflicts = conflicts
        names = ", ".join(row["path"] for row in conflicts[:5])
        super().__init__("source conflict: " + names)


def conflict_row(name, base, task, live):
    """Describe one same-file conflict without exposing content."""
    def digest(value):
        return None if value is None else hashlib.sha256(value[1]).hexdigest()
    if base is None and task is not None:
        kind = "added"
    elif task is None:
        kind = "deleted"
    else:
        kind = "modified"
    return {"path": name.removeprefix("v3/"), "kind": kind,
            "base_sha256": digest(base), "task_sha256": digest(task),
            "live_sha256": digest(live), "base_lines": conflict_lines(base, task, live)}


def conflict_lines(base, task, live):
    """Name the base line ranges both the task and live source changed, so the agent can fix only those."""
    if base is None or task is None or live is None:
        return []
    try:
        old, mine, theirs = (value[1].decode("utf-8").splitlines() for value in (base, task, live))
    except UnicodeDecodeError:
        return []
    def edits(other):
        matcher = difflib.SequenceMatcher(None, old, other, autojunk=False)
        return [(i1, i2) for tag, i1, i2, _, _ in matcher.get_opcodes() if tag != "equal"]
    found = []
    # Once, not per edit of mine (#563, 12-25: 20 s to 2 min of computing after a release, slowing every broker request).
    ours, others = edits(mine), edits(theirs)
    for a1, a2 in ours:
        for b1, b2 in others:
            if a1 <= b2 and b1 <= a2:
                start = min(a1, b1) + 1
                label = f"{start}-{max(a2, b2, start)}"
                if label not in found:
                    found.append(label)
    if not found and ours and others:
        # git merge-file pairs repeated lines its own way, so it can refuse edits that only lie close together here (#911):
        # name the closest pair.
        (a1, a2), (b1, b2) = min(((a, b) for a in ours for b in others), key=lambda p: max(p[0][0] - p[1][1], p[1][0] - p[0][1]))
        found.append(f"{min(a1, b1) + 1}-{max(a2, b2, min(a1, b1) + 1)}")
    return found[:10]


def conflict_places(rows):
    """The files of conflict rows with the lines both sides changed, or why there are none, for a message."""
    def place(row):
        if row.get("base_lines"):
            return " lines " + ", ".join(row["base_lines"])
        if row.get("base_sha256") is None:
            return " (both added it)"
        if row.get("task_sha256") is None or row.get("live_sha256") is None:
            return " (one side deleted it)"
        return " (no line numbers: not a text file, or only its last line ending differs)"
    return "; ".join(row["path"] + place(row) for row in rows[:10])


def new_conflicts(rows, released, told):
    """The conflict rows the release that changed the paths `released` brought, and what to remember as told. A conflict
    stays until its owner settles it, so a later release would otherwise be blamed for it again (#911)."""
    new = [row for row in rows if "v3/" + row["path"] in released
           and told.get(row["path"]) != [row.get("task_sha256"), row.get("base_lines")]]
    return new, {**told, **{row["path"]: [row.get("task_sha256"), row.get("base_lines")] for row in new}}


MAX_MERGE_BYTES = 4 * 1024 * 1024


def merged_mode(base, task, live):
    """The mode of a file merged from both sides: live's when only live changed the executable bit (#683)."""
    return live[0] if (task[0] ^ base[0]) & 0o100 == 0 and (live[0] ^ base[0]) & 0o100 else task[0]


def merge_lines(base, task, live):
    """Three-way line merge of one file changed by both the task and live source.

    Returns the merged (mode, bytes) only when git merge-file reports no overlapping
    hunks; binary, oversized or overlapping files return None and stay a conflict."""
    if base is None or task is None or live is None:
        return None
    texts = (base[1], task[1], live[1])
    if any(len(t) > MAX_MERGE_BYTES or b"\0" in t for t in texts):
        return None
    with tempfile.TemporaryDirectory(prefix="merge-") as folder:
        paths = []
        for label, text in zip(("task", "base", "live"), (texts[1], texts[0], texts[2])):
            path = os.path.join(folder, label)
            with open(path, "wb") as handle:
                handle.write(text)
            paths.append(path)
        result = subprocess.run(["git", "merge-file", "-p", *paths], capture_output=True, timeout=30)
    if result.returncode != 0:
        return None
    return (merged_mode(base, task, live), result.stdout)


CARGO_LOCK = "v3/Cargo.lock"


def _lock_parts(text):
    """(header, {(name, version, source): (fields, dependencies)}, trailer) of a Cargo.lock made only of
    [[package]] blocks after its header; None for any other shape (another table, unreadable text)."""
    try:
        text = text.decode("utf-8")
    except UnicodeDecodeError:
        return None
    trailer = text[len(text.rstrip("\n")):]
    header, *bodies = ("\n" + text.rstrip("\n")).split("\n[[package]]\n")
    if "[[package]]" in header or any(line.startswith("[") for body in bodies for line in body.splitlines()):
        return None
    packages = {}
    for body in bodies:
        fields, dependencies, inside = [], None, False
        for line in body.rstrip("\n").split("\n"):
            if line == "dependencies = [":
                inside, dependencies = True, []
            elif inside and line == "]":
                inside = False
            elif inside:
                dependencies.append(line.strip().rstrip(","))
            else:
                fields.append(line)
        value = dict(m.groups() for m in (re.fullmatch(r'(\w+) = "(.*)"', f) for f in fields) if m)
        if inside or "name" not in value or "version" not in value:
            return None
        key = (value["name"], value["version"], value.get("source", ""))
        if key in packages:
            return None
        packages[key] = (tuple(fields), tuple(dependencies) if dependencies else None)
    return header.removeprefix("\n"), packages, trailer


def _version_key(version):
    """Semver order as Cargo orders package ids (a pre-release before its release)."""
    core, _, pre = version.partition("+")[0].partition("-")
    return tuple(int(x) if x.isdigit() else 0 for x in core.split(".")), pre == "", pre


def merge_cargo_lock(base, task, live):
    """Three-way merge of Cargo.lock per [[package]] block, for two drafts that both added crates.

    A package changed on one side takes that side's block; one changed on both sides merges only when its other
    fields agree, its dependency list then taking both sides' additions and removals. A crate name whose versions
    both sides changed differently, or a header changed on both, stays a conflict (None), as does any other shape.
    Blocks keep Cargo's own text, sorted as Cargo sorts them (name, semver version, source). Every compile runs
    --locked, so a merged lock Cargo would write differently for the merged manifests fails that compile."""
    if base is None or task is None or live is None:
        return None
    parts = [_lock_parts(entry[1]) for entry in (base, task, live)]
    if any(part is None for part in parts):
        return None
    (base_header, old, _), (task_header, ours, _), (live_header, theirs, trailer) = parts
    if task_header != base_header and live_header != base_header and task_header != live_header:
        return None
    header = task_header if task_header != base_header else live_header
    versions = lambda side, name: {k for k in side if k[0] == name}
    for name in {k[0] for k in (*old, *ours, *theirs)}:
        had, mine, other = versions(old, name), versions(ours, name), versions(theirs, name)
        if mine != had and other != had and mine != other:
            return None
    merged = {}
    for key in set(old) | set(ours) | set(theirs):
        b, t, l = old.get(key), ours.get(key), theirs.get(key)
        if t == b:
            value = l
        elif l == b or t == l:
            value = t
        elif None in (b, t, l):
            return None
        else:
            fields = l[0] if t[0] == b[0] else t[0] if l[0] == b[0] else None
            if fields is None:
                return None
            had, mine, other = (set(x[1] or ()) for x in (b, t, l))
            value = (fields, tuple(sorted((other | (mine - had)) - (had - mine))) or None)
        if value is not None:
            merged[key] = value
    bodies = []
    for key in sorted(merged, key=lambda k: (k[0], _version_key(k[1]), k[2])):
        fields, dependencies = merged[key]
        lines = list(fields) + (["dependencies = ["] + [" " + d + "," for d in dependencies] + ["]"] if dependencies else [])
        bodies.append("\n".join(lines))
    # Cargo's layout: the header, a blank line, then the blocks separated by blank lines.
    text = header + ("\n" if header else "") + "\n\n".join("[[package]]\n" + body for body in bodies) + trailer
    return (merged_mode(base, task, live), text.encode("utf-8"))


# List the source paths (without the v3/ prefix) a draft changes against its base.
def changed_paths(base_blob, task_blob, validate):
    base, task = (_parsed_once(value, validate)[0] for value in (base_blob, task_blob))
    return sorted(name.removeprefix("v3/") for name in set(base) | set(task)
                  if not retired(name) and source_differs(base.get(name), task.get(name)))


# Build a rebased draft's new base: live source, with live files at their checkout bytes.
def rebased_base(live_blob, checkout_blob, validate):
    """Release admission merges live files against the checkout, so a base holding the release
    snapshot's stale live-file bytes would make every later delete or edit of them a conflict."""
    if checkout_blob is None:
        return live_blob
    live, current = _parsed_once(live_blob, validate)[0], _parsed_once(checkout_blob, validate)[0]
    patterns = live_patterns(live)
    base = {name: value for name, value in live.items() if not retired(name) and not is_live(name, patterns)}
    base.update({name: value for name, value in current.items() if not retired(name) and is_live(name, patterns)})
    return archive(base, validate)


def candidate(base_blob, task_blob, live_blob, validate, *, allow_empty=False, skip_live=False, merge=True, checkout=None,
              keep_deletes=False):
    """Merge a task onto live source; `checkout` (the checkout's bytes) is the live side of live files.

    The release snapshot keeps stale bytes for live files the app saves in place, so without
    `checkout` a live file takes the task's bytes; with it, a live file is three-way merged like
    any other file and overlapping lines are a SourceConflict.

    A task that deletes a file live source changed since base is a conflict (a delete cannot be
    line-merged), unless `keep_deletes`: then the delete wins. Only reopen/take_over's rebase
    passes it, and it reports those files so the caller sees the live edit it drops."""
    (base,base_inspection),(task,task_inspection),(live,_) = (_parsed_once(value,validate)for value in (base_blob,task_blob,live_blob))
    current = _parsed_once(checkout,validate)[0] if checkout is not None else None
    # Same attested identity without holding private inspection bodies in memory.
    if base_inspection!=task_inspection:raise ValueError("read-only inspection snapshot changed")
    changed = [name for name in sorted(set(base) | set(task))
               if not retired(name)
               and source_differs(base.get(name), task.get(name))]
    if (not changed and not allow_empty) or len(changed) > MAX_CHANGED_PATHS or any(
            not name.startswith("v3/") or name.startswith("v3/data/")
            for name in changed):
        raise ValueError("isolated task has no bounded V3 source changes")
    if LIVE_MANIFEST in changed:
        live_patterns(task)
    patterns = live_patterns(live)
    held = {name for name in changed if is_live(name, patterns)}
    if skip_live:
        changed = [name for name in changed if name not in held]
    merged = {name: value for name, value in live.items() if not retired(name)}
    if current is not None:
        # The release snapshot keeps stale bytes of live files the app saves and commits in place
        # (a live-config commit may have deleted or changed them since): take them from the checkout.
        merged = {name: value for name, value in merged.items() if not is_live(name, patterns)}
        merged.update({name: value for name, value in current.items() if not retired(name) and is_live(name, patterns)})
    conflicts = []
    for name in changed:
        if name == "v3/docs/index.md" and live.get(name) not in (base.get(name), task.get(name)):
            # The docs index is never merged: keep live and let the broker regenerate it.
            continue
        other = live.get(name) if name not in held else current.get(name) if current is not None else task.get(name)
        # Live changed the file only when its bytes or executable bit differ from both sides; a mode rewrite is not a change.
        if source_differs(other, base.get(name)) and source_differs(other, task.get(name)):
            if keep_deletes and name not in task:
                merged.pop(name, None)
                continue
            # Both sides changed the file: keep both when their lines do not overlap.
            # Cargo.lock merges per package block: two added crates often touch neighbouring lines.
            joined = ((merge_cargo_lock if name == CARGO_LOCK else merge_lines)(base.get(name), task.get(name), other)
                      if merge else None)
            if joined is not None:
                merged[name] = joined
                continue
            # Report every conflict in one reply so one decision can name the whole set.
            conflicts.append(conflict_row(name, base.get(name), task.get(name), other))
            continue
        if name in task:
            merged[name] = task[name]
        else:
            merged.pop(name, None)
    if conflicts:
        raise SourceConflict(conflicts)
    return archive(merged, validate), changed


def compensating_candidate(before_blob,after_blob,live_blob,owned_paths,validate):
    """Invert only one receipt's changed source onto latest source, preserving later independent edits."""
    before,_=candidate_entries(before_blob,validate);after,_=candidate_entries(after_blob,validate)
    paths=sorted(set(owned_paths))
    if not paths or len(paths)>MAX_CHANGED_PATHS or any(not path.startswith("v3/")or path.startswith("v3/data/")for path in paths):raise ValueError("Bounded receipt-owned source paths required")
    reverse=dict(after)
    for path in paths:
        if path in before:reverse[path]=before[path]
        else:reverse.pop(path,None)
    # Reuse the normal explicit same-file conflict contract; no automatic hunk merge.
    return candidate(archive(after,validate),archive(reverse,validate),live_blob,validate,merge=False)


ABILITY_TARGETS = ("/opt/v3/abilities", "/opt/v3/plugins/abilities")
LEGACY_TARGETS = {"/live-checkout": "/code", "/live-checkout/plugins": "/code/plugins",
                  "/run/v3": "/runtime", "/run/v3/gate": "/runtime/gate"}


def release_mounts(previous, root, asset_root=None, layout=None):
    """Pin code mounts and expose the read-only active guidance snapshot to API and loop.

    Earlier containers used /live-checkout and /run/v3; their mounts move to /code and
    /runtime. With `layout` (config.layout), live folders follow the installation config
    instead of the previous container, so a folder move needs only a config change.
    """
    abilities = "/opt/v3/abilities"
    mapping = {
        "/opt/v3/config": "v3/config",
        "/opt/v3/ui": "v3/ui",
        abilities: "v3/abilities",
    }
    host = dict(previous)
    host["Mounts"] = [dict(item, Target=LEGACY_TARGETS.get(item.get("Target"), item.get("Target")))
                      for item in host.get("Mounts") or []]
    mounts = []
    seen = set()
    # Only the API mounts the checkout writable; the loop's read-only checkout is for live files.
    api = any(item.get("Target") == "/code" and not item.get("ReadOnly")
              for item in host.get("Mounts") or [])
    legacy_assets = {"/opt/v3/ui", "/opt/v3/shared-ui/shared/css",
                     "/opt/v3/shared-ui/main-panel/agents",
                     "/opt/v3/shared-ui/vendor/fonts",
                     "/opt/v3/shared-ui/vendor/lucide",
                     "/opt/v3/shared-ui/favicon.svg"}
    # A loop created after the first conversion already has the whole checkout.
    whole_checkout = any(item.get("Target") == "/code" for item in host.get("Mounts") or [])
    for mount in host.get("Mounts") or []:
        mount = dict(mount)
        target = mount.get("Target")
        if target in ABILITY_TARGETS and target != abilities:
            mount["Target"] = target = abilities
        if target == "/live-v3":
            # The retired in-app promotion broker's frozen-source mount. Older API containers
            # read their abilities from it; they read the release snapshot below instead.
            continue
        if api and asset_root is not None and target in legacy_assets:
            continue
        if target == "/code/plugins" and whole_checkout:
            # Docker rejects a duplicate /code target; the nested read-only mount is redundant.
            continue
        if target == "/code/plugins":
            # The loop reads live files anywhere in the checkout and never writes it.
            mount.update(Source=str(Path(mount["Source"]).parent), Target="/code", ReadOnly=True)
            target = "/code"
        if layout is not None and target in layout:
            mount["Source"] = str(layout[target])
        if asset_root is not None and target == "/opt/v3/assets":
            mount["Source"] = str(asset_root)
            mount["ReadOnly"] = True
            seen.add(target)
        elif target in mapping:
            source = root / mapping[target]
            if not source.exists() or source.is_symlink():
                raise ValueError("release mount input unavailable: " + str(target))
            mount["Source"] = str(source)
            mount["ReadOnly"] = True
            seen.add(target)
        mounts.append(mount)
    if asset_root is not None and "/opt/v3/assets" not in seen:
        if not asset_root.is_dir() or asset_root.is_symlink():
            raise ValueError("stable asset mount unavailable")
        mounts.append({"Type": "bind", "Source": str(asset_root),
                       "Target": "/opt/v3/assets", "ReadOnly": True})
        seen.add("/opt/v3/assets")
    if api and abilities not in seen:
        # The API decides tool authority (build lease renewal, policy pages) from the same
        # read-only ability snapshot the loop runs.
        source = root / mapping[abilities]
        if not source.is_dir() or source.is_symlink():
            raise ValueError("release mount input unavailable: " + abilities)
        mounts.append({"Type": "bind", "Source": str(source),
                       "Target": abilities, "ReadOnly": True})
        seen.add(abilities)
    required = ({"/opt/v3/assets" if asset_root is not None else "/opt/v3/ui"} if api
                else {abilities} | ({"/opt/v3/assets"} if asset_root is not None else set()))
    if not required <= seen:
        raise ValueError("required release mounts absent")
    host["Mounts"] = mounts
    return host

def checkout_mode(mode):
    """Shared source stays readable to every local identity and writable to the
    webagent-source group (checkout owner, tool worker); only the owner execute bit
    is source identity."""
    return 0o775 if mode & 0o100 else 0o664


def make_source_parents(root, path):
    """Create missing parent folders as 2775 (group-writable, keeping the checkout's
    webagent-source group) regardless of the broker's private umask."""
    missing = []
    for parent in path.parents:
        if parent == root or parent.exists():
            break
        missing.append(parent)
    for parent in reversed(missing):
        parent.mkdir()
        parent.chmod(0o2775)


# The release-generated docs index: never drift, never a promotion conflict.
DOCS_INDEX = "v3/docs/index.md"


# Merge two line-based edits of the same base text; None when they touch the same lines differently.
def merge3(base, ours, theirs):
    if ours == theirs or theirs == base:
        return ours
    if ours == base:
        return theirs
    if base is None or ours is None or theirs is None:
        return None
    # A real three-way merge (git merge-file): a change made on both sides (12-22: a paragraph another release had
    # already promoted, when the release's base predated it) merges once. The former difflib hunk merge matched only
    # identical hunks and inserted that paragraph twice in docs/capacity.md. Any conflict or error returns None.
    with tempfile.TemporaryDirectory() as folder:
        paths = []
        for name, body in (("ours", ours), ("base", base), ("theirs", theirs)):
            path = Path(folder) / name
            path.write_bytes(body)
            paths.append(str(path))
        try:
            done = subprocess.run(["git", "merge-file", "-p", "-q", *paths], capture_output=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            return None
    return done.stdout if done.returncode == 0 else None


def promote_checkout(root, before_blob, after_blob, changed, validate, standalone=False, base_blob=None, skipped=None,
                     dry_run=False):
    """Copy a healthy release's changed files into the shared source checkout.

    dry_run runs every check and returns the number of files it would write, writing nothing.

    A live file is checked against the task's `base_blob` bytes when given: the
    released copy is stale by design, and an in-place edit since the task began
    must stop promotion instead of being overwritten. When `skipped` is a list,
    a file changed in the checkout is left untouched and its name appended there
    while the other files are still copied; otherwise any such file stops it all."""
    before, after = entries(before_blob, validate), entries(after_blob, validate)
    base = entries(base_blob, validate) if base_blob is not None else None
    patterns = live_patterns(after)
    root = Path(root).resolve()
    actions = []
    for name in changed:
        if not name.startswith("v3/") or name.startswith("v3/data/"):
            raise ValueError("checkout promotion path outside V3 source")
        # Archives keep stable v3/ names; the independent checkout starts at that root.
        path = root / (name.removeprefix("v3/") if standalone else name)
        for parent in (path, *path.parents):
            if parent == root:
                break
            if parent.is_symlink():
                raise ValueError("checkout promotion symlink forbidden")
        if path.exists():
            if not path.is_file():
                raise ValueError("checkout promotion special file forbidden")
            info = path.stat()
            current = (info.st_mode & 0o777, path.read_bytes())
        else:
            current = None
        current_body = current[1] if current is not None else None
        target = after.get(name)
        target = (checkout_mode(target[0]), target[1]) if target is not None else None
        source = base if base is not None and is_live(name, patterns) else before
        before_body = source[name][1] if name in source else None
        after_body = after[name][1] if name in after else None
        if name == DOCS_INDEX:
            # The broker regenerates the index for every release; a checkout copy is never kept.
            pass
        elif current_body not in (before_body, after_body):
            merged = merge3(before_body, current_body, after_body)
            if merged is not None and target is not None:
                # The release already holds (or cleanly merges with) the checkout's own change.
                target = (target[0], merged)
                if current != target:
                    actions.append((path, target))
                continue
            if skipped is None:
                raise ValueError("checkout changed during release: " + name)
            skipped.append(name)
            continue
        if current != target:
            actions.append((path, target))
    if dry_run:
        return len(actions)
    for path, target in actions:
        if target is None:
            path.unlink()
            continue
        mode, body = target
        make_source_parents(root, path)
        temporary = path.with_name(path.name + ".release-" + uuid.uuid4().hex)
        try:
            with temporary.open("xb") as output:
                output.write(body)
                output.flush()
                os.fsync(output.fileno())
            temporary.chmod(mode)
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)
    return len(actions)


def checkout_matches(root, after_blob, changed, validate, standalone=False):
    """Reconcile a completed deployment without writing the shared checkout."""
    after = entries(after_blob, validate)
    root = Path(root).resolve()
    for name in changed:
        if not name.startswith("v3/") or name.startswith("v3/data/"):
            return False
        # Archives keep stable v3/ names; the independent checkout starts at that root.
        path = root / (name.removeprefix("v3/") if standalone else name)
        for parent in (path, *path.parents):
            if parent == root:
                break
            if parent.is_symlink():
                return False
        if path.exists():
            if not path.is_file():
                return False
            info = path.stat()
            current = (info.st_mode & 0o777, path.read_bytes())
        else:
            current = None
        target = after.get(name)
        if current != ((checkout_mode(target[0]), target[1]) if target is not None else None):
            return False
    return True


WEB_STAMPED = ("v3/web/index.html", "v3/web/embed/embed.html")
WEB_VERSION_FILE = "v3/web/shell/version.js"
_WEB_REFERENCE = re.compile(rb"(/web/[A-Za-z0-9._/-]+)\?v=[A-Za-z0-9._-]*")
_PAGE_STAMP = re.compile(rb"(/web/[A-Za-z0-9._/-]+)\?v=[a-f0-9]{12}(?![A-Za-z0-9._-])")
_WEB_VERSION = re.compile(rb"(WEB_ASSET_VERSION\s*=\s*')[^']*(')")


def _stamp(data):
    return hashlib.sha256(data).hexdigest()[:12]


# A literal module path in `import ... from '…'`, `import '…'` or `import(…)`, relative or /web/.
_WEB_IMPORT = re.compile(rb"""(\b(?:from|import)\s*\(?\s*)(['"`])((?:\.{1,2}/|/web/)[A-Za-z0-9._/${}-]*\.js)\2""")


def _stamp_imports(name, data, files, version):
    """Give each literal module import of a release file the release-wide stamp, so the
    browser keeps every module without revalidating it. One stamp for all modules keeps a
    module that is imported along two paths a single instance."""
    folder = posixpath.dirname(name)
    def replace(match):
        path = match.group(3).decode()
        target = "v3" + path if path.startswith("/web/") else posixpath.normpath(posixpath.join(folder, path))
        if "${" not in path and target not in files:
            return match.group(0)
        quote = match.group(2)
        return match.group(1) + quote + match.group(3) + b"?v=" + version + quote
    return _WEB_IMPORT.sub(replace, data)


# Set the web UI cache stamps from content hashes when freezing a release copy.
def stamp_web_assets(files):
    """Each `/web/<file>?v=` in the release pages becomes the first 12 hex digits of that
    file's SHA-256, so only changed files refetch; WEB_ASSET_VERSION becomes the same
    length of SHA-256 over every web/ file's name and bytes (sorted, before stamping).
    A reference to a file the release lacks keeps its source stamp. Every literal module
    import inside web/ code (vendor/ aside) gets `?v=` plus WEB_ASSET_VERSION, so the server
    serves modules as immutable too. Source is untouched.

    The page stamps are taken last, from the bytes actually served: shell.js's source can stay
    the same while its import stamps move to a new release, and a stamp from the source would
    let a browser keep the immutable old shell.js, and with it every old module, for a year."""
    web = sorted(name for name in files if name.startswith("v3/web/"))
    if not web:
        return files
    files = dict(files)
    whole = hashlib.sha256()
    for name in web:
        whole.update(name.encode() + b"\0" + hashlib.sha256(files[name][1]).digest())
    version = whole.hexdigest()[:12].encode()
    for name in web:
        if name.endswith(".js") and not name.startswith("v3/web/vendor/"):
            mode, data = files[name]
            files[name] = (mode, _stamp_imports(name, data, files, version))
    if WEB_VERSION_FILE in files:
        mode, data = files[WEB_VERSION_FILE]
        files[WEB_VERSION_FILE] = (mode, _WEB_VERSION.sub(lambda m: m.group(1) + version + m.group(2), data, count=1))
    for name in WEB_STAMPED:
        if name not in files:
            continue
        mode, data = files[name]
        def replace(match):
            target = files.get("v3" + match.group(1).decode())
            return match.group(0) if target is None else match.group(1) + b"?v=" + _stamp(target[1]).encode()
        files[name] = (mode, _WEB_REFERENCE.sub(replace, data))
    return files


def web_unstamper(web):
    """A function (path under web, bytes) -> the bytes before stamp_web_assets' module stamps:
    import stamps removed, WEB_ASSET_VERSION and the stamps in the release pages (WEB_STAMPED) back to
    their 'dev' placeholder. Identity when the tree carries no stamp. The release-wide version changes with any web file, so stamped bytes
    of every module move on any web change; fixture runs and their traces use the plain bytes."""
    web = Path(web)
    found = _WEB_VERSION.search((web / "shell/version.js").read_bytes()) if (web / "shell/version.js").is_file() else None
    if not found:
        return lambda rel, data: data
    version = re.escape(re.search(rb"'([^']*)'", found.group(0)).group(1))
    stamp = re.compile(rb"(\.js)\?v=" + version + rb"(['\"`])")
    def plain(rel, data):
        rel = PurePosixPath(rel)
        if "v3/web/" + rel.as_posix() in WEB_STAMPED:
            return _PAGE_STAMP.sub(rb"\1?v=dev", data)
        if rel.suffix != ".js" or rel.parts[0] == "vendor":
            return data
        data = stamp.sub(rb"\1\2", data)
        return _WEB_VERSION.sub(rb"\1dev\2", data, count=1) if rel.as_posix() == "shell/version.js" else data
    return plain


def unstamp_web_tree(web):
    """Undo the module import stamps (_stamp_imports) and the page stamps in a copied web/ tree. UI fixtures
    load modules by plain paths, so stamped imports there would load a second copy of each. A page stamp moves
    with every release that changes a file the page names, so a page test passed early in a build never counted
    at its end (12-31, ea10f6da: 15 tests, 7 min, over stamps alone)."""
    web = Path(web)
    plain = web_unstamper(web)
    # The pages, every module, and last shell/version.js, which the unstamper reads its version from.
    pages = [web / name.removeprefix("v3/web/") for name in WEB_STAMPED]
    paths = pages + sorted(web.rglob("*.js"), key=lambda p: p == web / "shell/version.js")
    for path in paths:
        if path.is_symlink() or not path.is_file():
            continue
        data = path.read_bytes()
        cleaned = plain(path.relative_to(web).as_posix(), data)
        if cleaned != data:
            _write_copy(path, cleaned)


def ui_test_mount(root, scratch, tracer):
    """Copy a release's UI trees (v3/ui, v3/web, v3/brand, ui) from root into a fresh folder under scratch for
    the fixture container, with the module import stamps undone and every folder 0755. root may be a
    frozen release copy (0444 files, 0555 folders): the copy keeps those file modes. A broker install
    trial (lifecycle.py trial) runs this same code from the candidate broker before it goes live."""
    root, scratch = Path(root), Path(scratch)
    scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
    if scratch.is_symlink():
        raise ValueError("UI test mount directory symlink")
    mount = Path(tempfile.mkdtemp(dir=scratch))
    try:
        for tree in ("v3/ui", "v3/web", "v3/brand", "ui"):
            if (root / tree).is_symlink():
                raise ValueError("UI tree symlink")
            if (root / tree).is_dir():
                shutil.copytree(root / tree, mount / tree, symlinks=True)
        # Fixtures import modules by plain path; the release's import stamps would load a second copy of each.
        unstamp_web_tree(mount / "v3/web")
        (mount / ".ui-trace.cjs").write_text(tracer)
        for path in [mount, *mount.rglob("*")]:
            if path.is_dir() and not path.is_symlink():
                path.chmod(0o755)
        (mount / ".ui-trace.cjs").chmod(0o644)
    except BaseException:
        shutil.rmtree(mount, ignore_errors=True)
        raise
    return mount


def ui_test_command(mount, image, uid, gid, names, tests, concurrency=1):
    """The fixture container: no application credentials, mounts, authentication state or external network.
    concurrency (scheduler.ui_test_concurrency) runs that many fixture files at once, each with the
    single-file allowance (memory, processes, CPU, /dev/shm, /tmp); 1 is the original serial recipe."""
    n = concurrency
    return ["docker", "run", "--rm", "--network", "none", "--init", "--read-only", "--cap-drop", "ALL",
            "--security-opt", "no-new-privileges", "--user", str(uid) + ":" + str(gid),
            "--memory", str(n) + "g", "--pids-limit", str(256 * n), "--cpus", str(n), "--shm-size", str(256 * n) + "m",
            "--tmpfs", "/tmp:rw,size=" + str(512 * n) + "m,mode=1777", "--env", "HOME=/tmp", "--env", "NODE_PATH=/opt/ui-tests/node_modules",
            "--env", "PLAYWRIGHT_MODULE=/opt/ui-tests/playwright-entry.cjs",
            "--env", "CHROMIUM_PATH=/opt/ui-tests/chromium", "--env", "BROWSER_EXECUTABLE=/opt/ui-tests/chromium",
            "--env", "NODE_OPTIONS=--require=/candidate/.ui-trace.cjs",
            "--mount", "type=bind,src=" + str(mount) + ",dst=/candidate,readonly", "--workdir", "/candidate/v3",
            "--entrypoint", "node", image, "--experimental-vm-modules", "--test", "--test-concurrency=" + str(n),
            *["--test-name-pattern=^" + re.escape(n) + "$" for n in names], *["/candidate/" + p for p in tests]]


def _write_copy(path, data):
    """Rewrite a file of a copied tree; the copy keeps the release's read-only modes."""
    mode = path.stat().st_mode
    path.chmod(mode | 0o200)
    path.write_bytes(data)
    path.chmod(mode)


def stage_assets(root, job_id, blob, validate):
    """Freeze the tested source, including served UI and workspace templates, with the
    web/ cache stamps set from content hashes (stamp_web_assets)."""
    uuid.UUID(job_id)
    files = stamp_web_assets(entries(blob, validate))
    if "v3/web/index.html" not in files:
        raise ValueError("UI release has no application entrypoint")
    if root.is_symlink():
        raise ValueError("asset root symlink forbidden")
    root.mkdir(parents=True, exist_ok=True, mode=0o755)
    root.chmod(0o755)
    revisions = root / "releases"
    if revisions.is_symlink():
        raise ValueError("asset revisions symlink forbidden")
    revisions.mkdir(exist_ok=True, mode=0o755)
    revisions.chmod(0o755)
    destination = revisions / job_id
    if destination.exists():
        existing = {name:item for name,item in entries(
            snapshot(destination, ("v3", "ui"), lambda _: None), lambda _: None).items()
            if not name.startswith("v3/.code-index/")}
        for name in list(existing):
            if name=="v3/plugins/engine/catalog.json":
                if name in files:existing[name]=files[name]
                else:existing.pop(name)
            elif name.startswith("v3/plugins/engine/")and "/artifact/"in name:existing.pop(name)
            elif name.startswith("v3/plugins/engine/")and name.endswith("/component.json")and name in files:
                value=json.loads(existing[name][1]);value.pop("artifact_sha256",None)
                wanted=json.loads(files[name][1]);wanted.pop("artifact_sha256",None)
                if value==wanted:existing[name]=files[name]
        # A served release folder is read-only (Runner.readable_assets: 0444, or 0555 when executable), so only the
        # executable bit of a mode is compared; the bytes must be equal.
        served = lambda entries: {name: (bool(mode & 0o111), body) for name, (mode, body) in entries.items()}
        if served(existing) != served(files):
            raise ValueError("frozen UI asset release changed")
    else:
        extract(destination, archive(files, lambda _: None), lambda _: None)
        destination.chmod(0o755)
    return destination



def asset_source_digest(destination):
    """Hash exact source/artifact bytes without running an index or its size-bound parser."""
    destination=Path(destination);rows=[]
    for path in sorted(destination.rglob("*")):
        relative=path.relative_to(destination).as_posix()
        if relative.split("/")[0]in {".code-index",".git"}:continue
        info=path.lstat()
        if stat.S_ISDIR(info.st_mode):continue
        if not stat.S_ISREG(info.st_mode):raise ValueError("Invalid immutable source inode")
        if len(rows)>=50000:raise ValueError("Source receipt file bound exceeded")
        content=hashlib.sha256()
        with path.open("rb")as stream:
            for block in iter(lambda:stream.read(1024*1024),b""):content.update(block)
        rows.append([relative,info.st_mode&0o100,content.hexdigest()])
    return hashlib.sha256(json.dumps(rows,separators=(",",":")).encode()).hexdigest()


def write_source_receipt(destination, job_id, candidate_digest):
    """Seal exact immutable source independently of derived post-deployment metadata."""
    destination=Path(destination);uuid.UUID(job_id)
    value={"schema_version":1,"publication_mode":"post_deployment_indexing_v1",
           "release_id":job_id,"candidate_sha256":candidate_digest,
           "source_sha256":asset_source_digest(destination)}
    metadata=destination/".code-index"
    if metadata.is_symlink():raise ValueError("Source metadata directory symlink")
    metadata.mkdir(mode=0o755,exist_ok=True)
    # Explicit modes: the broker's private umask must not hide the receipt from runtime identities.
    metadata.chmod(0o755)
    path=metadata/"source-release.json"
    if path.exists():
        if path.is_symlink()or json.loads(path.read_bytes())!=value:raise ValueError("Immutable source receipt differs")
    else:
        temporary=metadata/(".source-release-"+uuid.uuid4().hex)
        fd=os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o644)
        with os.fdopen(fd,"w")as stream:
            os.fchmod(stream.fileno(),0o644)
            json.dump(value,stream,sort_keys=True,separators=(",",":"));stream.flush();os.fsync(stream.fileno())
        os.rename(temporary,path)
        for parent in (metadata,destination):
            fd=os.open(parent,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
            try:os.fsync(fd)
            finally:os.close(fd)
    return value


def verify_publication(destination, job_id, candidate_digest=None):
    """Validate a published release against its source receipt."""
    destination=Path(destination);path=destination/".code-index/source-release.json";uuid.UUID(job_id)
    if not path.exists():raise ValueError("Source publication receipt missing")
    if destination.is_symlink()or (destination/".code-index").is_symlink()or path.is_symlink()or not path.is_file()or path.stat().st_size>4096:raise ValueError("Invalid source publication receipt")
    value=json.loads(path.read_bytes())
    if any(not isinstance(value.get(k),str)or len(value[k])!=64 or any(c not in "0123456789abcdef"for c in value[k])for k in ("candidate_sha256","source_sha256")):raise ValueError("Invalid source publication digest")
    if set(value)!={"schema_version","publication_mode","release_id","candidate_sha256","source_sha256"}or value["schema_version"]!=1 or value["publication_mode"]!="post_deployment_indexing_v1"or value["release_id"]!=job_id or candidate_digest is not None and value["candidate_sha256"]!=candidate_digest:raise ValueError("Source publication receipt mismatch")
    expected=write_source_receipt(destination,job_id,value["candidate_sha256"])
    if value!=expected:raise ValueError("Published source bytes changed")
    return value


def install_prepared_assets(root, job_id, prepared, candidate_digest):
    """Atomically admit one verified complete snapshot only after the host wins publication."""
    uuid.UUID(job_id);root=Path(root);prepared=Path(prepared)
    if root.is_symlink()or prepared.is_symlink()or not prepared.is_dir():raise ValueError("Prepared asset path invalid")
    manifest=verify_publication(prepared,job_id,candidate_digest)
    revisions=root/"releases"
    if revisions.is_symlink():raise ValueError("Asset revisions symlink forbidden")
    revisions.mkdir(mode=0o755,parents=True,exist_ok=True)
    destination=revisions/job_id
    if destination.exists():
        existing=verify_publication(destination,job_id,candidate_digest)
        if existing["source_sha256"]!=manifest["source_sha256"]or existing.get("index_sha256")!=manifest.get("index_sha256"):raise ValueError("Immutable prepared release differs")
        return destination
    previous_parent=prepared.parent
    os.rename(prepared,destination)
    for parent in (revisions,previous_parent):
        fd=os.open(parent,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
        try:os.fsync(fd)
        finally:os.close(fd)
    return destination

def current_asset_id(root):
    pointer = root / "current"
    if not pointer.exists() and not pointer.is_symlink():
        return None
    if not pointer.is_symlink():
        raise ValueError("asset pointer is not a symlink")
    target = os.readlink(pointer)
    if not target.startswith("releases/") or "/" in target[len("releases/"):]:
        raise ValueError("asset pointer target invalid")
    job_id = target[len("releases/"):]
    uuid.UUID(job_id)
    if not (root / target).is_dir():
        raise ValueError("asset pointer target unavailable")
    return job_id




def activate_assets(root, job_id):
    """Atomically select a complete immutable UI snapshot."""
    uuid.UUID(job_id)
    target = root / "releases" / job_id
    if not target.is_dir() or target.is_symlink():
        raise ValueError("asset release unavailable")
    verify_publication(target, job_id)
    previous = current_asset_id(root)
    temporary = root / ("current-" + uuid.uuid4().hex)
    try:
        os.symlink("releases/" + job_id, temporary)
        os.replace(temporary, root / "current")
        directory = os.open(root, os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        temporary.unlink(missing_ok=True)
    return previous

def checkout_drift(live_blob, checkout_blob, candidate_blob, changed, validate, offset=0, base_blob=None):
    """Content-free report over allowlisted V3 source, never runtime data.

    With the task's `base_blob`, a live file the task changes is compared with its base
    bytes, so an in-place edit made since the task began shows as a promotion conflict."""
    live_entries = entries(live_blob, validate)
    patterns = live_patterns(live_entries)
    held = {name for name in changed if is_live(name, patterns)} if base_blob is not None else set()
    def source(files):
        # Git source identity tracks owner executable status, not ACL masks
        # or checkout read/write permissions. ACL masks can expose group execute
        # in st_mode even when no file entry grants execute. Live files are
        # edited in place by design, so they are never drift.
        return {name: (mode & 0o100, body)
                for name, (mode, body) in files.items()
                if name.startswith("v3/") and not name.startswith("v3/data/") and name != DOCS_INDEX
                and (not is_live(name, patterns) or name in held)}
    live, checkout, candidate = (source(live_entries), source(entries(checkout_blob, validate)),
                                 source(entries(candidate_blob, validate)))
    if held:
        base = source(entries(base_blob, validate))
        for name in held:
            if name in base:
                live[name] = base[name]
            else:
                live.pop(name, None)
    def fingerprint(values):
        return [(name, mode, hashlib.sha256(body).hexdigest())
                for name, (mode, body) in sorted(values.items())]
    changed = set(changed)
    rows = []
    for name in sorted(set(live) | set(checkout)):
        previous, current, target = live.get(name), checkout.get(name), candidate.get(name)
        if current == previous:
            continue
        # Judged on content: the draft already holding the checkout's text, or merging
        # cleanly with it (base, checkout, draft), needs no decision.
        body = lambda value: value[1] if value is not None else None
        clean = current == target or (current is not None and target is not None
            and merge3(body(previous), body(current), body(target)) is not None)
        rows.append({"path": name.removeprefix("v3/"),
            "kind": "missing" if current is None else "checkout_only" if previous is None else "modified",
            "affected_by_build": name in changed,
            "promotion_conflict": name in changed and not clean,
            "merges_cleanly": clean,
            "matches_candidate": current == target})
    # The digest covers only the files that need a decision and their bytes, so a proceed
    # with it stays valid while unrelated files (or the regenerated index) change.
    deciding = [row for row in rows if row["promotion_conflict"]]
    digest = hashlib.sha256(json.dumps([[row["path"],
        hashlib.sha256(body(checkout.get("v3/" + row["path"])) or b"").hexdigest(),
        hashlib.sha256(body(candidate.get("v3/" + row["path"])) or b"").hexdigest()] for row in deciding],
        separators=(",", ":")).encode()).hexdigest()
    return {"status": "drift" if rows else "synchronized", "digest": digest,
        "total": len(rows), "affected": len(deciding),
        "promotion_conflicts": sum(row["promotion_conflict"] for row in rows),
        "files": rows[offset:offset+40], "offset": offset,
        "next_offset": offset+40 if len(rows)>offset+40 else None,
        "choices": ["synchronize", "proceed", "cancel"] if rows else [],
        "guidance": "Only drift in files this release changes (affected_by_build) needs a decision; other drift is listed and the release goes on. Synchronize copies deployed files missing from the checkout back and lists the rest for a manual merge; proceed releases without overwriting conflicts but does not repair drift; cancel stops." if rows else "Checkout source matches the deployed release."}


# Files one source patch may change; workspace_support.py, which imports nothing from here, repeats it.
MAX_PATCH_FILES=500

def proposal_patch(before_blob,after_blob,validate):
    """Bounded UTF-8 proposal for checked source application, including deletions and Git modes."""
    import difflib
    before=entries(before_blob,validate);after=entries(after_blob,validate)
    changed=[p for p in sorted(set(before)|set(after)) if before.get(p)!=after.get(p) and not inspection_path(p)]
    if len(changed)>MAX_PATCH_FILES:raise ValueError("Successor proposal exceeds checked source path bound: %d files, the limit is %d"%(len(changed),MAX_PATCH_FILES))
    patches=[]
    for path in changed:
        if not path.startswith("v3/"):raise ValueError("Read-only shared input changed")
        name=path[3:];old=before.get(path);new=after.get(path)
        a=old[1].decode("utf-8","strict") if old else ""
        b=new[1].decode("utf-8","strict") if new else ""
        if "\0" in a+b:raise ValueError("Binary successor proposal requires explicit recovery")
        header="diff --git a/"+name+" b/"+name+"\n"
        mode=lambda value:"100755" if value[0]&0o100 else "100644"
        if old is None:header+="new file mode "+mode(new)+"\n"
        elif new is None:header+="deleted file mode "+mode(old)+"\n"
        elif mode(old)!=mode(new):header+="old mode "+mode(old)+"\nnew mode "+mode(new)+"\n"
        diff="".join(difflib.unified_diff(a.splitlines(True),b.splitlines(True),fromfile="a/"+name if old else "/dev/null",tofile="b/"+name if new else "/dev/null"))
        diff="".join(line if line.endswith("\n") else line+"\n\\ No newline at end of file\n" for line in diff.splitlines(True))
        patches.append(header+diff)
    patch="".join(patches)
    if len(patch.encode())>1024*1024:raise ValueError("Successor proposal exceeds checked patch byte bound")
    return patch


# Ability files the app silently skips when malformed (a tool or skill quietly vanishes). The fast
# release lane runs no Rust tests, so preflight refuses them by these rules: a mirror of the app's
# loaders (crates/modules/abilities: ToolDefinition::parse, Catalog's selectable skill front matter,
# SkillConfig), never stricter. tests/test_ability_files.py keeps TOOL_KEYS equal to the Rust struct.
# Mirrored for .tool.json: unknown keys (also in hints), name = folder, a description, effect read or
# write, default_policy roles, the parameters object shape with its required names, and hints naming
# real arguments and action values with 1 to 1000 characters each. Not mirrored (the app image's
# --validate-assets still finds them): owner_tier and role_access values, repeat_guard on read tools,
# and the other rules of ToolDefinition::validate.
TOOL_KEYS = ("name", "description", "strict", "parameters", "effect", "default_policy", "owner_tier",
             "role_access", "agent_access", "core", "repeat_guard", "usage_hint", "hints", "match", "retention",
             "duplicate_protection", "record", "task", "guard")
TOOL_HINT_KEYS = ("arguments", "actions")
TOOL_EFFECTS = ("read", "write")  # tool_definitions.rs Effect
TOOL_ROLES = ("operator", "member", "visitor")  # tool_definitions.rs ROLES
SKILL_CONFIG_KEYS = ("core", "default_mode")


# Where a typed product name counts. web/ has its own test (web/shared-assets/brand/brand.test.mjs);
# docs/, tests/ and brand/ may name the product.
TYPED_NAME_ROOTS = ("v3/src/", "v3/crates/", "v3/abilities/", "v3/config/", "v3/plugins/", "v3/tools/", "v3/build-service/")
TYPED_NAME_SUFFIXES = (".rs", ".py", ".js", ".mjs", ".cjs", ".html", ".css", ".json", ".md", ".toml", ".sh", ".yml", ".yaml", ".nsh")
_TEST_FILE = re.compile(r"/tests?/|(?:^|[/_.])tests?\.(?:rs|js|mjs|cjs)$|/test_[^/]*\.py$")


def _brand_words(files):
    """The words a release may not type anew, and the texts that may stay, from the candidate's brand/."""
    try:
        brand = json.loads(files["v3/brand/brand.json"][1])
        rules = json.loads(files["v3/brand/typed-names.json"][1])
        words = {brand["name"], *rules["names"], *(brand[key].split("://", 1)[1] for key in ("site", "app", "source") if key in brand)}
        return sorted(words, key=len, reverse=True), sorted(rules["allowed"], key=len, reverse=True)
    except (KeyError, IndexError, TypeError, AttributeError, ValueError):
        return [], []


def typed_names(changed, files, base):
    """`<path>:<line>` for every line in `changed` that types the product's name or web address and that
    no changed file held in `base` (so existing and moved lines pass). Comment lines and tests are skipped."""
    words, allowed = _brand_words(files)
    if not words:
        return []
    pattern = re.compile(r"(?<!\w)(?:" + "|".join(map(re.escape, words)) + r")(?!\w)")

    def lines(source, path):
        if path not in source or not path.startswith(TYPED_NAME_ROOTS) or not path.endswith(TYPED_NAME_SUFFIXES) or _TEST_FILE.search(path):
            return
        text = bytes(source[path][1]).decode("utf-8", "replace")
        if path.endswith(".rs"):
            text = re.split(r"(?m)^#\[cfg\(test\)\]\nmod \w+ \{", text)[0]
        comment = ("//", "/*", "*", "<!--") + (() if path.endswith((".md", ".rs", ".css", ".html")) else ("#",))
        for number, line in enumerate(text.split("\n"), 1):
            line = line.strip()
            shown = line
            for kept in allowed:
                shown = shown.replace(kept, "")
            if pattern.search(shown) and not (line.startswith(comment) and not path.endswith(".md")):
                yield number, line

    held = {line for path in changed for _, line in lines(base, path)}
    return [f"{path.removeprefix('v3/')}:{number}" for path in sorted(changed)
            for number, line in lines(files, path) if line not in held]


def ability_file_problems(path, data):
    """Problems that make the app skip ability file `path` (`abilities/<group>/<ability>/...`), each
    `<path>: <what is wrong, naming the key>`. Checks `tools/<tool>/<tool>.tool.json`, selectable
    skills `skills/<name>.skill.md` (not the ability's own) and `skills/<ability>.skill.json`;
    every other path returns []. Never quotes file content beyond key names."""
    parts = path.split("/")
    if len(parts) == 6 and parts[0] == "abilities" and parts[3] == "tools" and parts[5] == parts[4] + ".tool.json":
        found = _tool_json_problems(parts[4], data)
    elif len(parts) == 5 and parts[0] == "abilities" and parts[3] == "skills" and parts[4] == parts[2] + ".skill.json":
        found = _skill_json_problems(data)
    elif len(parts) == 5 and parts[0] == "abilities" and parts[3] == "skills" and parts[4].endswith(".skill.md") and parts[4] != parts[2] + ".skill.md":
        found = _skill_md_problems(parts[4].removesuffix(".skill.md"), data)
    else:
        return []
    return [f"{path}: {problem}" for problem in found]


def _json_object(data):
    try:
        value = json.loads(data)
    except UnicodeDecodeError:
        return None, ["not UTF-8 text"]
    except ValueError as error:
        return None, [f"JSON does not parse (line {getattr(error, 'lineno', '?')}, column {getattr(error, 'colno', '?')})"]
    if not isinstance(value, dict):
        return None, ["must be a JSON object"]
    return value, []


def _tool_json_problems(folder, data):
    tool, problems = _json_object(data)
    if tool is None:
        return problems
    problems += [f'key "{key}" is not allowed (allowed: {", ".join(TOOL_KEYS)})' for key in tool if key not in TOOL_KEYS]
    hints = tool.get("hints")
    if isinstance(hints, dict):
        problems += [f'key "hints.{key}" is not allowed (hints take only arguments and actions)' for key in hints if key not in TOOL_HINT_KEYS]
    if tool.get("name") != folder:
        problems.append(f'key "name" must be "{folder}" (the tool folder name)')
    description = tool.get("description")
    if not isinstance(description, str) or not description.strip():
        problems.append('key "description" is missing or empty')
    if "effect" not in tool:
        problems.append('key "effect" is missing')
    elif tool["effect"] not in TOOL_EFFECTS:
        problems.append('key "effect" must be read or write')
    policy = tool.get("default_policy")
    if isinstance(policy, dict):
        problems += [f'key "default_policy.{role}" names an unknown role (roles: {", ".join(TOOL_ROLES)})' for role in policy if role not in TOOL_ROLES]
    parameters = tool.get("parameters")
    if not isinstance(parameters, dict):
        problems.append('key "parameters" must be an object')
    else:
        properties, required = parameters.get("properties"), parameters.get("required")
        if parameters.get("type") != "object":
            problems.append('key "parameters.type" must be "object"')
        if not isinstance(properties, dict):
            problems.append('key "parameters.properties" must be an object')
        if not isinstance(required, list):
            problems.append('key "parameters.required" must be a list')
        elif isinstance(properties, dict):
            problems += [f'key "parameters.required" names "{name}", which is not in parameters.properties' for name in required if not isinstance(name, str) or name not in properties]
        if not isinstance(parameters.get("additionalProperties"), bool):
            problems.append('key "parameters.additionalProperties" must be true or false')
    if isinstance(hints, dict):
        # ToolHints::validate: every key names a real argument or action value, each text 1 to 1000 characters.
        properties = parameters.get("properties") if isinstance(parameters, dict) else None
        properties = properties if isinstance(properties, dict) else {}
        action = properties.get("action")
        actions = action.get("enum") if isinstance(action, dict) and isinstance(action.get("enum"), list) else []
        for group, known, what in (("arguments", properties, "an argument in parameters.properties"),
                                   ("actions", actions, "a value of the action enum")):
            entries = hints.get(group)
            if entries is None:
                continue
            if not isinstance(entries, dict):
                problems.append(f'key "hints.{group}" must be an object')
                continue
            for key, text in entries.items():
                if key not in known:
                    problems.append(f'key "hints.{group}.{key}" is not {what}')
                elif not isinstance(text, str) or not text.strip() or len(text.encode()) > 1000:
                    problems.append(f'key "hints.{group}.{key}" must be text of 1 to 1000 characters')
    return problems


def _skill_json_problems(data):
    config, problems = _json_object(data)
    if config is None:
        return problems
    problems += [f'key "{key}" is not allowed (allowed: core, default_mode)' for key in config if key not in SKILL_CONFIG_KEYS]
    if "core" in config and not isinstance(config["core"], bool):
        problems.append('key "core" must be true or false')
    mode = config.get("default_mode")
    if mode is not None and mode not in ("loaded", "on_request", "off"):
        problems.append('key "default_mode" must be loaded, on_request or off')
    return problems


def _skill_md_problems(name, data):
    """The first problem, worded as the app's `selectable_problem` (catalog.rs) words it."""
    try:
        text = data if isinstance(data, str) else bytes(data).decode("utf-8")
    except UnicodeDecodeError:
        return ["not UTF-8 text"]
    lines = [line.removesuffix("\r") for line in text.split("\n")]
    if not lines or lines[0] != "---":
        return ["front matter missing: the file must start with a line containing only ---"]
    values, rest = {"default_mode": "on_request"}, None
    for index, line in enumerate(lines[1:], 1):
        if line == "---":
            rest = lines[index + 1:]
            break
        key, colon, value = line.partition(":")
        if colon and key.strip() in ("id", "title", "when_to_use", "default_mode"):
            values[key.strip()] = value.strip().strip("'\"")
    if rest is None:
        return ["front matter not closed: add a closing --- line"]
    if values.get("id") != name:
        return [f'id: must be "{name}" (the file name), found "{values.get("id", "")}"']
    if not values.get("title"):
        return ["title: missing or empty"]
    if not values.get("when_to_use"):
        return ["when_to_use: missing or empty"]
    if values["default_mode"] not in ("loaded", "on_request"):
        return [f'default_mode: must be loaded or on_request, found "{values["default_mode"]}"']
    if all(not line.strip() for line in rest):
        return ["body: empty after the front matter"]
    return []
