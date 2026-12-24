"""#614: walks over live compiler output (sizes, newest mtime, inode lookups) skip a file or folder that vanishes
between listing and stat; other errors still raise, and verifying walks stay strict."""
import shutil
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import test_scheduler_executor as tse

Executor = tse.module.Executor


class VanishingBuildFiles(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp());self.addCleanup(shutil.rmtree, self.root, True)
        self.deps = self.root / "target/release/deps";self.deps.mkdir(parents=True)
        self.kept = self.deps / "libalpha-01.rlib";self.kept.write_bytes(b"a" * 10)
        self.temp = self.deps / "alpha-01.alpha.0.rcgu.o";self.temp.write_bytes(b"o" * 5)

    def vanish(self, gone, error=FileNotFoundError):
        real = Path.lstat
        def lstat(path, *args, **kwargs):
            if path == gone:raise error(2, "gone", str(path))
            return real(path, *args, **kwargs)
        return unittest.mock.patch.object(Path, "lstat", lstat)

    def test_file_vanishing_mid_walk_is_skipped(self):
        with self.vanish(self.temp):
            self.assertEqual(Executor.live_size(self.root.rglob("*"), Path.is_file), 10)
            self.assertEqual(Executor.newest_mtime_ns(self.root / "target"), self.kept.stat().st_mtime_ns)
            self.assertEqual(list(Executor.inode_map(self.deps).values()), [self.kept])

    def test_folder_vanishing_mid_walk_is_skipped(self):
        listed = list(self.root.rglob("*"));shutil.rmtree(self.deps)
        self.assertEqual(Executor.live_size(listed, Path.is_file), 0)
        self.assertEqual(Executor.inode_map(self.deps), {})
        with unittest.mock.patch.object(Path, "rglob", lambda self, pattern: iter(listed)):
            self.assertEqual(Executor.newest_mtime_ns(self.root / "target"), 0)

    def test_permission_error_still_raises(self):
        with self.vanish(self.temp, PermissionError):
            with self.assertRaises(PermissionError):Executor.live_size(self.root.rglob("*"), Path.is_file)
            with self.assertRaises(PermissionError):Executor.inode_map(self.deps)

    def test_verified_copy_missing_file_still_fails(self):
        real = shutil.copytree
        calls = []
        def copy_then_lose(source, destination, *args, **kwargs):
            outer = not calls;calls.append(source);result = real(source, destination, *args, **kwargs)
            if outer:(Path(destination) / "release/deps" / self.kept.name).unlink()
            return result
        with unittest.mock.patch.object(shutil, "copytree", copy_then_lose):
            with self.assertRaisesRegex(ValueError, "changed during copy"):
                Executor.seed_copy(self.root / "target", self.root / "copy", True)

    def uplifted(self):
        """target/release/alpha, a hard link of deps/alpha-01, with dep-info for two alpha units and a message file."""
        import json, os
        target = self.root / "target";real = self.deps / "alpha-01";real.write_bytes(b"x")
        os.link(real, target / "release/alpha")
        for unit in ("alpha-01.d", "alpha-02.d"):(self.deps / unit).write_text("x: src/lib.rs\n")
        messages = self.root / "messages.json"
        messages.write_text(json.dumps({"reason": "compiler-artifact", "target": {"name": "alpha", "kind": ["bin"]},
            "fresh": False, "filenames": ["/output/target/release/alpha"]}) + "\n")
        return target, real, messages

    def test_message_units_vanished_link_reads_every_crate_unit(self):
        target, real, messages = self.uplifted()
        self.assertEqual(Executor.message_units(target, [messages]), {self.deps / "alpha-01.d"})
        with self.vanish(real):
            units = Executor.message_units(target, [messages])
        self.assertIn(self.deps / "alpha-01.d", units)
        self.assertEqual(units, {self.deps / "alpha-01.d", self.deps / "alpha-02.d"})

    def test_check_infos_vanished_real_output_raises_temporary_skipped(self):
        target, real, messages = self.uplifted()
        with self.vanish(self.temp):
            self.assertEqual(Executor.warm_check_infos(target, messages, fresh=False), {self.deps / "alpha-01.d"})
        with self.vanish(real), self.assertRaises(FileNotFoundError):
            Executor.warm_check_infos(target, messages, fresh=False)


if __name__ == "__main__":
    unittest.main()


class TemporaryNameRuleTests(unittest.TestCase):
    """Only rustc's own temporaries (6 random characters after rmeta/rustc) count; a crate named rustc_* does not."""

    def test_rule(self):
        import re as _re
        pattern = r"\.rcgu\.o$|\.tmp$|^(?:rmeta|rustc)[A-Za-z0-9]{6}$"
        source = (Path(__file__).resolve().parents[1] / "build-service" / "executor.py").read_text()
        self.assertIn('r"' + pattern + '"', source, "executor.py inode_map uses this rule")
        rule = _re.compile(pattern)
        for name in ("x-1.a.rcgu.o", "f.tmp", "rmetaAb12Cd", "rustcZZ9x0q"):
            self.assertTrue(rule.search(name), name)
        for name in ("rustc_foo-0123abcd", "rmeta_tool-9f", "librustc_x-1.rlib", "rustcAb12Cd7"):
            self.assertFalse(rule.search(name), name)
