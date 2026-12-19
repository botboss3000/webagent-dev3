import importlib.util
import os
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("harness_bridge", ROOT / "tools" / "harness-bridge" / "harness-bridge.py")
bridge = importlib.util.module_from_spec(SPEC)
# The bridge reads its user's home at import; the test container's user has no passwd entry.
_HOME = tempfile.mkdtemp()
with mock.patch.dict(os.environ, {"HOME": _HOME}), \
        mock.patch("pwd.getpwuid", return_value=types.SimpleNamespace(pw_dir=_HOME)):
    SPEC.loader.exec_module(bridge)

CALL = {"role": "assistant", "content": "checking",
        "tool_calls": [{"id": "c1", "function": {"name": "build_work", "arguments": "{}"}}]}


class RenderToolNameTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())

    def test_claude_history_names_past_calls_by_their_callable_mcp_name(self):
        shown = bridge.render(CALL, self.folder, full=True, prefix=bridge.CLAUDE_TOOL_PREFIX)
        self.assertIn("→ mcp__harness__build_work({})", shown)
        self.assertNotIn("→ build_work(", shown)

    def test_claude_continued_prompt_uses_the_full_name(self):
        body = {"model": "m", "messages": [{"role": "user", "content": "go"}, CALL]}
        shown = bridge.continued_prompt({"body": body}, 0, self.folder, prefix=bridge.CLAUDE_TOOL_PREFIX)
        self.assertIn("→ mcp__harness__build_work({})", shown)

    def test_other_harnesses_keep_the_bare_name(self):
        self.assertIn("→ build_work({})", bridge.render(CALL, self.folder, full=True))


if __name__ == "__main__":
    unittest.main()
