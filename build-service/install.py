"""Protected V3 development broker installation and root supervisor.

No /etc, sudoers, arbitrary paths, commands, source databases or workspace data.
Review source, run --install as root, then --start the protected bootstrap copy.
"""
import argparse
import contextlib
import importlib.util
import ast
import io
import ctypes
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import select
import shutil
import signal
import socket
import stat
import struct
import tarfile
import threading
import subprocess
import sys
import time
import traceback
import uuid
import sqlite3
import tempfile

INSPECTION_CONTEXT = ("v3/data/user_data/admin", "v3/data/agent_data/shared_default")
MAX_INSPECTION_FILE = 256 * 1024 * 1024
MAX_MODULE_FILE = 4 * 1024 * 1024  # one broker source file, as host.SOURCE_TEXT_LIMIT (12-22: host.py was 1.2 MB)


import sys
_module_root = Path(os.environ.get("WEBAGENT_BUILD_MODULE_ROOT", str(Path(__file__).resolve().parent)))
_config_spec = importlib.util.spec_from_file_location("webagent_build_config", _module_root / "config.py")
_config_module = importlib.util.module_from_spec(_config_spec)
_config_spec.loader.exec_module(_config_module)
CONFIG = _config_module.load()

V3=Path(CONFIG["checkout_root"])
SOURCE=V3/"build-service"
SERVICE=Path(CONFIG["service_dir"])
RUNTIME=Path(CONFIG["runtime_root"])
JOBS=Path(CONFIG["state_root"])
# Rollback archives live beside the checkout, next to build-jobs, not inside the code folder.
INSTANCE=Path(CONFIG["state_root"]).parent
ARCHIVES=INSTANCE/"rollback/administrator"
MAX_IMAGES = 16 * 1024 * 1024 * 1024
RESERVE = 512 * 1024 * 1024


# Every protected broker file this installer copies besides host.py, bootstrap.py (this file), release.py and
# performance.py, which it publishes by name. The one list: tests/test_admin_build_install.py builds its fixture from
# it and checks every build-service file is either here or named in NOT_INSTALLED, so a new module cannot be left out
# (12-21: retention.py was missing here and the broker it was installed into could not start).
INSTALLED_MODULES=("config.py","workspace.py","workspace_support.py","workspace_executor.py","executor_worker.py","lifecycle.py","reconfigure.py","deploy.py","buildctl.py","ownership.py","scheduler.py","retention.py","audit.py","lessons.py","apt_prefetch.py","packaging_cache.py","image_reuse.py","ui_policy.py","ui_publication.py","ui-test.Dockerfile","compiler.Dockerfile","resources.py","resource_control.py","docker_retention.py","docker_guard_dispatch.py","executor.py","engine_components.py","monitoring_component.py","source_status.py","boot_host.py","board_host.py","artifact_prune.py","supply_chain_scan.py","operator_shell.py","host_helper.py","host_files.py","sidekick.py","production.py","docs_index.py","live_preview.py","scheduler-defaults.json")


def listed_modules(text):
    """The INSTALLED_MODULES that an install.py's own text lists, read without running it."""
    for node in ast.parse(text).body:
        if isinstance(node,ast.Assign) and any(isinstance(t,ast.Name) and t.id=="INSTALLED_MODULES" for t in node.targets):
            return ast.literal_eval(node.value)
    raise ValueError("The source's install.py has no INSTALLED_MODULES list")


class Privileges:
    def uid(self): return os.geteuid()
    def owner(self, info): return info.st_uid
    def mode(self, info): return info.st_mode
    def chown(self, fd, uid, gid): os.fchown(fd, uid, gid)


PRIVILEGES = Privileges()
_COPY_STOP = threading.Event()


def root_only():
    if PRIVILEGES.uid() != 0:
        raise PermissionError("protected broker installation requires root")


def directory(path, protected=False):
    """A handle on an absolute folder reached from / without following a link. protected (a staged copy, 12-23): every
    folder from / through path must also be root's and not writable by group or others."""
    path = Path(path)
    if not path.is_absolute() or ".." in path.parts:
        raise ValueError("absolute fixed directory required")
    fd = os.open("/", os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    try:
        where = Path("/")
        for component in path.parts[1:]:
            if protected:
                root_folder(fd, where)
            child = os.open(component, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=fd)
            os.close(fd)
            fd = child
            where = where / component
        if protected:
            root_folder(fd, where)
        return fd
    except BaseException:
        os.close(fd)
        raise


def root_folder(fd, where):
    info = os.fstat(fd)
    if PRIVILEGES.owner(info) != 0 or PRIVILEGES.mode(info) & 0o022:
        raise PermissionError("staged copy refused: %s is not root's or is writable by group or others" % where)


def protected_directory(parent, name, mode=0o755, gid=0):
    created = False
    try:
        os.mkdir(name, mode, dir_fd=parent)
        created = True
    except FileExistsError:
        pass
    fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
    try:
        if not created and PRIVILEGES.owner(os.fstat(fd)) != 0:
            raise PermissionError("existing service directory is not root-owned")
        if created:
            PRIVILEGES.chown(fd, 0, gid)
        os.fchmod(fd, mode)
        return fd
    except BaseException:
        os.close(fd)
        raise


def read_regular(parent, name, limit, owner=None):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=parent)
    try:
        before = os.fstat(fd)
        if not stat.S_ISREG(before.st_mode) or before.st_nlink != 1 or before.st_size > limit:
            raise ValueError("bounded single-link regular file required")
        if owner is not None and PRIVILEGES.owner(before) != owner:
            raise PermissionError("file ownership changed")
        chunks = []
        total = 0
        while data := os.read(fd, 1024 * 1024):
            total += len(data)
            if total > limit:
                raise ValueError("file exceeds bound")
            chunks.append(data)
        after = os.fstat(fd)
        if (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns):
            raise ValueError("file changed while reading")
        return b"".join(chunks)
    finally:
        os.close(fd)


def publish(parent, name, body, mode=0o600):
    # Refuse an attacker-created destination instead of following or replacing
    # it silently. Atomic replacement is allowed only for protected files.
    try:
        info = os.stat(name, dir_fd=parent, follow_symlinks=False)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or PRIVILEGES.owner(info) != 0:
            raise PermissionError("protected destination replaced")
    except FileNotFoundError:
        pass
    temporary = ".install-" + uuid.uuid4().hex
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=parent)
    try:
        PRIVILEGES.chown(fd, 0, 0)
        os.fchmod(fd, mode)
        owned_fd = fd
        fd = None
        with os.fdopen(owned_fd, "wb") as stream:
            stream.write(body)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, name, src_dir_fd=parent, dst_dir_fd=parent)
        os.fsync(parent)
    finally:
        if fd is not None:
            os.close(fd)
        try:
            os.unlink(temporary, dir_fd=parent)
        except FileNotFoundError:
            pass


