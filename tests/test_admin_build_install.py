import hashlib
import sqlite3
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import socket
import struct
import threading
import time
import types
import unittest
from unittest.mock import Mock, patch
import uuid

PATH = Path(__file__).resolve().parents[1] / "build-service/install.py"
spec = importlib.util.spec_from_file_location("admin_build_install", PATH)
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class FakePrivileges:
    def __init__(self):
        self.owners = {}
        self.euid = 0
    def uid(self): return self.euid
    def owner(self, info): return self.owners.get(info.st_ino, 1000)
    def chown(self, fd, uid, gid): self.owners[os.fstat(fd).st_ino] = uid


class InstallTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.v3 = self.root / "v3"
        self.source = self.v3 / "build-service"
        self.source.mkdir(parents=True)
        self.host = b"CONTEXT = ('v3/src',)\n"
        (self.source / "host.py").write_bytes(self.host)
        (self.source / "install.py").write_bytes(b"# fixture bootstrap\n")
        (self.source / "release.py").write_bytes(b"# fixture release\n")
        (self.source / "performance.py").write_bytes(b"# fixture protected performance\n")
        for name in installer.INSTALLED_MODULES:
            (self.source/name).write_bytes(b"# fixture module\n")
        (self.source/"scheduler-defaults.json").write_text("{}")
        self.fake = FakePrivileges()
        self.patches = [patch.object(installer.shutil, "disk_usage", return_value=types.SimpleNamespace(free=5*1024*1024*1024)),
                        patch.object(installer, "PRIVILEGES", self.fake),
                        patch.object(installer, "V3", self.v3), patch.object(installer, "INSTANCE", self.v3),
                        patch.object(installer, "SOURCE", self.source),
                        patch.object(installer, "SERVICE", self.v3 / "host-build-service"),
                        patch.object(installer, "JOBS", self.v3 / "build-jobs"),
                        patch.object(installer, "ARCHIVES", self.v3 / "rollback/administrator"),
                        # The fixtures own everything as uid 1000 (FakePrivileges' default owner, the server's ar). The
                        # installer's CONFIG resolves the service account where the tests run: 1000 on the server, but
                        # 1100 in the broker's check container, which failed five tests on every release (12-21).
                        patch.dict(installer.CONFIG, {"service_uid": 1000, "service_gid": 1000, "source_uid": 1000})]
        for item in self.patches: item.start()

    def tearDown(self):
        for item in reversed(self.patches): item.stop()
        self.temp.cleanup()

    def test_install_exact_protected_code_and_repeat(self):
        result = installer.install()
        service = self.v3 / "host-build-service"
        self.assertEqual(self.host, (service / "host.py").read_bytes())
        self.assertEqual(hashlib.sha256(self.host).hexdigest(), result["host_sha256"])
        self.assertEqual(0o755, service.stat().st_mode & 0o777)
        self.assertEqual(0o644, (service / "host.py").stat().st_mode & 0o777)
        self.assertEqual(0o600, (service / "installed.json").stat().st_mode & 0o777)
        self.assertEqual(0, self.fake.owner((service / "host.py").stat()))
        self.assertNotIn("scanner_sha256",result)
        self.assertFalse((service/"index-scanner.py").exists())
        self.assertEqual(hashlib.sha256(b"# fixture protected performance\n").hexdigest(), result["performance_sha256"])
        self.assertEqual(0o644,(service/"performance.py").stat().st_mode & 0o777)
        self.assertEqual(0,self.fake.owner((service/"performance.py").stat()))
        for name in installer.INSTALLED_MODULES:
            self.assertEqual(hashlib.sha256((self.source/name).read_bytes()).hexdigest(),result["modules"][name])
            self.assertEqual((self.source/name).read_bytes(),(service/name).read_bytes())
        self.assertEqual(result, installer.install())

    def test_reviewed_tree_install_is_confined(self):
        key="a"*64
        task=self.v3/"build-jobs/coordination/trees"/key/"v3"
        task.mkdir(parents=True)
        import shutil
        shutil.copytree(self.source,task/"build-service")
        result=installer.install(key)
        self.assertEqual(hashlib.sha256(self.host).hexdigest(),result["host_sha256"])
        for invalid in ("../escape","a"*63,"z"*64):
            with self.assertRaises(ValueError):installer.install(invalid)

    def test_nonroot_and_precreated_unowned_service_rejected(self):
        self.fake.euid = 1000
        with self.assertRaises(PermissionError): installer.install()
        self.fake.euid = 0
        (self.v3 / "host-build-service").mkdir()
        with self.assertRaisesRegex(PermissionError, "not root-owned"): installer.install()

    def test_symlink_and_hardlink_sources_or_destinations_rejected(self):
        (self.source / "host.py").unlink()
        outside = self.root / "private"
        outside.write_bytes(b"PRIVATE")
        (self.source / "host.py").symlink_to(outside)
        with self.assertRaises(OSError): installer.install()
        (self.source / "host.py").unlink()
        os.link(outside, self.source / "host.py")
        with self.assertRaisesRegex(ValueError, "single-link"): installer.install()
        (self.source / "host.py").unlink()
        (self.source / "host.py").write_bytes(self.host)
        installer.install()
        service = self.v3 / "host-build-service"
        (service / "host.py").unlink()
        (service / "host.py").symlink_to(outside)
        with self.assertRaises(PermissionError): installer.install()
        self.assertEqual(b"PRIVATE", outside.read_bytes())

    def test_component_symlink_directory_is_not_followed(self):
        outside = self.root / "outside"
        outside.mkdir()
        (self.root / "link").symlink_to(outside, target_is_directory=True)
        with self.assertRaises(OSError): installer.directory(self.root / "link")

    def artifact_fixture(self):
        jobs = self.v3 / "build-jobs"
        jobs.mkdir(mode=0o700)
        job = jobs / str(uuid.uuid4())
        job.mkdir(mode=0o700)
        (job / "rollback-images.tar").write_bytes(b"image export fixture")
        config = {role: {"Image": "sha256:" + "a" * 64, "Config": {"Env": ["TOKEN=PRIVATE-FIXTURE"]}, "HostConfig": {}} for role in ("api", "loop")}
        (job / "container-config.json").write_text(json.dumps(config))
        for name in ("rollback-images.tar", "container-config.json"): os.chmod(job / name, 0o600)
        return job

    def test_root_archives_only_two_private_artifacts_and_deduplicates(self):
        job = self.artifact_fixture()
        (job / "session.db").write_bytes(b"SQLite format 3\0PRIVATE")
        result = installer.archive_rollbacks()
        self.assertEqual({"copied": 2, "failed": 0}, result)
        protected = self.v3 / "rollback/administrator" / job.name
        self.assertEqual({"rollback-images.tar", "container-config.json", "manifest.json"}, {p.name for p in protected.iterdir()})
        self.assertEqual(0o700, protected.stat().st_mode & 0o777)
        self.assertEqual(0o600, (protected / "container-config.json").stat().st_mode & 0o777)
        self.assertEqual(0, self.fake.owner((protected / "rollback-images.tar").stat()))
        self.assertNotIn("PRIVATE-FIXTURE", (protected / "manifest.json").read_text())
        self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())

    def test_archive_copies_only_newest_kept_exports(self):
        # The Docker guard deletes older copies; recopying them made a 2 GB read loop.
        newest = self.artifact_fixture()
        for age in (1, 2):
            job = self.v3 / "build-jobs" / str(uuid.uuid4())
            job.mkdir(mode=0o700)
            for name in ("rollback-images.tar", "container-config.json"):
                (job / name).write_bytes((newest / name).read_bytes())
                os.chmod(job / name, 0o600)
            os.utime(job / "rollback-images.tar", ns=(age * 10**9, age * 10**9))
        scheduler = {**installer.CONFIG["scheduler"], "rollback_keep_archives": 1}
        with patch.dict(installer.CONFIG, {"scheduler": scheduler}):
            self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks())
            archives = self.v3 / "rollback/administrator"
            self.assertEqual({newest.name}, {p.name for p in archives.iterdir()})
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())

    def test_the_newest_exports_are_found_among_thousands_of_names_and_an_old_one_never_returns(self):
        """#652: only the first 1000 sorted names were read, so an old failed job's archive was copied every 15 minutes
        and the newest releases had none; a pruned job folder let old exports back in the same way."""
        import shutil
        first = self.artifact_fixture()
        jobs = self.v3 / "build-jobs"
        bodies = {a: (first / a).read_bytes() for a in ("rollback-images.tar", "container-config.json")}
        def export(name, age):
            (jobs / name).mkdir(mode=0o700)
            for artifact, body in bodies.items():
                (jobs / name / artifact).write_bytes(body)
                os.chmod(jobs / name / artifact, 0o600)
            os.utime(jobs / name / "rollback-images.tar", ns=(age * 10**9, age * 10**9))
        old, second, newest = ("%s%s" % (c * 8, "-0000-4000-8000-000000000000") for c in "0ef")
        export(old, 1); export(second, 2); export(newest, 3)
        shutil.rmtree(first)
        for n in range(1100):
            (jobs / ("1%07x-0000-4000-8000-000000000000.json" % n)).write_text("{}")
        archives = self.v3 / "rollback/administrator"
        held = lambda: {p.name for p in archives.iterdir()}
        scheduler = {**installer.CONFIG["scheduler"], "rollback_keep_archives": 2}
        with patch.dict(installer.CONFIG, {"scheduler": scheduler}):
            self.assertEqual({"copied": 4, "failed": 0}, installer.archive_rollbacks())
            self.assertEqual({second, newest}, held())
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())
            # The newest jobs' folders are pruned; their copies stay the newest, so the old export stays out.
            shutil.rmtree(jobs / newest); shutil.rmtree(jobs / second)
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())
            self.assertEqual({second, newest}, held())
            # An export without its container configuration takes no place.
            export("a" * 8 + "-0000-4000-8000-000000000000", 9)
            (jobs / ("a" * 8 + "-0000-4000-8000-000000000000") / "container-config.json").unlink()
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())

    def test_the_guard_ranks_held_copies_as_the_copier_does_and_damaged_ones_take_no_place(self):
        """Two different rules made one side delete what the other copied (#652)."""
        import shutil, time
        path = Path(__file__).resolve().parents[1] / "build-service/docker_retention.py"
        spec = importlib.util.spec_from_file_location("guard_rule", path)
        retention = importlib.util.module_from_spec(spec); spec.loader.exec_module(retention)
        guard = types.SimpleNamespace(config={"state_root": str(self.v3 / "build-jobs")}, clock=time.time)
        guard.export_time = lambda folder: retention.Retention.export_time(guard, folder)
        good = self.artifact_fixture()
        os.utime(good / "rollback-images.tar", ns=(5 * 10**9, 5 * 10**9))
        self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks())
        archives = self.v3 / "rollback/administrator"
        times = {"missing": None, "damaged": "x", "infinite": '{"rollback-images.tar":{"signature":[0,0,0,1e999]}}',
                 "future": '{"rollback-images.tar":{"signature":[0,0,0,%d]}}' % (2 * time.time_ns()),
                 "past": '{"rollback-images.tar":{"signature":[0,0,0,7]}}'}
        fd = installer.directory(archives)
        try:
            for label, manifest in times.items():
                folder = archives / str(uuid.uuid4()); folder.mkdir(mode=0o700)
                if manifest is not None:
                    (folder / "manifest.json").write_text(manifest); os.chmod(folder / "manifest.json", 0o600)
                    self.fake.owners[(folder / "manifest.json").stat().st_ino] = 0
                held = installer.held_export_time(fd, folder.name)
                self.assertEqual(held if held <= time.time_ns() else 0, retention.Retention.archive_time(guard, folder), label)
                if label in ("missing", "future"):
                    # Its job is gone and its time is worthless: the real export keeps the only place.
                    self.assertEqual(0, retention.Retention.archive_time(guard, folder))
                    shutil.rmtree(archives / good.name)
                    with patch.dict(installer.CONFIG, {"scheduler": {**installer.CONFIG["scheduler"], "rollback_keep_archives": 1}}):
                        self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks(), label)
                shutil.rmtree(folder)
        finally:
            os.close(fd)
        # A damaged manifest is no manifest: both files are copied again, once (#669).
        for damaged in ('{"rollback-images.tar":3}', "[]", "{cut off", "\xff"):
            (archives / good.name / "manifest.json").write_text(damaged, encoding="latin-1")
            self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks(), damaged)
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks(), damaged)

    def test_archive_copy_holds_its_pace_flushes_each_piece_and_a_cut_off_one_never_counts(self):
        """#582: 2 GB with one flush at the end held the apps' database commits longer than they wait."""
        job = self.artifact_fixture()
        body = os.urandom(45000)
        (job / "rollback-images.tar").write_bytes(body)
        protected = self.v3 / "rollback/administrator" / job.name
        flushed, real = [], installer.flush_range
        def flush(fd, offset, size):
            flushed.append((offset, size)); real(fd, offset, size)
        stopped = threading.Event()
        def cut(fd, offset, size):
            flushed.append((offset, size)); stopped.set()  # a broker stop in the middle of the copy
        pace = patch.multiple(installer, COPY_CHUNK=10000, COPY_BYTES_PER_SECOND=100000)
        pace.start(); self.addCleanup(pace.stop)
        with patch.multiple(installer, _COPY_STOP=stopped, flush_range=cut):
            self.assertEqual({"copied": 0, "failed": 1}, installer.archive_rollbacks())
            self.assertEqual([(0, 10000)], flushed)  # stops at the next piece
            self.assertEqual([], list(protected.iterdir()))
        flushed.clear()
        with patch.object(installer, "flush_range", flush):
            started = time.monotonic()
            self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks())
            self.assertGreaterEqual(time.monotonic() - started, 0.44)
        self.assertEqual([(0, 10000), (10000, 10000), (20000, 10000), (30000, 10000), (40000, 5000)], flushed[:5])
        self.assertEqual(body, (protected / "rollback-images.tar").read_bytes())

    def test_files_of_a_killed_copy_are_removed_but_never_one_being_written_or_another_name(self):
        job = self.artifact_fixture()
        installer.archive_rollbacks()
        archives = self.v3 / "rollback/administrator"
        protected = archives / job.name
        complete = {p.name for p in protected.iterdir()}
        # A folder whose copy was killed before its manifest, and whose job is gone.
        lost = archives / str(uuid.uuid4())
        lost.mkdir()
        self.fake.owners[lost.stat().st_ino] = 0
        left = ".archive-" + "a" * 32
        writing = ".archive-" + "b" * 32
        others = {".archive-" + "a" * 31, ".archive-" + "A" * 32, ".archive-" + "a" * 32 + ".tar", ".archive-" + "c" * 32}
        for folder, name in ((lost, left), (protected, left), (protected, writing), *((protected, o) for o in others)):
            if name.endswith("c" * 32):
                (folder / name).symlink_to(protected / "manifest.json")
            else:
                (folder / name).write_bytes(b"half")
        with open(protected / writing, "ab") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            self.assertEqual({"copied": 0, "failed": 0}, installer.archive_rollbacks())
            self.assertEqual(complete | others | {writing}, {p.name for p in protected.iterdir()})
            self.assertEqual([], list(lost.iterdir()))
        installer.archive_rollbacks()
        self.assertEqual(complete | others, {p.name for p in protected.iterdir()})

    def test_the_cleanup_leaves_the_file_a_running_copy_writes(self):
        job = self.artifact_fixture()
        archives = self.v3 / "rollback/administrator"
        seen = []
        def flush(fd, offset, size):
            folder = installer.directory(archives)
            try: installer.remove_unfinished_copies(folder)
            finally: os.close(folder)
            seen.append([p.name for p in (archives / job.name).iterdir() if p.name.startswith(".archive-")])
        with patch.object(installer, "flush_range", flush):
            self.assertEqual({"copied": 2, "failed": 0}, installer.archive_rollbacks())
        self.assertEqual([1, 1], [len(names) for names in seen])

    def test_archive_rejects_symlink_hardlink_database_and_disk_exhaustion(self):
        job = self.artifact_fixture()
        source_fd = installer.directory(job)
        destination = self.root / "destination"
        destination.mkdir()
        destination_fd = installer.directory(destination)
        try:
            with patch.object(installer.shutil, "disk_usage", return_value=types.SimpleNamespace(free=0)), self.assertRaisesRegex(ValueError, "space"):
                installer.copy_artifact(source_fd, destination_fd, "rollback-images.tar", 1000)
            (job / "rollback-images.tar").write_bytes(b"SQLite format 3\0PRIVATE")
            with self.assertRaisesRegex(ValueError, "database"):
                installer.copy_artifact(source_fd, destination_fd, "rollback-images.tar", 1000)
            (job / "rollback-images.tar").unlink()
            (job / "rollback-images.tar").symlink_to(job / "container-config.json")
            with self.assertRaises(OSError): installer.copy_artifact(source_fd, destination_fd, "rollback-images.tar", 1000)
            (job / "rollback-images.tar").unlink()
            os.link(job / "container-config.json", job / "rollback-images.tar")
            with self.assertRaises(PermissionError): installer.copy_artifact(source_fd, destination_fd, "rollback-images.tar", 1000)
            self.assertEqual([], list(destination.iterdir()))
        finally:
            os.close(source_fd); os.close(destination_fd)

    def test_snapshot_is_fixed_source_without_runtime_data(self):
        src = self.v3 / "src"
        src.mkdir()
        (src / "main.rs").write_text("fn main() {}")
        cache = src / "__pycache__"
        cache.mkdir()
        (cache / "generated.pyc").write_bytes(b"bytecode")
        (src / "generated.pyo").write_bytes(b"bytecode")
        gates = self.v3 / "data/config/gates"
        gates.mkdir(parents=True)
        (gates / "message_visibility_v1.json").write_text("{}")
        context = installer.snapshot_context(("v3/src",))
        self.assertGreater(len(context), 0)
        with installer.tarfile.open(fileobj=installer.io.BytesIO(context)) as archive:
            names = [member.name for member in archive]
        self.assertIn("v3/src/main.rs", names)
        self.assertFalse(any("__pycache__" in name or name.endswith((".pyc", ".pyo")) for name in names))
        for invalid in ("v3/data/session.db", "v3/data/config/gates/message_visibility_v1.json",
                        "v3/workspaces/source", "v3/../data"):
            with self.assertRaises(ValueError): installer.snapshot_context((invalid,))
        (src / "secret.db").write_bytes(b"SQLite format 3")
        with self.assertRaisesRegex(ValueError, "database"): installer.snapshot_context(("v3/src",))

    def test_snapshot_skips_installed_ability_packages(self):
        ability = self.v3 / "abilities/Core/mcp"
        (ability / "package").mkdir(parents=True)
        (ability / "package/webagent-mcp").write_bytes(b"installed")
        (ability / "mcp.json").write_text("{}")
        context = installer.snapshot_context(("v3/abilities",))
        with installer.tarfile.open(fileobj=installer.io.BytesIO(context)) as archive:
            names = [member.name for member in archive if "/Core/mcp/" in member.name]
        self.assertEqual(names, ["v3/abilities/Core/mcp/mcp.json"])

    def test_snapshot_skips_optional_root_files_until_first_promoted(self):
        src = self.v3 / "src"
        src.mkdir()
        (src / "main.rs").write_text("fn main() {}")
        context = installer.snapshot_context(("v3/src", "v3/live-files.json", "v3/rustfmt.toml"))
        with installer.tarfile.open(fileobj=installer.io.BytesIO(context)) as archive:
            names = [member.name for member in archive]
        self.assertEqual(names, ["v3/src/main.rs"])
        (self.v3 / "rustfmt.toml").write_text("max_width = 100\n")
        context = installer.snapshot_context(("v3/src", "v3/rustfmt.toml"))
        with installer.tarfile.open(fileobj=installer.io.BytesIO(context)) as archive:
            self.assertIn("v3/rustfmt.toml", [member.name for member in archive])

    def test_inspection_snapshot_backups_committed_wal_and_keeps_exact_scope(self):
        admin = self.v3 / "data/user_data/admin"
        agent = self.v3 / "data/agent_data/shared_default"
        admin.mkdir(parents=True)
        agent.mkdir(parents=True)
        live = sqlite3.connect(admin / "admin.db")
        try:
            live.execute("PRAGMA journal_mode=WAL")
            live.execute("PRAGMA wal_autocheckpoint=0")
            live.execute("CREATE TABLE docs (key TEXT, value BLOB)")
            live.execute("INSERT INTO docs VALUES (?,?)", ("wal-only", b"plaintext fixture"))
            live.commit()
            with sqlite3.connect(agent / "shared_default.db") as db:
                db.execute("CREATE TABLE settings (value TEXT)")
                db.execute("INSERT INTO settings VALUES ('agent fixture')")
            (admin / "notes.txt").write_text("all directory files included")
            blob = installer.snapshot_context(installer.INSPECTION_CONTEXT)
            with installer.tarfile.open(fileobj=installer.io.BytesIO(blob)) as archive:
                names = archive.getnames()
                self.assertIn("v3/data/user_data/admin/notes.txt", names)
                self.assertFalse(any(name.endswith(("-wal", "-shm")) for name in names))
                for member, table, expected in (
                    ("v3/data/user_data/admin/admin.db", "docs", "wal-only"),
                    ("v3/data/agent_data/shared_default/shared_default.db", "settings", "agent fixture")):
                    backup = self.root / (table + ".db")
                    backup.write_bytes(archive.extractfile(member).read())
                    with sqlite3.connect(backup.as_uri() + "?mode=ro&immutable=1", uri=True) as db:
                        self.assertEqual("ok", db.execute("PRAGMA integrity_check").fetchone()[0])
                        self.assertEqual(expected, db.execute("SELECT * FROM " + table).fetchone()[0])
                    self.assertEqual(0o440, archive.getmember(member).mode)
            for denied in ("v3/data", "v3/data/user_data", "v3/data/user_data/other", "v3/data/agent_data/other", "v3/data/encryption.key", "v3/data/runtime.sqlite"):
                with self.assertRaises(ValueError): installer.snapshot_context((denied,))
        finally:
            live.close()

    def test_inspection_rejects_key_and_database_links(self):
        admin = self.v3 / "data/user_data/admin"
        admin.mkdir(parents=True)
        (admin / "encryption.key").write_bytes(b"secret")
        with self.assertRaisesRegex(ValueError, "encryption key"):
            installer.snapshot_context((installer.INSPECTION_CONTEXT[0],))
        (admin / "encryption.key").unlink()
        outside = self.root / "outside.db"
        with sqlite3.connect(outside) as db: db.execute("CREATE TABLE t(v)")
        (admin / "admin.db").symlink_to(outside)
        with self.assertRaisesRegex(ValueError, "single-link"):
            installer.snapshot_context((installer.INSPECTION_CONTEXT[0],))
        (admin / "admin.db").unlink()
        os.link(outside, admin / "admin.db")
        with self.assertRaisesRegex(ValueError, "single-link"):
            installer.snapshot_context((installer.INSPECTION_CONTEXT[0],))

    def test_snapshot_maps_standalone_root_without_symlinks(self):
        css = self.v3 / "ui/shared/css"
        css.mkdir(parents=True)
        (css / "index.css").write_text("body {}")
        (self.v3 / "src").mkdir()
        (self.v3 / "src/main.rs").write_text("fn main() {}")
        blob = installer.snapshot_context(("v3/src", "v3/ui/shared/css/index.css"))
        with installer.tarfile.open(fileobj=installer.io.BytesIO(blob)) as archive:
            self.assertEqual(b"body {}", archive.extractfile("v3/ui/shared/css/index.css").read())
            self.assertEqual(b"fn main() {}", archive.extractfile("v3/src/main.rs").read())
        (css / "index.css").unlink()
        (css / "index.css").symlink_to(self.v3 / "src/main.rs")
        with self.assertRaises(OSError):
            installer.snapshot_context(("v3/ui/shared/css/index.css",))

    def test_snapshot_tolerates_a_retired_ui_folder_and_still_rejects_unknown_missing_roots(self):
        # ui/ was deleted from the checkout; the fixed context may still name it.
        (self.v3 / "src").mkdir()
        (self.v3 / "src/main.rs").write_text("fn main() {}")
        blob = installer.snapshot_context(("v3/src", "v3/ui", "v3/web"))
        with installer.tarfile.open(fileobj=installer.io.BytesIO(blob)) as archive:
            self.assertEqual(["v3/src/main.rs"], [m.name for m in archive.getmembers() if m.isfile()])
        with self.assertRaises(FileNotFoundError):
            installer.snapshot_context(("v3/src", "v3/tests"))

    def test_snapshot_protocol_checks_peer_before_reading_source(self):
        stopped = threading.Event()
        class Connection:
            def __init__(self): self.output = b""
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def settimeout(self, value): pass
            def getsockopt(self, *args): return struct.pack("3i", 1, 1101, 1100)
            def recv(self, count): raise AssertionError("unauthorized peer input must not be read")
            def sendall(self, data): self.output += data
        conn = Connection()
        class Listener:
            def settimeout(self, value): pass
            def accept(self): stopped.set(); return conn, None
        with patch.object(installer, "snapshot_context", side_effect=AssertionError("unauthorized snapshot")):
            installer.snapshot_server(Listener(), ("v3/src",), stopped)
        self.assertEqual(struct.pack("!Q", 0), conn.output)

    def test_privilege_drop_groups_before_ids_no_new_privs_fixed_exec(self):
        calls = []
        libc = Mock()
        libc.prctl.side_effect = lambda *args: calls.append(("no_new_privs", args)) or 0
        def record(name): return lambda *args: calls.append((name, args))
        with patch.object(installer.pwd, "getpwnam", return_value=types.SimpleNamespace(pw_name="ar",pw_uid=1000, pw_gid=1000)), \
             patch.dict(installer.os.environ,{"WEBAGENT_BUILD_CONFIG":"/etc/fixture.json"}), patch.object(installer.os,"getgroups",return_value=[1000]), patch.object(installer.os,"setgroups",record("supplementary")), patch.object(installer.os, "initgroups", record("groups")), patch.object(installer.os, "setgid", record("gid")), \
             patch.object(installer.os, "setuid", record("uid")), patch.object(installer.os, "set_inheritable", record("inheritable")), \
             patch.object(installer.os, "execve", record("exec")), patch.object(installer.ctypes, "CDLL", return_value=libc):
            installer._drop_and_exec(42, 43)
        self.assertEqual(["groups","supplementary","gid","uid","no_new_privs"], [name for name,_ in calls[:5]])
        command = calls[-1][1]
        self.assertEqual("/usr/bin/python3", command[0])
        self.assertIn("/proc/self/fd/42", command[1])
        self.assertEqual({"PATH","HOME","LANG","WEBAGENT_BUILD_CONFIG","WEBAGENT_BUILD_MODULE_ROOT"},set(command[2]))
        # The retired v2 Python bridge socket is no longer handed to the broker (12-20).
        self.assertNotIn("--bridge-listener-fd", command[1])



