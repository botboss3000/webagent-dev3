"""Skipping identical passed test executables must never skip a test whose runtime inputs changed."""
import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("executor_under_test", ROOT / "build-service" / "executor.py")
executor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(executor)
digest = executor.Executor.runtime_inputs_digest


class RuntimeInputsDigestTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.root = Path(self.folder.name)
        for name, text in {"crates/a/src/lib.rs": "fn a() {}", "src/main.rs": "fn main() {}",
                           "live-files.json": "{}", "abilities/x/adapter.rs": "fn x() {}",
                           "ui/app.css": "a{}"}.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text)
        self.before = digest(self.root)

    def tearDown(self):
        self.folder.cleanup()

    def test_files_tests_read_at_runtime_change_it(self):
        """Rust sources too (#871): a guard test reads other crates' sources while its own program stays the same."""
        for name in ["crates/a/src/lib.rs", "src/main.rs", "live-files.json", "abilities/x/adapter.rs", "ui/app.css"]:
            original = (self.root / name).read_text()
            (self.root / name).write_text(original + " ")
            self.assertNotEqual(digest(self.root), self.before, name)
            (self.root / name).write_text(original)
        (self.root / "docs.md").write_text("new")
        self.assertNotEqual(digest(self.root), self.before)


if __name__ == "__main__":
    unittest.main()
