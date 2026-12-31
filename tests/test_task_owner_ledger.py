import importlib.util
import types
import unittest
from pathlib import Path

PATH = Path(__file__).resolve().parents[1] / "build-service/host.py"
spec = importlib.util.spec_from_file_location("task_owner_ledger_host", PATH)
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)

SID = "feaf04f2-4925-4c64-9097-72acb53fee68"


class SessionNameTests(unittest.TestCase):
    def test_a_task_with_a_session_id_and_no_title_is_never_unknown(self):
        item = {"provenance": {"origin": "webagent", "session_id": SID, "session_name": None}, "summary": "x"}
        self.assertEqual(host.task_session(item), "session feaf04f2")

    def test_a_later_title_reaches_every_task_of_that_session(self):
        work = {"a": {"provenance": {"session_id": SID, "session_name": None}},
                "b": {"provenance": {"session_id": "other", "session_name": "Other"}}}
        changed = host.refresh_session_names(work, SID, "Broker: install side effects")
        self.assertEqual(changed, 1)
        self.assertEqual(host.task_session(work["a"]), "Broker: install side effects")
        self.assertEqual(host.task_session(work["b"]), "Other")
        self.assertEqual(host.refresh_session_names(work, SID, "Broker: install side effects"), 0)


class OwnerHistoryTests(unittest.TestCase):
    def test_begin_and_takeover_are_both_kept(self):
        item = {}
        host.record_owner(item, "begin", {"user_id": "u1", "session_name": "First"}, "s-1", at=1.0)
        host.record_owner(item, "takeover", {"user_id": "u2", "session_name": "Second"}, "s-2",
                          reason="Administrator takeover", at=2.0)
        history = item["owner_history"]
        self.assertEqual([h["event"] for h in history], ["begin", "takeover"])
        self.assertEqual(history[0]["session_id"], "s-1")
        self.assertEqual(history[1], {"event": "takeover", "at": 2.0, "user_id": "u2", "session_id": "s-2",
                                      "session_name": "Second", "reason": "Administrator takeover"})

    def test_history_is_bounded(self):
        item = {}
        for n in range(host.OWNER_HISTORY_LIMIT + 5):
            host.record_owner(item, "takeover", {"user_id": "u"}, "s", at=float(n))
        self.assertEqual(len(item["owner_history"]), host.OWNER_HISTORY_LIMIT)
        # The first owner and the newest changes are kept.
        self.assertEqual(item["owner_history"][0]["at"], 0.0)
        self.assertEqual(item["owner_history"][-1]["at"], float(host.OWNER_HISTORY_LIMIT + 4))


class ReleaseCommitTests(unittest.TestCase):
    def test_status_reads_the_closeout_commit(self):
        self.assertEqual(host.release_commit({"rebuild_closeout": {"commit": "9b37aa23"}}), "9b37aa23")
        self.assertEqual(host.release_commit({"commit": "abc"}), "abc")
        self.assertIsNone(host.release_commit({}))
        self.assertIsNone(host.release_commit(None))


class DraftNoticeTests(unittest.TestCase):
    def test_a_resolved_note_is_not_posted_again(self):
        text = "Automatic: open task x also changes tests/test_build_service.py."
        posted = []

        def notes(label, limit=10, archived=False):
            return {"notes": [{"text": text}] if archived else []}

        board = types.SimpleNamespace(notes=notes, call=posted.append)
        fake = types.SimpleNamespace(scheduler=types.SimpleNamespace(board=board))
        host.Broker._draft_notice(fake, {"task_id": "t"}, text)
        self.assertEqual(posted, [])
        host.Broker._draft_notice(fake, {"task_id": "t"}, text + " Now also README.md.")
        self.assertEqual(len(posted), 1)


class QueueHoldTests(unittest.TestCase):
    def test_tasks_queued_behind_a_reconciled_hold_are_told(self):
        told = []
        fake = types.SimpleNamespace(
            jobs={"h": {"job_id": "h", "task_id": "holder", "status": "completed"},
                  "q": {"job_id": "q", "task_id": "waiter", "status": "queued"},
                  "d": {"job_id": "d", "task_id": "done", "status": "completed"}},
            work={"1": {"task_id": "waiter"}, "2": {"task_id": "done"}, "3": {"task_id": "holder"}},
            _draft_notice=lambda item, text, passive=False: told.append((item["task_id"], text)))
        host.Broker._notify_hold_cleared(fake, fake.jobs["h"], "adopt")
        self.assertEqual([t for t, _ in told], ["waiter"])
        self.assertIn("release h (task holder) cleared (adopt)", told[0][1])


class CheckPlaceTests(unittest.TestCase):
    def take(self, old_tests, new_tests):
        def check(job_id, tests, at):
            return {"job_id": job_id, "operation": "check", "task_id": "t", "user_id": "u", "workspace": "w",
                    "check_task": "python_test", "status": "queued", "created_at": at, "python_test_selection": tests}
        old, new = check("old", old_tests, 1.0), check("new", new_tests, 2.0)
        fake = types.SimpleNamespace(jobs={"old": old, "new": new}, check_runs={}, job_cancellations={},
                                     _save=lambda job: None)
        return host.Broker._take_check_place(fake, new), old

    def test_checks_covering_different_tests_run_side_by_side(self):
        superseded, old = self.take(["tests/a.py"], ["tests/b.py"])
        self.assertEqual(superseded, [])
        self.assertEqual(old["status"], "queued")

    def test_a_repeated_check_still_takes_the_older_ones_place(self):
        superseded, old = self.take(["tests/a.py"], ["tests/a.py"])
        self.assertEqual(superseded, ["old"])
        self.assertEqual(old["phase"], "superseded")


if __name__ == "__main__":
    unittest.main()