class BoardServiceInstallTests(unittest.TestCase):
    """The blocker board installs from each release but restarts only when its code or unit changed."""
    def test_board_restarts_only_on_change(self):
        import importlib.util,tempfile,subprocess as sp
        from types import SimpleNamespace
        root=Path(__file__).resolve().parents[1]/"build-service"
        spec=importlib.util.spec_from_file_location("lifecycle_board",root/"lifecycle.py");lifecycle=importlib.util.module_from_spec(spec);spec.loader.exec_module(lifecycle)
        with tempfile.TemporaryDirectory() as temporary:
            base=Path(temporary);release=base/"release";release.mkdir();(base/"units").mkdir()
            (release/"board_host.py").write_text("print('v1')\n")
            calls=[]
            def run(argv,**kwargs):
                calls.append(argv)
                return SimpleNamespace(stdout="active\n",returncode=0)
            value={"instance":"test"}
            first=lifecycle.install_board(value,release,unit_root=base/"units",run=run,lib_root=base/"lib")
            self.assertTrue(first["restarted"]);self.assertTrue((base/"lib/test/board-service/board_host.py").exists())
            calls.clear()
            again=lifecycle.install_board(value,release,unit_root=base/"units",run=run,lib_root=base/"lib")
            self.assertFalse(again["restarted"]);self.assertNotIn(["systemctl","restart","webagent-board-test.service"],calls)
            (release/"board_host.py").write_text("print('v2')\n")
            self.assertTrue(lifecycle.install_board(value,release,unit_root=base/"units",run=run,lib_root=base/"lib")["restarted"])

