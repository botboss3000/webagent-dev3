"""The boot host keeps exactly the artifact bytes it checked (#479): a real publication on the disk."""
import hashlib
import json
import os
import stat
import sys
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "build-service"))
import boot_host
GOOD = b"checked artifact"


class BootArtifactTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(os.path.realpath(temporary.name))
        revision = str(uuid.uuid4())
        release = root / "jobs/ui-assets" / revision
        package = release / "v3/plugins/engine/boot-supervisor"
        (package / "artifact").mkdir(parents=True)
        (root / "jobs/ui-assets/current").symlink_to(release)
        self.binary = package / "artifact/webagent-boot-service"
        self.binary.write_bytes(GOOD)
        self.digest = hashlib.sha256(GOOD).hexdigest()
        descriptor = {"executable": "artifact/webagent-boot-service", "implementation_version": "0.1.0", "artifact_sha256": self.digest}
        (package / "component.json").write_text(json.dumps(descriptor))
        (package.parent / "catalog.json").write_text(json.dumps({"schema_version": 1, "revision": revision, "withdrawn": [], "components": [
            {"id": "boot-supervisor", "artifact_sha256": self.digest,
             "descriptor_sha256": hashlib.sha256((package / "component.json").read_bytes()).hexdigest()}]}))
        controls = root / "code/config/engine/engine-components.json"
        controls.parent.mkdir(parents=True)
        controls.write_text(json.dumps({"revision": 1, "disabled": []}))
        self.home = root / "home"
        self.home.mkdir()
        self.secret = root / "secret"
        self.secret.write_bytes(b"root only")
        self.engine = boot_host.Engine({"state_root": str(root / "jobs"), "checkout_root": str(root / "code")}, self.home)
        known = mock.patch.object(boot_host.engine_components, "descriptor", lambda path: json.loads(path.read_bytes()))
        known.start()
        self.addCleanup(known.stop)
        self.target = self.home / ("artifact-" + self.digest)

    def adopt(self, error=ValueError, reason="Boot metadata bounds"):
        """By default adoption goes as far as the launcher's receipt, which this fixture has not."""
        with self.assertRaisesRegex(error, reason):
            self.engine.adopt()

    def kept(self):
        return sorted(p.name for p in self.home.iterdir())

    def left_open(self):
        """This fixture's files still open in this process (a plain count also saw other tests' threads, 12-25)."""
        found = []
        for handle in os.listdir("/proc/self/fd"):
            try:
                found.append(os.readlink("/proc/self/fd/" + handle))
            except FileNotFoundError:
                pass  # another thread closed it meanwhile
        return [path for path in found if path.startswith(str(self.home.parent))]

    def test_the_checked_bytes_are_kept_whole_and_executable(self):
        self.adopt()
        self.assertEqual([self.target.name], self.kept())
        self.assertEqual((GOOD, 0o555), (self.target.read_bytes(), stat.S_IMODE(self.target.stat().st_mode)))

    def test_an_artifact_swapped_after_the_check_is_never_copied(self):
        # Before the fix the second read followed the swapped link and left the root-only bytes readable for everyone.
        real = hashlib.sha256
        def then_swapped(data=b""):
            if data == GOOD and not self.binary.is_symlink():
                self.binary.unlink()
                self.binary.symlink_to(self.secret)
            return real(data)
        with mock.patch.object(boot_host.hashlib, "sha256", then_swapped):
            self.adopt()
        self.assertEqual([self.target.name], self.kept())
        self.assertEqual(GOOD, self.target.read_bytes())

    def test_links_pipes_and_other_bytes_leave_nothing_behind(self):
        def link():
            self.binary.symlink_to(self.secret)
        def folder():
            self.binary.parent.rmdir()
            other = self.home.parent / "other"
            other.mkdir()
            (other / self.binary.name).write_bytes(GOOD)
            self.binary.parent.symlink_to(other)
        for name, plant in {"link": link, "pipe": lambda: os.mkfifo(self.binary), "changed": lambda: self.binary.write_bytes(b"other"),
                            "missing": lambda: None, "folder at the name": self.binary.mkdir, "folder link": folder}.items():
            with self.subTest(name):
                self.binary.rmdir() if self.binary.is_dir() and not self.binary.is_symlink() else self.binary.unlink(missing_ok=True)
                plant()
                self.adopt(reason="Boot artifact identity|Boot publication changed")
                self.assertEqual([], self.kept())
                self.assertEqual([], self.left_open())  # it is tried again every 30 s

    def test_a_copy_nobody_may_run_is_written_again(self):
        self.target.write_bytes(GOOD)
        self.target.chmod(0o600)  # the older code stopped between writing and setting the mode
        self.adopt()
        self.assertEqual(0o555, stat.S_IMODE(self.target.stat().st_mode))

    def test_a_damaged_kept_copy_is_written_again_from_checked_bytes(self):
        self.target.write_bytes(b"")  # a power cut left it empty: the boot host refused it for good
        self.adopt()
        self.assertEqual(GOOD, self.target.read_bytes())

    def test_a_copy_that_cannot_be_finished_is_removed(self):
        with mock.patch.object(boot_host.os, "fsync", side_effect=OSError(28, "No space left on device")):
            self.adopt(OSError, "No space left")
        self.assertEqual([], self.kept())


if __name__ == "__main__":
    unittest.main()
