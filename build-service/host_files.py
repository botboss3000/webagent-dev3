"""Root host file service: the File Manager's view of the computer outside the checkout.

Runs as root (webagent-host-files.service, installed by the host helper's supervisor_update).
Only the app's uid may call it, and every file operation needs a live grant for the signed-in
administrator. Grants are written only by the host helper after a Host Admin approval with
the host approval passphrase; they last the time set at approval and Host Admin can revoke them.
Each file operation runs first in a child process as the operator account (with its usual
groups except terminal_drop_groups, docker by default: the docker group is root without the
sudo password), so it can read and change what that account can; new files are created
ar:ar 600 (folders 700). When that is denied, the operation needs sudo, as in a terminal: it
runs as root once the account's sudo password is confirmed (by running sudo as that account),
then for the next 15 minutes without asking, or straight away while the account has
passwordless sudo. The password is never stored or logged. The locked folders (app data,
sockets, kernel views) stay refused either way (docs/security-spec.md FILES-1). Grants, the
sudo windows and the log stay with the root parent.
The checkout itself stays with the worker (/live-checkout). Every change is logged.

Terminals (FILES-3) need their own grant (terminal_grant). Each runs a login shell on a
pseudo-terminal as the operator account with the same groups, like a login on the computer
(sudo asks for the password in the shell). They outlive a page reload and close when the grant ends,
after 30 idle minutes, or on request; only their opening and closing are logged.
"""
import base64
import errno
import fcntl
import grp
import hashlib
import json
import os
import pty
import pwd
import secrets
import shutil
import signal
import socket
import stat
import struct
import subprocess
import sys
import termios
import threading
import time
import traceback
import uuid
from pathlib import Path

PROFILE = Path(os.environ.get("WEBAGENT_HOST_PROFILE", "/etc/webagent/host-profile.json"))
DEFAULTS = {"state": "/var/lib/webagent-host", "app_uid": 1100,
            "files_socket": "/home/ar/webagent-dev3/runtime/files/files.sock",
            "files_checkout": "/home/ar/webagent-dev3/code",
            "files_locked": ["/home/ar/webagent-dev3/state", "/home/ar/webagent-dev3/runtime", "/proc", "/sys", "/dev"],
            "operator_account": "ar", "terminal_drop_groups": ["docker"], "sudo_window_seconds": 900, "terminal_idle_seconds": 1800,
            "terminal_max": 4}
TERMINAL_BUFFER = 262144
TERMINAL_WAIT = 20
CHECKOUT_VIRTUAL = "/live-checkout"
ACCESS_LIST = "system.posix_acl_access"
MAX_FILE = 1024 * 1024
MAX_ENTRIES = 2000
MAX_REQUEST = 4 * 1024 * 1024


class Refused(Exception):
    """Shown to the administrator as is."""


class NeedsSudo(Exception):
    """The operator account was denied; the File Manager asks for its sudo password."""


class NeedsGrant(Exception):
    """No live grant for this administrator; Host Admin must approve one."""


