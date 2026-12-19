import importlib.util
import tempfile
import types
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "build-service"


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, ROOT / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


board_host = load("passive_board_host", "board_host.py")
host = load("passive_host", "host.py")


class PassiveBoardNoteTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.board = board_host.Board(Path(self.dir.name) / "board.db")
        board_host.handle(self.board, "broker", {"action": "tasks", "live": [
            {"label": "app-task-1", "owner_kind": "app", "owner_session": "sess-1"}]})

    def tearDown(self):
        self.board.db.close()
        self.dir.cleanup()

    def test_a_passive_note_is_listed_but_never_delivered_as_a_wake(self):
        passive = board_host.handle(self.board, "broker", {"action": "post", "author": "broker", "verified": True,
                                                           "to_task": "app-task-1", "text": "also changes x", "passive": True})
        active = board_host.handle(self.board, "broker", {"action": "post", "author": "broker", "verified": True,
                                                          "to_task": "app-task-1", "text": "same lines conflict"})
        waiting = board_host.handle(self.board, "app", {"action": "undelivered", "user": "admin"})["notes"]
        self.assertEqual([n["id"] for n in waiting], [active["id"]])
        listed = board_host.handle(self.board, "operator", {"action": "list", "task": "app-task-1"})["notes"]
        self.assertEqual({n["id"]: n["passive"] for n in listed}, {passive["id"]: True, active["id"]: False})

    def test_only_the_broker_posts_passive_notes(self):
        note = board_host.handle(self.board, "operator", {"action": "post", "to_task": "app-task-1",
                                                          "text": "please release", "passive": True})
        self.assertFalse(note["passive"])
        waiting = board_host.handle(self.board, "app", {"action": "undelivered", "user": "admin"})["notes"]
        self.assertEqual([n["id"] for n in waiting], [note["id"]])


class OverlapNoticeTests(unittest.TestCase):
    def test_draft_notice_posts_passive_when_asked(self):
        posted = []
        board = types.SimpleNamespace(notes=lambda *a, **k: {"notes": []}, call=posted.append)
        fake = types.SimpleNamespace(scheduler=types.SimpleNamespace(board=board))
        host.Broker._draft_notice(fake, {"task_id": "t"}, "Automatic: open task x also changes a.py.", passive=True)
        host.Broker._draft_notice(fake, {"task_id": "t"}, "Automatic: same lines.")
        self.assertEqual([p.get("passive", False) for p in posted], [True, False])


if __name__ == "__main__":
    unittest.main()