def install(tree=None, merged=None, staged=None):
    """Install the broker from a task tree, or from merged: lifecycle's copy of that tree with another task's uncommitted install merged in.

    staged (12-23): the root helper's root-only copy of the approved tree, install_root/staged/<id>/<tree>/v3/build-service,
    or lifecycle's merged copy of it, install_root/merged/<tree>. Every folder from / to it must be root's and not
    writable by group or others, and every file it reads root's."""
    root_only()
    if tree is not None and not re.fullmatch(r"[a-f0-9]{64}",tree):
        raise ValueError("Exact isolated task tree hash required")
    if merged is not None and (tree is None or Path(merged).name != tree):
        raise ValueError("A merged copy must name its task tree")
    if staged is not None:
        place, root = Path(staged), SERVICE.parent.parent
        if (tree is None or merged is not None or not place.is_absolute() or ".." in place.parts
                or not ((place.name == tree and place.parent == root/"merged")
                        or (place.parts[-3:] == (tree, "v3", "build-service") and place.parent.parent.parent.parent == root/"staged"))):
            raise ValueError("A staged copy must be install_root/staged/<id>/<tree>/v3/build-service or install_root/merged/<tree>")
    source_path = (Path(staged) if staged is not None else Path(merged) if merged is not None
                   else JOBS/"coordination/trees"/tree/"v3/build-service" if tree is not None else SOURCE)
    source = directory(source_path, protected=staged is not None)
    parent = directory(SERVICE.parent)
    service = None
    owner = 0 if staged is not None else CONFIG["service_uid"] if tree is not None else CONFIG["source_uid"]
    try:
        host = read_regular(source, "host.py", MAX_MODULE_FILE, owner=owner)
        bootstrap = read_regular(source, "install.py", MAX_MODULE_FILE, owner=owner)
        release = read_regular(source, "release.py", MAX_MODULE_FILE, owner=owner)
        performance = read_regular(source, "performance.py", MAX_MODULE_FILE, owner=owner)
        service = protected_directory(parent,SERVICE.name)
        # Compile without importing or executing source. The installed service
        # subsequently runs its protected copy, never this writable checkout.
        compile(host, "host.py", "exec")
        compile(bootstrap, "bootstrap.py", "exec")
        compile(release, "release.py", "exec")
        compile(performance, "performance.py", "exec")
        publish(service, "host.py", host, 0o644)
        publish(service, "bootstrap.py", bootstrap, 0o644)
        publish(service, "release.py", release, 0o644)
        publish(service, "performance.py", performance, 0o644)
        extra={}
        for name in INSTALLED_MODULES:
            try:body=read_regular(source,name,MAX_MODULE_FILE,owner=owner)
            except FileNotFoundError:
                if name in listed_modules(bootstrap):raise
                continue  # the source deleted it and took it off its own list (#727)
            if name.endswith(".py"):compile(body,name,"exec")
            elif name.endswith(".json"):json.loads(body)
            elif name in {"ui-test.Dockerfile","compiler.Dockerfile"}:body.decode("utf-8","strict")
            else:raise ValueError("Unknown protected installation input")
            publish(service,name,body,0o644)
            extra[name]=hashlib.sha256(body).hexdigest()
            if read_regular(source,name,MAX_MODULE_FILE,owner=owner)!=body:raise ValueError("Installation raced source edit")
        manifest = {"modules":extra,"performance_sha256": hashlib.sha256(performance).hexdigest(), "host_sha256": hashlib.sha256(host).hexdigest(), "bootstrap_sha256": hashlib.sha256(bootstrap).hexdigest(), "release_sha256": hashlib.sha256(release).hexdigest()}
        publish(service, "installed.json", json.dumps(manifest, sort_keys=True).encode())
        if read_regular(source, "performance.py", MAX_MODULE_FILE, owner=owner) != performance or read_regular(source, "host.py", MAX_MODULE_FILE, owner=owner) != host or read_regular(source, "install.py", MAX_MODULE_FILE, owner=owner) != bootstrap or read_regular(source, "release.py", MAX_MODULE_FILE, owner=owner) != release:
            raise ValueError("installation raced a source edit; repeat after writers pause")
        for name,expected in extra.items():
            if hashlib.sha256(read_regular(source,name,MAX_MODULE_FILE,owner=owner)).hexdigest()!=expected:raise ValueError("Installation raced a module edit")
        return manifest
    finally:
        os.close(source)
        os.close(parent)
        if service is not None:
            os.close(service)


# The disk pace of an archive copy, as executor.py's warm_copy: the apps' databases share the disk, and 2 GB written at
# full speed with one flush at the end held their commits past the 5 seconds they wait (#582).
COPY_CHUNK = 4 * 1024 * 1024
COPY_BYTES_PER_SECOND = 60 * 1024 * 1024


