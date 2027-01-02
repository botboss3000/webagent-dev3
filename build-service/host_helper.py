"""Root host helper: approval-gated host actions behind a peer-checked Unix socket.

Runs as root (webagent-host-helper.service). Callers are identified only by SO_PEERCRED:
the app may request, list, decide and set allow-all windows; the operator account (ar, which
runs operator_shell.py for release keys) may request and read status; root (the host operator
over SSH, `sudo buildctl host ...`) may list, decide and open windows without the app. Nothing
that changes the host runs without an approved decision or a live allow-all window. The app
approves a root-equivalent action ("root" below) or opens a window only with the host approval
passphrase, and only where the profile lists "app": approvers for those approvals,
window_openers for windows (HOSTACT-5). Every request, decision and result is appended to the log. Host-specific values
come from the host profile.
"""
import ast
import contextlib
import difflib
import errno
import getpass
import grp
import hashlib
import hmac
import fnmatch
import io
import json
import os
import pwd
import re
import secrets
import shutil
import socket
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from pathlib import Path

PROFILE = Path(os.environ.get("WEBAGENT_HOST_PROFILE", "/etc/webagent/host-profile.json"))
DEFAULTS = {"host_id": socket.gethostname(), "socket": "/home/ar/webagent-dev3/runtime/host/helper.sock",
            "state": "/var/lib/webagent-host", "app_uid": 1100, "operator_account": "ar",
            # 0: a request waits for a decision indefinitely; a positive value expires it.
            "request_ttl_seconds": 0, "allow_default_seconds": 3600, "allow_max_seconds": 86400,
            "snapshot_days": 30, "units": [], "containers": [],
            # file_write may touch only these paths; boot/disk paths also need password step-up.
            "editable": ["/etc/webagent/*"], "boot_disk_paths": ["/boot/*", "/etc/default/grub", "/etc/fstab", "/etc/crypttab"],
            "build_config": "/etc/webagent/development/build-service.json",
            "helper_unit": "webagent-host-helper.service", "helper_dir": "/usr/local/lib/webagent-host",
            "unit_dir": "/etc/systemd/system", "health_seconds": 120, "boot_health_seconds": 60, "restart_lock_seconds": 120,
            # files_grant / terminal_grant: how long an administrator may use the host file service
            # (host_files.py); the approver picks the time, up to the maximum.
            "grant_default_seconds": 3600, "grant_max_seconds": 86400, "files_unit": "webagent-host-files.service",
            # Who may open allow-all windows: "app" (Builds page, with the passphrase) and/or
            # "host" (root over SSH: sudo buildctl host allow). Development lists both; production
            # only "host", so no credential for a window ever passes through the app.
            "window_openers": ["host"],
            # Who may approve root-equivalent, boot/disk and File Manager grant requests: "app"
            # (Builds page, with the passphrase) and/or "host" (sudo buildctl host approve).
            # Development lists both; production only "host". Denials and ordinary approvals
            # (listed restarts, noop) are not limited by it.
            "approvers": ["host"],
            # Root-owned wrapper for the SSH route, installed with the helper by supervisor_update.
            "operator_command": "/usr/local/sbin/buildctl"}
CALLERS = ("app", "host")
# Grant actions and the file each one's live grants are kept in (host_files.py reads them too).
GRANTS = {"files_grant": "file-grants.json", "terminal_grant": "terminal-grants.json"}
FILES_UNIT = """[Unit]
Description=WebAgent root host file service (File Manager outside the checkout)
After=network.target

[Service]
Type=simple
ExecStart=/usr/bin/python3 -I {path}
Restart=on-failure
UMask=0077

[Install]
WantedBy=multi-user.target
"""
# The host operator's route that never passes through the app. It runs only the root-owned
# installed helper, never a checkout's buildctl.py (which the worker's group can write).
OPERATOR_COMMAND = """#!/bin/sh
# Installed by the WebAgent host helper (supervisor_update): sudo buildctl host pending|approve|deny|allow.
if [ "$1" != host ]; then
  echo "usage: sudo buildctl host pending | approve ID | deny ID | allow HOURS [--session KEY]" >&2
  exit 2
fi
shift
exec /usr/bin/python3 -I {path} operator "$@"
"""
# Undo classes: exact, best_effort or none. "read" actions change nothing and need no approval.
# Allow-all windows never cover "none" or boot/disk actions (step 3 adds the edit actions).
# "root" actions are root-equivalent: an app approval needs the passphrase unless a window
# (itself opened with the passphrase or over SSH) covers the request.
ACTIONS = {
    "host_status": {"read": True, "undo": "exact", "boot_disk": False},
    "noop": {"read": False, "undo": "exact", "boot_disk": False},
    "file_write": {"read": False, "undo": "exact", "boot_disk": False, "root": True},
    "host_revert": {"read": False, "undo": "exact", "boot_disk": False, "root": True},
    "unit_restart": {"read": False, "undo": "best_effort", "boot_disk": False},
    "container_restart": {"read": False, "undo": "best_effort", "boot_disk": False},
    "packages_upgrade": {"read": False, "undo": "best_effort", "boot_disk": False, "root": True},
    # Install supervisor: each runs in its own transient unit (it outlives a helper restart),
    # keeps the last-known-good copy, health-tests the result and reverts it on failure.
    "broker_install": {"read": False, "undo": "exact", "boot_disk": False, "root": True},
    "supervisor_update": {"read": False, "undo": "exact", "boot_disk": False, "root": True},
    # Installs the boot launcher the deployed release built (its api image carries it, its receipt records the sha256),
    # restarts the boot host and puts the old launcher back by itself if the boot planner does not answer. host_revert
    # puts the old pair back the same way; after a release that needs the newer launcher (the boot planner then refuses
    # to start under the old one) that revert fails its health check and puts the newer pair back.
    "boot_launcher_update": {"read": False, "undo": "exact", "boot_disk": False, "root": True},
    # Lets one administrator use the File Manager outside the checkout until it expires or is
    # revoked. It is root-equivalent while live, so it always needs the host approval
    # passphrase and no allow-all window covers it.
    "files_grant": {"read": False, "undo": "exact", "boot_disk": False, "passphrase": True},
    # The same for a terminal in the File Manager: a shell as the operator account without the
    # docker group (sudo asks for its password).
    "terminal_grant": {"read": False, "undo": "exact", "boot_disk": False, "passphrase": True},
}
SUPERVISED = ("broker_install", "supervisor_update")
# The fixed files install.py publishes in a release folder: installed name -> (manifest key, tree file).
INSTALLED_FILES = {"host.py": ("host_sha256", "host.py"), "bootstrap.py": ("bootstrap_sha256", "install.py"),
                   "release.py": ("release_sha256", "release.py"), "performance.py": ("performance_sha256", "performance.py")}
# Where the api image carries the built boot launcher (Dockerfile; host.py BOOT_LAUNCHER_IMAGE_PATH).
BOOT_LAUNCHER_IMAGE_PATH = "/usr/local/lib/webagent/engine/boot-supervisor/launcher"
BOOT_LAUNCHER_MAX = 32 * 1024 * 1024
# Written before a launcher swap and removed once the boot host answers; a helper that starts and finds it restores
# the pair it names (an interrupted swap leaves launcher and launcher.json disagreeing and the boot planner paused).
BOOT_MARKER = "boot-launcher-swap.json"
# A refusal names the running deploy from receipts written this recently (a running job rewrites its receipt).
LOCK_HOLDER_RECENT_SECONDS = 6 * 3600
# How often the helper looks for the broker's automatic revert request (Helper.auto_revert).
ROLLBACK_SECONDS = 30
# lifecycle.py trial's exit status for "wait, then try again" (lifecycle.TRIAL_WAIT).
TRIAL_WAIT = 75


class MaintenanceUnanswered(RuntimeError):
    """A drain or resume call got no answer in time and did not take effect meanwhile; it may still land."""


class InstallWaiting(RuntimeError):
    """The install trial says this install must wait (install queue, or an open holder changing the same lines)."""


class InstallWithdrawn(RuntimeError):
    """The requester withdrew this running install before it drained anything; the text names who."""


# The maintenance label an automatic revert drains the broker with: no task has it, so no release starts meanwhile.
REVERT_LABEL = "broker-auto-revert"
# The helper's answer to the broker's revert request, beside it (lifecycle.ROLLBACK_DONE).
ROLLBACK_DONE = "broker-rollback.done.json"
MAX_FILE = 1024 * 1024


# Paths another account can change (12-23) ------------------------------------------------------
# Root acts in folders the broker account owns (its coordination folder, /etc/webagent/production) and on paths a
# requester names. Every such folder is reached from / one component at a time without following a link, files are
# opened without following a link and without blocking, and new files are made under a fresh name and renamed into
# place, so a link or pipe another account leaves there is refused or replaced, never read or written through.
def has_acl(fd):
    """Whether an extended ACL is set on the open file or folder: it can deny one account what the mode bits give
    every account, so content under one never counts as readable by everyone."""
    try:
        return "system.posix_acl_access" in os.listxattr(fd)
    except OSError:
        return False


def open_folder(folder):
    """(handle, searchable) for an absolute folder reached without following a link; searchable says whether every
    folder on the way lets any account through by its mode bits (o+x) with no ACL. The caller closes the handle."""
    folder = Path(folder)
    if not folder.is_absolute() or ".." in folder.parts:
        raise ValueError("an absolute folder without '..' is needed: " + str(folder))
    fd = os.open("/", os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    try:
        searchable = bool(os.fstat(fd).st_mode & stat.S_IXOTH) and not has_acl(fd)
        for part in folder.parts[1:]:
            child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=fd)
            os.close(fd)
            fd = child
            searchable = searchable and bool(os.fstat(fd).st_mode & stat.S_IXOTH) and not has_acl(fd)
    except BaseException:
        os.close(fd)
        raise
    return fd, searchable


def open_regular(path):
    """The regular file at path as (binary stream, stat, readable by every account), or None when nothing is there.
    A link on the way or at the name, a folder, pipe or device is refused."""
    path = Path(path)
    try:
        folder, searchable = open_folder(path.parent)
    except FileNotFoundError:
        return None
    except OSError as error:
        raise PermissionError(str(path) + ": a folder on its path is a link or not a folder ("
                              + (error.strerror or type(error).__name__) + "); nothing was read") from None
    try:
        fd = os.open(path.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=folder)
    except FileNotFoundError:
        return None
    except OSError as error:
        raise PermissionError(str(path) + " is a link or cannot be opened ("
                              + (error.strerror or type(error).__name__) + "); nothing was read") from None
    finally:
        os.close(folder)
    stream = os.fdopen(fd, "rb")
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode):
        stream.close()
        raise PermissionError(str(path) + " is not a regular file; nothing was read")
    return stream, info, searchable and bool(info.st_mode & stat.S_IROTH) and not has_acl(fd)


def write_in(folder, name, data, mode, uid, gid):
    """Atomically replace name in the folder handle with data: a new file only this call made (never a link), owner and
    mode set on the open file, flushed, then renamed over name, so a link at name is replaced, not followed."""
    temporary = "." + name + "." + secrets.token_hex(6) + ".webagent-host"
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=folder)
    try:
        try:
            view = memoryview(data)
            while view:
                view = view[os.write(fd, view):]
            os.fchown(fd, uid, gid)
            os.fchmod(fd, mode)
            os.fsync(fd)
        finally:
            os.close(fd)
        os.replace(temporary, name, src_dir_fd=folder, dst_dir_fd=folder)
    except BaseException:
        try:
            os.unlink(temporary, dir_fd=folder)
        except OSError:
            pass
        raise
    os.fsync(folder)


def remove_file(path):
    """Remove the file at path (nothing when it is already gone), its folder reached without following a link."""
    path = Path(path)
    try:
        folder, _ = open_folder(path.parent)
    except FileNotFoundError:
        return
    try:
        os.unlink(path.name, dir_fd=folder)
    except FileNotFoundError:
        pass
    finally:
        os.close(folder)


def owner_text(info):
    """user:group of a stat result, by name where the names exist."""
    try:
        user = pwd.getpwuid(info.st_uid).pw_name
    except KeyError:
        user = str(info.st_uid)
    try:
        group = grp.getgrgid(info.st_gid).gr_name
    except KeyError:
        group = str(info.st_gid)
    return user + ":" + group


# The staged install (12-23, Night S, release B1) -------------------------------------------------
# An approved broker_install runs only the bytes the approver approved. Root copies the task's broker files once into a
# folder only root can write (install_root/staged/<request id>/<tree>/), checks the copy against the approved digests and
# installs only that copy: lifecycle.py trial|install --staged reads nothing else (release A). lifecycle.py of a release
# that can do this carries the line below and its installer takes `staged`.
STAGED_MARKER = re.compile(rb"^STAGED_INSTALL = 1$", re.MULTILINE)
STAGED_FILE_MAX = 16 * 1024 * 1024
STAGED_TOTAL_MAX = 64 * 1024 * 1024
STAGED_FILES_MAX = 4096
STAGED_DEPTH_MAX = 32
BASELINE_MAX = 1024 * 1024 * 1024
LINEAGE_MAX = 64 * 1024 * 1024
BASE_PREFIX = "v3/build-service/"


def takes_staged(source):
    """Whether installer source (bytes) defines a top-level install() with a `staged` parameter. Parsed, never run."""
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError):
        return False
    return any(isinstance(node, ast.FunctionDef) and node.name == "install"
               and "staged" in [a.arg for a in node.args.posonlyargs + node.args.args + node.args.kwonlyargs]
               for node in tree.body)


def staged_ready(lifecycle, installer):
    """Whether lifecycle.py bytes carry the staged install marker and the installer bytes take `staged` (None: missing)."""
    return bool(lifecycle and installer and STAGED_MARKER.search(lifecycle) and takes_staged(installer))


def bytecode(parts):
    """Python bytecode, by a file's path parts: digested (Python loads a .pyc even under -B), never copied or run."""
    return "__pycache__" in parts or parts[-1].endswith(".pyc")


def read_regular(path, limit=STAGED_FILE_MAX):
    """The bytes of the regular file at path, at most limit, reached without following a link; None when missing."""
    found = open_regular(path)
    if found is None:
        return None
    stream, _, _ = found
    with stream:
        body = stream.read(limit + 1)
    if len(body) > limit:
        raise ValueError(str(path) + " is larger than " + str(limit) + " bytes")
    return body


def read_present(path, limit=STAGED_FILE_MAX):
    """read_regular for a file that must be there: FileNotFoundError when missing, as Path.read_bytes."""
    body = read_regular(path, limit)
    if body is None:
        raise FileNotFoundError(str(path))
    return body


def walk_files(folder, owner=None, recursive=True):
    """Every regular file under the open folder handle as (path parts, bytes), sorted by the tuple of parts as
    sorted(Path) orders paths ("a/x" before "a-b/x", unlike plain text). One read each, through folder handles, never
    following a link: a link, fifo, socket or device is refused by name; with owner, each file must be a single link of
    that owner. At most 16 MiB a file, 64 MiB and 4,096 files and folders in all, folders 32 deep (so a planted tree
    cannot make root hold thousands of folder handles). Without recursive, only the folder's own files."""
    found, total, entries, pending = [], 0, 0, [((), os.dup(folder))]
    try:
        while pending:
            prefix, fd = pending.pop()
            try:
                for name in os.listdir(fd):
                    parts, entries = prefix + (name,), entries + 1
                    shown = "/".join(parts)
                    if entries > STAGED_FILES_MAX:
                        raise RuntimeError("the task tree's broker files pass 64 MiB or 4,096 files and folders; nothing was installed")
                    try:
                        shown.encode()
                    except UnicodeEncodeError:
                        raise RuntimeError("the task tree has a name that is not UTF-8 (" + ascii(shown)
                                           + "); nothing was installed") from None
                    try:
                        info = os.stat(name, dir_fd=fd, follow_symlinks=False)
                        if stat.S_ISLNK(info.st_mode):
                            raise RuntimeError("the task tree has symbolic links (" + shown + "); nothing was installed")
                        if stat.S_ISDIR(info.st_mode):
                            if recursive and len(parts) > STAGED_DEPTH_MAX:
                                raise RuntimeError("the task tree nests folders deeper than 32 (" + shown[:200] + "); nothing was installed")
                            if recursive:
                                child = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=fd)
                                pending.append((parts, child))
                                opened = os.fstat(child)
                                if (opened.st_dev, opened.st_ino) != (info.st_dev, info.st_ino):
                                    raise RuntimeError("the task tree changed while it was read (" + shown + "); nothing was installed")
                            continue
                        if not stat.S_ISREG(info.st_mode):
                            raise RuntimeError("the task tree has a fifo, socket or device (" + shown + "); nothing was installed")
                        file = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=fd)
                        try:
                            opened = os.fstat(file)
                            if not stat.S_ISREG(opened.st_mode) or (opened.st_dev, opened.st_ino) != (info.st_dev, info.st_ino):
                                raise RuntimeError("the task tree changed while it was read (" + shown + "); nothing was installed")
                            if owner is not None and opened.st_uid != owner:
                                raise RuntimeError("the task tree file " + shown + " belongs to another account; nothing was installed")
                            if owner is not None and opened.st_nlink != 1:
                                raise RuntimeError("the task tree file " + shown + " has a second hard link; nothing was installed")
                            chunks, size = [], 0
                            while chunk := os.read(file, 1024 * 1024):
                                size += len(chunk)
                                if size > STAGED_FILE_MAX:
                                    raise RuntimeError("the task tree file " + shown + " is larger than 16 MiB; nothing was installed")
                                chunks.append(chunk)
                        finally:
                            os.close(file)
                    except OSError as error:
                        raise RuntimeError("the task tree changed while it was read or cannot be opened (" + shown + ": "
                                           + (error.strerror or type(error).__name__) + "); nothing was installed") from None
                    total += size
                    found.append((parts, b"".join(chunks)))
                    if total > STAGED_TOTAL_MAX:
                        raise RuntimeError("the task tree's broker files pass 64 MiB or 4,096 files and folders; nothing was installed")
            finally:
                os.close(fd)
    finally:
        for _, fd in pending:
            os.close(fd)
    return sorted(found, key=lambda item: item[0])