if __name__ == "__main__": unittest.main()

class RuntimeSocketTests(unittest.TestCase):
    def test_restart_removes_only_runtime_socket_and_rejects_replaced_file(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);runtime=root/"runtime";runtime.mkdir()
            protected=root/"protected";protected.mkdir()
            (protected/"snapshot.sock").write_text("untouched protected file")
            listener=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM)
            listener.bind(str(runtime/"snapshot.sock"))
            fd=os.open(runtime,os.O_RDONLY|os.O_DIRECTORY)
            try:
                installer.remove_stale_socket(fd,"snapshot.sock",os.getuid())
                self.assertFalse((runtime/"snapshot.sock").exists())
                self.assertEqual((protected/"snapshot.sock").read_text(),"untouched protected file")
                (runtime/"snapshot.sock").write_text("replaced")
                with self.assertRaises(PermissionError):installer.remove_stale_socket(fd,"snapshot.sock",os.getuid())
            finally:os.close(fd);listener.close()

class WorkspaceInitializationTests(unittest.TestCase):
    def test_canonical_private_workspace_is_created_once_and_scope_escapes_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);privileges=FakePrivileges()
            with patch.object(installer,"PRIVILEGES",privileges),patch.dict(installer.CONFIG,{"workspace_root":str(root),"worker_uid":os.getuid(),"app_gid":os.getgid()}):
                sid=str(uuid.uuid4())
                result=installer.workspace_directory(sid);self.assertTrue(result["created"])
                self.assertEqual((root/sid).stat().st_mode&0o777,0o770)
                self.assertFalse(installer.workspace_directory(sid)["created"])
                with self.assertRaises(ValueError):installer.workspace_directory("../outside")
                other=str(uuid.uuid4());(root/other).symlink_to("/etc",target_is_directory=True)
                with self.assertRaises(OSError):installer.workspace_directory(other)
                with patch.dict(installer.CONFIG,{"worker_uid":os.getuid()+1}):
                    with self.assertRaises(PermissionError):installer.workspace_directory(sid)


