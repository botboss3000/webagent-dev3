"""Both build tools accept exactly the combined-check parts the broker does (12-21: build_release refused compile:core,
which finish if_checked needs)."""
import json
import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "build-service"))
import executor  # noqa: E402


class CheckPartsSchemaTests(unittest.TestCase):
    def test_the_tools_accept_every_compile_part_the_broker_runs(self):
        for tool in ("build_work", "build_release"):
            schema = json.loads((ROOT / "abilities/Administrator/host_admin/tools" / tool / (tool + ".tool.json")).read_text())
            text = json.dumps(schema)
            pattern = re.search(r'"(\^\(dependencies\|compile:[^"]*)"', text).group(1).replace("\\\\", "\\")
            for part in ("dependencies", "compile:default", "compile:live", "compile:core", "compile:stable", "test:storage"):
                self.assertRegex(part, pattern, tool)
                self.assertEqual([part], executor.check_parts([part]))
            self.assertNotRegex("compile:other", pattern, tool)


if __name__ == "__main__":
    unittest.main()