class Bounded:
    """A read-only stream that refuses to go past limit bytes (a file that grows while it is read)."""
    def __init__(self, stream, limit):
        self.stream, self.left = stream, limit

    def read(self, size=-1):
        data = self.stream.read(self.left + 1 if size is None or size < 0 else min(size, self.left + 1))
        self.left -= len(data)
        if self.left < 0:
            raise RuntimeError("the task's baseline.tar is larger than 1 GiB; nothing was installed")
        return data


def read_baseline(folder, owner=None):
    """The baseline.tar in folder, read once and streaming (tarfile mode "r|": plain tar, at most 1 GiB, parsed in
    memory, never extracted), as {member name: (mode, bytes)} of its regular v3/build-service/ and v3/tests/ members;
    None when there is none. Refused: a link or a file that is not regular, with owner one of another owner or with a
    second link, duplicate member names, names with "./" or "..", and a member under v3/build-service that is not a
    regular file (12-23, Night S)."""
    found = open_regular(Path(folder) / "baseline.tar")
    if found is None:
        return None
    stream, info, _ = found
    members, seen, kept = {}, set(), 0
    with stream:
        if owner is not None and (info.st_uid != owner or info.st_nlink != 1):
            raise RuntimeError("the task's baseline.tar is not one file of the broker's account; nothing was installed")
        if info.st_size > BASELINE_MAX:
            raise RuntimeError("the task's baseline.tar is larger than 1 GiB; nothing was installed")
        try:
            with tarfile.open(fileobj=Bounded(stream, BASELINE_MAX), mode="r|") as archive:
                for member in archive:
                    name, parts = member.name, member.name.split("/")
                    if name in seen:
                        raise RuntimeError("the task's baseline.tar holds " + name + " twice; nothing was installed")
                    seen.add(name)
                    if "./" in name or ".." in name or "" in parts or "." in parts:
                        raise RuntimeError("the task's baseline.tar has a member named " + ascii(name) + "; nothing was installed")
                    if parts[:2] == ["v3", "build-service"] and len(parts) > 2 and not member.isfile():
                        raise RuntimeError("the task's baseline.tar member " + name + " is not a regular file; nothing was installed")
                    if member.isfile() and len(parts) > 2 and parts[:2] in (["v3", "build-service"], ["v3", "tests"]):
                        kept += member.size
                        if member.size > STAGED_FILE_MAX or kept > STAGED_TOTAL_MAX:
                            raise RuntimeError("the task's baseline.tar has broker or test members past 16 MiB a file or "
                                               "64 MiB in all; nothing was installed")
                        members[name] = (member.mode & 0o755, archive.extractfile(member).read())
        except (tarfile.TarError, EOFError) as error:
            raise RuntimeError("the task's baseline.tar is not a plain tar (" + type(error).__name__ + ": " + str(error)[:100]
                               + "); nothing was installed") from None
    return members


def base_members(members):
    """{file name: bytes} of the top-level build-service files among read_baseline's members: the merge base."""
    return {name[len(BASE_PREFIX):]: body for name, (_, body) in (members or {}).items()
            if name.startswith(BASE_PREFIX) and "/" not in name[len(BASE_PREFIX):]}


def baseline_blob(members):
    """The staged copy's small baseline.tar: the given members, plain tar, sorted by name, never group/other-writable."""
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w") as archive:
        for name, (mode, body) in sorted(members.items()):
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(body), mode & 0o755
            archive.addfile(info, io.BytesIO(body))
    return output.getvalue()


def remove_in(folder, name):
    """Remove name and everything under it from the open folder handle, never following a link (nothing when gone)."""
    try:
        info = os.stat(name, dir_fd=folder, follow_symlinks=False)
    except FileNotFoundError:
        return
    if not stat.S_ISDIR(info.st_mode):
        os.unlink(name, dir_fd=folder)
        return
    fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=folder)
    try:
        for child in os.listdir(fd):
            remove_in(fd, child)
    finally:
        os.close(fd)
    os.rmdir(name, dir_fd=folder)


MAX_REQUEST = 256 * 1024


def load_profile(path=PROFILE):
    value = dict(DEFAULTS)
    if path.exists():
        value.update(json.loads(path.read_text()))
    for key in ("window_openers", "approvers"):
        callers = value[key]
        if not isinstance(callers, list) or not set(callers) <= set(CALLERS):
            raise ValueError(key + " must list only " + " and ".join(CALLERS))
    return value


