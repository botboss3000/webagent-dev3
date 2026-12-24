"""The app offers "Run the auditor again" by how the broker's question begins, so both sides must hold the same words."""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class AuditRerunWordsTests(unittest.TestCase):
    def test_the_app_knows_the_brokers_no_verdict_questions(self):
        broker = (ROOT / "build-service/audit.py").read_text()
        app = (ROOT / "crates/modules/administration/host/api/audit_rerun.rs").read_text()
        words = lambda text: re.findall(r'"([^"]+)"', text)
        asked = words(re.search(r"^NO_VERDICT_QUESTIONS = \((.*)\)$", broker, re.M).group(1))
        known = words(re.search(r"const NO_VERDICT: &\[&str\] = &\[(.*?)\];", app, re.S).group(1))
        self.assertEqual(asked, known)
        self.assertEqual(2, len(known))


if __name__ == "__main__":
    unittest.main()