class InstalledModulesListTests(unittest.TestCase):
    """12-21: retention.py was added to build-service/ but not to the installer's copy list, so the release it was
    installed into could not start; the fixture lists here were a third copy and missed it too."""
    # Files the installer publishes by name, and files that are never installed into the broker release.
    NAMED = {"host.py", "install.py", "release.py", "performance.py"}
    NOT_INSTALLED = {
        "local_models_relay.py",  # root host service of its own (installed by hand, not the broker)
        "sidekick_bootstrap.py",  # the sidekick's fixed SSH forced command, kept up to date by hand
    }

    def test_every_build_service_file_is_installed_or_named_as_not_installed(self):
        folder = PATH.parent
        files = {p.name for p in folder.iterdir() if p.is_file() and not p.name.endswith(".md")}
        missing = sorted(files - set(installer.INSTALLED_MODULES) - self.NAMED - self.NOT_INSTALLED)
        self.assertEqual(missing, [], "add each to install.py INSTALLED_MODULES, or to NOT_INSTALLED here with the reason")
        self.assertEqual(sorted(set(installer.INSTALLED_MODULES) - files), [])
        self.assertEqual(len(installer.INSTALLED_MODULES), len(set(installer.INSTALLED_MODULES)))

    def test_the_installer_copies_exactly_that_list(self):
        source = PATH.read_text()
        self.assertIn("for name in INSTALLED_MODULES:", source)
        self.assertEqual(source.count('"scheduler.py"'), 1)
