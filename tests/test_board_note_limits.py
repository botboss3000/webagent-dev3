"""Blocker board limits on the real store in an empty folder: automatic broker notes never use up the
places meant for notes sessions write (seen 12-21: run-activity-suggestions held 19 automatic notes)."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "build-service"
spec = importlib.util.spec_from_file_location("limits_board_host", ROOT / "board_host.py")
board_host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(board_host)
TASK = "run-activity-suggestions"


class BoardNoteLimitTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.now = [1000.0]
        self.board = board_host.Board(Path(self.dir.name) / "board.sqlite", clock=lambda: self.now[0],
                                      limits={"session_notes_per_task": 3, "automatic_notes_per_task": 2, "max_open": 5})
        board_host.handle(self.board, "broker", {"action": "tasks", "live": [{"label": TASK}, {"label": "other-task"}]})

    def test_notes_mask_url_passwords_and_key_blocks(self):
        secret = "fixture" + "-note" + "-value"
        begin, end = "-----BEGIN " + "RSA PRIVATE" + " KEY-----", "-----END " + "RSA PRIVATE" + " KEY-----"
        text = "clone https://u:" + secret + "@example.test/x then " + begin + "\nQUJDREVG\n" + end + " done"
        board_host.handle(self.board, "broker", {"action": "post", "to_task": TASK, "text": text})
        stored = json.dumps(board_host.handle(self.board, "broker", {"action": "list", "task": TASK}))
        self.assertNotIn(secret, stored)
        self.assertNotIn("QUJDREVG", stored)
        self.assertIn("https://" + "u:" + "[redacted]" + "@example.test/x then [redacted private key] done", stored)

    def tearDown(self):
        self.board.db.close()
        self.dir.cleanup()

    def automatic(self, text):
        self.now[0] += 1
        return board_host.handle(self.board, "broker", {"action": "post", "to_task": TASK, "text": text})

    def session(self, text, to=TASK):
        self.now[0] += 1
        return board_host.handle(self.board, "operator", {"action": "post", "origin": "claude-code", "to_task": to,
                                                          "from_task": "other-task", "text": text})

    def open_texts(self):
        return [n["text"] for n in self.board.list({"task": TASK, "limit": 200})["notes"]]

    def test_automatic_notes_keep_only_the_newest_and_never_block_a_session_note(self):
        for index in range(10):
            self.assertTrue(self.automatic(f"Automatic: release {index} changed your crates")["auto"])
        self.assertEqual(self.open_texts(), ["Automatic: release 8 changed your crates", "Automatic: release 9 changed your crates"])
        archived = self.board.list({"task": TASK, "archived": True, "limit": 200})["notes"]
        self.assertEqual({n["removal"] for n in archived}, {"superseded"})
        for index in range(3):
            self.assertFalse(self.session(f"conflict {index}")["auto"])
        self.assertEqual(len(self.open_texts()), 5)

    def test_an_unread_action_note_outlives_a_burst_of_informational_ones(self):
        self.automatic("Automatic: your queued patch no longer fits")
        for index in range(6):
            self.now[0] += 1
            board_host.handle(self.board, "broker", {"action": "post", "to_task": TASK, "passive": True,
                                                     "text": f"Automatic: open task t{index} also changes a.rs"})
        self.assertEqual(self.open_texts(), ["Automatic: your queued patch no longer fits", "Automatic: open task t5 also changes a.rs"])

    def test_a_repeated_automatic_note_replaces_its_older_copy(self):
        self.automatic("Automatic: open task x also changes a.rs")
        self.automatic("Automatic: lost heartbeat")
        self.automatic("Automatic: open task x also changes a.rs")
        self.assertEqual(self.open_texts(), ["Automatic: lost heartbeat", "Automatic: open task x also changes a.rs"])

    def test_session_notes_past_their_limit_are_refused_never_dropped(self):
        for index in range(3):
            self.session(f"conflict {index}")
        with self.assertRaisesRegex(ValueError, "3 open notes from sessions"):
            self.session("one more")
        self.assertEqual(self.open_texts(), ["conflict 0", "conflict 1", "conflict 2"])
        self.automatic("Automatic: still accepted")
        self.assertIn("Automatic: still accepted", self.open_texts())

    def test_board_wide_limit_counts_session_notes(self):
        for index in range(3):
            self.session(f"a {index}")
        for index in range(2):
            self.session(f"b {index}", to="other-task")
        with self.assertRaisesRegex(ValueError, "board is full"):
            self.session("b 2", to="other-task")

    def test_limits_come_from_the_installed_config(self):
        cfg = {"scheduler": {"board": {"session_notes_per_task": 7, "automatic_notes_per_task": 4}}}
        self.assertEqual(board_host.limits(cfg), {"session_notes_per_task": 7, "automatic_notes_per_task": 4})
        self.assertEqual(board_host.limits({}), {})
        defaults = json.loads((ROOT / "scheduler-defaults.json").read_text())["board"]
        self.assertEqual(set(defaults), set(board_host.LIMITS))


if __name__ == "__main__":
    unittest.main()
