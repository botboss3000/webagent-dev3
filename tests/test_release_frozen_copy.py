"""Release-copy transforms on a real frozen copy (files 0444, folders 0555, as the broker serves a release).

12-19: release.unstamp_web_tree passed its unit test on writable temporary files, but the UI-test mount copy of a frozen
release is read-only, so every session's UI stage failed with Errno 13. These tests run each transform that reads or
copies a release (stamp_web_assets, unstamp_web_tree, ui_test_mount, stage_assets) against such a copy."""
import importlib.util
import io
import os
import shutil
import stat
import tarfile
import tempfile
import unittest
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("frozen_copy_release", ROOT / "build-service/release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
NONE = lambda _: None
SOURCE = {"v3/brand/brand.json": "{}\n",
          "v3/web/index.html": '<script type="module" src="/web/shell/app.js?v=dev"></script>',
          "v3/web/shell/app.js": "import { v } from './version.js';\nimport { t } from '../tools/tool.js';\nexport const app = v + t;\n",
          "v3/web/shell/version.js": "export const WEB_ASSET_VERSION = 'dev';\nexport const v = 1;\n",
          "v3/web/tools/tool.js": "export const t = 2;\n",
          "v3/web/vendor/lib.js": "import './x.js';\n",
          "v3/ui/app.js": "console.log('ui');\n"}


def blob(files):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w") as archive:
        for name, body in files.items():
            data = body.encode()
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), 0o644
            archive.addfile(info, io.BytesIO(data))
    return stream.getvalue()


def freeze(root):
    """The broker's serve modes on a release copy, with folders read-only too."""
    for path in [root, *root.rglob("*")]:
        path.chmod(0o555 if path.is_dir() else (0o555 if path.stat().st_mode & 0o111 else 0o444))


def thaw(root):
    for path in [root, *root.rglob("*")]:
        if path.is_dir() and not path.is_symlink():
            path.chmod(0o755)


def modes_and_bytes(root):
    return {p.relative_to(root).as_posix(): (stat.S_IMODE(p.stat().st_mode), p.read_bytes() if p.is_file() else None)
            for p in sorted([root, *root.rglob("*")])}