def load_profile(path=PROFILE):
    value = dict(DEFAULTS)
    if path.exists():
        value.update(json.loads(path.read_text()))
    return value


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class Terminal:
    """One shell on a pseudo-terminal; a reader thread keeps the newest output."""

    def __init__(self, admin, cwd, pid, fd, clock):
        self.id, self.admin, self.cwd, self.pid, self.fd = secrets.token_hex(8), admin, cwd, pid, fd
        self.opened_at = self.seen = clock()
        self.output, self.base, self.exited = bytearray(), 0, False
        self.changed = threading.Condition()
        # Guards the descriptor's lifetime only: writers hold it while writing, the reader takes
        # it to close. Reads never wait on it, so output keeps draining while a write blocks.
        self.fd_lock = threading.Lock()
        self.fd_closed = False
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        # Only this thread closes the pseudo-terminal: closing it elsewhere while a read is
        # pending lets the number be reused by another open file, which this read would consume.
        while True:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            with self.changed:
                if not data:
                    self.exited = True
                    self.changed.notify_all()
            if not data:
                with self.fd_lock:
                    self.fd_closed = True
                    try:
                        os.close(self.fd)
                    except OSError:
                        pass
                return
            with self.changed:
                self.output += data
                if len(self.output) > TERMINAL_BUFFER:
                    drop = len(self.output) - TERMINAL_BUFFER
                    del self.output[:drop]
                    self.base += drop
                self.changed.notify_all()

    def read(self, offset, wait):
        """Output after offset, waiting up to wait seconds for some; offsets count every byte ever written."""
        with self.changed:
            end = self.base + len(self.output)
            if offset >= end and not self.exited and wait:
                self.changed.wait(wait)
            end = self.base + len(self.output)
            start = max(offset, self.base)
            data = bytes(self.output[start - self.base:])
        return {"id": self.id, "data": base64.b64encode(data).decode(), "offset": end,
                "truncated": offset < self.base, "exited": self.exited}

    def close(self):
        """End the shell; the reader sees end of output and closes the pseudo-terminal itself.
        A shell that ignores the hangup is killed two seconds later."""
        for signum, delay in ((signal.SIGHUP, 0), (signal.SIGKILL, 2)):
            def send(signum=signum):
                if not self.exited:
                    try:
                        os.killpg(self.pid, signum)
                    except OSError:
                        pass
            threading.Timer(delay, send).start() if delay else send()
        try:
            os.waitpid(self.pid, os.WNOHANG)
        except OSError:
            pass


