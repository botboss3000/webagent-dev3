import hashlib
import importlib.util
import os
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("harness_bridge_update", ROOT / "tools" / "harness-bridge" / "harness-bridge.py")
bridge = importlib.util.module_from_spec(SPEC)
# The bridge reads its user's home at import; the test container's user has no passwd entry.
_HOME = tempfile.mkdtemp()
with mock.patch.dict(os.environ, {"HOME": _HOME}), \
        mock.patch("pwd.getpwuid", return_value=types.SimpleNamespace(pw_dir=_HOME)):
    SPEC.loader.exec_module(bridge)

OLD = b"print('old')\n"
NEW = b"print('new')\n"


def sha(data):
    return hashlib.sha256(data).hexdigest()


class SelfUpdateTests(unittest.TestCase):
    def setUp(self):
        self.target = Path(tempfile.mkdtemp()) / "harness-bridge.py"
        self.target.write_bytes(OLD)
        self.restarts = []
        bridge.IN_FLIGHT[0] = 0

    def update(self, served):
        return bridge.self_update(served, self.target, sha(OLD), lambda: self.restarts.append(1))

    def test_the_same_bridge_changes_nothing(self):
        self.assertEqual(self.update(OLD), "current")
        self.assertEqual(self.target.read_bytes(), OLD)
        self.assertEqual(self.restarts, [])

    def test_a_served_file_that_does_not_compile_is_never_installed(self):
        self.assertEqual(self.update(b"def (:\n"), "invalid")
        self.assertEqual(self.target.read_bytes(), OLD)
        self.assertEqual(self.restarts, [])

    def test_a_call_in_flight_installs_but_holds_the_restart(self):
        bridge.track(1)
        self.assertEqual(self.update(NEW), "waiting")
        self.assertEqual(self.target.read_bytes(), NEW)
        self.assertEqual(self.restarts, [])
        bridge.track(-1)
        self.assertEqual(self.update(NEW), "restarted")
        self.assertEqual(self.restarts, [1])

    def test_an_idle_bridge_installs_and_restarts(self):
        self.assertEqual(self.update(NEW), "restarted")
        self.assertEqual(self.target.read_bytes(), NEW)
        self.assertEqual(self.restarts, [1])


if __name__ == "__main__":
    unittest.main()