class Helper:
    def __init__(self, profile, clock=time.time, runner=subprocess.run):
        self.profile = profile
        self.clock = clock
        self.runner = runner
        self.sleep = time.sleep
        self.state = Path(profile["state"])
        (self.state / "requests").mkdir(parents=True, exist_ok=True, mode=0o700)
        (self.state / "snapshots").mkdir(parents=True, exist_ok=True, mode=0o700)
        self.lock = threading.Lock()
        self.grants_lock = threading.Lock()
        self.app_uid = profile["app_uid"]
        self.operator_uid = pwd.getpwnam(profile["operator_account"]).pw_uid

    # Durable records -----------------------------------------------------------------
    def log(self, event):
        with (self.state / "log.jsonl").open("a") as stream:
            stream.write(json.dumps({"at": self.clock(), "host_id": self.profile["host_id"], **event}, sort_keys=True) + "\n")

    def path(self, request_id):
        if not isinstance(request_id, str) or not request_id.isalnum() or len(request_id) != 32:
            raise ValueError("invalid request id")
        return self.state / "requests" / (request_id + ".json")

    def load(self, request_id):
        path = self.path(request_id)
        if not path.exists():
            raise ValueError("unknown request")
        record = json.loads(path.read_text())
        if record["state"] == "pending" and record.get("expires_at") and self.clock() >= record["expires_at"]:
            record.update(state="expired", decided_at=record["expires_at"])
            self.save(record)
            self.log({"event": "expired", "id": request_id})
        return record

    def save(self, record):
        path = self.path(record["id"])
        temporary = path.with_suffix(".tmp")
        temporary.write_text(json.dumps(record, sort_keys=True))
        os.chmod(temporary, 0o600)
        os.replace(temporary, path)

    def windows(self):
        path = self.state / "allow.json"
        windows = json.loads(path.read_text()) if path.exists() else {}
        return {k: v for k, v in windows.items() if v > self.clock()}

    def window_starts(self):
        """When each live window was opened, for the Builds page's time bar; a window opened before this was kept has none."""
        path = self.state / "allow-starts.json"
        try:
            starts = json.loads(path.read_text())
        except (OSError, ValueError):
            starts = {}
        return {k: starts[k] for k in self.windows() if k in starts}

    def allow_window(self, session):
        """Covered by this requester's window or the page-wide one (key "*")."""
        windows = self.windows()
        return bool(session) and session in windows or "*" in windows

    # Actions ---------------------------------------------------------------------------
    def matches(self, path, key):
        return any(fnmatch.fnmatch(path, pattern) for pattern in self.profile[key])

    def check(self, action, args):
        """Validate arguments against the profile; returns whether the action is a boot/disk change."""
        expected = {"file_write": {"path", "content"}, "host_revert": {"request_id"}, "unit_restart": {"unit"},
                    "container_restart": {"container"}, "broker_install": {"task_id", "tree_hash"},
                    "files_grant": {"admin"}, "terminal_grant": {"admin"}}.get(action, set())
        optional = {"allow_stale_tree"} if action == "broker_install" else set()
        if not expected <= set(args) <= expected | optional:
            raise ValueError(action + " takes " + (", ".join(sorted(expected)) or "no arguments"))
        if action == "file_write":
            path = args["path"]
            if not isinstance(path, str) or not path.startswith("/") or os.path.normpath(path) != path or not isinstance(args["content"], str):
                raise ValueError("file_write needs an absolute normalized path and text content")
            if len(args["content"].encode()) > MAX_FILE:
                raise ValueError("file_write content is limited to 1 MiB")
            boot_disk = self.matches(path, "boot_disk_paths")
            if not boot_disk and not self.matches(path, "editable"):
                raise PermissionError("path is not editable under the host profile: " + path)
            if Path(path).is_symlink():
                raise PermissionError("file_write never follows a symlink")
            return boot_disk
        if action == "host_revert":
            target = self.load(args["request_id"])
            if target["action"] not in ("file_write", "broker_install", "boot_launcher_update", "supervisor_update") \
                    or target["state"] != "done" or target.get("reverted_by") or not target.get("result", {}).get("changed", True):
                raise ValueError("only a completed, not yet reverted file_write, broker_install, boot_launcher_update or "
                                 "supervisor_update can be reverted")
            return target["boot_disk"]
        if action == "broker_install":
            task, tree = args["task_id"], args["tree_hash"]
            if not isinstance(task, str) or not 0 < len(task) <= 80 or not all(c.isalnum() or c in "._-" for c in task):
                raise ValueError("broker_install needs a task id")
            if not isinstance(tree, str) or len(tree) != 64 or any(c not in "0123456789abcdef" for c in tree):
                raise ValueError("broker_install needs the exact 64-character tree hash")
            if not isinstance(args.get("allow_stale_tree", False), bool):
                raise ValueError("allow_stale_tree is true or false")
            if not (self.tree_root(tree) / "v3/build-service").is_dir():
                raise ValueError("no task tree with that hash")
        if action in GRANTS:
            admin = args["admin"]
            if not isinstance(admin, str) or not 0 < len(admin) <= 80 or not all(c.isalnum() or c in "._@-" for c in admin):
                raise ValueError(action + " needs the administrator's account name")
        if action == "unit_restart" and args["unit"] not in self.profile["units"]:
            raise PermissionError("unit is not listed in the host profile")
        if action == "container_restart" and args["container"] not in self.profile["containers"]:
            raise PermissionError("container is not listed in the host profile")
        return False

    def preview(self, action, args, content=None):
        """The exact effect shown on the approval card."""
        if action == "noop":
            return "Test request: changes nothing on the host."
        if action == "file_write":
            # The card goes to the requester before any decision (12-23): it shows the current content only when the
            # mode bits let every account read the file and its folders and no ACL is set (this can hide content some
            # accounts could read, never the reverse). Otherwise size, owner and mode, and no "No change" answer
            # either, which would let a requester test guesses of the content.
            path, new = Path(args["path"]), args["content"]
            current, old = open_regular(path), ""
            if current is not None:
                stream, info, public = current
                with stream:
                    data = stream.read(MAX_FILE + 1) if public else b""
                if not public or len(data) > MAX_FILE:
                    return ("Write " + str(path) + ". The current file has " + str(info.st_size) + " bytes, owner "
                            + owner_text(info) + ", mode " + format(stat.S_IMODE(info.st_mode), "04o") + "; content not shown: "
                            + ("only administrators can read this file" if not public else "it is larger than 1 MiB")
                            + ".\n\nNew content (" + str(len(new.encode())) + " bytes):\n" + new)
                old = data.decode(errors="replace")
            diff = "".join(difflib.unified_diff(old.splitlines(True), new.splitlines(True),
                                                str(path) + (" (current)" if current is not None else " (new file)"), str(path) + " (proposed)"))
            return diff or "No change: the file already has this content."
        if action == "host_revert":
            target = self.load(args["request_id"])
            if target["action"] == "broker_install":
                previous = target["result"]["previous_release"]
                return ("Restore the broker release saved before request " + target["id"] + " ("
                        + Path(previous).name[:12] + ") and restart the broker. The broker must be idle."
                        # 12-23, Night S: below the staged install only trees that carry it install (stage()).
                        + ("" if self.release_marked(previous) else " That release lacks the staged install (no "
                           "STAGED_INSTALL = 1 in its lifecycle.py): installs then run only from trees that carry the staged install."))
            if target["action"] == "supervisor_update":
                kept = self.state / "snapshots" / target["id"]
                old = read_regular(kept / "host_helper.py")
                return ("Put back the host helper saved before request " + target["id"] + " (sha256 "
                        + (hashlib.sha256(old).hexdigest()[:16] if old is not None else "missing") + ") in place of the running "
                        "one (sha256 " + str(target["result"].get("sha256"))[:16] + ")"
                        + (", and the host file service it replaced" if (kept / "host_files.py").is_file() else "")
                        + ", and restart them. If the restored helper does not answer within 30 s, the newer one is put back "
                        "and the revert fails.")
            if target["action"] == "boot_launcher_update":
                result = target["result"]
                return ("Put back the boot launcher saved before request " + target["id"] + " (sha256 " + result["old_sha256"]
                        + ", release " + str(result["old_release_id"]) + ") in place of " + result["new_sha256"]
                        + ", and restart webagent-boot. If the boot planner does not answer under it (a later release may "
                        "need the newer launcher), the newer launcher is put back and the revert fails.")
            return "Restore " + target["args"]["path"] + " to its content before request " + target["id"] + "."
        if action == "boot_launcher_update":
            source = self.boot_source()
            home = self.boot_home()
            old = json.loads((home / "launcher.json").read_text())
            return ("Install the boot launcher of the deployed release " + source["release_id"] + " (job " + source["job_id"]
                    + ", api image " + source["image"][:19] + "): sha256 " + old.get("sha256", "?") + " (release "
                    + str(old.get("release_id")) + ") becomes " + source["sha256"] + ". Restarts " + self.boot_unit()
                    + " and puts the old launcher back by itself if the boot planner does not answer within "
                    + str(self.profile["boot_health_seconds"]) + " s. host_revert undoes it.")
        if action == "broker_install":
            current = Path(self.build_config()["service_dir"]).name
            return ("Install broker tree " + args["tree_hash"][:12] + " for task " + args["task_id"]
                    + (" (stale-tree override)" if args.get("allow_stale_tree") else "")
                    + ". Drains the broker once approved, waits for running jobs, stops and restarts it, then resumes. Saves the current release "
                    + current[:12] + " and restores it automatically if the health test fails."
                    + (" Broker files sha256 " + content[:16] + ". Root copies the task's broker files once into a folder only "
                       "root can write, checks the copy against these approved files, and installs only that copy."
                       if content else ""))
        if action == "supervisor_update":
            old, new = self.helper_path(), Path(self.build_config()["service_dir"]) / "host_helper.py"
            diff = "".join(difflib.unified_diff(old.read_text().splitlines(True), new.read_text().splitlines(True),
                                                str(old) + " (running)", str(new) + " (installed broker release)"))
            files = Path(self.build_config()["service_dir"]) / "host_files.py"
            running = self.files_path()
            files_diff = "".join(difflib.unified_diff(running.read_text().splitlines(True) if running.exists() else [],
                                                      files.read_text().splitlines(True) if files.exists() else [],
                                                      str(running) + " (running)", str(files) + " (installed broker release)"))
            digests = content or self.helper_release()
            return ("Replace the host helper (and the host file service) with the installed broker release's copies and "
                    "restart them; the previous helper is restored if it does not answer. Installs only host_helper.py sha256 "
                    + str(digests["host_helper.py"])[:16] + " and host_files.py "
                    + ("sha256 " + digests["host_files.py"][:16] if digests["host_files.py"] else "(none)")
                    + "; other bytes are refused. host_revert puts the previous helper back.\n\n"
                    + (diff[:20000] or "No change: the helper is already current.")
                    + ("\n\n" + files_diff[:20000] if files_diff else ""))
        if action in GRANTS:
            limit = "for the time you set when approving (" + str(round(self.profile["grant_default_seconds"] / 3600)) \
                + " h by default, at most " + str(round(self.profile["grant_max_seconds"] / 3600)) + " h)"
            if action == "terminal_grant":
                return ("Let administrator " + args["admin"] + " open terminals in the File Manager " + limit + ": a shell as "
                        + self.profile["operator_account"] + ", like a login on this computer (sudo asks for its password). "
                        "Revoke it here any time.")
            return ("Let administrator " + args["admin"] + " browse and change files outside the checkout through the "
                    "File Manager " + limit + ", with the file permissions of " + self.profile["operator_account"]
                    + "; anything needing root asks for its sudo password (app data and sockets stay locked). "
                    "Revoke it here any time.")
        if action == "unit_restart":
            return "Restart systemd unit " + args["unit"] + "."
        if action == "container_restart":
            return "Restart container " + args["container"] + " (brief interruption)."
        if action == "packages_upgrade":
            return "apt-get update, then apt-get upgrade -y. The installed package list is saved first for a best-effort downgrade."
        return "Read host status: uptime, disk use, listed units and containers."

    def snapshot(self, request_id, path):
        """Save the current bytes and mode of path (or its absence) before a write; return the saved file's stat, or
        None when there was none. Read without following a link (12-23: it copied whatever a link pointed at)."""
        folder = self.state / "snapshots" / request_id
        folder.mkdir(parents=True, mode=0o700)
        current = open_regular(path)
        if current is None:
            (folder / "meta.json").write_text(json.dumps({"path": str(path), "existed": False}))
            return None
        stream, info, _ = current
        with stream, (folder / "content").open("wb") as saved:
            shutil.copyfileobj(stream, saved)
        (folder / "meta.json").write_text(json.dumps({"path": str(path), "existed": True, "mode": info.st_mode & 0o7777,
                                                      "uid": info.st_uid, "gid": info.st_gid}))
        return info

    @staticmethod
    def write(path, data, mode=0o644, uid=None, gid=None):
        """Atomic replace in the same directory; a new file belongs to the helper (root). The folder is reached and the
        file made without following a link (12-23: a fixed temporary name let a planted link redirect the write)."""
        path = Path(path)
        folder, _ = open_folder(path.parent)
        try:
            write_in(folder, path.name, data, mode, os.geteuid() if uid is None else uid, os.getegid() if gid is None else gid)
        finally:
            os.close(folder)

    def execute(self, action, args, request_id=None):
        def run(command, timeout=30):
            result = self.runner(command, capture_output=True, text=True, timeout=timeout)
            if result.returncode:
                raise RuntimeError(" ".join(command[:3]) + " failed: " + (result.stderr or result.stdout)[-300:])
            return result.stdout.strip()
        if action == "noop":
            return {"changed": False}
        if action == "file_write":
            path = Path(args["path"])
            info = self.snapshot(request_id, path)
            if info is not None:
                self.write(path, args["content"].encode(), info.st_mode & 0o7777, info.st_uid, info.st_gid)
            else:
                self.write(path, args["content"].encode())
            return {"path": str(path), "bytes": len(args["content"].encode()), "snapshot": request_id}
        if action == "boot_launcher_update":
            return self.boot_launcher_update(request_id)
        if action == "host_revert" and self.load(args["request_id"])["action"] == "boot_launcher_update":
            return self.boot_launcher_revert(self.load(args["request_id"]), request_id)
        if action == "host_revert" and self.load(args["request_id"])["action"] == "supervisor_update":
            return self.revert_helper(self.load(args["request_id"]), request_id)
        if action == "host_revert" and self.load(args["request_id"])["action"] == "broker_install":
            target = self.load(args["request_id"])
            self.require_idle()
            # The health test checks that the restart lost or changed no job receipt.
            before = self.jobs()
            self.restore_broker(self.state / "snapshots" / target["id"])
            target["reverted_by"] = request_id
            self.save(target)
            return {"restored_release": target["result"]["previous_release"], "health": self.broker_health(before)}
        if action == "broker_install":
            return self.install_broker(args, request_id, run)
        if action == "supervisor_update":
            expected = self.load(request_id).get("helper_files")
            if not isinstance(expected, dict):
                raise RuntimeError("this helper update request has no approved digests (made before 12-23); nothing was "
                                   "changed, request the update again")
            return self.update_helper(request_id, expected)
        if action in GRANTS:
            seconds = args.get("seconds", self.profile["grant_default_seconds"])
            with self.grants_lock:
                grants = self.grants(action)
                grants[args["admin"]] = self.clock() + seconds
                self.save_grants(action, grants)
            return {"admin": args["admin"], "until": grants[args["admin"]]}
        if action == "host_revert":
            target = self.load(args["request_id"])
            folder = self.state / "snapshots" / target["id"]
            meta = json.loads((folder / "meta.json").read_text())
            path = Path(meta["path"])
            if meta["existed"]:
                self.write(path, (folder / "content").read_bytes(), meta["mode"], meta["uid"], meta["gid"])
            else:
                remove_file(path)
            target["reverted_by"] = request_id
            self.save(target)
            return {"path": str(path), "restored_from": target["id"]}
        if action == "unit_restart":
            run(["systemctl", "restart", args["unit"]], 120)
            return {"unit": args["unit"], "state": run(["systemctl", "is-active", args["unit"]])}
        if action == "container_restart":
            # Waits its turn behind releases, reconfigure and boot recovery (the boot effects lock).
            home = self.boot_home()
            if not (home / "effects.lock").exists() and not (home / "ui.sock").exists():
                fd = None  # no boot host on this machine: nothing to serialize with
            else:
                fd = self.boot_lock(home, self.profile.get("restart_lock_seconds", 120))
            try:
                run(["docker", "restart", args["container"]], 180)
            finally:
                if fd is not None:
                    os.close(fd)
            return {"container": args["container"]}
        if action == "packages_upgrade":
            folder = self.state / "snapshots" / request_id
            folder.mkdir(parents=True, mode=0o700)
            (folder / "packages.txt").write_text(run(["dpkg-query", "-W", "-f", "${Package}=${Version}\\n"]))
            run(["apt-get", "update"], 600)
            output = run(["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "upgrade", "-y"], 3600)
            return {"upgraded": output[-1500:], "package_list": str(folder / "packages.txt")}
        def run(command):
            result = self.runner(command, capture_output=True, text=True, timeout=30)
            return result.stdout.strip()
        disk = shutil.disk_usage("/")
        return {"host_id": self.profile["host_id"], "uptime": run(["uptime", "-p"]),
                "disk": {"total": disk.total, "free": disk.free},
                "units": {u: run(["systemctl", "is-active", u]) for u in self.profile["units"]},
                "containers": {c: run(["docker", "inspect", "-f", "{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{end}}", c])
                               for c in self.profile["containers"]}}

    # Boot launcher -------------------------------------------------------------------------
    def boot_home(self):
        return Path(self.build_config()["install_root"]).parent / "boot-supervisor"

    def boot_recovery(self):
        """The boot host's automatic recovery state for the Builds page's Host access popup, from its adoption.json:
        known state words only, short reasons, "unknown" when the file is missing or unreadable."""
        states = {"on", "waiting", "guarded", "paused", "off"}
        def clean(value):
            state = value.get("state") if isinstance(value, dict) else None
            reason = value.get("reason") if isinstance(value, dict) else None
            return {"state": state if state in states else "unknown",
                    "reason": reason[:200] if isinstance(reason, str) else ""}
        try:
            raw = (self.boot_home() / "adoption.json").read_bytes()
            if len(raw) > 65536: raise ValueError("adoption bounds")
            recovery = json.loads(raw).get("recovery")
            if not isinstance(recovery, dict): raise ValueError("no recovery")
        except (OSError, ValueError, AttributeError, KeyError):
            return {"state": "unknown", "reason": "boot host state unreadable", "services": {}}
        services = recovery.get("services") if isinstance(recovery.get("services"), dict) else {}
        return {**clean(recovery), "services": {str(k)[:80]: clean(v) for k, v in list(services.items())[:8]}}

    def boot_unit(self):
        return "webagent-boot-" + self.build_config()["instance"] + ".service"

    def boot_source(self):
        """The completed release whose images the api and loop containers run now, and the launcher sha256 it
        recorded. Never a caller value; a receipt without the sha (made before the image carried it) is refused."""
        cfg = self.build_config()
        running = {}
        for role, name in (("api", cfg["api_container"]), ("loop", cfg["loop_container"])):
            result = self.runner(["docker", "inspect", "-f", "{{.Image}} {{if .State.Health}}{{.State.Health.Status}}{{end}}", name],
                                 capture_output=True, text=True, timeout=30)
            parts = (result.stdout or "").split()
            if result.returncode or len(parts) != 2 or parts[1] != "healthy":
                raise RuntimeError("container " + name + " is not running healthy; the boot launcher is not changed now")
            running[role] = parts[0]
        matches = []
        for path in Path(cfg["state_root"]).glob("*.json"):
            try:
                job = json.loads(path.read_text())
            except (OSError, ValueError):
                continue
            if job.get("operation") == "build_deploy" and job.get("status") == "completed" and job.get("images") == running:
                matches.append(job)
        if not matches:
            raise RuntimeError("no completed release recorded the images the api and loop containers run now")
        recorded = [j for j in matches if isinstance((j.get("runtime_preflight") or {}).get("boot_launcher_sha256"), str)]
        if not recorded:
            raise RuntimeError("the deployed release was made before releases recorded the boot launcher; release again first")
        job = max(recorded, key=lambda j: j.get("status_updated_at") or 0)
        sha = job["runtime_preflight"]["boot_launcher_sha256"]
        if len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha):
            raise RuntimeError("the release's boot launcher sha256 is malformed")
        return {"job_id": job["job_id"], "release_id": job.get("release_id") or job["job_id"], "image": running["api"], "sha256": sha}

    @staticmethod
    def fsync_dir(path):
        fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)

    def boot_swap(self, home, launcher, receipt):
        """Put launcher bytes and receipt bytes in place: each written beside its target (root, synced), then renamed."""
        for name, data, mode in (("launcher", launcher, 0o555), ("launcher.json", receipt, 0o644)):
            temporary = home / ("." + name + ".new")
            temporary.unlink(missing_ok=True)
            fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
            try:
                view = memoryview(data)
                while view:
                    view = view[os.write(fd, view):]
                os.fchown(fd, os.geteuid(), os.getegid())
                os.fchmod(fd, mode)
                os.fsync(fd)
            finally:
                os.close(fd)
        for name in ("launcher", "launcher.json"):
            os.replace(home / ("." + name + ".new"), home / name)
        self.fsync_dir(home)

    def boot_healthy(self, since):
        """The unit is active and the boot host wrote adoption.json after the restart with the planner answering:
        every reconcile asks the planner, and a refused or missing answer leaves component_paused true."""
        deadline = self.clock() + self.profile["boot_health_seconds"]
        cfg = self.build_config()
        published = (Path(cfg["state_root"]) / "ui-assets/current/v3").resolve().parent.name
        last = "no answer"
        while True:
            state = self.runner(["systemctl", "is-active", self.boot_unit()], capture_output=True, text=True, timeout=30).stdout.strip()
            path = self.boot_home() / "adoption.json"
            try:
                written = path.stat().st_mtime
                value = json.loads(path.read_text())
                if state == "active" and written > since and value.get("mode") == "live" and value.get("required") is True \
                        and value.get("component_paused") is False and value.get("pending") is False and value.get("revision") == published:
                    return state
                last = "unit " + state + ", adoption " + ("stale" if written <= since else json.dumps(
                    {k: value.get(k) for k in ("mode", "required", "component_paused", "pending", "revision")}))
            except (OSError, ValueError):
                last = "unit " + state + ", adoption unreadable"
            if self.clock() >= deadline:
                raise RuntimeError("boot host not healthy: " + last)
            self.sleep(1)

    def boot_restart(self):
        """Stop first, then take the time: the old boot host can no longer write a healthy adoption.json after it."""
        stopped = self.runner(["systemctl", "stop", self.boot_unit()], capture_output=True, text=True, timeout=120)
        since = self.clock()
        if stopped.returncode:
            raise RuntimeError("systemctl stop failed: " + (stopped.stderr or "")[-300:])
        started = self.runner(["systemctl", "start", self.boot_unit()], capture_output=True, text=True, timeout=120)
        if started.returncode:
            raise RuntimeError("systemctl start failed: " + (started.stderr or "")[-300:])
        return self.boot_healthy(since)

    def boot_lock(self, home, wait=0):
        """The boot host's effects lease: the broker holds it while it replaces containers. Waits up to
        `wait` seconds, then refuses naming the running deploy, if any; the caller closes the descriptor."""
        import fcntl
        fd = os.open(home / "effects.lock", os.O_RDONLY | os.O_NOFOLLOW)
        deadline = self.clock() + wait
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return fd
            except BlockingIOError:
                if self.clock() < deadline:
                    self.sleep(0.5)
                    continue
                os.close(fd)
                raise RuntimeError("the boot effects lock is held (" + self.boot_lock_holder()
                                   + "); nothing was changed, try again after it")

    def boot_lock_holder(self):
        """Which release holds the effects lock, read only on a refusal. A running job rewrites its receipt as it
        goes, so only receipts written in the last LOCK_HOLDER_RECENT_SECONDS are read, newest first: the folder
        keeps thousands of finished receipts and a refusal used to parse every one."""
        try:
            cutoff = time.time() - LOCK_HOLDER_RECENT_SECONDS
            recent = []
            for entry in os.scandir(self.build_config()["state_root"]):
                if entry.name.endswith(".json") and entry.is_file(follow_symlinks=False):
                    mtime = entry.stat(follow_symlinks=False).st_mtime
                    if mtime >= cutoff:
                        recent.append((mtime, entry.path))
            for _, name in sorted(recent, reverse=True):
                path = Path(name)
                try:
                    job = json.loads(path.read_bytes())
                except (OSError, ValueError):
                    continue
                if job.get("status") == "running" and job.get("operation") in (
                        "deploy", "build_deploy", "ui_deploy", "plugin_deploy", "host_service_deploy"):
                    return "running deploy: job " + str(job.get("job_id"))[:8]
        except (OSError, ValueError, KeyError):
            pass
        return "a reconfigure, boot recovery or boot launcher update"

    def boot_pair(self, home):
        """The current launcher and receipt bytes, refusing symlinks and a launcher that does not match its receipt."""
        launcher, receipt = home / "launcher", home / "launcher.json"
        for path in (launcher, receipt):
            if path.is_symlink() or not path.is_file():
                raise RuntimeError(str(path) + " is not a regular file")
        data, meta = launcher.read_bytes(), receipt.read_bytes()
        if hashlib.sha256(data).hexdigest() != json.loads(meta)["sha256"]:
            raise RuntimeError("the installed launcher does not match launcher.json")
        return data, meta

    def boot_extract(self, home, image, sha):
        """Copy the launcher out of the image (never run) and check it against the release's sha256."""
        folder = home / ".launcher-extract"
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(mode=0o700)
        try:
            container = self.runner(["docker", "create", "--network", "none", image], capture_output=True, text=True, timeout=60)
            if container.returncode:
                raise RuntimeError("docker create failed: " + (container.stderr or "")[-300:])
            cid = container.stdout.strip()
            try:
                copied = self.runner(["docker", "cp", cid + ":" + BOOT_LAUNCHER_IMAGE_PATH, str(folder / "launcher")],
                                     capture_output=True, text=True, timeout=60)
            finally:
                self.runner(["docker", "rm", "-f", cid], capture_output=True, text=True, timeout=60)
            path = folder / "launcher"
            if copied.returncode or path.is_symlink() or not path.is_file():
                raise RuntimeError("the release image's launcher is missing or not a regular file")
            if path.stat().st_size > BOOT_LAUNCHER_MAX:
                raise RuntimeError("the release image's launcher is too large")
            data = path.read_bytes()
        finally:
            shutil.rmtree(folder, ignore_errors=True)
        if hashlib.sha256(data).hexdigest() != sha:
            raise RuntimeError("the image's launcher sha256 differs from the one its release recorded")
        return data

    def boot_marker(self, request_id, folder):
        marker = self.state / BOOT_MARKER
        marker.write_text(json.dumps({"request": request_id, "restore": str(folder)}))
        with marker.open() as stream:
            os.fsync(stream.fileno())
        return marker

    def boot_launcher_update(self, request_id):
        home = self.boot_home()
        fd = self.boot_lock(home)
        try:
            source = self.boot_source()
            expected = (self.load(request_id) if request_id else {}).get("expected")
            if expected != {"release_id": source["release_id"], "sha256": source["sha256"]}:
                raise RuntimeError("the deployed release changed since approval (approved " + json.dumps(expected) + ", now "
                                   + source["release_id"] + " " + source["sha256"] + "); file a new request")
            old, old_receipt = self.boot_pair(home)
            receipt = json.loads(old_receipt)
            result = {"old_sha256": receipt["sha256"], "old_release_id": receipt.get("release_id"), "new_sha256": source["sha256"],
                      "release_id": source["release_id"], "job_id": source["job_id"], "image": source["image"], "restored": False}
            if receipt["sha256"] == source["sha256"]:
                return {**result, "changed": False, "unit": "unchanged"}
            data = self.boot_extract(home, source["image"], source["sha256"])
            folder = self.state / "snapshots" / request_id
            folder.mkdir(parents=True, mode=0o700)
            (folder / "launcher").write_bytes(old)
            (folder / "launcher.json").write_bytes(old_receipt)
            # `stable` and `stable_sha256` named a fallback launcher nothing reads; the snapshot above keeps them for a revert.
            kept = {key: value for key, value in receipt.items() if key not in ("stable", "stable_sha256")}
            new_receipt = (json.dumps({**kept, "sha256": source["sha256"], "release_id": source["release_id"]}) + "\n").encode()
            marker = self.boot_marker(request_id, folder)
            try:
                self.boot_swap(home, data, new_receipt)
                result["unit"] = self.boot_restart()
            except Exception as error:
                self.boot_swap(home, old, old_receipt)
                marker.unlink()
                try:
                    state = self.boot_restart()
                except Exception as again:
                    raise RuntimeError("new launcher failed (" + str(error) + "); old launcher put back but the boot host is "
                                       "still not healthy: " + str(again)) from again
                raise RuntimeError("new launcher failed (" + str(error) + "); old launcher put back and the boot host is "
                                   + state + " again") from error
            marker.unlink()
            return {**result, "changed": True}
        finally:
            os.close(fd)

    def boot_launcher_revert(self, target, request_id):
        home = self.boot_home()
        fd = self.boot_lock(home)
        try:
            kept = self.state / "snapshots" / target["id"]
            newer, newer_receipt = self.boot_pair(home)
            folder = self.state / "snapshots" / request_id
            folder.mkdir(parents=True, mode=0o700)
            (folder / "launcher").write_bytes(newer)
            (folder / "launcher.json").write_bytes(newer_receipt)
            result = {"old_sha256": hashlib.sha256(newer).hexdigest(), "new_sha256": hashlib.sha256((kept / "launcher").read_bytes()).hexdigest(),
                      "restored_from": target["id"], "restored": False}
            marker = self.boot_marker(request_id, folder)
            try:
                self.boot_swap(home, (kept / "launcher").read_bytes(), (kept / "launcher.json").read_bytes())
                result["unit"] = self.boot_restart()
            except Exception as error:
                self.boot_swap(home, newer, newer_receipt)
                marker.unlink()
                state = self.boot_restart()
                raise RuntimeError("the old launcher did not become healthy (" + str(error) + "); the newer launcher is back and "
                                   "the boot host is " + state) from error
            marker.unlink()
            target["reverted_by"] = request_id
            self.save(target)
            return result
        finally:
            os.close(fd)

    def resume_boot_swap(self):
        """At helper start: a swap the helper did not finish is undone (both kept files back, unit restarted)."""
        marker = self.state / BOOT_MARKER
        if not marker.is_file():
            return None
        value = json.loads(marker.read_text())
        folder = Path(value["restore"])
        self.boot_swap(self.boot_home(), (folder / "launcher").read_bytes(), (folder / "launcher.json").read_bytes())
        marker.unlink()
        try:
            state = self.boot_restart()
        except Exception as error:  # logged; the operator sees it on the Builds page
            state = "not healthy: " + str(error)[-300:]
        record = self.load(value["request"])
        if record["state"] in ("running", "approved"):
            record.update(state="failed", error="interrupted during the launcher swap; the kept launcher was put back (" + state + ")",
                          finished_at=self.clock())
            self.save(record)
        self.log({"event": "boot_swap_restored", "id": value["request"], "unit": state})
        return state

    # Install supervisor ------------------------------------------------------------------
    def build_config(self):
        return json.loads(read_present(Path(self.profile["build_config"])))

    def tree_root(self, tree):
        return Path(self.build_config()["state_root"]) / "coordination/trees" / tree

    def service_uid(self):
        """uid of the broker's service account (build config service_account, webagent-build by default as config.load
        reads it): task trees and their files belong to it."""
        account = self.build_config().get("service_account", "webagent-build")
        try:
            return pwd.getpwnam(account).pw_uid
        except KeyError:
            raise RuntimeError("the broker's service account " + str(account) + " is unknown; nothing was installed") from None

    def tree_content(self, tree, with_files=False):
        """SHA-256 over the tree's broker files (relative path and bytes, in order): what the approver approves, what
        a repeat matches, and what stage() checks its copy against (12-23). Read by read_tree, as stage() reads it."""
        digest, files, _ = self.read_tree(tree)
        return (digest, files) if with_files else digest

    def read_tree(self, tree):
        """(digest, {path: sha256}, [(path parts, bytes)]) of the tree's v3/build-service in one pass through folder handles
        (walk_files): a missing folder, a link, fifo, socket or device anywhere in it, a file with a second link, of
        another account than the broker's or past the size bounds is refused, so nothing outside the folder is digested,
        copied or installed. Sorted by path parts as before, so the digest of a request made earlier is unchanged."""
        root = self.tree_root(tree) / "v3/build-service"
        owner = self.service_uid()
        try:
            folder, _ = open_folder(root)
        except FileNotFoundError:
            raise RuntimeError("the task tree folder " + str(root) + " is missing; nothing was installed, request the install again") from None
        except (OSError, ValueError) as error:
            raise RuntimeError("the task tree folder " + str(root) + " is a link or cannot be opened (" + str(error)[:200]
                               + "); nothing was installed") from None
        try:
            found = walk_files(folder, owner)
        finally:
            os.close(folder)
        digest, files = hashlib.sha256(), {}
        # Every file counts, __pycache__ too: Python loads a matching .pyc even under -B (review 12-23), so bytecode
        # planted after approval must change the digest.
        for parts, body in found:
            name = "/".join(parts)
            digest.update(name.encode() + b"\0" + body + b"\0")
            files[name] = hashlib.sha256(body).hexdigest()
        return digest.hexdigest(), files, found

    def unchecked_install(self, tree, staged=None):
        """Warning only (12-23, step 2 of the install gate): why this install has no passed check on exactly its bytes, else
        None. Reads the receipt lifecycle.front_check keeps (install_root/front-checks/<tree>.json: "passed", and
        "code_sha256" = code_digest + ":" + tests digest) and compares its code part, as lifecycle.front_checked does, with
        lifecycle.code_digest of the bytes the install copies: install_root/merged/<tree> when the receipt names merged
        holders (a stacked install), else the staged copy's build-service folder (staged; without it the tree's), read with
        walk_files. Called after the trial, which writes both. Never raises, never refuses."""
        try:
            install_root = Path(self.build_config()["install_root"])
            path = install_root / "front-checks" / (tree + ".json")
            if path.is_symlink() or not path.is_file():
                return ("no front-check result for tree " + tree[:12] + " (install-front-check not installed yet or the "
                        "check did not run): these bytes have no passed check")
            front = json.loads(path.read_text())
            if not front.get("passed"):
                return "the front check of tree " + tree[:12] + " did not pass"
            code = (install_root / "merged" / tree if front.get("merged")
                    else Path(staged) if staged else self.tree_root(tree) / "v3/build-service")
            if front.get("merged") and not code.is_dir():
                return "the front check of tree " + tree[:12] + " was stacked but there is no merged copy to compare"
            folder, _ = open_folder(code)
            try:
                found = walk_files(folder, recursive=False)
            except RuntimeError as error:
                if "symbolic link" in str(error):
                    return ("the folder being installed for tree " + tree[:12] + " holds a symbolic link: these bytes have "
                            "no passed check (the staged install refuses links)")
                raise
            finally:
                os.close(folder)
            # As lifecycle.code_digest (top-level files, name and bytes), without bytecode: the staged copy holds none,
            # so a .pyc in the tree would otherwise warn "other bytes" for a copy that never carried it.
            digest = hashlib.sha256()
            for parts, body in found:
                if bytecode(parts):
                    continue
                digest.update(parts[0].encode() + b"\0" + body + b"\0")
            if str(front.get("code_sha256", "")).split(":")[0] != digest.hexdigest():
                return ("the front check of tree " + tree[:12] + " ran on other bytes than the "
                        + ("stacked " if front.get("merged") else "") + "ones being installed")
            return None
        except Exception as error:  # noqa: BLE001 - a warning must never stop an install
            return "the front check of tree " + tree[:12] + " could not be read (" + type(error).__name__ + ")"

    def approved_record(self, request_id):
        """The approved broker_install request. One without per-file, merge-base or content digests (made before 12-23)
        is refused first, before anything is staged, tried, held or stopped: request the install again."""
        record = self.load(request_id)
        if not isinstance(record.get("files"), dict) or not isinstance(record.get("base_files"), dict):
            raise RuntimeError("this install request has no approved per-file or merge-base digests (made before 12-23); nothing was "
                               "installed, request the install again")
        if not record.get("content"):
            raise RuntimeError("this install request has no approved content digest (made before 12-23); nothing was "
                               "installed, request the install again")
        return record

    # Owner (uid, gid) of the staged copy: root. Tests, which cannot give files to root, set their own.
    ROOT = (0, 0)

    def staged_dir(self, request_id):
        """install_root/staged/<request id>: the root-only copy one broker_install runs from (12-23, Night S). Only a plain
        request id (32 lowercase hex characters, as request() makes them) names one."""
        if not isinstance(request_id, str) or len(request_id) != 32 or any(c not in "0123456789abcdef" for c in request_id):
            raise ValueError("invalid request id for a staged copy")
        return Path(self.build_config()["install_root"]) / "staged" / request_id

    def root_folder(self, parent, name):
        """The handle of folder name in the parent handle, made root:root 0755 when missing; an existing one must be
        root-owned and not group- or other-writable, and never a link. The caller closes it."""
        try:
            os.mkdir(name, 0o700, dir_fd=parent)
            made = True
        except FileExistsError:
            made = False
        fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
        try:
            info = os.fstat(fd)
            if made:
                os.fchown(fd, *self.ROOT)
                os.fchmod(fd, 0o755)
            elif info.st_uid != self.ROOT[0] or info.st_mode & 0o022:
                raise PermissionError("the folder " + name + " is not root-only (" + owner_text(info) + ", mode "
                                      + format(stat.S_IMODE(info.st_mode), "04o") + "); nothing was installed")
            return fd
        except BaseException:
            os.close(fd)
            raise

    def staged_root(self):
        """The handle of install_root/staged, made when missing; install_root and it must be root-only."""
        install_root = Path(self.build_config()["install_root"])
        top, _ = open_folder(install_root)
        try:
            info = os.fstat(top)
            if info.st_uid != self.ROOT[0] or info.st_mode & 0o022:
                raise PermissionError(str(install_root) + " is not root-only; nothing was installed")
            return self.root_folder(top, "staged")
        finally:
            os.close(top)

    def stage(self, record):
        """Root copies the task's broker files once into a folder only root can write, checks the copy against these
        approved files, and installs only that copy (12-23, Night S, release B1). It removes the request's leftover copy,
        then reads the tree's v3/build-service once (read_tree): its digest and per-file map must equal the request's.
        baseline.tar is read the same way (read_baseline); its top-level build-service members must equal the request's
        base_files, names and bytes (a missing member is not an empty one). The copy, install_root/staged/<request
        id>/<tree>/, root:root with folders 0755 and files 0644, holds v3/build-service without __pycache__ or .pyc
        (digested, never copied, so never run) and a small baseline.tar of the baseline's top-level build-service and its
        tests members, which the front check uses to choose tests. The install runs the running release's lifecycle.py
        when that release carries the staged install (STAGED_INSTALL = 1 and an installer that takes `staged`), else the
        copy's own when the copy carries it (approved bytes only root can write: how a release reverted below the staged
        install installs it again). A copy without the staged install is refused, whatever the running release has. All of
        it comes before any trial, hold, drain or stop. Returns (the staged folder, the lifecycle.py to run)."""
        tree, request_id = record["args"]["tree_hash"], record["id"]
        if not isinstance(tree, str) or len(tree) != 64 or any(c not in "0123456789abcdef" for c in tree):
            raise ValueError("broker_install needs the exact 64-character tree hash")
        staged, service_dir = self.staged_dir(request_id), self.build_config()["service_dir"]
        running = self.release_ready(service_dir)
        parent, folders = self.staged_root(), {}
        try:
            remove_in(parent, request_id)
            content, files, found = self.read_tree(tree)
            if content != record["content"] or files != record["files"]:
                raise RuntimeError("the task's broker files changed after approval (tree " + tree[:12]
                                   + "); nothing was installed, request the install again")
            members = read_baseline(self.tree_root(tree), self.service_uid()) or {}
            base = {name: hashlib.sha256(body).hexdigest() for name, body in base_members(members).items()}
            if base != record["base_files"]:
                differ = sorted(n for n in set(base) | set(record["base_files"]) if base.get(n) != record["base_files"].get(n))
                raise RuntimeError("the task's merge base (baseline.tar: " + ", ".join(differ[:5]) + ") differs from the one "
                                   "recorded for this request (changed, or the request moved to another tree folder before "
                                   "12-23); nothing was installed, request the install again")
            code = dict(found)
            # The copy must carry the staged install itself, whatever the running release has (design B1.3): installing
            # one without it would put back a lifecycle.py without the merge-base and root path rules and leave the next
            # install to the fallback below. Going back below it deliberately is a host_revert the user approves.
            if not staged_ready(code.get(("lifecycle.py",)), code.get(("install.py",))):
                raise RuntimeError("this task's broker files do not carry the staged install (lifecycle.py with STAGED_INSTALL "
                                   "= 1 and an installer that takes staged); nothing was installed. Rebase the task onto "
                                   "current source (tools/broker-cycle.py rebase TASK), then request the install again")
            try:
                top = self.root_folder(parent, request_id)
                try:
                    folders[()] = self.root_folder(top, tree)
                finally:
                    os.close(top)
                def at(parts):
                    if parts not in folders:
                        folders[parts] = self.root_folder(at(parts[:-1]), parts[-1])
                    return folders[parts]
                at(("v3", "build-service"))
                for parts, body in found:
                    if not bytecode(parts):
                        write_in(at(("v3", "build-service") + parts[:-1]), parts[-1], body, 0o644, *self.ROOT)
                kept = {name: value for name, value in members.items()
                        if not name.startswith(BASE_PREFIX) or "/" not in name[len(BASE_PREFIX):]}
                write_in(folders[()], "baseline.tar", baseline_blob(kept), 0o644, *self.ROOT)
            except BaseException:
                remove_in(parent, request_id)
                raise
        finally:
            for fd in folders.values():
                os.close(fd)
            os.close(parent)
        lifecycle = self.release_dir(service_dir) / "lifecycle.py" if running else staged / tree / "v3/build-service/lifecycle.py"
        self.log({"event": "broker_install_staged", "id": request_id, "lifecycle": str(lifecycle)})
        return staged, lifecycle

    def recheck(self, record, staged):
        """Right before the stop (12-23, Night S, S2-9): the task tree still holds the approved bytes, since a session that
        changed it after approval would release other bytes than were installed, and the staged copy holds exactly the
        approved files without bytecode. Refused before anything stops: request the install again."""
        tree = record["args"]["tree_hash"]
        content, files, _ = self.read_tree(tree)
        if content != record["content"] or files != record["files"]:
            raise RuntimeError("the task's broker files changed after approval (tree " + tree[:12] + "): its release would "
                               "publish other bytes than were installed; nothing was installed, request the install again")
        try:
            folder, _ = open_folder(Path(staged) / tree / "v3/build-service")
            try:
                copied = {"/".join(parts): hashlib.sha256(body).hexdigest() for parts, body in walk_files(folder, self.ROOT[0])}
            finally:
                os.close(folder)
        except (OSError, ValueError, RuntimeError) as error:
            raise RuntimeError("the staged copy of tree " + tree[:12] + " cannot be read (" + str(error)[:200]
                               + "); nothing was installed, request the install again") from None
        if copied != {name: sha for name, sha in record["files"].items() if not bytecode(tuple(name.split("/")))}:
            raise RuntimeError("the staged copy of tree " + tree[:12] + " differs from the approved files; nothing was "
                               "installed, request the install again")

    def clean_staged(self):
        """Remove every staged copy while no install runs: install.lock taken without waiting, at helper start and after
        each supervised request ends. Never by request state alone (a running install reads its copy). Best effort."""
        import fcntl
        try:
            with (self.state / "install.lock").open("a") as lock:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    return None
                try:
                    folder, _ = open_folder(Path(self.build_config()["install_root"]) / "staged")
                except FileNotFoundError:
                    return []
                try:
                    names = sorted(os.listdir(folder))
                    for name in names:
                        remove_in(folder, name)
                finally:
                    os.close(folder)
        except Exception as error:  # noqa: BLE001 - the next start or install tries again
            self.log({"event": "staged_clean_failed", "error": type(error).__name__ + ": " + str(error)[-300:]})
            return None
        if names:
            self.log({"event": "staged_removed", "names": names[:50]})
        return names

    def release_dir(self, service_dir):
        return Path(service_dir)

    def release_file(self, folder, name):
        """A release folder's file (bytes, at most 16 MiB), read without following a link; None when missing, a link or
        unreadable."""
        try:
            return read_regular(self.release_dir(folder) / name) if folder else None
        except (OSError, ValueError):
            return None

    def release_marked(self, folder):
        """Whether the release folder's lifecycle.py carries the staged install marker (STAGED_INSTALL = 1)."""
        return bool(STAGED_MARKER.search(self.release_file(folder, "lifecycle.py") or b""))

    def release_ready(self, folder):
        """Whether the release installs from a staged copy: its lifecycle.py carries the marker and its installer
        (install.py, else bootstrap.py, as lifecycle.installation_entry picks it) takes `staged`."""
        installer = self.release_file(folder, "install.py")
        return staged_ready(self.release_file(folder, "lifecycle.py"),
                            installer if installer is not None else self.release_file(folder, "bootstrap.py"))

    def installed_manifest(self, folder):
        """installed.json of a release folder: the names (and sha256) of the files install.py published there."""
        return json.loads((Path(folder) / "installed.json").read_text())

    def check_installed(self, record, previous, staged=None):
        """After lifecycle.py install, before the new broker starts: the new release folder may hold only the files
        install.py's manifest names (plus installed.json), and each, hashed here from disk, must be the approved bytes or
        the helper's own merge of the staged copy's file, the staged baseline's file and the running release's file
        (stacked_merge, whose base must pass release A's rule A3). The running release's bytes alone no longer pass
        (12-23, Night S: nothing legitimate needed it). __pycache__ is removed first (the broker writes it again; a
        planted .pyc would run even under -B). staged defaults to the request's staged folder."""
        approved = record.get("files")
        if not isinstance(approved, dict) or not isinstance(record.get("base_files"), dict):
            raise RuntimeError("this install request has no approved per-file or merge-base digests (made before 12-23); nothing was "
                               "kept, request the install again")
        staged = staged or self.staged_dir(record["id"])
        def published(folder):
            """{tree file name: sha256 of the installed file on disk} for every file the folder's manifest names."""
            folder = self.release_dir(folder)
            manifest = self.installed_manifest(folder)
            names = {installed: source for installed, (key, source) in INSTALLED_FILES.items() if key in manifest}
            names.update({name: name for name in manifest.get("modules") or {}})
            found = {}
            for installed, source in names.items():
                if not installed or "/" in installed or ".." in installed:
                    raise RuntimeError("the installed release's manifest names a file outside its folder (" + ascii(installed)[:80] + ")")
                try:
                    body = read_regular(folder / installed)
                except (OSError, ValueError):
                    body = None
                if body is None:
                    raise RuntimeError("the installed release lacks " + installed)
                found[source] = hashlib.sha256(body).hexdigest()
            return found, set(names)
        folder = self.release_dir(self.build_config()["service_dir"])
        cache = folder / "__pycache__"
        if cache.is_symlink():
            cache.unlink()
        elif cache.is_dir():
            shutil.rmtree(cache)
        new, listed = published(self.build_config()["service_dir"])
        extra = sorted(p.name for p in folder.iterdir() if p.name not in listed | {"installed.json"})
        bad = extra + sorted(name for name, sha in new.items() if sha != approved.get(name)
                             and sha != self.stacked_merge(record, name, previous, staged))
        if bad:
            raise RuntimeError("the installed files differ from the approved bytes (" + ", ".join(bad[:5])
                               + "); restored release " + Path(previous).name[:12] + ", request the install again")

    def baseline_files(self, tree):
        """sha256 of each top-level build-service file in the task's baseline.tar: the merge base stacking uses. Read with
        read_baseline, as stage() reads it; {} without a baseline.tar (a stacked file's base is then b"", as
        merge_holders reads it)."""
        members = read_baseline(self.tree_root(tree), self.service_uid())
        return {name: hashlib.sha256(body).hexdigest() for name, body in base_members(members).items()}

    def stacked_merge(self, record, name, previous, staged):
        """The sha256 lifecycle.merge_holders produces for a file both this tree and the running holder changed:
        `git merge-file` (merge_file) of ours (the staged copy's file, only while it has the approved bytes), base (the
        staged baseline's file, only while it has the bytes recorded at request time; none is b"", as merge_holders
        reads it) and theirs (the running release's root-owned file). The base must pass release A's rule A3
        (base_live). None when any side is not what was approved, the base fails that rule or the merge does not apply
        cleanly (12-23)."""
        approved, bases = record.get("files") or {}, record.get("base_files")
        if name not in approved or not isinstance(bases, dict):
            return None
        code = Path(staged) / record["args"]["tree_hash"]
        try:
            ours = read_regular(code / "v3/build-service" / name)
            base = base_members(read_baseline(code, self.ROOT[0])).get(name)
        except (OSError, ValueError, RuntimeError):
            return None
        theirs = self.release_file(previous, "bootstrap.py" if name == "install.py" else name)
        if ours is None or theirs is None or hashlib.sha256(ours).hexdigest() != approved[name] \
                or (None if base is None else hashlib.sha256(base).hexdigest()) != bases.get(name):
            return None
        if not self.base_live(name, base, theirs, previous):
            return None
        merged = self.merge_file(ours, b"" if base is None else base, theirs)
        return hashlib.sha256(merged).hexdigest() if merged is not None else None

    def ancestry(self, previous):
        """The running release folder, then each release it went over by install-lineage.json's `previous` chain (root's,
        under install_root; folders install_root/releases/<name>), each once: where rule A3 looks for a base's file."""
        install_root = self.build_config().get("install_root")
        folders, name, seen = [previous], Path(previous).name, {Path(previous).name}
        try:
            raw = read_regular(Path(install_root) / "install-lineage.json", LINEAGE_MAX) if install_root else None
            entries = json.loads(raw) if raw else []
        except (OSError, ValueError):
            entries = []
        releases = {e["release"]: e for e in entries if isinstance(e, dict) and isinstance(e.get("release"), str)} \
            if isinstance(entries, list) else {}
        while isinstance(releases.get(name), dict):
            name = releases[name].get("previous")
            # The same name rule as lifecycle.ancestry (release A), so both walk the same releases (12-23, Night R).
            if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}", name) or name in seen:
                break
            seen.add(name)
            folders.append(str(Path(install_root) / "releases" / name))
        return folders

    def base_live(self, name, base, running, previous):
        """Release A's rule A3 (NS-1): a stacked file's merge base passes only when, for some release P in the running
        release's ancestry, `git merge-file` of ours = base, base = P's file and theirs = the running file gives exactly
        the running file without conflict: the base's own changes are live already. That accepts an untouched file and a
        tree cut after an out-of-order commit of a stacked install; it refuses a crafted base (lines no release had) and a
        fix committed but never installed. "ours == base" is never exempt: that is the crafted-base drop. A base without
        the file (base None) matches only a release without it; a release folder that is gone proves nothing and is
        skipped, and so is one whose file is there but not one plain file (a link). Both as release A's
        lifecycle.base_refusals decides, so a merge lifecycle makes is never refused here."""
        installed = "bootstrap.py" if name == "install.py" else name
        for folder in self.ancestry(previous):
            try:
                top, _ = open_folder(self.release_dir(folder))
            except (OSError, ValueError):
                continue
            try:
                os.stat(installed, dir_fd=top, follow_symlinks=False)
                there = True
            except FileNotFoundError:
                there = False
            except OSError:
                continue
            finally:
                os.close(top)
            earlier = self.release_file(folder, installed) if there else None
            if there and earlier is None:
                continue
            if (earlier is None) == (base is None) and (base is None or self.merge_file(base, earlier, running) == running):
                return True
        return False

    def merge_file(self, ours, base, theirs):
        """`git merge-file -p ours base theirs` as root runs it, the same way release A's staged stacking does, so both
        give the same bytes: /usr/bin/git, a fixed environment with no inherited GIT_*, from a scratch folder only root
        can enter (in the helper's state folder). The merged bytes, or None on a conflict or error."""
        try:
            with tempfile.TemporaryDirectory(dir=self.state) as scratch:
                paths = [Path(scratch, n) for n in ("ours", "base", "theirs")]
                for path, body in zip(paths, (ours, base, theirs)):
                    path.write_bytes(body)
                # The same argv, names and environment as lifecycle.merge_file (release A), so both give the same bytes.
                out = subprocess.run(["/usr/bin/git", "merge-file", "-p", "ours", "base", "theirs"], capture_output=True, timeout=60,
                                     cwd=scratch, env={"PATH": "/usr/bin:/bin", "HOME": "/nonexistent", "GIT_CONFIG_NOSYSTEM": "1",
                                                       "GIT_CONFIG_GLOBAL": "/dev/null", "LC_ALL": "C"})
        except (OSError, subprocess.SubprocessError):
            return None
        return out.stdout if out.returncode == 0 else None

    def helper_path(self):
        return Path(self.profile["helper_dir"]) / "host_helper.py"

    def jobs(self):
        """Job receipt states; the install must keep every one of them."""
        root = Path(self.build_config()["state_root"])
        return {p.name: json.loads(p.read_text()).get("status") for p in root.glob("*.json") if p.name != "maintenance.json"}

    def unsettled_checks(self):
        """Checks queued or running before the install: the restarted broker may interrupt, requeue or drop them."""
        root = Path(self.build_config()["state_root"])
        found = set()
        for path in root.glob("*.json"):
            if path.name == "maintenance.json":
                continue
            receipt = json.loads(path.read_text())
            if receipt.get("operation") == "check" and receipt.get("status") in ("queued", "running"):
                found.add(path.name)
        return found

    def production_releases(self):
        """Production releases the broker is running (production.py): not queue jobs, but a broker
        install would cut them off, so they count as busy too."""
        root = Path(self.build_config()["state_root"]) / "production"
        found = {}
        for path in root.glob("*.json") if root.is_dir() else ():
            try:
                found["production " + path.stem[:8]] = json.loads(path.read_text()).get("status")
            except ValueError:
                continue
        return found

    def busy(self):
        """Running jobs and production releases a broker restart would cut off; queued jobs are not busy,
        neither are running checks (the restarted broker removes their containers and queues them again)
        nor releases parked for a decision before any deployment effect."""
        root = Path(self.build_config()["state_root"])
        busy = []
        for path in root.glob("*.json"):
            if path.name == "maintenance.json":
                continue
            receipt = json.loads(path.read_text())
            # A release parked for a decision with no deployment effect started has no process a restart
            # would cut off (its receipt survives the restart); counting it held installs, and with them the
            # whole drained queue, until someone decided (12-19: a closed task's parked ui_deploy). It holds them
            # only for install_safety.decision_hold_seconds, the same rule as lifecycle.decision_parked.
            if receipt.get("status") == "needs_decision" and not receipt.get("effects_started"):
                since = ((receipt.get("ui_test_failure") or {}).get("at") or receipt.get("synchronization_at")
                         or receipt.get("finished_at") or receipt.get("created_at") or 0)
                try:
                    parked = self.clock() - float(since) >= self.decision_hold()
                except (TypeError, ValueError):
                    parked = True
                if parked:
                    continue
            if receipt.get("status") in ("running", "needs_decision") and not (
                    receipt.get("operation") == "check" and receipt.get("status") == "running"):
                busy.append(path.name)
        return busy + [name for name, status in self.production_releases().items() if status in ("approved", "running")]

    def decision_hold(self):
        """install_safety.decision_hold_seconds from the build config (default 300, as scheduler-defaults.json)."""
        value = ((self.build_config().get("scheduler") or {}).get("install_safety") or {}).get("decision_hold_seconds", 300)
        return value if type(value) is int and 0 <= value <= 3600 else 300

    def require_idle(self):
        busy = self.busy()
        if busy:
            raise RuntimeError("broker is busy (" + ", ".join(busy[:3]) + "); drain it and wait until idle")

    def broker_unit(self):
        return "webagent-build-" + self.build_config()["instance"] + ".service"

    # Receipt states a job never leaves; a queued or running receipt may move on while the install runs.
    FINISHED_RECEIPTS = ("completed", "failed", "cancelled", "stale")

    def broker_health(self, before, checks=()):
        """The unit is active, status answers through the installed CLI, no job receipt was lost and no
        finished receipt changed. Receipts of jobs queued or running during the install may change, and the
        restart may drop the receipts of checks that were unsettled before it (checks)."""
        config = self.profile["build_config"]
        deadline, problem = self.clock() + self.profile["health_seconds"], "no answer"
        while self.clock() < deadline:
            active = self.runner(["systemctl", "is-active", self.broker_unit()], capture_output=True, text=True, timeout=30).stdout.strip()
            lifecycle = Path(self.build_config()["service_dir"]) / "lifecycle.py"
            try:
                answer = self.runner(["python3", "-B", str(lifecycle), "status", "--config", config],
                                     capture_output=True, text=True, timeout=60)
            except subprocess.TimeoutExpired:
                # 12-21: a broker still starting (60 s) made one call time out and refused the install (dc5ec0ff),
                # though the test means to keep asking until health_seconds: a timed-out call is one failed attempt.
                problem = "unit " + active + "; status did not answer within 60 s"
                time.sleep(3)
                continue
            if active == "active" and answer.returncode == 0:
                after = self.jobs()
                changed = [name for name, status in before.items() if name not in checks and (
                           name not in after or (status in self.FINISHED_RECEIPTS and after[name] != status))]
                if changed:
                    return {"healthy": False, "problem": "job receipts changed: " + ", ".join(changed[:5])}
                return {"healthy": True, "unit": active, "jobs": len(after)}
            problem = "unit " + active + "; status: " + (answer.stderr or answer.stdout)[-200:]
            time.sleep(3)
        return {"healthy": False, "problem": problem}

    def release_health(self, before, checks):
        """Judge an install with the installed release's own health test (the root-owned copy supervisor_update
        would install), so a health-test fix protects its own install; without that file, use this helper's."""
        import importlib.util
        path = Path(self.build_config()["service_dir"]) / "host_helper.py"
        if not path.is_file():
            return self.broker_health(before, checks)
        try:
            spec = importlib.util.spec_from_file_location("installed_host_helper", path)
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            return module.Helper(self.profile, clock=self.clock, runner=self.runner).broker_health(before, checks)
        except Exception as error:
            return {"healthy": False, "problem": "the installed release's health test did not run: " + str(error)[-300:]}

    def restore_broker(self, folder):
        """Put back the saved build config and unit, then restart the broker on that release."""
        meta = json.loads((folder / "broker.json").read_text())
        # lifecycle.py writes the config 0644; the broker and buildctl read it as non-root users.
        self.write(Path(meta["config"]), read_present(folder / "build-service.json"), 0o644)
        self.write(Path(meta["unit"]), read_present(folder / "unit"), 0o644)
        pin = read_regular(folder / "boot-pin.conf")
        repinned = meta.get("boot_pin") and pin is not None and read_regular(Path(meta["boot_pin"])) != pin
        if repinned:
            self.write(Path(meta["boot_pin"]), pin, 0o644)
        self.runner(["systemctl", "daemon-reload"], check=True, timeout=60)
        self.runner(["systemctl", "restart", meta["unit_name"]], check=True, timeout=120)
        if repinned:
            # Only the boot host, and only when it was pinned elsewhere; an operator-stopped one stays stopped.
            state = self.runner(["systemctl", "is-active", meta["boot_unit"]], capture_output=True, text=True, timeout=30).stdout.strip()
            if state != "inactive":
                self.runner(["systemctl", "reset-failed", meta["boot_unit"]], timeout=30)
                self.runner(["systemctl", "restart", meta["boot_unit"]], check=True, timeout=120)

    def maintenance(self, action, task_id):
        """Drain, hold or resume the broker through its CLI as the operator; the broker socket admits only that uid.
        Hold is asked once. Drain and resume are judged by the broker's own maintenance file, because a call can fail
        yet take effect. A refused call (a broker just (re)started refuses its socket for a few seconds) is sent again,
        2 s apart, until health_seconds. A call with no answer within 60 s may still wait inside the broker and land
        later (12-20: a drain landed minutes after its call timed out), so it is never sent again: the file is watched
        until health_seconds instead, and MaintenanceUnanswered says that it may still land."""
        command = ["runuser", "-u", self.profile["operator_account"], "--", "env",
                   "WEBAGENT_BUILD_CONFIG=" + self.profile["build_config"], "python3", "-B",
                   str(Path(self.build_config()["service_dir"]) / "buildctl.py"), "maintenance", action, "--task-id", task_id]
        if action not in ("drain", "resume"):
            result = self.runner(command, capture_output=True, text=True, timeout=60)
            if result.returncode:
                raise RuntimeError("maintenance " + action + " failed: " + (result.stderr or result.stdout)[-300:])
            return
        deadline, error = self.clock() + self.profile["health_seconds"], None
        for _ in range(max(1, self.profile["health_seconds"] // 2 + 1)):  # bounded even if the clock stands still
            if not isinstance(error, MaintenanceUnanswered):
                try:
                    result = self.runner(command, capture_output=True, text=True, timeout=60)
                    if not result.returncode:
                        return
                    error = RuntimeError("maintenance " + action + " failed: " + (result.stderr or result.stdout)[-300:])
                except subprocess.TimeoutExpired:
                    error = MaintenanceUnanswered("maintenance " + action + " got no answer within 60 s and had not taken "
                                                  "effect " + str(self.profile["health_seconds"]) + " s on; it may still land")
            if self.maintenance_took_effect(action, task_id):
                return
            if self.clock() >= deadline:
                break
            time.sleep(2)
        raise error

    def maintenance_state(self):
        """The broker's coordination/maintenance.json, read directly, so it answers while the broker is busy or
        restarting. A missing file is not drained, as the broker reads it; anything unreadable is None."""
        path = Path(self.build_config()["state_root"]) / "coordination" / "maintenance.json"
        try:
            fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
        except FileNotFoundError:
            return {"drained": False, "task_id": None}
        except OSError:
            return None
        try:
            with os.fdopen(fd, "rb") as stream:
                if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
                    return None
                state = json.loads(stream.read(65536))
        except (OSError, ValueError):
            return None
        return state if isinstance(state, dict) else None

    def maintenance_took_effect(self, action, task_id):
        """Drain: the broker is drained by this task. Resume: it is neither drained nor held."""
        state = self.maintenance_state()
        if state is None:
            return False
        if action == "drain":
            return state.get("drained") is True and state.get("task_id") == task_id
        return state.get("drained") is False and not state.get("held")

    def undo_own_drain(self, task_id, request_id, error):
        """After a failed drain: resume when the broker's file shows this task's drain or hold, so a refused install
        never leaves the broker drained or held (12-20: drained 6 min under a failed request). Another task's drain or
        hold is never resumed; its own install resumes it, which also clears a drain of this task landing before that. A drain that got
        no answer may still land, so the file is watched for health_seconds while it shows no drain. Never raises: the
        drain's own error is the one to report."""
        deadline = self.clock() + self.profile["health_seconds"]
        watch = isinstance(error, MaintenanceUnanswered)
        for _ in range(max(1, self.profile["health_seconds"] // 2 + 1)):  # bounded even if the clock stands still
            state = self.maintenance_state() or {}
            owner = state.get("task_id")
            if state.get("drained") and owner == task_id:
                break
            if (state.get("drained") or state.get("held")) and owner != task_id:
                self.log({"event": "broker_install_drain_not_ours", "id": request_id, "task_id": str(owner)[:80]})
                return
            if not watch or self.clock() >= deadline:
                break
            time.sleep(2)
        if not ((state.get("drained") or state.get("held")) and owner == task_id):
            return
        try:
            self.resume_when_answering(task_id)
            self.log({"event": "broker_install_drain_undone", "id": request_id})
        except Exception as problem:  # noqa: BLE001 - logged; the drain's own error is the one to report
            self.log({"event": "broker_install_drain_undone", "id": request_id, "error": str(problem)[-200:]})

    def install_trial(self, args, request_id, lifecycle, staged):
        """Try the new broker before anything stops or drains (lifecycle.py trial --staged): stages its changed files touch
        run with the staged copy's code beside the running broker, which keeps building. A failure refuses the install with
        the failure in its error; lifecycle.py leaves the board note. lifecycle is the lifecycle.py stage() chose, which
        carries the staged install and so the trial (12-23, Night S: no release without it is run any more); staged is
        the request's staged folder."""
        safety = (self.build_config().get("scheduler") or {}).get("install_safety") or {}
        command = ["python3", "-B", str(lifecycle), "trial", "--config", self.profile["build_config"], "--install-tree", args["tree_hash"],
                   "--staged", str(staged)]
        result = self.runner(command + (["--allow-stale-tree"] if args.get("allow_stale_tree") else []), capture_output=True, text=True,
                             timeout=int(safety.get("trial_timeout_seconds", 600)) + 900
                             # The front check (broker tests on the install bytes) runs inside the trial; it may run
                             # twice (the installed release's run of failed tests) and repeat when the bytes change.
                             + 4 * int(safety.get("front_check_timeout_seconds", 1200)))
        if result.returncode == TRIAL_WAIT:
            try:
                why = json.loads(result.stdout.strip().splitlines()[-1])["waiting"]
            except (ValueError, IndexError, KeyError, TypeError):
                why = "the install trial asked to wait"
            raise InstallWaiting(str(why))
        if result.returncode:
            raise RuntimeError((result.stderr or result.stdout).strip()[-1500:] or "install trial failed")
        self.log({"event": "broker_install_trial", "id": request_id, "output": result.stdout.strip()[-300:]})
        try:
            return json.loads(result.stdout.strip().splitlines()[-1])
        except (ValueError, IndexError):
            return {"output": result.stdout.strip()[-300:]}

    def install_broker(self, args, request_id, run):
        """Root copies the task's broker files once into a folder only root can write, checks the copy against these
        approved files, and installs only that copy (stage, 12-23, Night S). Then it tries the new broker from that copy,
        and drains only once approved, so the broker keeps building while the request waits for a decision and while the
        trial runs. A refusal after a passed trial also takes the tree out of lifecycle's install queue (leave_queue)."""
        staged, lifecycle = self.stage(self.approved_record(request_id))
        try:
            trial = self.install_trial(args, request_id, lifecycle, staged)
        except InstallWaiting as error:
            # Withdrawn during a trial that then joined the install queue again: settle ends it, so its place goes too. A
            # withdrawal after this look drops the place itself (buildctl), because the trial is over.
            if self.load(request_id).get("withdrawn_by"):
                self.leave_queue(args, request_id, lifecycle, error)
            raise
        unchecked = self.unchecked_install(args["tree_hash"], staged / args["tree_hash"] / "v3/build-service")
        if unchecked:
            self.log({"event": "broker_install_unchecked", "id": request_id, "warning": unchecked})
        # Wait for a gap without draining, so queued releases keep starting meanwhile (12-20 DRAIN IDLE: a drain that
        # only waited kept the Rust slot empty 21 min); then drain, and wait for whatever slipped in as before.
        # 12-21: hold new starts while waiting for the gap (queued checks and releases wait; running ones finish), or a
        # broker that starts work non-stop gives no gap (page-tests-faster waited 27 min). A broker without the hold
        # action refuses it: the wait then works as before.
        try:
            self.maintenance("hold", args["task_id"])
        except Exception as error:  # noqa: BLE001 - optional; the gap wait and its cap still apply
            self.log({"event": "broker_install_hold_unavailable", "id": request_id, "error": str(error)[-200:]})
        try:
            gap = self.wait_for_gap(request_id, args["task_id"])
        except BaseException as error:
            self.leave_queue(args, request_id, lifecycle, error)
            try:
                self.resume_when_answering(args["task_id"])
            except Exception:  # noqa: BLE001 - the wait's own error is the one to report
                pass
            raise
        try:
            self.maintenance("drain", args["task_id"])
        except BaseException as error:
            self.leave_queue(args, request_id, lifecycle, error)
            self.undo_own_drain(args["task_id"], request_id, error)
            raise
        failure = None
        try:
            drain = self.wait_for_running_jobs(request_id)
            drain["gap"] = gap
            result = self.install_drained(args, request_id, run, staged, lifecycle)
            result["drain"] = drain
            result["trial"] = trial
            if unchecked:
                result["unchecked"] = unchecked
            ordered = self.release_ordered(args["task_id"])
            self.board_note(args["task_id"], "Automatic: your broker install " + str(result.get("installed_release"))[:8]
                            + " is live for every session (previous " + Path(str(result.get("previous_release"))).name[:8]
                            + ("). The broker now sends the release you ordered: it" if ordered else "). Finish your task now: its release")
                            + " goes to the front of the queue and commits the install. "
                            "A failed release, or none within the configured limit, reverts it automatically."
                            + (" Warning: " + unchecked + "; the install went ahead (warning only)." if unchecked else ""),
                            passive=ordered)
            return result
        except BaseException as error:
            failure = error
            self.leave_queue(args, request_id, lifecycle, error)
            raise
        finally:
            # The installed (or restored) broker reads the same maintenance file; resume it either way.
            try:
                self.resume_when_answering(args["task_id"])
            except Exception as error:
                if failure is None:
                    raise
                # Never hide the install's own error behind the resume's (2026-11-27: a refused install
                # was reported as "maintenance resume failed: Connection refused").
                raise RuntimeError(str(failure)[-600:] + "; then the resume failed too, so the broker may still be drained"
                                   " (buildctl maintenance resume --task-id " + args["task_id"] + "): " + str(error)[-200:]) from failure

    def leave_queue(self, args, request_id, lifecycle, error):
        """After a passed trial the tree holds its place in lifecycle's install queue; a refusal takes it out again
        (lifecycle.py leave-queue, release A), so the next install does not wait behind it. Best effort: logged, never
        raises, never hides the refusal's own error (12-23, Night S)."""
        command = ["python3", "-B", str(lifecycle), "leave-queue", "--config", self.profile["build_config"],
                   "--install-tree", args["tree_hash"]]
        try:
            result = self.runner(command, capture_output=True, text=True, timeout=60)
            self.log({"event": "broker_install_left_queue", "id": request_id, "returncode": result.returncode,
                      "output": ((result.stdout or "") + (result.stderr or "")).strip()[-200:], "refused": str(error)[-200:]})
        except Exception as problem:  # noqa: BLE001 - the refusal is the error to report
            self.log({"event": "broker_install_left_queue", "id": request_id, "error": type(problem).__name__ + ": "
                      + str(problem)[-200:], "refused": str(error)[-200:]})

    def running_checks(self):
        """Running checks. A broker restart would stop them (the restarted broker queues them again from the
        start), so an install waits for them too, up to the install queue's front timeout."""
        root = Path(self.build_config()["state_root"])
        names = []
        for path in root.glob("*.json"):
            if path.name == "maintenance.json":
                continue
            try:
                receipt = json.loads(path.read_text())
            except (OSError, ValueError):
                continue
            if receipt.get("status") == "running" and receipt.get("operation") == "check":
                names.append(path.name)
        return sorted(names)

    PAST_COMPILE_CAP_SECONDS = 1800

    def checks_past_compile(self):
        """Running checks whose test compile has finished (or whose tests run): a restart would throw that work away
        and send them back to the start, so an install waits for them past the check cap too, for at most
        PAST_COMPILE_CAP_SECONDS (30 min) from the start of the wait; one still running then is queued again and
        named (checks_past_compile_requeued)."""
        root = Path(self.build_config()["state_root"])
        names = []
        for name in self.running_checks():
            try:
                receipt = json.loads((root / name).read_text())
            except (OSError, ValueError):
                continue
            compiled = any(p.get("phase") == "compile_test" and p.get("outcome") == "completed"
                           for p in receipt.get("phase_timings") or [])
            testing = any(p.get("phase") == "test" for p in receipt.get("active_phases") or [])
            if compiled or testing:
                names.append(name)
        return names

    def wait_for_gap(self, request_id, task_id):
        """Before draining: wait, never kill, for the first moment nothing a restart would cut runs (release work and,
        within park_after_minutes, running checks), seen twice 5 s apart. The queue keeps admitting releases meanwhile,
        and the install waits for those too. Past scheduler.park_after_minutes (the install queue's front timeout,
        15 min) it stops looking and the caller drains as before, so an install never starves. What it waits for is kept on
        the request (install_wait) and noted once on the task's board."""
        scheduler = self.build_config().get("scheduler") or {}
        check_cap = 60 * int(scheduler.get("park_after_minutes", 15))
        cap = check_cap
        started, waited_on, noted = self.clock(), [], False
        def holding():
            elapsed = self.clock() - started
            return self.busy() + (self.running_checks() if elapsed < check_cap
                                  else self.checks_past_compile() if elapsed < self.PAST_COMPILE_CAP_SECONDS else [])
        while self.clock() - started < cap:
            self.stop_if_withdrawn(request_id)
            busy = holding()
            if not busy:
                time.sleep(5)
                busy = holding()
                if not busy:
                    break
            new = [name for name in busy if name not in waited_on]
            if new:
                waited_on += new
                self.note_install_wait(request_id, {"phase": "gap", "waiting_on": busy, "since": started})
                if not noted:
                    noted = True
                    self.board_note(task_id, "Automatic: your broker install waits for a gap (nothing is drained; new checks "
                                    "and releases are held and wait, running ones finish): running " + ", ".join(n[:8] for n in busy[:4])
                                    + ". After %d min it drains and waits as before." % (cap // 60), passive=True)
            time.sleep(5)
        found = self.clock() - started < cap
        gap = {"found": found, "waited_seconds": int(self.clock() - started), "waited_on": waited_on, "cap_seconds": cap}
        self.log({"event": "broker_install_gap", "id": request_id, **gap})
        # Decided under the same file lock as withdraw: from here on a withdrawal is refused, so exactly one wins (#714).
        with self.lock, self.transition():
            self.stop_if_withdrawn(request_id)
            record = self.load(request_id)
            record["install_wait"] = {"phase": "draining", "gap": found, "since": started, "at": self.clock()}
            self.save(record)
        return gap

    def stop_if_withdrawn(self, request_id):
        by = self.load(request_id).get("withdrawn_by")
        if by:
            raise InstallWithdrawn(by)

    def note_install_wait(self, request_id, value):
        """Best effort: what a waiting install waits for, on its request record (Builds page, buildctl host status)."""
        try:
            with self.lock, self.transition():  # withdraw writes the same record from another process
                record = self.load(request_id)
                record["install_wait"] = {**value, "at": self.clock()}
                self.save(record)
        except Exception:
            pass

    def wait_for_running_jobs(self, request_id):
        """Wait, never kill, until no job is running. Past scheduler.install_drain_seconds (default 600) it
        keeps waiting and logs what it waits on once; returns how long it waited and for which jobs.

        Running checks are waited for as well, for at most scheduler.park_after_minutes (the install queue's
        front timeout, default 15 min); only checks still running after that are queued again by the restart,
        and the result names them (checks_requeued)."""
        scheduler = self.build_config().get("scheduler") or {}
        cap = int(scheduler.get("install_drain_seconds", 600))
        check_cap = 60 * int(scheduler.get("park_after_minutes", 15))
        started, waited_on, past_cap = self.clock(), [], False
        def holding():
            # Past the check cap, a check that has finished its compile is still waited for, up to 30 minutes.
            elapsed = self.clock() - started
            checks = (self.running_checks() if elapsed < check_cap
                      else self.checks_past_compile() if elapsed < self.PAST_COMPILE_CAP_SECONDS else [])
            return self.busy() + checks
        while True:
            busy = holding()
            if not busy:
                # A fast release admitted just as the long job ended is saved running within seconds: look twice.
                time.sleep(5)
                busy = holding()
                if not busy:
                    break
            waited_on += [name for name in busy if name not in waited_on]
            if not past_cap and self.clock() - started >= cap:
                past_cap = True
                self.log({"event": "broker_install_waiting", "id": request_id, "waiting_on": busy,
                          "waited_seconds": int(self.clock() - started), "cap_seconds": cap})
            time.sleep(5)
        drain = {"waited_seconds": int(self.clock() - started), "waited_on": waited_on, "cap_seconds": cap,
                 "past_cap": past_cap, "check_cap_seconds": check_cap, "checks_requeued": self.running_checks(),
                 "checks_past_compile_requeued": self.checks_past_compile()}
        self.log({"event": "broker_install_drained", "id": request_id, **drain})
        return drain

    def resume_when_answering(self, task_id):
        """A broker that was just (re)started refuses its socket for a few seconds; maintenance() sends the resume again
        until it answers or the broker's file shows it resumed, for up to health_seconds."""
        return self.maintenance("resume", task_id)

    def install_drained(self, args, request_id, run, staged, lifecycle):
        """Snapshot the running release, check the tree and the staged copy again (recheck), stop the broker, install
        the staged copy (lifecycle.py install --staged, the lifecycle.py stage() chose), check the installed files
        (check_installed) and start the new broker; any refusal after the stop restores the snapshot."""
        config_path, unit_name = Path(self.profile["build_config"]), self.broker_unit()
        unit = Path(self.profile["unit_dir"]) / unit_name
        previous = self.build_config()["service_dir"]
        # Last-known-good: the config and unit that point at the running release.
        folder = self.state / "snapshots" / request_id
        folder.mkdir(parents=True, mode=0o700)
        # Read without following a link (12-23 audit of helper-leak-fixes: these reads went by path).
        (folder / "build-service.json").write_bytes(read_present(config_path))
        (folder / "unit").write_bytes(read_present(unit))
        # The boot host's release pin too: lifecycle.py install repoints it, and a refused install must put it back
        # (12-21: dc5ec0ff's refused install left webagent-boot pinned to the refused release folder).
        boot_unit = "webagent-boot-" + self.build_config()["instance"] + ".service"
        boot_pin = Path(self.profile["unit_dir"]) / (boot_unit + ".d") / "50-reviewed-broker-release.conf"
        pin = read_regular(boot_pin) if not boot_pin.is_symlink() else None
        if pin is not None:
            (folder / "boot-pin.conf").write_bytes(pin)
        (folder / "broker.json").write_text(json.dumps({"config": str(config_path), "unit": str(unit), "unit_name": unit_name,
                                                         "release": previous,
                                                         **({"boot_pin": str(boot_pin), "boot_unit": boot_unit}
                                                            if (folder / "boot-pin.conf").is_file() else {})}))
        before, checks = self.jobs(), self.unsettled_checks()
        command = ["python3", "-B", str(lifecycle), "install", "--config", str(config_path), "--install-tree", args["tree_hash"],
                   "--staged", str(staged)]
        record = self.approved_record(request_id)
        self.recheck(record, staged)
        run(["systemctl", "stop", unit_name], 120)
        try:
            output = run(command + (["--allow-stale-tree"] if args.get("allow_stale_tree") else []), 900)
        except Exception:
            # A refused install must never leave the broker stopped on a half-written release.
            self.restore_broker(folder)
            raise
        try:
            self.check_installed(record, previous, staged)
        except Exception:
            self.restore_broker(folder)
            raise
        # lifecycle.py install leaves the unit stopped; start it before the health test. A start that fails restores too.
        try:
            run(["systemctl", "start", unit_name], 120)
        except Exception:
            self.restore_broker(folder)
            raise
        health = self.release_health(before, checks)
        if not health["healthy"]:
            self.log({"event": "broker_reverted", "id": request_id, "problem": health["problem"]})
            self.restore_broker(folder)
            raise RuntimeError("health test failed (" + health["problem"] + "); restored release " + Path(previous).name[:12])
        installed = json.loads(output.splitlines()[-1])
        return {"installed_release": installed.get("version"), "previous_release": previous, "health": health}

    # Automatic revert ----------------------------------------------------------------------
    def rollback_path(self):
        return Path(self.build_config()["state_root"]) / "coordination/broker-rollback.json"

    def release_ordered(self, task):
        """Whether the broker sends this task's release itself once its install is live (README "Release when live").
        False when that cannot be read: the owner is then told to finish, as without an order."""
        try:
            items = json.loads((Path(self.build_config()["state_root"]) / "coordination/items.json").read_text())
            return any((item.get("install_release") or {}).get("state") in ("pending", "submitting")
                       for item in items.values() if item.get("task_id") == task)
        except (OSError, ValueError, KeyError, AttributeError):
            return False

    def board_note(self, task, text, passive=False):
        """Best effort: one note on a task's blocker board, as the broker (the board trusts root as the broker). A passive
        one is information only and wakes no session."""
        if not task:
            return
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
                connection.settimeout(5)
                connection.connect(str(Path(self.build_config()["runtime_root"]).parent / "board" / "board.sock"))
                if not root_answers(connection):
                    return
                connection.sendall(json.dumps({"action": "post", "author": "broker", "verified": True, "to_task": task,
                                               "text": text[:1000], **({"passive": True} if passive else {})}).encode() + b"\n")
                connection.makefile("rb").readline(65536)
        except (OSError, ValueError, KeyError):
            pass

    def revert_target(self, running):
        """The supervised broker_install that installed the running broker over another release and is not reverted
        yet, or None. A reinstall of the running release (its previous_release is that same release) is skipped: its
        snapshot holds the running release itself, so restoring it reverted nothing and the broker never asked again
        (12-21: the revert after 77077f27 landed on 595e2896 itself)."""
        records = [self.load(p.stem) for p in sorted((self.state / "requests").glob("*.json"))]
        return max((r for r in records if r["action"] == "broker_install" and r["state"] == "done" and not r.get("reverted_by")
                    and (r.get("result") or {}).get("installed_release") == running
                    and Path(str((r.get("result") or {}).get("previous_release") or "")).name != running),
                   key=lambda r: r.get("finished_at") or 0, default=None)

    def revert_mark(self):
        """Written before an automatic revert drains the broker, removed once it resumed: a leftover mark means the helper
        stopped in between, and resume_leftover_revert resumes that drain."""
        return self.state / "revert-drain.json"

    def resume_leftover_revert(self):
        """Resume a drain an automatic revert left behind (the helper stopped or the resume failed); retried every pass."""
        mark = self.revert_mark()
        if not mark.exists():
            return None
        self.resume_when_answering(REVERT_LABEL)
        mark.unlink(missing_ok=True)
        self.log({"event": "auto_rollback_resumed_leftover"})
        return True

    def auto_revert(self):
        """Carry out the broker's revert request (host.py _install_watch from lifecycle.rollback_due). Only the
        supervised broker_install that installed the running broker is reverted, and only when that is still so after
        the install lock is taken: drain (marked, so a stopped helper resumes it on start), wait for running release work
        (never kill it), restore that install's last-known-good release with its health test, resume, and note the
        tasks with the real outcome. The answer is kept in broker-rollback.done.json, readable by the broker, which
        never asks again for the same running release."""
        path = self.rollback_path()
        # The request sits in the broker account's folder (12-23): reach it without following a link and read only a
        # single regular file of the folder's owner, without blocking (a pipe there would hang this thread). Anything
        # else counts as no valid request and is answered and removed like one.
        try:
            folder, _ = open_folder(path.parent)
        except FileNotFoundError:
            return None
        try:
            try:
                fd = os.open(path.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=folder)
            except FileNotFoundError:
                os.close(folder)
                return None
            except OSError:
                fd = None
            raw = b""
            if fd is not None:
                with os.fdopen(fd, "rb") as stream:
                    info, owner = os.fstat(stream.fileno()), os.fstat(folder)
                    if stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == owner.st_uid:
                        raw = stream.read(65537)
            try:
                request = json.loads(raw) if raw and len(raw) <= 65536 else None
            except ValueError:
                request = None
            running = Path(self.build_config()["service_dir"]).name
        except BaseException:
            os.close(folder)
            raise
        outcome, notify = {"reverted": False, "release": running}, False
        try:
            if not isinstance(request, dict) or request.get("release") != running:
                outcome["why"] = "the request does not name the running broker"
                return outcome
            notify = True
            target = self.revert_target(running)
            if target is None:
                outcome["why"] = "no supervised broker_install installed the running broker"
                return outcome
            # 12-23, Night S: never back below the staged install. A broker-rollback.json the broker account writes could
            # otherwise step back one install every 30 s until installs refuse; a manual host_revert still can.
            below = str((target.get("result") or {}).get("previous_release") or "")
            if not self.release_marked(below):
                outcome["why"] = ("the release before it (" + Path(below).name[:8] + ") lacks the staged install, and an "
                                  "automatic revert never goes back below it")
                return outcome
            import fcntl
            # One install, helper update or revert at a time.
            with (self.state / "install.lock").open("a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                # An install may have finished while this waited for the lock: revert only what the request was about.
                now_running = Path(self.build_config()["service_dir"]).name
                again = self.revert_target(now_running)
                if now_running != running or again is None or again["id"] != target["id"]:
                    outcome["why"] = ("the running broker changed while this revert waited for the install lock (now "
                                      + now_running[:8] + "); nothing reverted")
                    return outcome
                now = self.clock()
                record = {"id": secrets.token_hex(16), "action": "host_revert", "args": {"request_id": target["id"]},
                          "preview": "Automatic broker revert: " + str(request.get("why"))[:500], "undo": "exact", "boot_disk": False,
                          "passphrase": False, "root": True, "requester": {"channel": "broker", "identity": "auto-rollback"},
                          "state": "running", "created_at": now, "decided_at": now, "decided_by": "auto-rollback"}
                self.save(record)
                self.revert_mark().write_text(json.dumps({"request": record["id"], "at": now}))
                self.maintenance("drain", REVERT_LABEL)
                try:
                    drain = self.wait_for_running_jobs(record["id"])
                    result = self.execute("host_revert", {"request_id": target["id"]}, record["id"])
                    health = result.get("health") or {}
                    record.update(state="done", result={**result, "drain": drain})
                    outcome.update(reverted=True, restored_release=result["restored_release"], request=record["id"],
                                   healthy=bool(health.get("healthy")), problem=health.get("problem"))
                except Exception as error:
                    record.update(state="failed", error=type(error).__name__ + ": " + str(error)[-1000:])
                    outcome["why"] = record["error"]
                finally:
                    record["finished_at"] = self.clock()
                    self.save(record)
                    try:
                        self.resume_when_answering(REVERT_LABEL)
                        self.revert_mark().unlink(missing_ok=True)
                    except Exception as error:
                        # The mark stays: watch_rollbacks resumes it on every pass and when the helper starts.
                        outcome["resume"] = "failed: " + str(error)[-200:]
            return outcome
        finally:
            # The broker reads the answer (it never asks twice for one running release). It is written through the
            # folder handle under a fresh name and renamed over the answer's name (12-23: it was written and chowned
            # through a path the broker account controls).
            try:
                owner = os.fstat(folder)
                write_in(folder, ROLLBACK_DONE, json.dumps({"request": request, "outcome": outcome, "at": self.clock()}).encode(),
                         0o644, owner.st_uid, owner.st_gid)
                try:
                    os.unlink(path.name, dir_fd=folder)
                except FileNotFoundError:
                    pass
            finally:
                os.close(folder)
            self.log({"event": "auto_rollback", **outcome})
            if notify:
                self.revert_notes(request, outcome)

    def revert_notes(self, request, outcome):
        """One note per task the request names, with what really happened."""
        running = outcome["release"]
        if outcome["reverted"]:
            done = ("was reverted to " + Path(outcome["restored_release"]).name[:8]
                    + ("; the health test passed" if outcome.get("healthy") else
                       ", but the health test failed (" + str(outcome.get("problem"))[:200] + ")"))
        else:
            done = ("could not be reverted (" + str(outcome.get("why"))[:300]
                    + "); the broker asks once per release, so an operator decides (host_revert on the Builds page)")
        if outcome.get("resume"):
            done += (". The broker is still drained (" + REVERT_LABEL + "): the helper retries the resume every "
                     + str(ROLLBACK_SECONDS) + " s, or run buildctl maintenance resume --task-id " + REVERT_LABEL)
        advice = request.get("advice") or {task: "" for task in [request.get("task"), *(request.get("tasks") or ())]}
        for task, text in advice.items():
            self.board_note(task, "Automatic: broker install " + running[:8] + " (task " + str(request.get("task")) + ") " + done
                            + ". Why: " + str(request.get("why"))[:400] + "." + (" " + text if outcome["reverted"] and text else ""))

    def helper_answers(self):
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.settimeout(5)
                probe.connect(self.profile["socket"])
                if not root_answers(probe):
                    return False
                probe.sendall(json.dumps({"op": "status", "id": "0" * 32}).encode() + b"\n")
                return probe.makefile("rb").readline().startswith(b"{")
        except OSError:
            return False

    def files_path(self):
        return Path(self.profile["helper_dir"]) / "host_files.py"

    def files_unit_path(self):
        return Path(self.profile["unit_dir"]) / self.profile["files_unit"]

    def update_files_service(self, folder):
        """Install or refresh host_files.py and its unit from the installed broker release; False if current."""
        new = read_regular(Path(self.build_config()["service_dir"]) / "host_files.py")
        if new is None:
            return False
        target, unit = self.files_path(), self.files_unit_path()
        unit_text = FILES_UNIT.format(path=target).encode()
        if target.exists() and target.read_bytes() == new and unit.exists() and unit.read_bytes() == unit_text:
            return False
        if target.exists():
            (folder / "host_files.py").write_bytes(target.read_bytes())
        self.write(target, new, 0o644)
        self.write(unit, unit_text, 0o644)
        self.runner(["systemctl", "daemon-reload"], timeout=60)
        self.runner(["systemctl", "enable", self.profile["files_unit"]], timeout=60)
        self.runner(["systemctl", "restart", self.profile["files_unit"]], timeout=60)
        return True

    def update_operator_command(self):
        """Install the root-owned `buildctl` wrapper for the SSH route; False if current."""
        target, text = Path(self.profile["operator_command"]), OPERATOR_COMMAND.format(path=self.helper_path()).encode()
        if target.exists() and target.read_bytes() == text:
            return False
        self.write(target, text, 0o755, 0, 0)
        return True

    def install_extras(self, request_id):
        """What a helper update installs beside the helper itself; True if the file service changed."""
        folder = self.state / "snapshots" / request_id
        folder.mkdir(parents=True, mode=0o700, exist_ok=True)
        # The file service ships beside the helper; a failed file service never blocks the helper update.
        files = self.update_files_service(folder)
        self.update_operator_command()
        return files

    def helper_release(self):
        """{file: sha256, None when absent} of host_helper.py and host_files.py in the running broker release: what a
        supervisor_update may install (read without following a link)."""
        folder = Path(self.build_config()["service_dir"])
        found = {}
        for name in ("host_helper.py", "host_files.py"):
            body = read_regular(folder / name)
            found[name] = hashlib.sha256(body).hexdigest() if body is not None else None
        return found

    def update_helper(self, request_id, expected=None):
        """Replace the helper with the running broker release's host_helper.py (the new file installs its extras), restart
        it and put the old one back if it does not answer. expected (the request's helper_files) refuses other bytes
        before anything changes (12-23, Night S: a broker install that lands after approval would otherwise put a helper
        nobody approved in place; host_files.py, which the new helper's install step copies from the same root-owned
        release folder, is checked here too)."""
        target = self.helper_path()
        new = read_present(Path(self.build_config()["service_dir"]) / "host_helper.py")
        if expected is not None:
            found = {**self.helper_release(), "host_helper.py": hashlib.sha256(new).hexdigest()}
            if found != expected:
                differ = sorted(n for n in set(found) | set(expected) if found.get(n) != expected.get(n))
                raise RuntimeError("the broker release's " + " and ".join(differ) + " differ from the approved bytes (release "
                                   + Path(self.build_config()["service_dir"]).name[:12] + "); nothing was changed, request "
                                   "the update again")
        old = target.read_bytes()
        if new == old:
            return {"changed": False, "files_service": self.install_extras(request_id)}
        folder = self.state / "snapshots" / request_id
        folder.mkdir(parents=True, mode=0o700, exist_ok=True)
        (folder / "host_helper.py").write_bytes(old)
        self.write(target, new, 0o644)
        # This update runs the old helper's code; the new file installs its own extras, so a
        # helper that adds install-time behaviour needs one supervisor_update, not two.
        result = self.runner(["/usr/bin/python3", "-I", str(target), "install", request_id],
                             capture_output=True, text=True, timeout=300)
        if result.returncode:
            self.write(target, old, 0o644)
            raise RuntimeError("the new helper's install step failed; previous copy restored: "
                               + (result.stderr or result.stdout)[-300:])
        files = result.stdout.strip() == "files_service changed"
        unit = self.profile["helper_unit"]
        self.runner(["systemctl", "restart", unit], timeout=60)
        deadline = self.clock() + 30
        while self.clock() < deadline:
            time.sleep(2)
            if self.helper_answers():
                return {"changed": True, "files_service": files, "sha256": hashlib.sha256(new).hexdigest(),
                        "previous": str(folder / "host_helper.py")}
        self.write(target, old, 0o644)
        self.runner(["systemctl", "restart", unit], timeout=60)
        raise RuntimeError("the new helper did not answer within 30 seconds; previous copy restored")

    def revert_helper(self, target, request_id):
        """host_revert of a supervisor_update, the direct undo of a helper update (12-23, Night S): put back the helper
        that update kept (and the host file service, when it replaced that too), restart them and wait 30 s for the
        restored helper to answer; if it does not, the newer copies go back and the revert fails. Runs in its own
        transient unit (supervised), since the helper restart would cut off a thread of the helper itself."""
        kept = self.state / "snapshots" / target["id"]
        old, old_files = read_regular(kept / "host_helper.py"), read_regular(kept / "host_files.py")
        if old is None:
            raise RuntimeError("request " + target["id"] + " kept no previous helper; nothing was changed")
        helper, files, unit = self.helper_path(), self.files_path(), self.profile["helper_unit"]
        newer, newer_files = read_regular(helper), read_regular(files) if old_files is not None else None
        def put(body, files_body):
            self.write(helper, body, 0o644)
            if files_body is not None:
                self.write(files, files_body, 0o644)
                self.runner(["systemctl", "restart", self.profile["files_unit"]], timeout=60)
            self.runner(["systemctl", "restart", unit], timeout=60)
        put(old, old_files)
        deadline = self.clock() + 30
        while self.clock() < deadline:
            time.sleep(2)
            if self.helper_answers():
                target["reverted_by"] = request_id
                self.save(target)
                return {"restored_from": target["id"], "sha256": hashlib.sha256(old).hexdigest(),
                        "files_service": old_files is not None}
        put(newer, newer_files)
        raise RuntimeError("the restored helper did not answer within 30 seconds; the newer helper was put back")

    def supervised(self, record):
        """Whether the request runs in its own transient unit under the install lock: an install, a helper update, or
        the revert of a helper update, which restarts the helper itself (12-23, Night S)."""
        if record["action"] in SUPERVISED:
            return True
        try:
            return record["action"] == "host_revert" and self.load(record["args"]["request_id"])["action"] == "supervisor_update"
        except (OSError, ValueError, KeyError, TypeError):
            return False

    def supervising(self, own=None):
        """The id of a broker_install or supervisor_update that is running now, other than own."""
        for path in sorted((self.state / "requests").glob("*.json")):
            other = self.load(path.stem)
            if other["id"] != own and other["state"] == "running" and self.supervised(other):
                return other["id"]
        return None

    def start_waiting(self):
        """Start the oldest approved install or helper update that waits, once none is running. An install the trial
        told to wait (retry_at) is tried again from its retry time on."""
        if self.supervising():
            return
        waiting = [r for r in (self.load(p.stem) for p in sorted((self.state / "requests").glob("*.json")))
                   if r["state"] == "approved" and self.supervised(r) and (r.get("retry_at") or 0) <= self.clock()]
        if waiting:
            self.run_approved(min(waiting, key=lambda r: r.get("decided_at") or 0))

    @contextlib.contextmanager
    def transition(self):
        """Held for the moment an approved request starts or ends unstarted. A file lock, because the supervisor of the
        previous install starts the next one from its own process: exactly one of a start and a cancellation wins."""
        import fcntl
        with (self.state / "transition.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            yield

    def withdraw(self, message):
        """End the operator's own approved broker install before it starts (#407), or a running one that has not begun to
        drain (#714): that one ends at its next look, within seconds while it waits for a gap, else after its trial. Every
        local session uses the one operator account, so task and session only prevent mistakes; they do not prove which
        session is calling."""
        if set(message) - {"op", "id", "task_id", "session"}:
            raise ValueError("withdraw takes id, task_id and session")
        task, session = message.get("task_id"), message.get("session")
        if not all(isinstance(v, str) and v for v in (task, session)):
            raise ValueError("withdraw needs the task and the session that asked for the install")
        with self.lock, self.transition():
            record = self.load(message.get("id"))
            if record["requester"].get("channel") != "ssh":
                raise PermissionError("not your request")
            if record["action"] != "broker_install":
                raise ValueError("only a broker install can be withdrawn; this request is " + record["action"])
            if record["args"].get("task_id") != task:
                raise PermissionError("this install belongs to another task")
            if record["requester"].get("session") != session:
                raise PermissionError("this install was asked for by another session, or by a version that recorded none")
            by = "requester: " + session
            if record["state"] != "cancelled" or record.get("cancelled_by") != by:  # a repeat gets the same answer
                if record["state"] == "running" and (record.get("install_wait") or {}).get("phase") != "draining":
                    record["withdrawn_by"] = by
                    self.save(record)
                    self.log({"event": "withdraw_requested", "id": record["id"], "by": by})
                elif record["state"] == "approved":
                    self.end_unstarted(record, by)
                else:
                    raise ValueError("an install can be withdrawn until it stops other work; this request is "
                                     + ("already past that point" if record["state"] == "running" else record["state"]))
            # Another install of the task may hold the same tree's place in the install queue: then it must stay.
            others = [self.load(p.stem) for p in (self.state / "requests").glob("*.json") if p.stem != record["id"]]
            return {**record, "other_install": any(o["action"] == "broker_install" and o["args"].get("task_id") == task
                                                   and o["state"] in ("approved", "running") for o in others)}

    def end_unstarted(self, record, by):
        record.update(state="cancelled", finished_at=self.clock(), cancelled_by=by)
        self.save(record)
        self.log({"event": "cancelled", "id": record["id"], "by": by})
        return record

    def cancel(self, message):
        """Cancel an approved install or helper update that waits and has not started."""
        with self.lock, self.transition():
            record = self.load(message.get("id"))
            if not self.supervised(record) or record["state"] != "approved":
                raise ValueError("only an approved install that has not started can be cancelled; this request is "
                                 + record["state"])
            return self.end_unstarted(record, message.get("by") or "host")

    def run_approved(self, record):
        """Run in the background; status reads show running until it settles. One install or helper
        update runs at a time: another approved one waits (state approved, waiting_for) until it ends."""
        with self.transition():
            # A supervised request ended, or already started by the other process, since the caller read it. (A request
            # approved as it is filed is still "pending" in its file.)
            current = self.load(record["id"])
            if self.supervised(record) and current["state"] not in ("approved", "pending"):
                record.update(current)
                self.log({"event": "start_skipped", "id": record["id"], "state": current["state"]})
                return
            if self.supervised(record) and (running := self.supervising(record["id"])):
                record.update(state="approved", waiting_for=running)
                self.save(record)
                self.log({"event": "waiting", "id": record["id"], "waiting_for": running})
                return
            record["state"] = "running"
            self.save(record)
        if self.supervised(record):
            # Its own transient unit, so a broker or helper restart cannot cut it off.
            self.runner(["systemd-run", "--unit", "webagent-supervisor-" + record["id"][:12], "--collect",
                         "/usr/bin/python3", "-I", str(Path(__file__).resolve()), "supervise", record["id"]],
                        check=True, capture_output=True, timeout=30)
            return
        thread = threading.Thread(target=self.settle, args=(record,), daemon=True)
        thread.start()
        if record["action"] in ("noop", "host_status", *GRANTS):
            thread.join()
            record.update(self.load(record["id"]))

    def settle(self, record):
        try:
            record.update(state="done", result=self.execute(record["action"], record["args"], record["id"]))
        except InstallWaiting as error:
            # Nothing drained or changed: keep the request approved and try again (watch_rollbacks -> retry_waiting).
            first = not record.get("waiting_since")
            record.update(state="approved", waiting_for=str(error)[:1000], retry_at=self.clock() + ROLLBACK_SECONDS)
            record.setdefault("waiting_since", self.clock())
            # Withdrawn during the trial: this process's copy of the record does not know it, so read it again (#714).
            with self.lock, self.transition():
                by = self.load(record["id"]).get("withdrawn_by")
                if by:
                    self.end_unstarted(record, by)
                else:
                    self.save(record)
            if by:
                return
            self.log({"event": "waiting", "id": record["id"], "waiting_for": record["waiting_for"][:300]})
            if first:
                self.board_note(record["args"].get("task_id"), "Automatic: your broker install waits, nothing drained or changed: "
                                + record["waiting_for"][:700] + ". It starts by itself; request " + record["id"][:12]
                                + " shows it (buildctl host wait), and buildctl host withdraw drops it when the request recorded your session.", passive=True)
            return
        except InstallWithdrawn as error:  # nothing drained or changed
            record.update(state="cancelled", cancelled_by=str(error))
        except Exception as error:  # the log keeps the failure; the caller reads it through status
            # The actionable part (file names, remedy) is printed last, so keep the tail.
            text = str(error)
            record.update(state="failed", error=type(error).__name__ + ": " + (text if len(text) <= 4000 else "…" + text[-4000:]))
        record["finished_at"] = self.clock()
        # A withdrawal reads and saves the record under this lock: without it, it could put "running" back over the end.
        # Not self.lock: a caller that waits for this thread may hold it.
        with self.transition():
            self.save(record)
        self.log({"event": record["state"], "id": record["id"], "action": record["action"]})

    def supervise(self, request_id):
        """Settle one install or helper update while holding the exclusive install lock, so two never run
        at once even when both were started; afterwards start the oldest one that waits."""
        import fcntl
        with (self.state / "install.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            record = self.load(request_id)
            if record["state"] == "running":
                self.settle(record)
        # The install ended: its staged copy goes, unless another install took the lock meanwhile (12-23, Night S).
        self.clean_staged()
        self.start_waiting()

    # Operations ------------------------------------------------------------------------
    def handle(self, uid, message):
        op = message.get("op")
        app = uid == self.app_uid
        root = uid == 0
        operator = uid == self.operator_uid or root
        if op == "request" and (app or operator):
            return self.request(message, "app" if app else "ssh")
        if op == "status" and (app or operator):
            record = self.load(message.get("id"))
            if not app and not root and record["requester"]["channel"] != "ssh":
                raise PermissionError("not your request")
            return record
        if op == "list" and (app or root):
            with self.lock:
                records = [self.load(p.stem) for p in sorted((self.state / "requests").glob("*.json"))]
            pending = [r for r in records if r["state"] == "pending"]
            recent = sorted((r for r in records if r["state"] != "pending"), key=lambda r: -r.get("decided_at", 0))[:50]
            return {"pending": pending, "recent": recent, "windows": self.windows(), "window_starts": self.window_starts(),
                    "window_openers": self.profile["window_openers"], "approvers": self.profile["approvers"],
                    "file_grants": self.grants("files_grant"), "terminal_grants": self.grants("terminal_grant"),
                    "file_log": self.file_log(50), "boot": self.boot_recovery()}
        # Root is the host operator over SSH (sudo): its decisions and windows never pass through the app.
        if op == "decide" and (app or root):
            return self.decide(message, "app" if app else "host")
        if op == "allow" and (app or root):
            return self.allow(message, "app" if app else "host")
        if op == "cancel" and (app or root):
            return self.cancel(message)
        if op == "withdraw" and uid == self.operator_uid:
            return self.withdraw(message)
        if op == "files_revoke" and app:
            return self.files_revoke(message)
        raise PermissionError("operation not allowed for this caller")

    def request(self, message, channel):
        action, args = message.get("action"), message.get("args") or {}
        if action not in ACTIONS or not isinstance(args, dict):
            raise ValueError("unknown host action")
        requester = message.get("requester") or {}
        if not isinstance(requester, dict) or set(requester) - {"identity", "session", "user"}:
            raise ValueError("requester takes identity, session and user")
        spec = ACTIONS[action]
        boot_disk = spec["boot_disk"] or self.check(action, args)
        now = self.clock()
        if action in GRANTS:
            # Only the File Manager files these (app channel, no chat session): an agent's
            # host_admin call never asks for root-equivalent file access (FILES-2).
            if channel != "app" or requester.get("session") or requester.get("user") != args.get("admin"):
                raise PermissionError(action + " is requested only by the File Manager for its own administrator")
            # One waiting grant per administrator: each further click finds the same request.
            with self.lock:
                for path in sorted((self.state / "requests").glob("*.json")):
                    waiting = self.load(path.stem)
                    if waiting["state"] == "pending" and waiting["action"] == action and waiting["args"] == args:
                        return waiting
        if action == "broker_install":
            # One request per task and tree: a repeat (a rerun after the caller was stopped) gets the request already
            # waiting, running, or done and still the running broker, so it reports where that one stands.
            # The tree hash names the task's tree folder, not its bytes, so the broker files' content decides alone:
            # a correction in the same folder is a new request (12-22), and the same bytes from a new folder (a reopen
            # or rebase) are the same request.
            running = Path(self.build_config()["service_dir"]).name
            # One read of the folder: the digests a new or moved request keeps (12-23, Night S).
            content, files = self.tree_content(args["tree_hash"], with_files=True)
            base_files = self.baseline_files(args["tree_hash"])
            with self.lock:
                for path in sorted((self.state / "requests").glob("*.json"), reverse=True):
                    earlier = self.load(path.stem)
                    if earlier["action"] != "broker_install" or earlier["args"].get("task_id") != args.get("task_id") \
                            or earlier.get("content") != content \
                            or bool(earlier["args"].get("allow_stale_tree")) != bool(args.get("allow_stale_tree")):
                        continue
                    if earlier["state"] in ("pending", "approved", "running") or (
                            earlier["state"] == "done" and not earlier.get("reverted_by")
                            and (earlier.get("result") or {}).get("installed_release") == running):
                        if earlier["state"] == "pending" and earlier["args"]["tree_hash"] != args["tree_hash"]:
                            # Still waiting for approval: install from the task's current folder, since a reopen or
                            # rebase may prune the old one. Only pending moves (decide() reads it under this lock), and it
                            # takes that folder's digests from the read above: the same broker files, but its own merge
                            # base. An approved request keeps the folder and the digests the approver saw; the install
                            # copies that folder and checks the copy against them (stage), so it never moves.
                            earlier["args"] = {**earlier["args"], "tree_hash": args["tree_hash"]}
                            earlier.update(content=content, files=files, base_files=base_files)
                            earlier["preview"] = self.preview(action, earlier["args"], content)
                            self.save(earlier)
                        return {**earlier, "repeat": True}
        if action != "broker_install":
            # supervisor_update: the digests of the helper files it may install (12-23, Night S); the card shows them.
            content = self.helper_release() if action == "supervisor_update" else None
        record = {"id": secrets.token_hex(16), "action": action, "args": args, "preview": self.preview(action, args, content),
                  # What the approver saw; boot_launcher_update refuses to install anything else.
                  **({"expected": {k: v for k, v in self.boot_source().items() if k in ("release_id", "sha256")}}
                     if action == "boot_launcher_update" else {}),
                  **({"helper_files": content} if action == "supervisor_update" else {}),
                  "undo": spec["undo"], "boot_disk": boot_disk, "passphrase": bool(spec.get("passphrase")),
                  "root": bool(spec.get("root")),
                  "requester": {"channel": channel, **requester},
                  "state": "pending", "created_at": now, "expires_at": now + ttl if (ttl := self.profile["request_ttl_seconds"]) else None,
                  **({"content": content, "files": files, "base_files": base_files}
                     if action == "broker_install" else {})}
        with self.lock:
            self.save(record)
            self.log({"event": "requested", "id": record["id"], "action": action, "requester": record["requester"]})
            # An app request is covered by its chat session's window, an SSH request by "ssh:<identity>".
            key = requester.get("session") if channel == "app" else "ssh:" + str(requester.get("identity", ""))
            record["allow_key"] = key
            covered = spec["undo"] != "none" and not boot_disk and not spec.get("passphrase") and self.allow_window(key)
            self.save(record)
            if spec["read"] or covered:
                record.update(state="approved", decided_at=now, decided_by="read-only" if spec["read"] else "allow-all")
                self.log({"event": "approved", "id": record["id"], "by": record["decided_by"]})
                self.run_approved(record)
        return record

    def decide(self, message, caller="app"):
        decision, admin = message.get("decision"), message.get("admin")
        if decision not in ("approve", "deny") or not isinstance(admin, str) or not admin:
            raise ValueError("decision approve or deny and the deciding admin required")
        with self.lock:
            record = self.load(message.get("id"))
            if record["state"] != "pending":
                raise ValueError("request is " + record["state"])
            # Boot and disk approvals need the host approval passphrase, checked here, never by the app.
            # So do File Manager grants (files and terminals outside the checkout) and every
            # root-equivalent action. Root over SSH already holds root and needs no passphrase.
            needs = record["boot_disk"] or record.get("passphrase") or ACTIONS[record["action"]].get("root")
            if decision == "approve" and needs:
                if caller not in self.profile["approvers"]:
                    raise PermissionError("on this host this request is approved only "
                                          + ("over SSH: sudo buildctl host approve " + record["id"] if caller == "app" else "in the app"))
                if caller == "app":
                    self.check_passphrase(message.get("passphrase"))
            if decision == "approve" and record["action"] in GRANTS:
                # The approver sets how long the grant lasts: default 1 h, never above the maximum.
                seconds = message.get("seconds", self.profile["grant_default_seconds"])
                if type(seconds) is not int or not 60 <= seconds <= self.profile["grant_max_seconds"]:
                    raise ValueError("grant time must be between 1 minute and " + str(self.profile["grant_max_seconds"] // 3600) + " h")
                record["args"] = {**record["args"], "seconds": seconds}
            record.update(state="approved" if decision == "approve" else "denied", decided_at=self.clock(), decided_by=admin)
            self.save(record)
            self.log({"event": record["state"], "id": record["id"], "by": admin})
            if decision == "approve":
                self.run_approved(record)
        return record

    # Host approval passphrase -----------------------------------------------------------
    def passphrase_path(self):
        return self.state / "passphrase.json"

    def check_passphrase(self, given):
        """Verify against the salted scrypt hash; 5 wrong tries lock it for 15 minutes. A missing
        or empty passphrase is refused without counting as a try."""
        path = self.passphrase_path()
        if not path.exists():
            raise PermissionError("no host approval passphrase is set; set it at the server console first")
        stored = json.loads(path.read_text())
        now = self.clock()
        failures = [t for t in stored.get("failures", []) if t > now - 900]
        if len(failures) >= 5:
            raise PermissionError("too many wrong passphrases; try again in 15 minutes")
        if not isinstance(given, str) or not given:
            raise PermissionError("type the host approval passphrase")
        digest = hashlib.scrypt(given.encode(), salt=bytes.fromhex(stored["salt"]), n=2 ** 14, r=8, p=1).hex()
        if not hmac.compare_digest(digest, stored["hash"]):
            stored["failures"] = failures + [now]
            path.write_text(json.dumps(stored))
            self.log({"event": "passphrase_failed"})
            raise PermissionError("wrong host approval passphrase")
        if stored.get("failures"):
            stored["failures"] = []
            path.write_text(json.dumps(stored))

    def set_passphrase(self, value):
        if len(value) < 12:
            raise ValueError("use at least 12 characters")
        salt = secrets.token_bytes(16)
        digest = hashlib.scrypt(value.encode(), salt=salt, n=2 ** 14, r=8, p=1).hex()
        path = self.passphrase_path()
        temporary = path.with_suffix(".tmp")
        temporary.write_text(json.dumps({"salt": salt.hex(), "hash": digest, "set_at": self.clock()}))
        os.chmod(temporary, 0o600)
        os.replace(temporary, path)
        self.log({"event": "passphrase_set"})

    # File Manager outside the checkout ----------------------------------------------------
    def grants(self, action):
        """Live grants for one grant action: administrator -> expiry time. host_files.py reads the same file."""
        path = self.state / GRANTS[action]
        grants = json.loads(path.read_text()) if path.exists() else {}
        return {admin: until for admin, until in grants.items() if until > self.clock()}

    def save_grants(self, action, grants):
        path = self.state / GRANTS[action]
        temporary = path.with_suffix(".tmp")
        temporary.write_text(json.dumps(grants, sort_keys=True))
        os.chmod(temporary, 0o600)
        os.replace(temporary, path)

    def file_log(self, limit):
        """The newest changes the host file service made, newest first."""
        path = self.state / "files-log.jsonl"
        if not path.exists():
            return []
        with path.open("rb") as stream:
            stream.seek(max(0, path.stat().st_size - 256 * 1024))
            lines = stream.read().decode(errors="replace").splitlines()
        entries = []
        for line in reversed(lines):
            try:
                entries.append(json.loads(line))
            except ValueError:
                continue
            if len(entries) >= limit:
                break
        return entries

    def files_revoke(self, message):
        """Narrowing needs no passphrase: any administrator may end a grant at once."""
        admin, by = message.get("admin"), message.get("by")
        action = {"files": "files_grant", "terminal": "terminal_grant"}.get(message.get("kind", "files"))
        if not isinstance(admin, str) or not admin or not isinstance(by, str) or not by or not action:
            raise ValueError("files_revoke takes the granted admin, the revoking admin and kind files or terminal")
        with self.grants_lock:
            grants = self.grants(action)
            existed = grants.pop(admin, None) is not None
            self.save_grants(action, grants)
        self.log({"event": "files_revoke", "kind": message.get("kind", "files"), "admin": admin, "by": by})
        return {"admin": admin, "kind": message.get("kind", "files"), "revoked": existed}

    def allow(self, message, caller="app"):
        session, seconds, admin = message.get("session"), message.get("seconds", self.profile["allow_default_seconds"]), message.get("admin")
        if not isinstance(session, str) or not session or not isinstance(admin, str) or type(seconds) is not int \
                or not 0 <= seconds <= self.profile["allow_max_seconds"]:
            raise ValueError("allow takes a session, an admin and seconds up to the configured maximum")
        # Opening or extending a window is root-equivalent; ending one (0 seconds) is free, like files_revoke.
        if seconds:
            if caller not in self.profile["window_openers"]:
                raise PermissionError("on this host windows are opened only "
                                      + ("over SSH: sudo buildctl host allow <hours>" if caller == "app" else "in the app"))
            if caller == "app":
                self.check_passphrase(message.get("passphrase"))
        with self.lock:
            path = self.state / "allow.json"
            windows = json.loads(path.read_text()) if path.exists() else {}
            windows = {k: v for k, v in windows.items() if v > self.clock()}
            if seconds:
                windows[session] = self.clock() + seconds
            else:
                windows.pop(session, None)
            path.write_text(json.dumps(windows))
            starts = {**self.window_starts(), session: self.clock()}
            (self.state / "allow-starts.json").write_text(json.dumps({k: v for k, v in starts.items() if k in windows}))
            self.log({"event": "allow", "session": session, "seconds": seconds, "by": admin, "caller": caller})
        return {"session": session, "until": windows.get(session)}


def watch_rollbacks(helper):
    """Every ROLLBACK_SECONDS: act on the broker's automatic revert request (Helper.auto_revert), then try again an
    install the trial told to wait (Helper.start_waiting honours its retry time)."""
    while True:
        # The first pass runs at once: a drain an automatic revert left behind (helper stopped) is resumed on start.
        for step, name in ((helper.resume_leftover_revert, "auto_rollback_resume_failed"), (helper.auto_revert, "auto_rollback_failed"),
                           (helper.start_waiting, "retry_failed")):
            try:
                step()
            except Exception as error:  # the next pass tries again; the log keeps why
                helper.log({"event": name, "error": type(error).__name__ + ": " + str(error)[-300:]})
        time.sleep(ROLLBACK_SECONDS)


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


def serve(helper, path):
    listener = listen_at(path)
    while True:
        connection, _ = listener.accept()
        threading.Thread(target=client, args=(helper, connection), daemon=True).start()


def client(helper, connection):
    with connection:
        try:
            connection.settimeout(30)
            _, uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            raw = connection.makefile("rb").readline(MAX_REQUEST + 1)
            if len(raw) > MAX_REQUEST or not raw.endswith(b"\n"):
                raise ValueError("bounded request required")
            reply = {"status": "success", "output": helper.handle(uid, json.loads(raw))}
        except Exception as error:
            reply = {"status": "failed", "output": type(error).__name__ + ": " + str(error)[:300]}
        connection.sendall(json.dumps(reply, sort_keys=True).encode() + b"\n")


def root_answers(connection):
    """Whether root serves the other end: the socket's path alone proves nothing, since another account can swap the
    folder it lies in (#438). Asked before anything is sent."""
    _, uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    return uid == 0


def call(path, message):
    """One request to the running helper; as root it is the host operator (uid 0)."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(60)
        connection.connect(path)
        if not root_answers(connection):
            sys.exit(f"{path} is not served by root, so it is not the host helper. Nothing was sent; "
                     "see who owns its folder, then restart webagent-host-helper.service")
        connection.sendall(json.dumps(message).encode() + b"\n")
        reply = json.loads(connection.makefile("rb").readline(2 * 1024 * 1024))
    if reply.get("status") != "success":
        sys.exit(str(reply.get("output")))
    return reply["output"]


def operator(argv, profile):
    """`sudo buildctl host ...`: read, decide and open windows as root, never through the app.
    Root needs no passphrase; the decisions are logged as host:<sudo user>."""
    import argparse
    parser = argparse.ArgumentParser(prog="sudo buildctl host")
    commands = parser.add_subparsers(dest="op", required=True)
    commands.add_parser("pending", help="waiting requests and live windows")
    for name in ("approve", "deny"):
        decide = commands.add_parser(name, help=name + " one waiting request")
        decide.add_argument("id")
        if name == "approve":
            decide.add_argument("--hours", type=float, help="File Manager grants: how long (default 1)")
    allow = commands.add_parser("allow", help="open an allow-all window for HOURS (0 ends it)")
    allow.add_argument("hours", type=float)
    allow.add_argument("--session", default="*", help='requester key; "*" (default) covers every requester')
    args = parser.parse_args(argv)
    admin, path = "host:" + os.environ.get("SUDO_USER", "root"), profile["socket"]
    left = lambda until: f"until {time.strftime('%m-%d %H:%M', time.localtime(until))} ({int(until - time.time()) // 60} min left)"
    if args.op == "pending":
        page = call(path, {"op": "list"})
        for record in page["pending"]:
            flags = [f for f in ("root", "boot_disk", "passphrase") if record.get(f)]
            print(record["id"], record["action"], json.dumps(record["requester"], sort_keys=True), " ".join(flags))
            print("    " + "\n    ".join(record["preview"].splitlines()[:6]))
        print(f"{len(page['pending'])} waiting. Windows: "
              + (", ".join(f"{key} {left(until)}" for key, until in page["windows"].items()) or "none")
              + ". Openers on this host: " + ", ".join(page.get("window_openers", [])))
    elif args.op in ("approve", "deny"):
        message = {"op": "decide", "id": args.id, "decision": args.op, "admin": admin}
        if getattr(args, "hours", None) is not None:
            message["seconds"] = round(args.hours * 3600)
        record = call(path, message)
        print(record["id"], record["action"], record["state"])
    else:
        result = call(path, {"op": "allow", "session": args.session, "seconds": round(args.hours * 3600), "admin": admin})
        print(f"window {result['session']} " + (left(result["until"]) if result.get("until") else "ended"))


def main():
    if os.geteuid() != 0:
        sys.exit("host helper must run as root")
    os.umask(0o077)
    profile = load_profile()
    if sys.argv[1:2] == ["supervise"] and len(sys.argv) == 3:
        # Started by run_approved through systemd-run: settle one approved supervised request.
        helper = Helper(profile)
        record = helper.load(sys.argv[2])
        if record["state"] != "running" or not helper.supervised(record):
            sys.exit("request is not a running supervised action")
        helper.supervise(record["id"])
        return
    if sys.argv[1:2] == ["install"] and len(sys.argv) == 3:
        # Run by update_helper from the newly written helper file: install what ships beside it.
        print("files_service changed" if Helper(profile).install_extras(sys.argv[2]) else "files_service current")
        return
    if sys.argv[1:2] == ["operator"]:
        operator(sys.argv[2:], profile)
        return
    if sys.argv[1:] == ["passphrase"]:
        # Console only: set or change the host approval passphrase (never over the app).
        first = getpass.getpass("New host approval passphrase: ")
        if first != getpass.getpass("Repeat it: "):
            sys.exit("the two entries differ; nothing changed")
        Helper(profile).set_passphrase(first)
        print("Host approval passphrase saved.")
        return
    helper = Helper(profile)
    try:
        helper.resume_boot_swap()
    except Exception as error:  # the next start tries again; the log keeps why
        helper.log({"event": "boot_swap_resume_failed", "error": type(error).__name__ + ": " + str(error)[-300:]})
    # Staged copies a stopped install left behind (12-23, Night S); skipped while an install holds install.lock.
    helper.clean_staged()
    threading.Thread(target=watch_rollbacks, args=(helper,), daemon=True).start()
    serve(helper, profile["socket"])


if __name__ == "__main__":
    main()
