"""Broker install lineage when the same release is installed twice (12-21, group D: a second install copied the new
retention.py the first one's installer did not; it recorded itself as its own previous release, and the revert chain
lost e4b7985a)."""
import importlib.util
import io
import shutil
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("install_reinstall_lifecycle", ROOT / "build-service/lifecycle.py")
lifecycle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lifecycle)


class SameReleaseReinstallTests(unittest.TestCase):
    def tree(self, root):
        tree = root / ("a" * 64)
        code = tree / "v3/build-service"
        code.mkdir(parents=True)
        (code / "host.py").write_bytes(b"new\n")
        with tarfile.open(tree / "baseline.tar", "w") as archive:
            body = b"old\n"
            info = tarfile.TarInfo("v3/build-service/host.py")
            info.size = len(body)
            archive.addfile(info, io.BytesIO(body))
        return tree

    def test_a_second_install_of_the_same_release_keeps_the_release_it_first_went_over(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        tree = self.tree(root)
        lifecycle.record_lineage(root, tree, "r1", previous="r0")
        lifecycle.record_lineage(root, tree, "r1", previous="r1")
        lineage = lifecycle.read_lineage(root)
        self.assertEqual([(e["release"], e["previous"]) for e in lineage], [("r1", "r0")])
        tasks = {tree.name: ("task-d", "releasing")}
        chain = lifecycle.install_chain(lineage, "r1", tasks)
        self.assertEqual([(e["release"], e["previous"]) for e, _ in chain], [("r1", "r0")])

    def test_a_different_release_still_records_the_running_one(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        tree = self.tree(root)
        lifecycle.record_lineage(root, tree, "r1", previous="r0")
        lifecycle.record_lineage(root, tree, "r2", previous="r1")
        self.assertEqual([e["previous"] for e in lifecycle.read_lineage(root)], ["r0", "r1"])


if __name__ == "__main__":
    unittest.main()