class Files:
    def __init__(self, profile, clock=time.time):
        self.profile = profile
        self.clock = clock
        self.state = Path(profile["state"])
        self.app_uid = profile["app_uid"]
        self.checkout = os.path.realpath(profile["files_checkout"])
        self.locked = [os.path.realpath(p) for p in profile["files_locked"]]
        self.terminals = {}
        self.terminals_lock = threading.Lock()
        self.pending_log = None
        self.sudo_until = {}      # administrator -> end of their sudo window
        self.sudo_failures = {}   # administrator -> times of recent wrong passwords

    # Grants and log ----------------------------------------------------------------------
    def granted(self, admin, name="file-grants.json"):
        path = self.state / name
        grants = json.loads(path.read_text()) if path.exists() else {}
        until = grants.get(admin) if isinstance(admin, str) and admin else None
        return bool(until) and until > self.clock()

    def log(self, admin, op, path, **extra):
        if self.pending_log is not None:  # in the operator child: the root parent writes it
            self.pending_log.append([admin, op, path, extra])
            return
        with (self.state / "files-log.jsonl").open("a") as stream:
            stream.write(json.dumps({"at": self.clock(), "admin": admin, "op": op, "path": path, **extra}, sort_keys=True) + "\n")

    # Paths -------------------------------------------------------------------------------
    @staticmethod
    def absolute(raw):
        if not isinstance(raw, str) or not raw.startswith("/") or "\0" in raw or len(raw) > 4096:
            raise Refused("An absolute path is required")
        path = os.path.normpath(raw)
        return "/" + path.lstrip("/")

    @staticmethod
    def inside(path, folder):
        return path == folder or path.startswith(folder.rstrip("/") + "/")

    def lock_reason(self, real):
        if any(self.inside(real, folder) for folder in self.locked):
            return "Locked for security: app data and sockets stay closed"
        if self.inside(real, self.checkout):
            return "Open the app checkout through " + CHECKOUT_VIRTUAL
        return None

    def check(self, real):
        reason = self.lock_reason(real)
        if reason:
            raise Refused(reason)

    def entry(self, raw):
        """An entry to change, exactly as the page named it: no link on the way is followed (the
        walk refuses one), so the text checked against the locked list is the place changed."""
        path = self.absolute(raw)
        if path == "/":
            raise Refused("The root folder cannot be changed")
        self.check(os.path.dirname(path))
        self.check(path)
        return path

    def through_link(self, path):
        """The refusal for `path` when a name on it is a link: it names the real place, so an
        administrator who means it can open that on purpose (a locked place is only called locked)."""
        real = os.path.realpath(path)
        return Refused(self.lock_reason(real)
                       or "This path goes through a link; open its real location " + real + " instead")

    def not_a_folder(self, folder, name, path):
        """The refusal when `name` inside `folder` is not a folder: a link is named as one, anything
        else changed since the page showed it."""
        try:
            is_link = stat.S_ISLNK(os.stat(name, dir_fd=folder, follow_symlinks=False).st_mode)
        except OSError:
            is_link = False
        return self.through_link(path) if is_link else Refused("A folder on this path changed; reload and try again")

    def open_folder(self, path, readable=False):
        """Folder `path`, opened one name at a time from the root without following any link, so
        everything after happens inside the folder that was checked: a link on the path, made
        before the request or swapped in during it, is refused. `readable` opens the folder itself
        for listing; otherwise it is a path-only handle."""
        names = [part for part in path.split("/") if part]
        last = os.O_RDONLY if readable else os.O_PATH
        fd = os.open("/", (last if not names else os.O_PATH) | os.O_DIRECTORY | os.O_CLOEXEC)
        try:
            for index, name in enumerate(names):
                flags = (last if index == len(names) - 1 else os.O_PATH) | os.O_DIRECTORY | os.O_NOFOLLOW
                try:
                    step = os.open(name, flags | os.O_CLOEXEC, dir_fd=fd)
                except OSError as error:
                    if error.errno in (errno.ELOOP, errno.ENOTDIR):
                        raise self.not_a_folder(fd, name, path) from None
                    raise
                # A path-only open of a link with O_NOFOLLOW opens the link itself, not a folder.
                if not stat.S_ISDIR(os.fstat(step).st_mode):
                    os.close(step)
                    raise self.not_a_folder(fd, name, path)
                os.close(fd)
                fd = step
            return fd
        except BaseException:
            os.close(fd)
            raise

    def no_locked_inside(self, real):
        """Deleting or moving a folder must not take a locked folder or the checkout with it."""
        for folder in self.locked + [self.checkout]:
            if self.inside(folder, real):
                raise Refused("This folder contains locked app folders")

    def shown(self, real):
        return CHECKOUT_VIRTUAL if real == self.checkout else real

    # Terminals ---------------------------------------------------------------------------
    def shell_identity(self):
        """The operator account and its groups minus the dropped ones (docker by default)."""
        account = pwd.getpwnam(self.profile["operator_account"])
        dropped = set()
        for name in self.profile["terminal_drop_groups"]:
            try:
                dropped.add(grp.getgrnam(name).gr_gid)
            except KeyError:
                pass
        groups = [g for g in os.getgrouplist(account.pw_name, account.pw_gid) if g not in dropped]
        return account, groups

    def terminal_open(self, admin, cwd, cols, rows):
        with self.terminals_lock:
            if sum(1 for t in self.terminals.values() if t.admin == admin) >= self.profile["terminal_max"]:
                raise Refused("At most " + str(self.profile["terminal_max"]) + " terminals; close one first")
        account, groups = self.shell_identity()
        folder = account.pw_dir
        if isinstance(cwd, str) and cwd.startswith("/") and "\0" not in cwd and os.path.isdir(cwd):
            folder = os.path.realpath(cwd)
        size = struct.pack("HHHH", max(2, min(int(rows or 24), 500)), max(2, min(int(cols or 80), 500)), 0, 0)
        environment = {"HOME": account.pw_dir, "USER": account.pw_name, "LOGNAME": account.pw_name,
                       "SHELL": account.pw_shell or "/bin/bash", "TERM": "xterm-256color", "LANG": "C.UTF-8",
                       "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"}
        pid, fd = pty.fork()
        if pid == 0:  # child: become the operator account, then the shell; never returns
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, size)
                # The service ignores SIGCHLD; an ignored signal survives exec, and then programs
                # that wait for their children (apt, make) fail with "it wasn't there".
                signal.signal(signal.SIGCHLD, signal.SIG_DFL)
                os.setgroups(groups)
                os.setgid(account.pw_gid)
                os.setuid(account.pw_uid)
                os.chdir(folder)
                shell = account.pw_shell or "/bin/bash"
                os.execve(shell, [shell, "-l"], environment)
            finally:
                os._exit(127)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, size)
        terminal = Terminal(admin, folder, pid, fd, self.clock)
        with self.terminals_lock:
            self.terminals[terminal.id] = terminal
        self.log(admin, "terminal_open", folder, terminal=terminal.id)
        return {"id": terminal.id, "cwd": folder, "opened_at": terminal.opened_at}

    def terminal(self, admin, terminal_id):
        with self.terminals_lock:
            terminal = self.terminals.get(terminal_id)
        if terminal is None or terminal.admin != admin:
            raise Refused("No such terminal")
        terminal.seen = self.clock()
        return terminal

    def terminal_close(self, admin, terminal_id, reason="closed"):
        terminal = self.terminal(admin, terminal_id)
        with self.terminals_lock:
            self.terminals.pop(terminal.id, None)
        terminal.close()
        self.log(admin, "terminal_close", terminal.cwd, terminal=terminal.id, reason=reason)
        return {"id": terminal.id, "status": "closed"}

    def terminal_send(self, admin, terminal_id, data):
        if not isinstance(data, str) or len(data) > 65536:
            raise Refused("Invalid terminal input")
        terminal = self.terminal(admin, terminal_id)
        with terminal.fd_lock:
            if terminal.fd_closed:
                raise Refused("The shell has exited")
            view = memoryview(data.encode())
            while view:
                view = view[os.write(terminal.fd, view):]
        return {"id": terminal.id, "status": "ok"}

    def terminal_resize(self, admin, terminal_id, cols, rows):
        terminal = self.terminal(admin, terminal_id)
        with terminal.fd_lock:
            if terminal.fd_closed:
                raise Refused("The shell has exited")
            fcntl.ioctl(terminal.fd, termios.TIOCSWINSZ,
                        struct.pack("HHHH", max(2, min(int(rows), 500)), max(2, min(int(cols), 500)), 0, 0))
        return {"id": terminal.id, "status": "ok"}

    def terminal_list(self, admin):
        with self.terminals_lock:
            mine = [t for t in self.terminals.values() if t.admin == admin]
        return {"terminals": [{"id": t.id, "cwd": t.cwd, "opened_at": t.opened_at, "exited": t.exited} for t in mine]}

    def reap(self):
        """Close terminals whose grant ended, that sat idle too long, or whose shell exited."""
        with self.terminals_lock:
            terminals = list(self.terminals.values())
        for terminal in terminals:
            reason = None
            if not self.granted(terminal.admin, "terminal-grants.json"):
                reason = "grant ended"
            elif self.clock() - terminal.seen > self.profile["terminal_idle_seconds"]:
                reason = "idle"
            elif terminal.exited and self.clock() - terminal.seen > 60:
                reason = "exited"
            if reason:
                try:
                    self.terminal_close(terminal.admin, terminal.id, reason)
                except Refused:
                    pass

    # Operations --------------------------------------------------------------------------
    def tree(self, raw, show_hidden):
        path = self.absolute(raw)
        self.check(path)
        entries = []
        truncated = False
        folder = self.open_folder(path, readable=True)
        try:
            with os.scandir(folder) as listing:
                for item in listing:
                    if not show_hidden and item.name.startswith("."):
                        continue
                    if len(entries) >= MAX_ENTRIES:
                        truncated = True
                        break
                    full = os.path.join(path, item.name)
                    try:
                        info = os.stat(item.name, dir_fd=folder)  # follows a symlink to show what it points at
                    except OSError:
                        continue
                    if not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode)):
                        continue
                    is_dir = stat.S_ISDIR(info.st_mode)
                    real = os.path.realpath(full) if item.is_symlink() else full
                    value = {"name": item.name, "path": self.shown(real) if real == self.checkout else full,
                             "is_dir": is_dir, "size": 0 if is_dir else info.st_size}
                    reason = self.lock_reason(real)
                    if reason and real != self.checkout:
                        value["locked"] = True
                        value["size"] = 0
                    if item.is_symlink():
                        value["symlink"] = True
                        if not value.get("locked"):
                            value["target"] = self.shown(real)  # the page may offer to open it
                    entries.append((not is_dir, item.name.lower(), item.name, value))
        finally:
            os.close(folder)
        entries.sort(key=lambda e: e[:3])
        return {"path": path, "parent": None if path == "/" else os.path.dirname(path),
                "project_root": CHECKOUT_VIRTUAL, "host": True, "truncated": truncated,
                "entries": [e[3] for e in entries]}

    def read(self, raw):
        real = self.absolute(raw)
        self.check(real)
        parent, name = os.path.split(real)
        if not name:
            raise Refused("Only regular files can be opened")
        folder = self.open_folder(parent)
        try:
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=folder)
        except OSError as error:
            if error.errno == errno.ELOOP:
                raise self.through_link(real) from None
            raise
        finally:
            os.close(folder)
        if not stat.S_ISREG(os.fstat(fd).st_mode):  # checked before fdopen, which would leak a folder's fd
            os.close(fd)
            raise Refused("Only regular files can be opened")
        with os.fdopen(fd, "rb") as stream:
            info = os.fstat(stream.fileno())
            if not stat.S_ISREG(info.st_mode):
                raise Refused("Only regular files can be opened")
            if info.st_size > MAX_FILE:
                raise Refused("File exceeds the one MiB editor limit")
            data = stream.read(MAX_FILE + 1)
        if len(data) > MAX_FILE:
            raise Refused("File exceeds the one MiB editor limit")
        try:
            content, encoding, binary = data.decode("utf-8"), "utf-8", False
        except UnicodeDecodeError:
            content, encoding, binary = base64.b64encode(data).decode(), "base64", True
        return {"path": real, "content": content, "encoding": encoding, "binary": binary,
                "size": len(data), "truncated": False, "sha256": sha256(data)}

    def write(self, admin, raw, content, encoding, expected):
        if not isinstance(content, str) or encoding not in ("utf-8", "base64"):
            raise Refused("Invalid file content")
        try:
            data = content.encode() if encoding == "utf-8" else base64.b64decode(content, validate=True)
        except ValueError:
            raise Refused("Invalid file encoding") from None
        if len(data) > MAX_FILE:
            raise Refused("File exceeds the one MiB editor limit")
        if not isinstance(expected, str):
            raise Refused("Expected file digest required")
        real = self.entry(raw)
        folder = self.open_folder(os.path.dirname(real))
        try:
            return self.write_in(admin, folder, real, data, expected)
        finally:
            os.close(folder)

    def write_in(self, admin, folder, real, data, expected):
        """Save `data` as `real`'s name inside the open `folder`. The new text is written to a
        temporary file and is on the disk before that file takes the name, never following a link, so
        a save that stops partway leaves the old file whole (#495). The file keeps its owner, group,
        mode and access list; giving a new file to another owner needs root, so there the operator
        account is denied and the save goes on through sudo. Another account's file with more names
        (hard links) is refused: taking one name would part it from the others."""
        name, attributes = os.path.basename(real), {}
        try:
            old = os.stat(name, dir_fd=folder, follow_symlinks=False)
        except FileNotFoundError:
            old = None
        if old is None:
            if expected:
                raise Refused("File disappeared; reload before saving")
            mode = 0o600
        else:
            if not stat.S_ISREG(old.st_mode):
                raise Refused("Only regular files can be saved")
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=folder)
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                os.close(fd)
                raise Refused("File changed; reload before saving")
            with os.fdopen(fd, "rb") as stream:
                now = os.fstat(stream.fileno())
                if not stat.S_ISREG(now.st_mode) or (now.st_dev, now.st_ino) != (old.st_dev, old.st_ino):
                    raise Refused("File changed; reload before saving")
                if sha256(stream.read(MAX_FILE + 1)) != expected:
                    raise Refused("File changed; reload before saving")
                mode = stat.S_IMODE(now.st_mode)
                if now.st_nlink > 1 and (now.st_uid != os.geteuid() or os.geteuid() == 0):
                    raise Refused("This file belongs to another account and has more than one name (hard "
                                  "links), so it cannot be saved safely here; nothing was changed")
                # Capabilities and signatures given to the old text are not kept (writing in place cleared them too).
                try:
                    names = os.listxattr(stream.fileno())
                except OSError as error:  # a file system without them has none to keep
                    if error.errno != errno.EOPNOTSUPP:
                        raise
                    names = []
                attributes = {key: os.getxattr(stream.fileno(), key) for key in names
                              if key == ACCESS_LIST or key.startswith("user.")}
        try:
            self.replace(folder, name, data, old, mode, attributes)
        except PermissionError:
            if os.geteuid() != 0:
                raise  # asks for sudo
            raise Refused("This folder does not allow a second file beside this one, which a safe save needs; "
                          "nothing was changed") from None
        except FileExistsError:
            raise
        except OSError as error:
            raise Refused("Saving failed (" + str(error.strerror or error) + "); nothing was changed") from None
        self.log(admin, "write", real, bytes=len(data))
        return {"path": real, "size": len(data), "status": "ok", "sha256": sha256(data)}

    @staticmethod
    def replace(folder, name, data, old, mode, attributes):
        """Write `data` to a new file on the disk, then give it `name` in one step. `old` is what has
        the name now (None: nothing); its owner, group and `attributes` (access list included) are kept."""
        temporary = ".webagent-files-" + uuid.uuid4().hex
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600,
                     dir_fd=folder)
        try:
            with os.fdopen(fd, "wb") as stream:
                stream.write(data)
                stream.flush()
                if old is not None and old.st_uid != os.geteuid():  # before the mode: this clears set-id bits
                    os.fchown(stream.fileno(), old.st_uid, old.st_gid)
                elif old is not None:  # keep the replaced file's group, where this account may set it
                    try:
                        os.fchown(stream.fileno(), -1, old.st_gid)
                    except PermissionError:
                        pass
                if old is not None and ACCESS_LIST not in attributes:
                    try:  # the folder's default list would let in accounts the old file did not
                        os.removexattr(stream.fileno(), ACCESS_LIST)
                    except OSError as error:
                        if error.errno not in (errno.ENODATA, errno.EOPNOTSUPP):
                            raise
                # The access list after the others: it may take away the right to set them.
                for key in sorted(attributes, key=lambda key: key == ACCESS_LIST):
                    os.setxattr(stream.fileno(), key, attributes[key])
                os.fchmod(stream.fileno(), mode)  # last: with an access list its group bits are the list's limit
                os.fsync(stream.fileno())
            if old is None:  # never replaces a file created meanwhile
                os.link(temporary, name, src_dir_fd=folder, dst_dir_fd=folder, follow_symlinks=False)
            else:
                os.replace(temporary, name, src_dir_fd=folder, dst_dir_fd=folder)
        finally:
            try:
                os.unlink(temporary, dir_fd=folder)
            except FileNotFoundError:
                pass

    def create(self, admin, raw, kind):
        if kind not in ("file", "dir"):
            raise Refused("Invalid entry kind")
        real = self.entry(raw)
        name = os.path.basename(real)
        folder = self.open_folder(os.path.dirname(real))
        try:
            if kind == "dir":
                os.mkdir(name, 0o700, dir_fd=folder)
                fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=folder)
            else:
                fd = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600,
                             dir_fd=folder)
            try:
                os.fchmod(fd, 0o700 if kind == "dir" else 0o600)  # the entry just made, not whatever the name is now
            finally:
                os.close(fd)
        finally:
            os.close(folder)
        self.log(admin, "create", real, kind=kind)
        return {"path": real, "kind": kind, "status": "ok"}

    def rename(self, admin, raw, new_raw):
        source, target = self.entry(raw), self.entry(new_raw)
        self.no_locked_inside(source)
        source_folder = self.open_folder(os.path.dirname(source))
        try:
            # Inside one folder both names use the one open folder, so the rename cannot span two.
            same = os.path.dirname(source) == os.path.dirname(target)
            target_folder = source_folder if same else self.open_folder(os.path.dirname(target))
            try:
                try:
                    os.stat(os.path.basename(target), dir_fd=target_folder, follow_symlinks=False)
                    raise Refused("An entry with that name already exists")
                except FileNotFoundError:
                    pass
                os.rename(os.path.basename(source), os.path.basename(target),
                          src_dir_fd=source_folder, dst_dir_fd=target_folder)
            finally:
                if not same:
                    os.close(target_folder)
        finally:
            os.close(source_folder)
        self.log(admin, "rename", source, to=target)
        return {"from": source, "to": target, "status": "ok"}

    def delete(self, admin, raw):
        real = self.entry(raw)
        name = os.path.basename(real)
        folder = self.open_folder(os.path.dirname(real))
        try:
            info = os.stat(name, dir_fd=folder, follow_symlinks=False)
            if stat.S_ISDIR(info.st_mode):
                self.no_locked_inside(real)
                shutil.rmtree(name, dir_fd=folder)  # descriptor-based: removes links inside, never what they point at
            else:
                os.unlink(name, dir_fd=folder)
        finally:
            os.close(folder)
        self.log(admin, "delete", real)
        return {"path": real, "status": "deleted"}

    def handle(self, uid, message):
        if uid != self.app_uid:
            raise Refused("Only the app may use the host file service")
        op = message.get("op")
        if op == "locate":
            # Where the checkout sits, so the File Manager can offer its parent; changes nothing.
            return {"checkout": self.checkout, "parent": os.path.dirname(self.checkout)}
        admin = message.get("admin")
        if isinstance(op, str) and op.startswith("terminal_"):
            if not self.granted(admin, "terminal-grants.json"):
                raise NeedsGrant("Host Admin must authorize terminal access")
            if op == "terminal_open":
                return self.terminal_open(admin, message.get("cwd"), message.get("cols"), message.get("rows"))
            if op == "terminal_list":
                return self.terminal_list(admin)
            terminal_id = message.get("id")
            if op == "terminal_read":
                offset, wait = message.get("offset", 0), message.get("wait", 0)
                if type(offset) is not int or offset < 0 or type(wait) not in (int, float):
                    raise Refused("Invalid terminal read")
                return self.terminal(admin, terminal_id).read(offset, max(0, min(wait, TERMINAL_WAIT)))
            if op == "terminal_send":
                return self.terminal_send(admin, terminal_id, message.get("data"))
            if op == "terminal_resize":
                return self.terminal_resize(admin, terminal_id, message.get("cols"), message.get("rows"))
            if op == "terminal_close":
                return self.terminal_close(admin, terminal_id)
            raise Refused("Unsupported terminal action")
        if not self.granted(admin):
            raise NeedsGrant("Host Admin must authorize browsing outside the checkout")
        if op not in ("tree", "read", "write", "create", "rename", "delete"):
            raise Refused("Unsupported File Manager action")
        try:
            return self.as_operator(admin, op, message)
        except PermissionError:
            if not self.sudo_allowed(admin, message.get("sudo_password")):
                raise
        result = self.file_op(admin, op, message)  # as root: the parent process
        return {**result, "as_root": True} if isinstance(result, dict) else result

    def sudo_allowed(self, admin, password):
        """Whether a denied operation may run as root: a live sudo window, passwordless sudo, or
        a correct sudo password for the operator account (checked by sudo itself)."""
        now = self.clock()
        if self.sudo_until.get(admin, 0) > now:
            return True
        account = self.profile["operator_account"]
        run = lambda command, **extra: subprocess.run(command, capture_output=True, timeout=20, **extra).returncode == 0
        if run(["runuser", "-u", account, "--", "sudo", "-n", "-v"]):
            return True
        if not isinstance(password, str) or not password:
            raise NeedsSudo("This needs the sudo password for " + account)
        failures = [t for t in self.sudo_failures.get(admin, []) if t > now - 900]
        if len(failures) >= 5:
            raise Refused("Too many wrong sudo passwords; try again in 15 minutes")
        if len(password) > 1024 or not run(["runuser", "-u", account, "--", "sudo", "-S", "-k", "-v", "-p", ""],
                                           input=(password + "\n").encode()):
            self.sudo_failures[admin] = failures + [now]
            raise NeedsSudo("Wrong sudo password for " + account + "; try again")
        self.sudo_failures.pop(admin, None)
        self.sudo_until[admin] = now + self.profile["sudo_window_seconds"]
        self.log(admin, "sudo", "", reason="password confirmed")
        return True

    def file_op(self, admin, op, message):
        if op == "tree":
            return self.tree(message.get("path") or "/", message.get("show_hidden") is True)
        if op == "read":
            return self.read(message.get("path"))
        if op == "write":
            return self.write(admin, message.get("path"), message.get("content"), message.get("encoding"),
                              message.get("expected_sha256"))
        if op == "create":
            return self.create(admin, message.get("path"), message.get("kind"))
        if op == "rename":
            return self.rename(admin, message.get("path"), message.get("new_path"))
        return self.delete(admin, message.get("path"))

    def as_operator(self, admin, op, message):
        """Run one file operation in a child that has become the operator account (without the
        dropped groups); its result, refusal or error and its log lines come back over a pipe."""
        account, groups = self.shell_identity()
        reader, writer = os.pipe()
        pid = os.fork()
        if pid == 0:
            try:
                os.close(reader)
                os.setgroups(groups)
                os.setgid(account.pw_gid)
                os.setuid(account.pw_uid)
                os.umask(0o077)
                self.pending_log = []
                try:
                    reply = {"output": self.file_op(admin, op, message)}
                except Refused as error:
                    reply = {"refused": str(error)}
                except OSError as error:
                    reply = {"errno": error.errno, "error": str(error.strerror or error)}
                except Exception as error:
                    reply = {"error": type(error).__name__, "detail": traceback.format_exc(limit=1)[-200:]}
                reply["log"] = self.pending_log
                data = json.dumps(reply).encode()
                view = memoryview(data)
                while view:
                    view = view[os.write(writer, view):]
            finally:
                os._exit(0)
        os.close(writer)
        chunks = []
        with os.fdopen(reader, "rb") as stream:
            while chunk := stream.read(1 << 20):
                chunks.append(chunk)
        try:
            os.waitpid(pid, 0)
        except ChildProcessError:  # SIGCHLD is ignored in the service: the kernel reaped it
            pass
        if not chunks:
            raise Refused("File operation failed")
        reply = json.loads(b"".join(chunks))
        for entry_admin, entry_op, entry_path, extra in reply.get("log", []):
            self.log(entry_admin, entry_op, entry_path, **extra)
        if "output" in reply:
            return reply["output"]
        if "refused" in reply:
            raise Refused(reply["refused"])
        if reply.get("errno") is not None:
            raise OSError(reply["errno"], reply["error"])  # EACCES/EPERM become PermissionError
        raise Refused("File operation failed (" + str(reply.get("error")) + ")")