def flush_range(fd, offset, size):
    """Write one just-copied range to the disk now, without a journal commit (sync_file_range: wait, write, wait)."""
    call = ctypes.CDLL(None, use_errno=True).sync_file_range
    call.argtypes = [ctypes.c_int, ctypes.c_int64, ctypes.c_int64, ctypes.c_uint]
    call.restype = ctypes.c_int
    if call(fd, offset, size, 7) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def copy_artifact(source, destination, name, limit):
    before_fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=source)
    temporary = ".archive-" + uuid.uuid4().hex
    output = None
    try:
        before = os.fstat(before_fd)
        if not stat.S_ISREG(before.st_mode) or before.st_nlink != 1 or PRIVILEGES.owner(before) != CONFIG["service_uid"] or before.st_mode & 0o077:
            raise PermissionError("rollback artifact must be private and owned by ar")
        if not 0 < before.st_size <= limit:
            raise ValueError("rollback artifact exceeds bound")
        available = shutil.disk_usage("/proc/self/fd/" + str(destination)).free
        if available < before.st_size + RESERVE:
            raise ValueError("insufficient space for protected rollback copy")
        if name == "container-config.json":
            body = os.read(before_fd, before.st_size + 1)
            value = json.loads(body)
            if set(value) != {"api", "loop"} or any(not isinstance(v, dict) or not re.fullmatch(r"sha256:[0-9a-f]{64}", v.get("Image", "")) or not isinstance(v.get("Config"), dict) or not isinstance(v.get("HostConfig"), dict) for v in value.values()):
                raise ValueError("invalid private rollback configuration")
            os.lseek(before_fd, 0, os.SEEK_SET)
        elif name != "rollback-images.tar":
            raise ValueError("artifact not allowlisted")
        output = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=destination)
        fcntl.flock(output, fcntl.LOCK_EX)  # held while written: remove_unfinished_copies leaves it alone
        PRIVILEGES.chown(output, 0, 0)
        digest = hashlib.sha256()
        total = 0
        began = time.monotonic()
        while data := os.read(before_fd, COPY_CHUNK):
            if _COPY_STOP.is_set():
                raise InterruptedError("rollback copy interrupted; retained originals remain")
            total += len(data)
            if total > limit:
                raise ValueError("rollback artifact grew beyond bound")
            if total == len(data) and data.startswith(b"SQLite format 3"):
                raise ValueError("database files are not rollback image inputs")
            digest.update(data)
            view = memoryview(data)
            while view:
                view = view[os.write(output, view):]
            flush_range(output, total - len(data), len(data))
            # Rest until this piece's share of the pace has passed, and at least as long as it took. Not _COPY_STOP.wait:
            # the signal handler sets that event in this same thread and could block on its lock for good.
            took = time.monotonic() - began
            time.sleep(max(len(data) / COPY_BYTES_PER_SECOND - took, took))
            began = time.monotonic()
        after = os.fstat(before_fd)
        if total != before.st_size or (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns):
            raise ValueError("rollback artifact changed during copy")
        os.fsync(output)
        os.close(output)
        output = None
        # Only root can write the destination directory. Never extract images.
        try:
            old = os.stat(name, dir_fd=destination, follow_symlinks=False)
            if not stat.S_ISREG(old.st_mode) or old.st_nlink != 1 or PRIVILEGES.owner(old) != 0:
                raise PermissionError("protected archive destination replaced")
        except FileNotFoundError:
            pass
        os.replace(temporary, name, src_dir_fd=destination, dst_dir_fd=destination)
        os.fsync(destination)
        return {"bytes": total, "sha256": digest.hexdigest()}
    finally:
        os.close(before_fd)
        if output is not None:
            os.close(output)
        try:
            os.unlink(temporary, dir_fd=destination)
        except FileNotFoundError:
            pass


def remove_unfinished_copies(archives):
    """Delete the temporary files copy_artifact left behind when it was killed or the power failed: up to 2 GB each, and
    the Docker guard keeps any archive folder holding one. A file still being written is locked and stays."""
    for name in os.listdir(archives):
        folder = None
        try:
            if str(uuid.UUID(name)) != name:
                continue
            folder = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=archives)
            if PRIVILEGES.owner(os.fstat(folder)) != 0:
                continue
            for left in os.listdir(folder):
                if not re.fullmatch(r"\.archive-[0-9a-f]{32}", left):
                    continue
                fd = None
                try:
                    fd = os.open(left, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=folder)
                    if stat.S_ISREG(os.fstat(fd).st_mode):
                        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        os.unlink(left, dir_fd=folder)
                except OSError:  # locked, a link or already gone
                    continue
                finally:
                    if fd is not None:
                        os.close(fd)
        except (ValueError, OSError):  # not a job's folder; never ends the supervisor
            continue
        finally:
            if folder is not None:
                os.close(folder)


def held_export_time(archives, name):
    """When a protected copy's image export was made (its manifest), its folder's time when that is unreadable, or 0
    without one: a copy that never completed must not take a kept place."""
    folder = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=archives)
    try:
        try:
            return int(json.loads(read_regular(folder, "manifest.json", 4096, owner=0))["rollback-images.tar"]["signature"][3])
        except FileNotFoundError:
            return 0
        except (OSError, ValueError, TypeError, KeyError, IndexError, OverflowError):
            return os.fstat(folder).st_mtime_ns
    finally:
        os.close(folder)


def archive_rollbacks():
    root_only()
    try:
        jobs = directory(JOBS)
    except FileNotFoundError:
        return {"copied": 0, "failed": 0}
    jobs_info = os.fstat(jobs)
    if PRIVILEGES.owner(jobs_info) != CONFIG["service_uid"] or jobs_info.st_mode & 0o077:
        os.close(jobs)
        raise PermissionError("private ar job state required")
    base = directory(INSTANCE)
    rollback = protected_directory(base, "rollback", 0o700)
    archives = protected_directory(rollback, "administrator", 0o700)
    copied = failed = 0
    try:
        remove_unfinished_copies(archives)
        # Only canonical job directories and two exact artifact names. Every job counts: the first 1000 of 8500 sorted
        # names once hid the newest exports (#652).
        exports, held = {}, {}
        for name in os.listdir(jobs):
            if len(name) != 36:  # most names are <job>.json receipts
                continue
            try:
                if str(uuid.UUID(name)) != name:
                    continue
                os.stat(name + "/container-config.json", dir_fd=jobs, follow_symlinks=False)
                exports[name] = os.stat(name + "/rollback-images.tar", dir_fd=jobs, follow_symlinks=False).st_mtime_ns
            except (ValueError, OSError):
                continue
        for name in os.listdir(archives):
            try:
                if name not in exports and str(uuid.UUID(name)) == name:
                    held[name] = held_export_time(archives, name)
            except (ValueError, OSError):
                continue
        # Copy only what the Docker guard keeps: the newest rollback_keep_archives by export time, by the same rule as
        # its archive_time. Copies already held count too: a pruned job folder must not let an older export back in,
        # which the guard would delete and this would copy again (~2 GB) every guard run.
        # Read at each run: a live setting (README "Live settings"). An invalid file keeps the value from the start.
        try: scheduler = _config_module.load()["scheduler"] if os.environ.get("WEBAGENT_BUILD_CONFIG") else CONFIG["scheduler"]
        except (OSError, ValueError, KeyError): scheduler = CONFIG["scheduler"]
        keep = scheduler.get("rollback_keep_archives", 2)
        # A time in the future (a clock jump) ranks last, or it would keep its place for good.
        now = time.time_ns()
        ranked = sorted(((at if at <= now else 0, name) for name, at in {**held, **exports}.items()), reverse=True)[:keep]
        for _, name in ranked:
            if name not in exports:
                continue
            source = destination = None
            try:
                source = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=jobs)
                info = os.fstat(source)
                if PRIVILEGES.owner(info) != CONFIG["service_uid"] or info.st_mode & 0o077:
                    raise PermissionError("private ar rollback directory required")
                # Skip before deployment has completed its export pair.
                for artifact in ("rollback-images.tar", "container-config.json"):
                    os.stat(artifact, dir_fd=source, follow_symlinks=False)
                destination = protected_directory(archives, name, 0o700)
                manifest = {}
                try:
                    existing = json.loads(read_regular(destination, "manifest.json", 4096, owner=0))
                    if not isinstance(existing, dict) or not all(isinstance(v, dict) for v in existing.values()):
                        existing = {}
                except (FileNotFoundError, json.JSONDecodeError, UnicodeDecodeError, RecursionError):
                    existing = {}  # none yet, or damaged: copy both files again (#669)
                for artifact, bound in (("rollback-images.tar", MAX_IMAGES), ("container-config.json", 1024 * 1024)):
                    source_info = os.stat(artifact, dir_fd=source, follow_symlinks=False)
                    signature = [source_info.st_dev, source_info.st_ino, source_info.st_size, source_info.st_mtime_ns, source_info.st_ctime_ns]
                    if existing.get(artifact, {}).get("signature") == signature:
                        manifest[artifact] = existing[artifact]
                    else:
                        manifest[artifact] = copy_artifact(source, destination, artifact, bound) | {"signature": signature}
                        copied += 1
                publish(destination, "manifest.json", json.dumps(manifest, sort_keys=True).encode())
            except FileNotFoundError:
                pass
            except (OSError, ValueError, TypeError, AttributeError, RecursionError):  # never ends the supervisor
                failed += 1
            finally:
                if source is not None:
                    os.close(source)
                if destination is not None:
                    os.close(destination)
        return {"copied": copied, "failed": failed}
    finally:
        for fd in (jobs, archives, rollback, base):
            os.close(fd)



