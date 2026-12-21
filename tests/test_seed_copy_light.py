"""Seed copy light (README "Previous-execution target seeding"): one test or more per rule. Incremental folders of an
older unit identity are deleted from the kept target and never copied, decided exactly (a folder the job that owned the
target compiled into is kept, every other folder of that crate dropped; crates it did not compile, host crates and
unreadable metadata keep everything); stable releases copy no incremental state; the copy is proven by (size, mtime_ns,
inode) snapshots and a (path, size) comparison instead of three hash passes, failing exactly as before."""
import json
import os
import tempfile
import time
import unittest
import unittest.mock
import uuid
from pathlib import Path

import test_scheduler_executor as tse

module = tse.module
Executor = module.Executor


def folder(root, name, mtime, size=64):
    """An incremental crate folder with one session, every entry at mtime (seconds)."""
    session = root / "release/incremental" / name / ("s-" + uuid.uuid4().hex[:6])
    session.mkdir(parents=True)
    (session / "query-cache.bin").write_bytes(b"q" * size)
    for path in (session / "query-cache.bin", session, session.parent):
        os.utime(path, (mtime, mtime))
    return session.parent


class StaleIncrementalTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.target = Path(self.temp.name)
        self.since = 1_000_000.0

    def tearDown(self):
        self.temp.cleanup()

    def names(self, host=frozenset()):
        return [p.name for p in Executor.stale_incremental(self.target, self.since, set(host))]

    def test_two_variants_of_one_crate_drop_only_the_one_the_job_did_not_compile(self):
        folder(self.target, "webagent_v3-newid", self.since + 30)
        folder(self.target, "webagent_v3-oldid", self.since - 3600)
        self.assertEqual(["webagent_v3-oldid"], self.names())

    def test_a_crate_the_job_did_not_compile_keeps_every_folder(self):
        """Its current unit was fresh (no new session), so its folder may be older than a stale one: keep both."""
        folder(self.target, "webagent_engine-a", self.since - 60)
        folder(self.target, "webagent_engine-b", self.since - 7200)
        self.assertEqual([], self.names())

    def test_host_crates_and_crates_with_two_compiled_units_keep_every_folder(self):
        folder(self.target, "webagent_module_interface-host", self.since + 10)
        folder(self.target, "webagent_module_interface-old", self.since - 10)
        folder(self.target, "webagent_diagnostics-a", self.since + 10)
        folder(self.target, "webagent_diagnostics-b", self.since + 20)
        self.assertEqual([], self.names(host={"webagent_module_interface"}))

    def test_no_job_start_or_no_metadata_drops_nothing(self):
        folder(self.target, "webagent_v3-newid", self.since + 30)
        folder(self.target, "webagent_v3-oldid", self.since - 3600)
        self.assertEqual([], Executor.stale_incremental(self.target, None, set()))
        self.assertEqual([], Executor.stale_incremental(self.target, self.since, None))

    def test_host_crates_from_metadata(self):
        metadata = self.target / "dependency-metadata.json"
        metadata.write_text(json.dumps({"packages": [
            {"id": "a", "name": "webagent-v3", "source": None, "targets": [{"name": "webagent-v3", "kind": ["bin"]}]},
            {"id": "m", "name": "webagent-module-interface", "source": None, "targets": [{"name": "webagent_module_interface", "kind": ["lib"]}]},
            {"id": "p", "name": "webagent-macros", "source": None, "targets": [{"name": "webagent-macros", "kind": ["proc-macro"]}]}],
            "resolve": {"nodes": [{"id": "a", "deps": [{"pkg": "m", "dep_kinds": [{"kind": "build"}, {"kind": None}]},
                                                       {"pkg": "p", "dep_kinds": [{"kind": None}]}]}]}}))
        self.assertEqual({"webagent_module_interface", "webagent_macros"}, Executor.host_crates(metadata))
        self.assertIsNone(Executor.host_crates(self.target / "missing.json"))


class SeedCopyTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.target, self.copy = root / "target", root / "copy"
        for relative in ("release/deps/libx-1.rlib", "release/webagent-v3", "debug/deps/x-1.d", "release/deps/incremental/keep"):
            (self.target / relative).parent.mkdir(parents=True, exist_ok=True)
            (self.target / relative).write_bytes(b"bytes of " + relative.encode())
        folder(self.target, "webagent_v3-a", time.time())
        (self.target / "debug/incremental/x-1").mkdir(parents=True)
        (self.target / "debug/incremental/x-1/s").write_bytes(b"d")

    def tearDown(self):
        self.temp.cleanup()

    def test_copies_every_file_and_leaves_out_only_profile_incremental_folders(self):
        before = Executor.seed_copy(self.target, self.copy, False)
        self.assertTrue((self.copy / "release/deps/incremental/keep").is_file())        # not rustc's folder
        self.assertFalse((self.copy / "release/incremental").exists())
        self.assertFalse((self.copy / "debug/incremental").exists())
        self.assertEqual(b"bytes of release/webagent-v3", (self.copy / "release/webagent-v3").read_bytes())
        self.assertNotIn("release/incremental", " ".join(before))
        shutil = module.shutil
        shutil.rmtree(self.copy)
        Executor.seed_copy(self.target, self.copy, True)
        self.assertTrue(any((self.copy / "release/incremental").rglob("query-cache.bin")))

    def changed_during_copy(self, change):
        real, depth = module.shutil.copytree, []
        def copytree(*args, **options):
            depth.append(1)                                  # shutil.copytree calls itself for each folder
            try:
                result = real(*args, **options)
            finally:
                depth.pop()
            if not depth:
                change()
            return result
        with unittest.mock.patch.object(module.shutil, "copytree", copytree):
            with self.assertRaisesRegex(ValueError, "Previous compiler cache changed during copy"):
                Executor.seed_copy(self.target, self.copy, True)

    def test_a_source_change_in_size_mtime_or_inode_fails_the_seed(self):
        path = self.target / "release/deps/libx-1.rlib"
        self.changed_during_copy(lambda: path.write_bytes(b"other length bytes"))
        module.shutil.rmtree(self.copy)
        self.changed_during_copy(lambda: os.utime(path, (1, 1)))
        module.shutil.rmtree(self.copy)
        def new_inode():
            info = path.stat()
            replacement = path.with_name("replacement")
            replacement.write_bytes(path.read_bytes())
            os.utime(replacement, ns=(info.st_atime_ns, info.st_mtime_ns))
            os.replace(replacement, path)
        self.changed_during_copy(new_inode)

    def test_a_short_or_missing_copy_fails_the_seed(self):
        self.changed_during_copy(lambda: (self.copy / "release/webagent-v3").write_bytes(b""))
        module.shutil.rmtree(self.copy)
        self.changed_during_copy(lambda: (self.copy / "debug/deps/x-1.d").unlink())

    def test_a_link_anywhere_fails_the_seed(self):
        (self.target / "release/deps/escape").symlink_to("/etc/passwd")
        with self.assertRaisesRegex(ValueError, "symlink"):
            Executor.seed_copy(self.target, self.copy, True)


class SeedIntegrationTests(unittest.TestCase):
    setUp = tse.CacheTests.setUp
    tearDown = tse.CacheTests.tearDown
    candidate = tse.CacheTests.candidate
    output = tse.CacheTests.output
    previous_cargo_cache = tse.CacheTests.previous_cargo_cache
    changed_seed = tse.CacheTests.changed_seed

    def test_stale_folders_are_deleted_from_the_kept_target_and_never_copied(self):
        since = time.time() - 600
        previous, blob, job, _, _ = self.changed_seed({"v3/src/main.rs": "fn main(){3;}"}, started_at=since)
        kept = self.root / "execution" / previous / "output/target"
        (kept.parent / "dependency-metadata.json").write_text(json.dumps({"packages": [], "resolve": {"nodes": []}}))
        folder(kept, "webagent_v3-current", since + 60, size=100)
        old = folder(kept, "webagent_v3-older", since - 86400, size=5000)
        self.assertTrue(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        seed = self.job["cargo_cache_seed"]
        self.assertEqual((1, 5000, "copied"), (seed["stale_incremental_removed"], seed["stale_incremental_bytes"], seed["incremental"]))
        self.assertFalse(old.exists())                                                         # gone from the kept target
        copied = job / "output/target/release/incremental"
        self.assertEqual(["webagent_v3-current"], sorted(p.name for p in copied.iterdir()))

    def test_without_the_job_start_nothing_is_dropped(self):
        previous, blob, job, _, _ = self.changed_seed({"v3/src/main.rs": "fn main(){4;}"})
        kept = self.root / "execution" / previous / "output/target"
        (kept.parent / "dependency-metadata.json").write_text(json.dumps({"packages": [], "resolve": {"nodes": []}}))
        folder(kept, "webagent_v3-current", time.time())
        folder(kept, "webagent_v3-older", time.time() - 86400)
        self.assertTrue(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        self.assertEqual(0, self.job["cargo_cache_seed"]["stale_incremental_removed"])
        self.assertEqual(2, len(list((job / "output/target/release/incremental").iterdir())))

    def test_a_stable_release_copies_no_incremental_state(self):
        since = time.time() - 600
        previous, blob, job, _, _ = self.changed_seed({"v3/src/main.rs": "fn main(){5;}"}, release_mode="stable", started_at=since)
        folder(self.root / "execution" / previous / "output/target", "webagent_v3-current", since + 60)
        self.job["release_mode"] = "stable"
        self.assertTrue(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        self.assertEqual("not_read_stable", self.job["cargo_cache_seed"]["incremental"])
        self.assertFalse((job / "output/target/release/incremental").exists())
        self.assertTrue((job / "output/target/debug/deps/dependency.rlib").is_file())


if __name__ == "__main__":
    unittest.main()