def reply_for(files, uid, message):
    try:
        return {"status": "success", "output": files.handle(uid, message)}
    except NeedsGrant as error:
        return {"status": "failed", "code": "authorization_required", "output": str(error)}
    except NeedsSudo as error:
        return {"status": "failed", "code": "sudo_required", "output": str(error)}
    except Refused as error:
        return {"status": "failed", "output": str(error)}
    except FileNotFoundError:
        return {"status": "failed", "output": "No such file or folder"}
    except FileExistsError:
        return {"status": "failed", "output": "An entry with that name already exists"}
    except PermissionError:
        return {"status": "failed", "output": "Permission denied: the operator account cannot do this"}
    except OSError as error:
        return {"status": "failed", "output": type(error).__name__ + ": " + str(error)[:200]}
    except Exception as error:  # a malformed request must not stop the service
        return {"status": "failed", "output": type(error).__name__}


def client(files, connection):
    with connection:
        try:
            connection.settimeout(TERMINAL_WAIT + 30)
            _, uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            raw = connection.makefile("rb").readline(MAX_REQUEST + 1)
            if len(raw) > MAX_REQUEST or not raw.endswith(b"\n"):
                raise ValueError("bounded request required")
            message = json.loads(raw)
            if not isinstance(message, dict):
                raise ValueError("request must be an object")
            reply = reply_for(files, uid, message)
        except Exception as error:
            reply = {"status": "failed", "output": type(error).__name__}
        connection.sendall(json.dumps(reply, sort_keys=True).encode() + b"\n")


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


def serve(files, path):
    listener = listen_at(path)
    while True:
        connection, _ = listener.accept()
        threading.Thread(target=client, args=(files, connection), daemon=True).start()


def main():
    if os.geteuid() != 0:
        sys.exit("host file service must run as root")
    profile = load_profile()
    files = Files(profile)
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)  # finished shells are reaped by the kernel

    def reaper():
        while True:
            time.sleep(30)
            files.reap()
    threading.Thread(target=reaper, daemon=True).start()
    serve(files, profile["files_socket"])


if __name__ == "__main__":
    main()