def backup_database(parent, name):
    """Root-only fixed-scope SQLite backup, including committed WAL frames.

    Keep the parent directory pinned, reject links and special files, and
    check source identities again before releasing any bytes to the broker.
    Never checkpoint, chmod, decrypt or otherwise mutate the live database.
    """
    info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > MAX_INSPECTION_FILE:
        raise ValueError("bounded single-link database required")
    for suffix in ("-wal", "-shm"):
        try:
            sidecar = os.stat(name + suffix, dir_fd=parent, follow_symlinks=False)
        except FileNotFoundError:
            continue
        if not stat.S_ISREG(sidecar.st_mode) or sidecar.st_nlink != 1:
            raise ValueError("database sidecar link rejected")
    uri = Path("/proc/self/fd/" + str(parent) + "/" + name).as_uri() + "?mode=ro"
    deadline = time.monotonic() + 15
    def progress(status, remaining, total):
        if time.monotonic() > deadline or total * page_size > MAX_INSPECTION_FILE:
            raise ValueError("database backup exceeds bound")
    with tempfile.TemporaryDirectory(prefix="v3-inspection-") as temporary:
        destination = Path(temporary) / "backup.db"
        try:
            source = sqlite3.connect(uri, uri=True, timeout=1)
            target = None
            try:
                target = sqlite3.connect(destination)
                page_size = source.execute("PRAGMA page_size").fetchone()[0]
                source.execute("PRAGMA query_only=ON")
                source.backup(target, pages=256, progress=progress, sleep=.01)
            finally:
                source.close()
                if target is not None:
                    target.close()
            after = os.stat(name, dir_fd=parent, follow_symlinks=False)
            if (info.st_dev, info.st_ino) != (after.st_dev, after.st_ino):
                raise ValueError("database identity changed during backup")
            fd = directory(temporary)
            try:
                return read_regular(fd, "backup.db", MAX_INSPECTION_FILE)
            finally:
                os.close(fd)
        except sqlite3.Error as error:
            raise ValueError("consistent database backup unavailable") from error


# Root-installed executable plugin folders inside the source tree; never source inputs.
INSTALLED_PACKAGES = ("v3/abilities/Core/mcp/package",)


