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
import difflib
import getpass
import grp
import hashlib
import hmac
import fnmatch
import json
import os
import pwd
import secrets
import shutil
import socket
import stat
import struct
import subprocess
import sys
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


class InstallWaiting(RuntimeError):
    """The install trial says this install must wait (install queue, or an open holder changing the same lines)."""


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
            if target["action"] not in ("file_write", "broker_install", "boot_launcher_update") or target["state"] != "done" \
                    or target.get("reverted_by") or not target.get("result", {}).get("changed", True):
                raise ValueError("only a completed, not yet reverted file_write, broker_install or boot_launcher_update can be reverted")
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
                return ("Restore the broker release saved before request " + target["id"] + " ("
                        + Path(target["result"]["previous_release"]).name[:12] + ") and restart the broker. The broker must be idle.")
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
                    + (" Broker files sha256 " + content[:16] + ": compared with the approved files before the trial, before the install and "
                       "after it; between those moments the server user could still change the task folder. Root also loads the folder's "
                       "config.py and restarts the board and boot hosts on the new files before the last comparison, which cannot undo those."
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
            return ("Replace the host helper (and the host file service) with the installed broker release's copies and "
                    "restart them; the previous helper is restored if it does not answer.\n\n"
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
            return self.update_helper(request_id)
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
        return json.loads(Path(self.profile["build_config"]).read_text())

    def tree_root(self, tree):
        return Path(self.build_config()["state_root"]) / "coordination/trees" / tree

    def tree_content(self, tree, with_files=False):
        """SHA-256 over the tree's broker files (relative path and bytes, in order): what the approver approves, what
        a repeat matches, and what an approved install checks again before it trials and installs (12-23). A missing
        folder or a symbolic link anywhere in it is refused, so nothing outside the folder is digested or installed."""
        root = self.tree_root(tree) / "v3/build-service"
        if root.is_symlink() or not root.is_dir():
            raise RuntimeError("the task tree folder " + str(root) + " is missing; nothing was installed, request the install again")
        found = list(root.rglob("*"))
        if links := [str(p.relative_to(root)) for p in found if p.is_symlink()]:
            raise RuntimeError("the task tree has symbolic links (" + ", ".join(links[:3]) + "); nothing was installed")
        digest, files = hashlib.sha256(), {}
        # Every file counts, __pycache__ too: Python loads a matching .pyc even under -B (review 12-23), so bytecode
        # planted after approval must change the digest.
        for path in sorted(p for p in found if p.is_file()):
            body = path.read_bytes()
            digest.update(str(path.relative_to(root)).encode() + b"\0" + body + b"\0")
            files[str(path.relative_to(root))] = hashlib.sha256(body).hexdigest()
        return (digest.hexdigest(), files) if with_files else digest.hexdigest()

    def unchecked_install(self, tree):
        """Warning only (12-23, step 2 of the install gate): why this install has no passed check on exactly its bytes, else
        None. Reads the receipt lifecycle.front_check keeps (install_root/front-checks/<tree>.json: "passed", and
        "code_sha256" = code_digest + ":" + tests digest) and compares its code part, as lifecycle.front_checked does, with
        lifecycle.code_digest of the bytes the install copies: install_root/merged/<tree> when the receipt names merged
        holders (a stacked install), else the tree's build-service folder. Called after the trial, which writes both.
        Never raises, never refuses."""
        try:
            install_root = Path(self.build_config()["install_root"])
            path = install_root / "front-checks" / (tree + ".json")
            if path.is_symlink() or not path.is_file():
                return ("no front-check result for tree " + tree[:12] + " (install-front-check not installed yet or the "
                        "check did not run): these bytes have no passed check")
            front = json.loads(path.read_text())
            if not front.get("passed"):
                return "the front check of tree " + tree[:12] + " did not pass"
            code = install_root / "merged" / tree if front.get("merged") else self.tree_root(tree) / "v3/build-service"
            if front.get("merged") and not code.is_dir():
                return "the front check of tree " + tree[:12] + " was stacked but there is no merged copy to compare"
            digest = hashlib.sha256()  # as lifecycle.code_digest: top-level files, name and bytes
            for item in sorted(code.iterdir()):
                if item.is_file() and not item.is_symlink():
                    digest.update(item.name.encode() + b"\0" + item.read_bytes() + b"\0")
            if str(front.get("code_sha256", "")).split(":")[0] != digest.hexdigest():
                return ("the front check of tree " + tree[:12] + " ran on other bytes than the "
                        + ("stacked " if front.get("merged") else "") + "ones being installed")
            return None
        except Exception as error:  # noqa: BLE001 - a warning must never stop an install
            return "the front check of tree " + tree[:12] + " could not be read (" + type(error).__name__ + ")"

    def approved_content(self, args, request_id):
        """Refuse an approved broker_install whose task folder no longer holds the bytes the approver saw (12-23:
        the folder stays writable by the broker's owner after approval). The files are compared with the approved ones
        before the trial, before the install and after it (check_installed); between those moments the server user could
        still change the task folder. Root also loads the folder's config.py and restarts the board and boot hosts on the
        new files before the last comparison, which cannot undo those. A request without per-file and merge-base digests is refused here, before anything
        is drained or stopped."""
        record = self.load(request_id)
        approved = record.get("content")
        if not isinstance(record.get("files"), dict) or not isinstance(record.get("base_files"), dict):
            raise RuntimeError("this install request has no approved per-file or merge-base digests (made before 12-23); nothing was "
                               "installed, request the install again")
        if not approved:
            raise RuntimeError("this install request has no approved content digest (made before 12-23); nothing was "
                               "installed, request the install again")
        if self.tree_content(args["tree_hash"]) != approved:
            raise RuntimeError("the task's broker files changed after approval (tree " + args["tree_hash"][:12]
                               + "); nothing was installed, request the install again")

    def release_dir(self, service_dir):
        return Path(service_dir)

    def installed_manifest(self, folder):
        """installed.json of a release folder: the names (and sha256) of the files install.py published there."""
        return json.loads((Path(folder) / "installed.json").read_text())

    def check_installed(self, record, previous):
        """After lifecycle.py install, before the new broker starts: the new release folder may hold only the files
        install.py's manifest names (plus installed.json), and each, hashed here from disk, must be the approved bytes or
        the running release's own (stacking merges the running holder's files in). __pycache__ is removed first (the
        broker writes it again; a planted .pyc would run even under -B). This closes the seconds between
        approved_content and install.py's copy (12-23)."""
        approved = record.get("files")
        if not isinstance(approved, dict) or not isinstance(record.get("base_files"), dict):
            raise RuntimeError("this install request has no approved per-file or merge-base digests (made before 12-23); nothing was "
                               "kept, request the install again")
        def published(folder):
            """{tree file name: sha256 of the installed file on disk} for every file the folder's manifest names."""
            folder = self.release_dir(folder)
            manifest = self.installed_manifest(folder)
            names = {installed: source for installed, (key, source) in INSTALLED_FILES.items() if key in manifest}
            names.update({name: name for name in manifest.get("modules") or {}})
            found = {}
            for installed, source in names.items():
                path = folder / installed
                if path.is_symlink() or not path.is_file():
                    raise RuntimeError("the installed release lacks " + installed)
                found[source] = hashlib.sha256(path.read_bytes()).hexdigest()
            return found, set(names)
        try:
            running, _ = published(previous)
        except (OSError, ValueError, AttributeError, RuntimeError):
            running = {}
        folder = self.release_dir(self.build_config()["service_dir"])
        cache = folder / "__pycache__"
        if cache.is_symlink():
            cache.unlink()
        elif cache.is_dir():
            shutil.rmtree(cache)
        new, listed = published(self.build_config()["service_dir"])
        extra = sorted(p.name for p in folder.iterdir() if p.name not in listed | {"installed.json"})
        bad = extra + sorted(name for name, sha in new.items() if sha not in (approved.get(name), running.get(name))
                             and sha != self.stacked_merge(record, name, previous))
        if bad:
            raise RuntimeError("the installed files differ from the approved bytes (" + ", ".join(bad[:5])
                               + "); restored release " + Path(previous).name[:12] + ", request the install again")

    def baseline_files(self, tree):
        """sha256 of each top-level build-service file in the task's baseline.tar: the merge base stacking uses."""
        import tarfile
        found = {}
        if not (self.tree_root(tree) / "baseline.tar").is_file():
            return found  # no merge base: a stacked file then has to match base b"" (as merge_holders reads it)
        with tarfile.open(self.tree_root(tree) / "baseline.tar") as archive:
            for member in archive.getmembers():
                name = member.name[len("v3/build-service/"):]
                if member.isfile() and member.name.startswith("v3/build-service/") and name and "/" not in name:
                    found[name] = hashlib.sha256(archive.extractfile(member).read()).hexdigest()
        return found

    def stacked_merge(self, record, name, previous):
        """The sha256 lifecycle.merge_holders produces for a file both this tree and the running holder changed:
        `git merge-file` of ours (the tree file, only while it still has the approved bytes), base (the baseline's file,
        only while it has the bytes recorded at request time) and theirs (the running release's root-owned file).
        None when any side is not what was approved or the merge does not apply cleanly (12-23)."""
        import tarfile, tempfile
        approved, bases = record.get("files") or {}, record.get("base_files")
        if name not in approved or not isinstance(bases, dict):
            return None
        root = self.tree_root(record["args"]["tree_hash"])
        try:
            ours = (root / "v3/build-service" / name).read_bytes()
            with tarfile.open(root / "baseline.tar") as archive:
                try:
                    base = archive.extractfile("v3/build-service/" + name).read()
                except KeyError:
                    base = b""
            theirs = (self.release_dir(previous) / ("bootstrap.py" if name == "install.py" else name)).read_bytes()
        except (OSError, tarfile.TarError, AttributeError):
            return None
        if hashlib.sha256(ours).hexdigest() != approved[name] or hashlib.sha256(base).hexdigest() != bases.get(name, hashlib.sha256(b"").hexdigest()):
            return None
        with tempfile.TemporaryDirectory() as scratch:
            paths = [Path(scratch, n) for n in ("ours", "base", "theirs")]
            for path, body in zip(paths, (ours, base, theirs)):
                path.write_bytes(body)
            # Root runs git: absolute path, no inherited PATH or git config (merge drivers, attributes).
            out = subprocess.run(["/usr/bin/git", "merge-file", "-p", *map(str, paths)], capture_output=True, timeout=60,
                                 cwd=scratch, env={"PATH": "/usr/bin:/bin", "HOME": scratch, "GIT_CONFIG_NOSYSTEM": "1",
                                                   "GIT_CONFIG_GLOBAL": "/dev/null"})
        return hashlib.sha256(out.stdout).hexdigest() if out.returncode == 0 else None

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
        self.write(Path(meta["config"]), (folder / "build-service.json").read_bytes(), 0o644)
        self.write(Path(meta["unit"]), (folder / "unit").read_bytes(), 0o644)
        pin = folder / "boot-pin.conf"
        repinned = meta.get("boot_pin") and pin.is_file() and Path(meta["boot_pin"]).read_bytes() != pin.read_bytes()
        if repinned:
            self.write(Path(meta["boot_pin"]), pin.read_bytes(), 0o644)
        self.runner(["systemctl", "daemon-reload"], check=True, timeout=60)
        self.runner(["systemctl", "restart", meta["unit_name"]], check=True, timeout=120)
        if repinned:
            # Only the boot host, and only when it was pinned elsewhere; an operator-stopped one stays stopped.
            state = self.runner(["systemctl", "is-active", meta["boot_unit"]], capture_output=True, text=True, timeout=30).stdout.strip()
            if state != "inactive":
                self.runner(["systemctl", "reset-failed", meta["boot_unit"]], timeout=30)
                self.runner(["systemctl", "restart", meta["boot_unit"]], check=True, timeout=120)

    def maintenance(self, action, task_id):
        """Drain or resume the broker through its CLI as the operator; the broker socket admits only that uid."""
        command = ["runuser", "-u", self.profile["operator_account"], "--", "env",
                   "WEBAGENT_BUILD_CONFIG=" + self.profile["build_config"], "python3", "-B",
                   str(Path(self.build_config()["service_dir"]) / "buildctl.py"), "maintenance", action, "--task-id", task_id]
        result = self.runner(command, capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError("maintenance " + action + " failed: " + (result.stderr or result.stdout)[-300:])

    def install_trial(self, args, request_id):
        """Try the new broker before anything stops or drains (lifecycle.py trial): stages its changed files touch run
        with its own code beside the running broker, which keeps building. A failure refuses the install with the
        failure in its error; lifecycle.py leaves the board note. A running lifecycle.py without the trial skips it
        (lifecycle.py install of the new release then runs it itself)."""
        lifecycle = Path(self.build_config()["service_dir"]) / "lifecycle.py"
        try:
            known = "\ndef trial(" in lifecycle.read_text()
        except OSError:
            known = False
        if not known:
            return {"skipped": "the running lifecycle.py has no trial"}
        safety = (self.build_config().get("scheduler") or {}).get("install_safety") or {}
        command = ["python3", "-B", str(lifecycle), "trial", "--config", self.profile["build_config"], "--install-tree", args["tree_hash"]]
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
        """Try the new broker first, then drain only once approved, so the broker keeps building while the request
        waits for a decision and while the trial runs."""
        self.approved_content(args, request_id)
        trial = self.install_trial(args, request_id)
        unchecked = self.unchecked_install(args["tree_hash"])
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
        except BaseException:
            try:
                self.resume_when_answering(args["task_id"])
            except Exception:  # noqa: BLE001 - the wait's own error is the one to report
                pass
            raise
        self.maintenance("drain", args["task_id"])
        failure = None
        try:
            drain = self.wait_for_running_jobs(request_id)
            drain["gap"] = gap
            result = self.install_drained(args, request_id, run)
            result["drain"] = drain
            result["trial"] = trial
            if unchecked:
                result["unchecked"] = unchecked
            self.board_note(args["task_id"], "Automatic: your broker install " + str(result.get("installed_release"))[:8]
                            + " is live for every session (previous " + Path(str(result.get("previous_release"))).name[:8]
                            + "). Finish your task now: its release goes to the front of the queue and commits the install. "
                            "A failed release, or none within the configured limit, reverts it automatically."
                            + (" Warning: " + unchecked + "; the install went ahead (warning only)." if unchecked else ""))
            return result
        except BaseException as error:
            failure = error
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
                                    + ". After %d min it drains and waits as before." % (cap // 60))
            time.sleep(5)
        found = self.clock() - started < cap
        gap = {"found": found, "waited_seconds": int(self.clock() - started), "waited_on": waited_on, "cap_seconds": cap}
        self.log({"event": "broker_install_gap", "id": request_id, **gap})
        self.note_install_wait(request_id, {"phase": "draining", "gap": found, "since": started})
        return gap

    def note_install_wait(self, request_id, value):
        """Best effort: what a waiting install waits for, on its request record (Builds page, buildctl host status)."""
        try:
            with self.lock:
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
        """A broker that was just (re)started refuses its socket for a few seconds; retry the resume until it
        answers, for up to health_seconds."""
        deadline = self.clock() + self.profile["health_seconds"]
        while True:
            try:
                return self.maintenance("resume", task_id)
            except RuntimeError:
                if self.clock() >= deadline:
                    raise
                time.sleep(2)

    def install_drained(self, args, request_id, run):
        config_path, unit_name = Path(self.profile["build_config"]), self.broker_unit()
        unit = Path(self.profile["unit_dir"]) / unit_name
        previous = self.build_config()["service_dir"]
        # Last-known-good: the config and unit that point at the running release.
        folder = self.state / "snapshots" / request_id
        folder.mkdir(parents=True, mode=0o700)
        shutil.copyfile(config_path, folder / "build-service.json")
        shutil.copyfile(unit, folder / "unit")
        # The boot host's release pin too: lifecycle.py install repoints it, and a refused install must put it back
        # (12-21: dc5ec0ff's refused install left webagent-boot pinned to the refused release folder).
        boot_unit = "webagent-boot-" + self.build_config()["instance"] + ".service"
        boot_pin = Path(self.profile["unit_dir"]) / (boot_unit + ".d") / "50-reviewed-broker-release.conf"
        if boot_pin.is_file() and not boot_pin.is_symlink():
            shutil.copyfile(boot_pin, folder / "boot-pin.conf")
        (folder / "broker.json").write_text(json.dumps({"config": str(config_path), "unit": str(unit), "unit_name": unit_name,
                                                         "release": previous,
                                                         **({"boot_pin": str(boot_pin), "boot_unit": boot_unit}
                                                            if (folder / "boot-pin.conf").is_file() else {})}))
        before, checks = self.jobs(), self.unsettled_checks()
        lifecycle = Path(previous) / "lifecycle.py"
        command = ["python3", "-B", str(lifecycle), "install", "--config", str(config_path), "--install-tree", args["tree_hash"]]
        self.approved_content(args, request_id)
        run(["systemctl", "stop", unit_name], 120)
        try:
            output = run(command + (["--allow-stale-tree"] if args.get("allow_stale_tree") else []), 900)
        except Exception:
            # A refused install must never leave the broker stopped on a half-written release.
            self.restore_broker(folder)
            raise
        try:
            self.check_installed(self.load(request_id), previous)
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

    def board_note(self, task, text):
        """Best effort: one note on a task's blocker board, as the broker (the board trusts root as the broker)."""
        if not task:
            return
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
                connection.settimeout(5)
                connection.connect(str(Path(self.build_config()["runtime_root"]).parent / "board" / "board.sock"))
                connection.sendall(json.dumps({"action": "post", "author": "broker", "verified": True, "to_task": task,
                                               "text": text[:1000]}).encode() + b"\n")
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
        source = Path(self.build_config()["service_dir"]) / "host_files.py"
        if not source.exists():
            return False
        new, target, unit = source.read_bytes(), self.files_path(), self.files_unit_path()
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

    def update_helper(self, request_id):
        target = self.helper_path()
        new = (Path(self.build_config()["service_dir"]) / "host_helper.py").read_bytes()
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

    def supervising(self, own=None):
        """The id of a broker_install or supervisor_update that is running now, other than own."""
        for path in sorted((self.state / "requests").glob("*.json")):
            other = self.load(path.stem)
            if other["id"] != own and other["action"] in SUPERVISED and other["state"] == "running":
                return other["id"]
        return None

    def start_waiting(self):
        """Start the oldest approved install or helper update that waits, once none is running. An install the trial
        told to wait (retry_at) is tried again from its retry time on."""
        if self.supervising():
            return
        waiting = [r for r in (self.load(p.stem) for p in sorted((self.state / "requests").glob("*.json")))
                   if r["state"] == "approved" and r["action"] in SUPERVISED and (r.get("retry_at") or 0) <= self.clock()]
        if waiting:
            self.run_approved(min(waiting, key=lambda r: r.get("decided_at") or 0))

    def cancel(self, message):
        """Cancel an approved install or helper update that waits and has not started."""
        with self.lock:
            record = self.load(message.get("id"))
            if record["action"] not in SUPERVISED or record["state"] != "approved":
                raise ValueError("only an approved install that has not started can be cancelled; this request is "
                                 + record["state"])
            record.update(state="cancelled", finished_at=self.clock(), cancelled_by=message.get("by") or "host")
            self.save(record)
            self.log({"event": "cancelled", "id": record["id"], "by": record["cancelled_by"]})
        return record

    def run_approved(self, record):
        """Run in the background; status reads show running until it settles. One install or helper
        update runs at a time: another approved one waits (state approved, waiting_for) until it ends."""
        if record["action"] in SUPERVISED and (running := self.supervising(record["id"])):
            record.update(state="approved", waiting_for=running)
            self.save(record)
            self.log({"event": "waiting", "id": record["id"], "waiting_for": running})
            return
        record["state"] = "running"
        self.save(record)
        if record["action"] in SUPERVISED:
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
            self.save(record)
            self.log({"event": "waiting", "id": record["id"], "waiting_for": record["waiting_for"][:300]})
            if first:
                self.board_note(record["args"].get("task_id"), "Automatic: your broker install waits, nothing drained or changed: "
                                + record["waiting_for"][:700] + ". It starts by itself; request " + record["id"][:12]
                                + " shows it (buildctl host wait), and cancel drops it.")
            return
        except Exception as error:  # the log keeps the failure; the caller reads it through status
            # The actionable part (file names, remedy) is printed last, so keep the tail.
            text = str(error)
            record.update(state="failed", error=type(error).__name__ + ": " + (text if len(text) <= 4000 else "…" + text[-4000:]))
        record["finished_at"] = self.clock()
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
            content = self.tree_content(args["tree_hash"])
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
                            # rebase may prune the old one. Only pending moves (decide() reads it under this lock):
                            # nothing re-checks the folder's bytes at install time, so an approved request keeps the
                            # folder the approver saw.
                            earlier["args"] = {**earlier["args"], "tree_hash": args["tree_hash"]}
                            earlier["preview"] = self.preview(action, earlier["args"], content)
                            self.save(earlier)
                        return {**earlier, "repeat": True}
        content, files = self.tree_content(args["tree_hash"], with_files=True) if action == "broker_install" else (None, None)
        record = {"id": secrets.token_hex(16), "action": action, "args": args, "preview": self.preview(action, args, content),
                  # What the approver saw; boot_launcher_update refuses to install anything else.
                  **({"expected": {k: v for k, v in self.boot_source().items() if k in ("release_id", "sha256")}}
                     if action == "boot_launcher_update" else {}),
                  "undo": spec["undo"], "boot_disk": boot_disk, "passphrase": bool(spec.get("passphrase")),
                  "root": bool(spec.get("root")),
                  "requester": {"channel": channel, **requester},
                  "state": "pending", "created_at": now, "expires_at": now + ttl if (ttl := self.profile["request_ttl_seconds"]) else None,
                  **({"content": content, "files": files, "base_files": self.baseline_files(args["tree_hash"])}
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


def serve(helper, path):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    os.chmod(path.parent, 0o755)
    path.unlink(missing_ok=True)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(str(path))
    os.chmod(path, 0o666)  # every peer is checked by uid below
    listener.listen(16)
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


def call(path, message):
    """One request to the running helper; as root it is the host operator (uid 0)."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(60)
        connection.connect(path)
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
        if record["state"] != "running" or record["action"] not in SUPERVISED:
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
    threading.Thread(target=watch_rollbacks, args=(helper,), daemon=True).start()
    serve(helper, profile["socket"])


if __name__ == "__main__":
    main()