@unittest.skipIf(os.geteuid() == 0, "root ignores file modes, so a read-only copy proves nothing")
class FrozenCopyTests(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: (thaw(self.temp), shutil.rmtree(self.temp)))
        self.frozen = self.temp / "release"
        release.extract(self.frozen, release.archive(release.stamp_web_assets(release.entries(blob(SOURCE), NONE)), NONE), NONE)
        freeze(self.frozen)
        self.before = modes_and_bytes(self.frozen)

    def test_the_copy_is_really_read_only(self):
        with self.assertRaises(PermissionError):
            (self.frozen / "v3/web/shell/app.js").write_text("x")
        with self.assertRaises(PermissionError):
            (self.frozen / "v3/web/new.js").write_text("x")

    def test_stamping_reads_a_frozen_copy_without_touching_it(self):
        files = release.entries(release.snapshot(self.frozen, ("v3",), NONE), NONE)
        self.assertEqual(files["v3/web/shell/app.js"][0], 0o444)
        stamped = release.stamp_web_assets(files)
        version = release._WEB_VERSION.search(stamped["v3/web/shell/version.js"][1]).group(0)
        self.assertNotIn(b"'dev'", version)
        self.assertIn(b"./version.js?v=", stamped["v3/web/shell/app.js"][1])
        # Modes pass through as read; the frozen copy itself is unchanged.
        self.assertEqual(stamped["v3/web/shell/app.js"][0], 0o444)
        self.assertEqual(modes_and_bytes(self.frozen), self.before)

    def test_unstamping_a_copy_of_a_frozen_release_keeps_its_modes(self):
        copy = self.temp / "copy"
        shutil.copytree(self.frozen, copy, symlinks=True)
        self.assertEqual(stat.S_IMODE((copy / "v3/web/shell/app.js").stat().st_mode), 0o444)
        self.assertEqual(stat.S_IMODE((copy / "v3/web/shell").stat().st_mode), 0o555)
        release.unstamp_web_tree(copy / "v3/web")
        self.assertEqual((copy / "v3/web/shell/app.js").read_text(), SOURCE["v3/web/shell/app.js"])
        self.assertIn("'dev'", (copy / "v3/web/shell/version.js").read_text())
        self.assertEqual(stat.S_IMODE((copy / "v3/web/shell/app.js").stat().st_mode), 0o444)
        self.assertEqual(modes_and_bytes(self.frozen), self.before)

    def test_the_ui_test_mount_is_made_from_a_frozen_release(self):
        mount = release.ui_test_mount(self.frozen, self.temp / "mounts", "// tracer\n")
        self.assertEqual((mount / "v3/web/shell/app.js").read_text(), SOURCE["v3/web/shell/app.js"])
        self.assertEqual((mount / "v3/ui/app.js").read_text(), SOURCE["v3/ui/app.js"])
        self.assertEqual((mount / "v3/brand/brand.json").read_text(), SOURCE["v3/brand/brand.json"])
        self.assertTrue(all(stat.S_IMODE(p.stat().st_mode) == 0o755 for p in [mount, *mount.rglob("*")] if p.is_dir()))
        self.assertEqual(stat.S_IMODE((mount / ".ui-trace.cjs").stat().st_mode), 0o644)
        self.assertEqual(modes_and_bytes(self.frozen), self.before)
        command = release.ui_test_command(mount, "sha256:" + "e" * 64, 1100, 1100, ["a b"], ["v3/web/x.test.mjs"])
        self.assertIn("type=bind,src=" + str(mount) + ",dst=/candidate,readonly", command)
        self.assertEqual(command[-2:], ["--test-name-pattern=^a\\ b$", "/candidate/v3/web/x.test.mjs"])

    def test_staging_into_a_frozen_asset_root_and_restaging_a_frozen_release(self):
        assets = self.temp / "assets"
        job = str(uuid.uuid4())
        first = release.stage_assets(assets, job, blob(SOURCE), NONE)
        self.assertIn(b"?v=", (first / "v3/web/shell/app.js").read_bytes())
        # The broker serves it read-only (Runner.readable_assets) and keeps the releases folder.
        freeze(first)
        (assets / "releases").chmod(0o555)
        # A second release stages beside it while that one is frozen.
        (assets / "releases").chmod(0o755)
        second = release.stage_assets(assets, str(uuid.uuid4()), blob(SOURCE), NONE)
        self.assertEqual((second / "v3/web/shell/app.js").read_bytes(), (first / "v3/web/shell/app.js").read_bytes())
        # A resumed release stages the same job again over its frozen folder: the same bytes are accepted.
        self.assertEqual(release.stage_assets(assets, job, blob(SOURCE), NONE), first)
        changed = dict(SOURCE, **{"v3/web/tools/tool.js": "export const t = 3;\n"})
        with self.assertRaisesRegex(ValueError, "frozen UI asset release changed"):
            release.stage_assets(assets, job, blob(changed), NONE)


class NotRootTests(unittest.TestCase):
    """FrozenCopyTests skip as root, where file modes prove nothing. The broker's Python check (host.py
    python_test_check) runs them as the app user, never root; this keeps that from changing unnoticed."""
    def test_the_broker_runs_python_tests_as_the_app_user(self):
        source = (ROOT / "build-service/host.py").read_text()
        check = source[source.index("    def _python_test_argv("):]
        check = check[:check.index("\n    def python_test_check(", 10)]
        self.assertEqual(source.count("self._python_test_argv"), 2)  # the run itself and the record of how it runs
        self.assertIn('"--user", str(CONFIG["app_uid"]) + ":" + str(CONFIG["app_gid"])', check)


if __name__ == "__main__":
    unittest.main()