def snapshot_context(context):
    root_only()
    origin = directory(V3)
    stream = io.BytesIO()
    total = count = 0
    try:
        with tarfile.open(fileobj=stream, mode="w") as archive:
            for name in context:
                if not isinstance(name, str) or name.startswith("/") or ".." in Path(name).parts or not name.startswith("v3/"):
                    raise ValueError("fixed source context rejected")
                if name.startswith("v3/data/") and name not in INSPECTION_CONTEXT:
                    raise ValueError("runtime data outside inspection allowlist")
                if name.startswith(("v3/workspaces/", "v3/build-jobs/", "v3/rollback/", "v3/runtime/", "v3/target/")):
                    raise ValueError("runtime directory rejected")
                # Preserve archive names while reading V3 from its independent root.
                inspection = name in INSPECTION_CONTEXT
                source = V3 / name.removeprefix("v3/")
                if name in {"v3/build-service","v3/crates","v3/plugins/engine","v3/services/system-monitoring","v3/abilities","v3/web","v3/tools","v3/brand","v3/ui"} and not source.exists()and not source.is_symlink():continue
                parent_path, leaf = source.parent, source.name
                try:
                    parent = directory(parent_path)
                except FileNotFoundError:
                    if inspection:
                        continue
                    raise
                try:
                    try:
                        info = os.stat(leaf, dir_fd=parent, follow_symlinks=False)
                    except FileNotFoundError:
                        # Root files added after a checkout's creation are optional until first promoted.
                        if inspection or name in ("v3/ability_plugin_worker.py", "v3/live-files.json", "v3/rustfmt.toml"):
                            continue
                        raise
                    if inspection and not stat.S_ISDIR(info.st_mode):
                        raise ValueError("inspection root must be a directory")
                    if stat.S_ISDIR(info.st_mode):
                        top = os.open(leaf, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
                        try:
                            for relative, dirs, files, fd in os.fwalk(".", topdown=True, follow_symlinks=False, dir_fd=top):
                                dirs[:] = [child for child in dirs if child != "__pycache__"
                                           and str(Path(name) / relative / child) not in INSTALLED_PACKAGES]
                                for child in dirs:
                                    if not stat.S_ISDIR(os.stat(child, dir_fd=fd, follow_symlinks=False).st_mode):
                                        raise ValueError("source symlink directory rejected")
                                for child in files:
                                    if child.endswith((".pyc", ".pyo")):
                                        continue
                                    rel = str(Path(name) / relative / child)
                                    if child == "encryption.key":
                                        raise ValueError("encryption key is not an inspection input")
                                    if inspection and child.endswith(("-wal", "-shm", "-journal")):
                                        # Backup produces one self-contained SQLite file.
                                        continue
                                    is_database = child.endswith((".db", ".sqlite", ".sqlite3"))
                                    if not inspection and (is_database or child.endswith((".db-wal", ".db-shm"))):
                                        raise ValueError("database files are not build inputs")
                                    body = backup_database(fd, child) if inspection and is_database else read_regular(fd, child, 16*1024*1024)
                                    mode = 0o440 if inspection else os.stat(child, dir_fd=fd, follow_symlinks=False).st_mode & 0o777
                                    total += len(body); count += 1
                                    if total > 512*1024*1024 or count > 10000:
                                        raise ValueError("fixed source context exceeds bound")
                                    member = tarfile.TarInfo(rel); member.size = len(body); member.mode = mode
                                    archive.addfile(member, io.BytesIO(body))
                        finally:
                            os.close(top)
                    else:
                        body = read_regular(parent, leaf, 16*1024*1024)
                        total += len(body); count += 1
                        if total > 512*1024*1024 or count > 10000:
                            raise ValueError("fixed source context exceeds bound")
                        member = tarfile.TarInfo(name); member.size = len(body); member.mode = info.st_mode & 0o777
                        archive.addfile(member, io.BytesIO(body))
                finally:
                    os.close(parent)
        result = stream.getvalue()
        if len(result) > 512*1024*1024:
            raise ValueError("tar context exceeds bound")
        return result
    finally:
        os.close(origin)


def workspace_directory(workspace):
    root_only()
    if not isinstance(workspace,str) or str(uuid.UUID(workspace))!=workspace:raise ValueError("Canonical workspace ID required")
    parent=directory(Path(CONFIG["workspace_root"]))
    child=None;created=False
    try:
        try:os.mkdir(workspace,0o700,dir_fd=parent);created=True
        except FileExistsError:pass
        child=os.open(workspace,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC,dir_fd=parent)
        meta=os.fstat(child)
        if created:
            os.fchown(child,CONFIG["worker_uid"],CONFIG["app_gid"])
            os.fchmod(child,0o770);os.fsync(child);os.fsync(parent)
        elif meta.st_uid!=CONFIG["worker_uid"] or meta.st_gid!=CONFIG["app_gid"]:
            raise PermissionError("Workspace identity changed")
        return {"workspace":workspace,"created":created}
    finally:
        if child is not None:os.close(child)
        os.close(parent)

def snapshot_server(listener, context, stopping):
    listener.settimeout(.5)
    while not stopping.is_set():
        try:
            conn, _ = listener.accept()
        except socket.timeout:
            continue
        except OSError:
            return
        with conn:
            conn.settimeout(60)
            blob=None
            try:
                _, uid, _ = struct.unpack("3i", conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                if uid != CONFIG["service_uid"]:
                    raise PermissionError("snapshot caller denied")
                request=bytearray()
                while not request.endswith(b"\n") and len(request)<=64:
                    part=conn.recv(65-len(request))
                    if not part:raise PermissionError("Incomplete helper request")
                    request.extend(part)
                request=bytes(request)
                if request in (b"{}\n",b'{"inspection":true}\n'):
                    blob=snapshot_context(context+INSPECTION_CONTEXT if request!=b"{}\n" else context)
                else:
                    value=json.loads(request)
                    if not isinstance(value,dict) or set(value)!={"workspace"}:raise PermissionError("Helper operation denied")
                    blob=json.dumps(workspace_directory(value["workspace"]),separators=(",",":")).encode()
                conn.sendall(struct.pack("!Q", len(blob)))
                conn.sendall(blob)
            except (OSError, ValueError, PermissionError):
                try:
                    conn.sendall(struct.pack("!Q", 0))
                except OSError:
                    pass
            finally:
                # Never retain the last inspection archive while waiting for another request.
                blob=None


def _drop_and_exec(host_fd, listener_fd, sleep_fd=None):
    account=pwd.getpwnam(CONFIG["service_account"])
    if account.pw_uid!=CONFIG["service_uid"] or account.pw_gid!=CONFIG["service_gid"]:raise PermissionError("Service identity changed")
    os.initgroups(account.pw_name,account.pw_gid)
    os.setgroups(sorted(set(os.getgroups())|{CONFIG["app_gid"],CONFIG["worker_gid"]}))
    os.setgid(account.pw_gid)
    os.setuid(account.pw_uid)
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(38, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "broker no_new_privs failed")
    os.set_inheritable(host_fd, True)
    os.set_inheritable(listener_fd, True)
    if sleep_fd is not None:
        os.set_inheritable(sleep_fd, True)
    # fd pins the protected code inode even if a source author renames its
    # enclosing checkout directory. No root code is loaded after privilege drop.
    os.execve("/usr/bin/python3", ["python3", "-I", "/proc/self/fd/" + str(host_fd), "--listener-fd", str(listener_fd), "--snapshot-socket", str(RUNTIME/"snapshot.sock"),
                                    *(() if sleep_fd is None else ("--sleep-fd", str(sleep_fd)))],
              {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": CONFIG["service_home"], "LANG": "C.UTF-8", "WEBAGENT_BUILD_CONFIG":os.environ["WEBAGENT_BUILD_CONFIG"], "WEBAGENT_BUILD_MODULE_ROOT":str(SERVICE)})


def remove_stale_socket(directory_fd,name,owner):
    """Remove only the expected socket through the retained runtime directory FD."""
    try:existing=os.stat(name,dir_fd=directory_fd,follow_symlinks=False)
    except FileNotFoundError:return
    if not stat.S_ISSOCK(existing.st_mode) or existing.st_uid!=owner:raise PermissionError("Snapshot socket replaced")
    os.unlink(name,dir_fd=directory_fd)

def startup_ready_seconds(config):
    """Seconds the supervisor waits for a starting broker to accept its probe."""
    return config.get("scheduler", {}).get("startup_ready_seconds", 90)


# Start failures for the app's issue intake (README "Broker failures"): content-free, root-owned, world-readable so
# the broker (service account) can show it; no message text, only exception types and code locations.
START_FAILURES = "start-failures.json"
START_FAILURES_KEEP = 20


def _read_tail(parent, name, limit):
    """The last `limit` bytes of a root-owned regular file in parent, or b"" when it is missing or not ours."""
    try:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
    except FileNotFoundError:
        return b""
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or PRIVILEGES.owner(info) != 0:
            return b""
        os.lseek(fd, max(0, info.st_size - limit), os.SEEK_SET)
        return os.read(fd, limit)
    finally:
        os.close(fd)


def start_failure_kind(error, child_log=b""):
    """'<ExceptionType> at <file>:<line> (broker|supervisor)', or a fixed phrase; never message text."""
    reason = str(error)
    if isinstance(error, RuntimeError) and reason == "broker exited during startup":
        text = child_log.decode("utf-8", "replace").rsplit("Traceback (most recent call last):", 1)
        block = text[-1] if len(text) == 2 else ""
        frames = list(re.finditer(r'File "([^"]+)", line (\d+)', block))
        # The exception line is the first unindented line after the last frame; later lines may be message text.
        after = block[frames[-1].end():] if frames else ""
        kind = re.search(r"^([A-Za-z_][\w.]*)(?::|$)", after, re.M)
        if frames and kind:
            return kind.group(1)[-60:] + " at " + Path(frames[-1].group(1)).name[:60] + ":" + frames[-1].group(2) + " (broker)"
        return "broker exited during startup without a traceback"
    if isinstance(error, RuntimeError) and reason.startswith("broker did not become ready"):
        return "broker did not become ready in time"
    frames = traceback.extract_tb(error.__traceback__) if error.__traceback__ else []
    where = " at " + Path(frames[-1].filename).name[:60] + ":" + str(frames[-1].lineno) if frames else ""
    return type(error).__name__[:60] + where + " (supervisor)"


def _start_record(runtime):
    try:
        value = json.loads(_read_tail(runtime, START_FAILURES, 256 * 1024) or b"{}")
    except ValueError:
        value = {}
    if not isinstance(value, dict):
        value = {}
    pending = value.get("pending") if isinstance(value.get("pending"), dict) else None
    recovered = [row for row in value.get("recovered") or [] if isinstance(row, dict)]
    return {"pending": pending, "recovered": recovered[-START_FAILURES_KEEP:]}


def record_start_failure(runtime, kind, now=None):
    """Count one failed start since the last good one (at most 8 kinds; the rest count as other)."""
    now = time.time() if now is None else now
    value = _start_record(runtime)
    pending = value["pending"] or {"count": 0, "first_at": now, "kinds": {}}
    pending["count"] = int(pending.get("count", 0)) + 1
    pending["last_at"] = now
    kinds = pending.setdefault("kinds", {})
    key = kind if kind in kinds or len(kinds) < 8 else "other"
    kinds[key] = int(kinds.get(key, 0)) + 1
    value["pending"] = pending
    publish(runtime, START_FAILURES, json.dumps(value, sort_keys=True).encode(), 0o644)


def record_start_success(runtime, now=None):
    """At a good start, move the pending failures (if any) to the bounded recovered list."""
    value = _start_record(runtime)
    pending = value["pending"]
    if not pending:
        return
    row = {**pending, "id": int(pending.get("first_at", 0)), "recovered_at": time.time() if now is None else now}
    value["recovered"] = (value["recovered"] + [row])[-START_FAILURES_KEEP:]
    value["pending"] = None
    publish(runtime, START_FAILURES, json.dumps(value, sort_keys=True).encode(), 0o644)


# host.SLEEP_EXIT: the broker ended because it has nothing to do (README "Sleep when idle").
SLEEP_EXIT = 75
# Beside build.sock while the broker sleeps; the app's background watches then ask nothing (broker_sleep.rs).
ASLEEP = "asleep.json"
LAST_WAKE = "last-wake.json"


def _remove(directory_fd, name):
    try:
        os.unlink(name, dir_fd=directory_fd)
    except FileNotFoundError:
        pass


# Starts of a woken broker before the service gives up its socket and ends with an error (systemd then starts it anew).
WAKE_ATTEMPTS = 3


def _sleep(listener, attempt=1):
    """Replace this supervisor by a fresh one that only holds the socket: same process ID, none of the memory or threads."""
    os.set_inheritable(listener.fileno(), True)
    os.execv("/usr/bin/python3", ["/usr/bin/python3", "-I", str(SERVICE / "bootstrap.py"), "--foreground",
                                  "--asleep-listener", str(listener.fileno()), "--wake-attempt", str(attempt)])


def _sleep_notices(pipe, runtime, seconds=.1):
    """Wait up to `seconds` for the broker's word that it is about to sleep (b"s") or stays awake (b"w"), and publish or
    remove the marker the app's watches look at. The broker's account cannot write in the runtime directory.
    False once the broker's end is closed: it is ending."""
    if not select.select([pipe], [], [], seconds)[0]:
        return True
    word = os.read(pipe, 64)
    if word.endswith(b"s"):
        publish(runtime, ASLEEP, json.dumps({"since": time.time()}).encode(), 0o644)
    elif word:
        _remove(runtime, ASLEEP)
    else:
        time.sleep(seconds)
    return bool(word)


def wait_asleep(listener, runtime, minutes, clock=time.monotonic):
    """Hold the socket without a broker until a request waits in it ("request") or the longest sleep is over ("timer").
    None: the service was stopped. The request stays in the listener for the broker that starts next."""
    stopped = []
    for signum in (signal.SIGTERM, signal.SIGINT):
        signal.signal(signum, lambda *_: stopped.append(True))
    deadline = clock() + minutes * 60
    while not stopped:
        cause = "request" if select.select([listener], [], [], 1)[0] else "timer" if clock() >= deadline else None
        if cause:
            publish(runtime, LAST_WAKE, json.dumps({"cause": cause, "at": time.time()}).encode(), 0o644)
            return cause
    _remove(runtime, ASLEEP)
    publish(runtime, "ready.json", b'{"ready":false}')
    return None


def _supervisor(service, ready, listener=None, attempt=1):
    """Bind the broker's socket, or go on with the one a sleep kept (listener), and run the broker behind it."""
    _COPY_STOP.clear()
    stopping = sleeping = retry = False
    child = None
    def stop(_signum, _frame):
        nonlocal stopping
        stopping = True
        _COPY_STOP.set()
        if child:
            try:
                os.kill(child, signal.SIGTERM)
            except ProcessLookupError:
                pass
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    runtime_parent=directory(RUNTIME.parent)
    # The app owns the socket; Codex needs directory traversal to reach it.
    # Neither account can replace entries in this protected directory.
    runtime = protected_directory(runtime_parent,RUNTIME.name,0o751,gid=CONFIG["service_gid"])
    os.fchown(runtime,0,CONFIG["service_gid"])  # Also repair an existing protected directory.
    kept = listener is not None
    if not kept:
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    host_fd = sleep_read = sleep_write = None
    child = None
    snapshot_listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    resource_listener = socket.socket(socket.AF_UNIX,socket.SOCK_STREAM)
    snapshot_stopping = threading.Event()
    started = False
    try:
        # Bind through a retained directory descriptor, not a mutable path.
        sockname = "/proc/self/fd/" + str(runtime) + "/build.sock"
        if not kept:
            try:
                old = os.stat("build.sock", dir_fd=runtime, follow_symlinks=False)
                if not stat.S_ISSOCK(old.st_mode) or old.st_uid != CONFIG["app_uid"]:
                    raise PermissionError("unexpected broker socket")
                os.unlink("build.sock", dir_fd=runtime)
            except FileNotFoundError:
                pass
            listener.bind(sockname)
            os.chown(sockname,CONFIG["app_uid"],CONFIG["service_gid"])
            os.chmod(sockname, 0o660)
            # Room for the requests that arrive while a sleeping broker starts.
            listener.listen(128)
        # The retired v2 Python bridge socket (removed 12-20): clear a leftover from older brokers.
        remove_stale_socket(runtime,"python.sock",CONFIG["service_uid"])
        host_fd = os.open("host.py", os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=service)
        info = os.fstat(host_fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or PRIVILEGES.owner(info) != 0 or info.st_mode & 0o022:
            raise PermissionError("protected host code replaced")
        host_body = read_regular(service, "host.py", MAX_MODULE_FILE, owner=0)
        tree = ast.parse(host_body)
        context = next(ast.literal_eval(node.value) for node in tree.body if isinstance(node, ast.Assign) and any(isinstance(target, ast.Name) and target.id == "CONTEXT" for target in node.targets))
        snapshot_path = "/proc/self/fd/" + str(runtime) + "/snapshot.sock"
        remove_stale_socket(runtime,"snapshot.sock",CONFIG["service_uid"])
        snapshot_listener.bind(snapshot_path)
        os.chown(snapshot_path,CONFIG["service_uid"],CONFIG["service_gid"])
        os.chmod(snapshot_path, 0o600)
        snapshot_listener.listen(4)
        resource_path="/proc/self/fd/"+str(runtime)+"/resource.sock"
        remove_stale_socket(runtime,"resource.sock",CONFIG["service_uid"])
        resource_listener.bind(resource_path)
        os.chown(resource_path,CONFIG["service_uid"],CONFIG["service_gid"]);os.chmod(resource_path,0o600);resource_listener.listen(8)
        resource_body=read_regular(service,"resource_control.py",MAX_MODULE_FILE,owner=0)
        resource_namespace={"__name__":"protected_build_resources"}
        exec(compile(resource_body,"protected-resource-control.py","exec"),resource_namespace)
        error_fd = os.open("broker-error.log", os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=runtime)
        error_info = os.fstat(error_fd)
        if not stat.S_ISREG(error_info.st_mode) or error_info.st_nlink != 1 or PRIVILEGES.owner(error_info) != 0:
            os.close(error_fd)
            raise PermissionError("private broker error destination replaced")
        os.fchmod(error_fd, 0o600)
        sleep_read, sleep_write = os.pipe()
        child = os.fork()
        if child == 0:
            os.setsid()
            os.dup2(error_fd, 2)
            os.close(error_fd)
            _drop_and_exec(host_fd, listener.fileno(), sleep_write)
        os.close(error_fd)
        os.close(sleep_write)
        sleep_write = None
        threading.Thread(target=snapshot_server, args=(snapshot_listener, context, snapshot_stopping), daemon=True).start()
        threading.Thread(target=resource_namespace["serve"],args=(resource_listener,snapshot_stopping,CONFIG),daemon=True).start()
        publish(runtime, "supervisor.pid", str(os.getpid()).encode())
        publish(runtime, "broker.pid", str(child).encode())
        # Wait for the starting broker to answer its socket; scheduler startup_ready_seconds (default 90).
        ready_seconds = startup_ready_seconds(CONFIG)
        deadline = time.monotonic() + ready_seconds
        while time.monotonic() < deadline:
            pid, _ = os.waitpid(child, os.WNOHANG)
            if pid:
                child = None
                raise RuntimeError("broker exited during startup")
            try:
                probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                probe.settimeout(.2)
                probe.connect(sockname)
                # An unauthorized root probe should receive a bounded denial;
                # that confirms the broker accept loop rather than just bind.
                denial = probe.recv(4096)
                probe.close()
                if denial:
                    break
            except (OSError, TimeoutError):
                # Beside waiting requests an unanswered probe takes a place in the socket's queue: probe slower.
                time.sleep(1 if kept else .1)
        else:
            raise RuntimeError("broker did not become ready within " + str(ready_seconds) + " seconds (scheduler startup_ready_seconds)")
        publish(runtime, "ready.json", json.dumps({"ready": True, "supervisor_pid": os.getpid(), "broker_pid": child}).encode())
        try:
            record_start_success(runtime)
        except Exception:  # noqa: BLE001 - the record never stops a good start
            pass
        started = True
        _remove(runtime, ASLEEP)  # only now: the app's watches would only wait for the starting broker
        os.write(ready, b"ready\n")
        os.close(ready)
        ready = None
        while not stopping:
            pid, status = os.waitpid(child, os.WNOHANG)
            if pid:
                child = None
                if stopping:
                    break
                if os.waitstatus_to_exitcode(status) != SLEEP_EXIT:
                    # Ends with an error, so systemd (Restart=on-failure) starts it again.
                    raise RuntimeError("broker ended by itself")
                sleeping = True
                break
            report = archive_rollbacks()
            publish(runtime, "archive-status.json", json.dumps(report).encode())
            for _ in range(50):
                if stopping or not _sleep_notices(sleep_read, runtime):
                    break
    except BaseException as error:
        # A start that failed before readiness (not a stop asked for): counted for the app's issue intake. The child's
        # traceback is read now, before the next start truncates broker-error.log.
        if not started and not stopping:
            try:
                record_start_failure(runtime, start_failure_kind(error, _read_tail(runtime, "broker-error.log", 65536)))
            except Exception:  # noqa: BLE001
                pass
            # Requests wait in the kept socket: try again behind it before they are given up.
            retry = kept and attempt < WAKE_ATTEMPTS and isinstance(error, Exception)
        if not retry:
            raise
    finally:
        if child:
            try:
                os.kill(child, signal.SIGTERM)
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline:
                    if os.waitpid(child, os.WNOHANG)[0]:
                        child = None
                        break
                    time.sleep(.1)
                if child:
                    os.killpg(child, signal.SIGKILL)
                    os.waitpid(child, 0)
            except ProcessLookupError:
                pass
        snapshot_stopping.set()
        snapshot_listener.close()
        resource_listener.close()
        if (sleeping or retry) and not stopping:
            publish(runtime, ASLEEP, json.dumps({"since": time.time()}).encode(), 0o644)
            publish(runtime, "ready.json", json.dumps({"ready": True, "asleep": True, "supervisor_pid": os.getpid()}).encode())
        else:
            _remove(runtime, ASLEEP)
            publish(runtime, "ready.json", b'{"ready":false}')
        if ready is not None:
            os.close(ready)
        if not (sleeping or retry):
            listener.close()
        for descriptor in (host_fd, sleep_read, sleep_write):
            if descriptor is not None:
                os.close(descriptor)
        os.close(runtime)
        os.close(runtime_parent)
    if stopping:
        with contextlib.suppress(FileNotFoundError):  # a stop that came right after the lines above
            (RUNTIME / ASLEEP).unlink()
        return
    if retry:
        time.sleep(2)
        _sleep(listener, attempt + 1)
    if sleeping:
        _sleep(listener)


def start():
    root_only()
    if Path(__file__).resolve() != SERVICE / "bootstrap.py":
        raise PermissionError("start only the installed protected bootstrap copy")
    service = directory(SERVICE)
    runtime = directory(RUNTIME)
    try:
        manifest = json.loads(read_regular(service, "installed.json", 4096, owner=0))
        for name, key in (("host.py", "host_sha256"), ("bootstrap.py", "bootstrap_sha256"), ("release.py", "release_sha256"), ("performance.py", "performance_sha256")):
            body = read_regular(service, name, MAX_MODULE_FILE, owner=0)
            if hashlib.sha256(body).hexdigest() != manifest[key]:
                raise ValueError("installed broker code digest changed")
        for name,expected in manifest.get("modules",{}).items():
            if hashlib.sha256(read_regular(service,name,MAX_MODULE_FILE,owner=0)).hexdigest()!=expected:raise ValueError("Installed module changed")
        try:
            pid = int(read_regular(runtime,"supervisor.pid",64,owner=0))
            os.kill(pid, 0)
            raise ValueError("broker supervisor already running")
        except (FileNotFoundError, ProcessLookupError):
            pass
        read_fd, write_fd = os.pipe()
        child = os.fork()
        if child == 0:
            os.close(read_fd)
            os.setsid()
            null = os.open("/dev/null", os.O_RDWR)
            for fd in (0, 1, 2):
                os.dup2(null, fd)
            if null > 2:
                os.close(null)
            try:
                _supervisor(service, write_fd)
            except BaseException as error:
                try:
                    publish(runtime,"startup-error.json", json.dumps({"error": type(error).__name__, "reason": str(error)[:512]}).encode())
                except BaseException:
                    pass
                os._exit(1)
            os._exit(0)
        os.close(write_fd)
        import select
        try:
            if not select.select([read_fd], [], [], 12)[0] or os.read(read_fd, 64) != b"ready\n":
                raise RuntimeError("protected broker startup failed; inspect private readiness files")
        finally:
            os.close(read_fd)
        return {"started": True, "supervisor_pid": child}
    finally:
        os.close(service)


def snapshot():
    """Export only the installed broker's fixed build allowlist."""
    root_only()
    if Path(__file__).resolve() != SERVICE / "bootstrap.py":
        raise PermissionError("snapshot only through installed protected bootstrap")
    service = directory(SERVICE)
    try:
        body = read_regular(service, "host.py", MAX_MODULE_FILE, owner=0)
        tree = ast.parse(body)
        context = next(ast.literal_eval(node.value) for node in tree.body
            if isinstance(node, ast.Assign) and any(isinstance(target, ast.Name)
            and target.id == "CONTEXT" for target in node.targets))
        return snapshot_context(context)
    finally:
        os.close(service)


def main():
    parser = argparse.ArgumentParser()
    actions = parser.add_mutually_exclusive_group(required=True)
    actions.add_argument("--install", action="store_true")
    actions.add_argument("--start", action="store_true")
    actions.add_argument("--snapshot", action="store_true")
    actions.add_argument("--foreground",action="store_true")
    parser.add_argument("--install-tree",help="Reviewed isolated task tree hash; operator install only")
    parser.add_argument("--asleep-listener",type=int,help="The kept broker socket; only the supervisor passes it to itself")
    parser.add_argument("--wake-attempt",type=int,default=1,help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.asleep_listener is not None and not args.foreground:
        parser.error("--asleep-listener requires --foreground")
    if args.install_tree and not args.install:
        parser.error("--install-tree requires --install")
    if args.foreground:
        root_only()
        if Path(__file__).resolve()!=SERVICE/"bootstrap.py":raise PermissionError("Installed bootstrap required")
        listener=None
        if args.asleep_listener is not None:
            listener=socket.socket(fileno=args.asleep_listener);os.set_inheritable(args.asleep_listener,False)
            if listener.family!=socket.AF_UNIX:raise PermissionError("Unix listener required")
            runtime=directory(RUNTIME)
            cause=wait_asleep(listener,runtime,_config_module.idle_sleep(CONFIG.get("scheduler"))[1])
            os.close(runtime)
            if cause is None:return
        service=directory(SERVICE)
        manifest=json.loads(read_regular(service,"installed.json",8192,owner=0))
        for name,key in (("host.py","host_sha256"),("bootstrap.py","bootstrap_sha256"),("release.py","release_sha256"),("performance.py","performance_sha256")):
            if hashlib.sha256(read_regular(service,name,MAX_MODULE_FILE,owner=0)).hexdigest()!=manifest[key]:raise ValueError("Installed code changed")
        for name,expected in manifest.get("modules",{}).items():
            if hashlib.sha256(read_regular(service,name,MAX_MODULE_FILE,owner=0)).hexdigest()!=expected:raise ValueError("Installed module changed")
        ready=os.open("/dev/null",os.O_WRONLY);_supervisor(service,ready,listener,args.wake_attempt);return
    if args.snapshot:
        sys.stdout.buffer.write(snapshot())
        return
    result = install(args.install_tree) if args.install else start()
    # Only content-free hashes/PIDs; no container environment or credentials.
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
