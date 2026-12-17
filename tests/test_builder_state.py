"""A builder chat's state, reported through board note delivery, makes its task unattended or Permanently parked."""
import unittest
from types import SimpleNamespace

import test_admin_build as fixtures

Scheduler = fixtures.host.scheduler_module.Scheduler
NOW = 10_000.0
SCOPES = ["path:build-service/host.py", "path:docs/a.md"]


class Store:
    """The claim store holding one orphaned task's claims; records what is released."""
    def __init__(self):
        self.value = {"id": "k", "owner": "o", "revision": 3, "epoch": 1, "state": "orphaned",
                      "scopes": list(SCOPES), "requested": []}
        self.released = []

    def get(self, key):
        if key != "k":
            raise ValueError("unknown")
        return self.value

    def clock(self):
        return NOW

    def release_scopes(self, *args):
        self.released.append(args[4])


def scheduler(outcome, delivered_at, jobs=()):
    """A scheduler stand-in whose one task's orphan note was delivered with this outcome."""
    item = {"mode": "isolated", "key": "k", "task_id": "t1",
            "orphan_notice": {"posted_at": NOW - 5000, "scopes": SCOPES, "text": "N"}}
    board = SimpleNamespace(
        notes=lambda task, limit: {"notes": [{"text": "N", "outcome": outcome, "delivered_at": delivered_at}]},
        call=lambda request: {})
    return SimpleNamespace(
        store=Store(), broker=SimpleNamespace(work={"k": item}, _save_work=lambda: None), board=board,
        board_owner=lambda item: {"owner_kind": "app"}, task_jobs=lambda item: list(jobs),
        notify_waiters=lambda *args: None, ORPHAN_GRACE=300, failure_grace=900), item


class BuilderStateTests(unittest.TestCase):
    def test_deleted_archived_or_gone_chat_parks_the_task_for_good_at_once(self):
        for outcome in ("deleted", "archived", "gone"):
            fake, item = scheduler(outcome, NOW - 1)
            Scheduler.release_orphan_claims(fake)
            self.assertEqual(fake.store.released, [SCOPES], outcome)
            self.assertEqual(item["builder_state"]["state"], "permanently_parked")

    def test_stopped_chat_is_unattended_only_after_park_after_minutes(self):
        fake, item = scheduler("stopped", NOW - 899)
        Scheduler.release_orphan_claims(fake)
        self.assertEqual(fake.store.released, [])
        self.assertNotIn("builder_state", item)
        fake, item = scheduler("stopped", NOW - 901)
        Scheduler.release_orphan_claims(fake)
        self.assertEqual(fake.store.released, [SCOPES])
        self.assertEqual(item["builder_state"]["state"], "unattended")

    def test_a_parked_release_keeps_its_claims(self):
        fake, item = scheduler("deleted", NOW - 1, jobs=[{"status": "parked", "created_at": NOW - 10}])
        Scheduler.release_orphan_claims(fake)
        self.assertEqual(fake.store.released, [])
        self.assertNotIn("builder_state", item)


class FinishArgumentTests(unittest.TestCase):
    """build_work finish accepts the user requests it delivers and its stage of a staged plan."""
    def setUp(self):
        import tempfile, time, uuid
        from pathlib import Path
        self.temporary = tempfile.TemporaryDirectory()
        runner = fixtures.FakeRunner(); runner.blob = fixtures.context()
        self.broker = fixtures.host.Broker(Path(self.temporary.name) / "jobs", runner)
        self.trusted = {"user_id": "codex-local", "session_id": str(uuid.uuid4()), "local_caller": True,
                        "lease_until": time.time() + 120, "access_fingerprint": "f" * 64}

    def tearDown(self):
        self.broker.shutdown(); self.temporary.cleanup()

    def test_finish_with_requests_and_part_gets_past_the_argument_check(self):
        arguments = {"action": "finish", "task_id": "no-such-task", "expected_inputs_sha256": "0" * 64,
                     "requests": ["u1"], "part": "R2 of 3"}
        try:
            outcome = self.broker.handle({"name": "build_work", "arguments": arguments, "trusted": self.trusted,
                                          "workspace": self.trusted["session_id"]})
        except Exception as error:
            outcome = error
        self.assertNotIn("unsupported build_work argument", str(outcome))


if __name__ == "__main__":
    unittest.main()
