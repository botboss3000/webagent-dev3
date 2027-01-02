"""The server browser and the Browser Extension know secret fields by the same file."""
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class SecretFieldsTest(unittest.TestCase):
    def test_one_rule_in_both_browsers(self):
        extension = ROOT / "web/browser-extension/secret.js"
        if not extension.is_file():
            self.skipTest("the page sources are not in this copy")
        worker = ROOT / "crates/modules/worker/src/browser/secret.js"
        self.assertEqual(worker.read_text(), extension.read_text(), "copy web/browser-extension/secret.js to the worker")


if __name__ == "__main__":
    unittest.main()
