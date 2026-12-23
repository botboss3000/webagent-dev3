"""12-21 group J: preflight parses its archives before the broker lock; the locked part finds them cached by hash."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import uuid

import test_admin_build as fixtures

host = fixtures.host
release = host.release


def blob(text):
    """A valid build context whose README differs per text."""
    files = release.entries(fixtures.context(), host.context_digest)
    files["v3/README.md"] = (0o644, text.encode())
    return release.archive(files, host.context_digest)


class EntriesCacheTests(unittest.TestCase):
    def test_the_same_bytes_are_parsed_once_and_changed_bytes_again_and_callers_get_their_own_dict(self):
        first, second = blob("one"), blob("two")
        release._ENTRIES.clear()
        with patch.object(release.tarfile, "open", wraps=release.tarfile.open) as opened:
            a = release.entries(first, host.context_digest)
            a["v3/extra"] = (0o644, b"mine")
            b = release.entries(first, host.context_digest)
            self.assertEqual(opened.call_count, 1)
            self.assertNotIn("v3/extra", b)
            self.assertEqual(release.entries(second, host.context_digest)["v3/README.md"][1], b"two")
            self.assertEqual(opened.call_count, 2)
        for n in range(6):
            release.entries(blob("n%d" % n), host.context_digest)
        self.assertLessEqual(len(release._ENTRIES), 4)


class PrewarmTests(unittest.TestCase):
    def test_a_preflight_parses_base_task_live_and_candidate_before_taking_the_lock(self):
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job_id = str(uuid.uuid4()); folder = broker.state / job_id; folder.mkdir(parents=True)
            base, task, live = blob("base"), blob("task"), blob("base")
            (folder / "base.tar").write_bytes(base); (folder / "task.tar").write_bytes(task)
            broker.jobs[job_id] = {"job_id": job_id, "status": "failed", "created_at": 1}
            broker.work["k" * 64] = {"key": "k" * 64, "task_id": "warm-task", "mode": "isolated", "job_id": job_id, "status": "open",
                                     "user_id": "u", "workspace": str(uuid.uuid4())}
            release._ENTRIES.clear()
            seen = []
            def locked(request):
                seen.append((broker.lock.holder_ident, len(release._ENTRIES)))
                return {}
            with patch.object(broker, "_current_release_blob", return_value=live), patch.object(broker, "_handle", side_effect=locked):
                broker.handle({"name": "v3_build_work", "arguments": {"action": "preflight", "task_id": "warm-task"}})
            self.assertEqual(seen, [(None, 2)])  # base (== live) and task, before _handle and without the lock
            with patch.object(release.tarfile, "open", side_effect=AssertionError("parsed under the lock")):
                for warmed in (base, task, live):
                    release.entries(warmed, host.context_digest)
            # Any other request is not touched, and a failure inside the warm-up never reaches the caller.
            with patch.object(broker, "_handle", return_value={"ok": 1}), patch.object(release, "snapshot", side_effect=OSError("gone")):
                self.assertEqual(broker.handle({"name": "v3_build_work", "arguments": {"action": "status"}}), {"ok": 1})
                broker.work["k" * 64].update(job_id=None)
                self.assertEqual(broker.handle({"name": "v3_build_work", "arguments": {"action": "preflight", "task_id": "warm-task"}}), {"ok": 1})


class PlanArchivesTests(unittest.TestCase):
    def test_the_plans_docs_indexed_candidate_and_base_stay_parsed_for_the_locked_preflight(self):
        """12-21 group L: _release_plan's generic_package_path parsed the docs-indexed candidate under the lock (4-8 s)."""
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            job_id = str(uuid.uuid4()); folder = broker.state / job_id; folder.mkdir(parents=True)
            base = fixtures.context(extra={"v3/docs/index.md": "stale\n"})
            task = fixtures.context(extra={"v3/docs/index.md": "stale\n", "v3/docs/alpha.md": "# Alpha\n\nStatus: planned\n"})
            live = fixtures.context("two", extra={"v3/docs/index.md": "stale\n"})
            (folder / "base.tar").write_bytes(base); (folder / "task.tar").write_bytes(task)
            broker.jobs[job_id] = {"job_id": job_id, "status": "failed", "created_at": 1}
            broker.work["k" * 64] = {"key": "k" * 64, "task_id": "plan-task", "mode": "isolated", "job_id": job_id, "status": "open",
                                     "user_id": "u", "workspace": str(uuid.uuid4())}
            release._ENTRIES.clear()
            with patch.object(broker, "_current_release_blob", return_value=live), patch.object(broker, "_handle", return_value={}):
                broker.handle({"name": "v3_build_work", "arguments": {"action": "preflight", "task_id": "plan-task"}})
            merged, changed = release.candidate(base, task, live, host.context_digest, allow_empty=True)
            indexed = host.Broker._docs_index_candidate(broker, merged, changed)[0]
            self.assertNotEqual(indexed, merged)  # the docs index was regenerated: other bytes than the merge
            with patch.object(release.tarfile, "open", side_effect=AssertionError("parsed under the lock")):
                for warmed in (indexed, base):
                    release.entries(warmed, host.context_digest)


if __name__ == "__main__":
    unittest.main()


class InstallConflictAfterLockTests(unittest.TestCase):
    def test_install_conflict_advice_is_read_after_the_lock_and_only_for_broker_installs(self):
        """12-23: lifecycle's install-conflict advice held the broker lock up to 2.9 s; it reads no broker memory."""
        with tempfile.TemporaryDirectory() as temp:
            broker = host.Broker(Path(temp) / "jobs", fixtures.FakeRunner())
            held = []
            def conflict(key):
                held.append((key, broker.lock.holder_ident))
                return {"stale": ["host.py"], "stacks_on": None}
            reply = {"task_id": "t", "tree_hash": "a" * 64, "release_plan": {"broker_install_required": True}}
            request = {"name": "v3_build_work", "arguments": {"action": "preflight", "task_id": "install-task"}}
            with patch.object(broker, "_handle", return_value=dict(reply)), patch.object(broker, "_install_conflict", side_effect=conflict), \
                    patch.object(broker, "_preflight_prewarm"):
                result = broker.handle(request)
                self.assertEqual(result["install_conflict"], {"stale": ["host.py"], "stacks_on": None})
                self.assertEqual(held, [("a" * 64, None)])  # computed without the broker lock
                # No advice for other releases, other actions, or an empty conflict.
                broker._handle.return_value = {**reply, "release_plan": {"broker_install_required": False}}
                self.assertNotIn("install_conflict", broker.handle(request))
                broker._handle.return_value = dict(reply)
                self.assertNotIn("install_conflict", broker.handle({**request, "arguments": {"action": "status", "task_id": "install-task"}}))
                broker._install_conflict.side_effect = lambda key: {"stale": [], "stacks_on": None}
                self.assertNotIn("install_conflict", broker.handle(request))
            self.assertEqual(len(held), 1)
