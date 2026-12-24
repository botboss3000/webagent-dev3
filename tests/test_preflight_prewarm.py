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



class PlanResultsTests(unittest.TestCase):
    """12-23: release plans computed before the broker lock are reused only on identical inputs."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.broker = host.Broker(Path(self.temp.name) / "jobs", fixtures.FakeRunner())
        self.api = {"Id": "c1", "State": {"StartedAt": "t1"}}
        self.loop = {"Id": "l1", "State": {"StartedAt": "t1"}}
        self.asset = "job-1"
        self.broker.runner.live_identities = lambda: tuple(c["Id"] + c["State"]["StartedAt"] for c in (self.api, self.loop))
        self.broker.runner.current_asset_id = lambda: self.asset
        self.plans = []
        self.broker._release_plan = lambda *a: self.plans.append(a) or {"operation": "ui_deploy", "changed_paths": list(a[0])}

    def plan(self, changed=("v3/README.md",), current=("v3/README.md",), candidate=None, base=None, trusted=None):
        return self.broker._cached_release_plan(list(changed), list(current), candidate or blob("c"), base or blob("b"),
                                                trusted or {"user_id": "u", "session_id": "s", "local_caller": True})

    def test_the_cache_is_bounded_ages_out_and_hands_out_copies(self):
        cache = host.ResultCache(entries=2, seconds=60)
        cache.put("a", {"x": [1]}); cache.put("b", 2); cache.put("c", 3)
        self.assertIsNone(cache.get("a"))
        self.assertEqual(cache.get("b"), 2)
        cache.put("d", {"y": [1]}); value = cache.get("d"); value["y"].append(2)
        self.assertEqual(cache.get("d"), {"y": [1]})
        with patch.object(host.time, "monotonic", return_value=host.time.monotonic() + 61):
            self.assertIsNone(cache.get("d"))

    def test_each_plan_input_changed_after_preparation_computes_the_plan_again(self):
        self.plan(); self.plan()
        self.assertEqual(len(self.plans), 1)  # identical inputs: reused
        changes = [
            lambda: self.plan(changed=("v3/README.md", "v3/x.md")),
            lambda: self.plan(current=("v3/x.md",)),
            lambda: self.plan(candidate=blob("c2")),
            lambda: self.plan(base=blob("b2")),
            lambda: self.plan(trusted={"user_id": "u", "session_id": "s"}),
            lambda: self.plan(trusted={"user_id": "u", "session_id": "s", "administrator": True}),
        ]
        for n, change in enumerate(changes, start=2):
            change()
            self.assertEqual(len(self.plans), n)
        count = len(self.plans)
        for change in (lambda: setattr(self, "asset", "job-2"), lambda: self.api.update(Id="c2"),
                       lambda: self.api.update(State={"StartedAt": "t2"}), lambda: self.loop.update(Id="l2"),
                       lambda: self.loop.update(State={"StartedAt": "t3"}),
                       lambda: host.CONFIG.__setitem__("service_dir", host.CONFIG["service_dir"] + "-x"),
                       lambda: host.CONFIG.__setitem__("plan_cache_probe", 1)):
            with patch.dict(host.CONFIG):
                change()
                self.plan()
                count += 1
                self.assertEqual(len(self.plans), count)

    def test_a_returned_plan_cannot_change_the_stored_one(self):
        first = self.plan(); first["changed_paths"].append("v3/evil.md")
        self.assertEqual(self.plan()["changed_paths"], ["v3/README.md"])

    def test_a_plan_whose_reads_fell_back_or_whose_context_failed_or_moved_is_never_stored(self):
        """Review 12-23 (Night R F4-2): a docker read that silently fell back must not pin the slower lane."""
        def falling(*a):
            host.plan_fallback("core_inputs")
            self.plans.append(a)
            return {"operation": "build_deploy", "changed_paths": list(a[0])}
        self.broker._release_plan = falling
        self.plan(); self.plan()
        self.assertEqual(len(self.plans), 2)
        self.assertEqual(self.broker.plan_results._items, {})
        def stacked(*a):
            host.Broker._stacked_carries("host.py", b"new", b"installed")  # reads the checkout, not in the key
            self.plans.append(a)
            return {"operation": "build_deploy", "changed_paths": list(a[0])}
        self.broker._release_plan = stacked
        self.plan()
        self.assertEqual(self.broker.plan_results._items, {})
        self.broker._release_plan = lambda *a: self.plans.append(a) or {"operation": "ui_deploy", "changed_paths": list(a[0])}
        def broken():
            raise OSError("docker socket gone")
        self.broker.runner.current_asset_id = broken
        self.plan(); self.plan()
        self.assertEqual(self.broker.plan_results._items, {})
        self.broker.runner.current_asset_id = lambda: self.asset
        real = self.broker._release_plan
        def moving(*a):
            self.api["Id"] = self.api["Id"] + "x"
            return real(*a)
        self.broker._release_plan = moving
        self.plan()
        self.assertEqual(self.broker.plan_results._items, {})

    def test_the_real_plan_marks_failed_compiler_and_engine_reads(self):
        """Through _release_plan itself: these reads fail quietly and pick the full build, so the plan is not stored."""
        del self.broker._release_plan
        base, trusted = blob("b"), {"user_id": "u", "session_id": "s", "local_caller": True}
        def failing(*a, **k):
            raise RuntimeError("docker busy")
        self.broker.runner.core_compile_inputs = failing
        self.broker._cached_release_plan(["v3/docs/x.md"], ["v3/docs/x.md"], base, base, trusted)
        self.assertEqual(self.broker.plan_results._items, {})
        self.broker.runner.core_compile_inputs = lambda: {"v3/src/main.rs"}
        self.broker._cached_release_plan(["v3/docs/x.md"], ["v3/docs/x.md"], base, base, trusted)
        self.assertEqual(len(self.broker.plan_results._items), 1)
        # An engine change asks the boot supervisor, which can pause without a release: never stored, healthy or not.
        self.broker.runner.engine_hot_swappable = lambda: True
        with patch.object(host, "engine_component_source_path", lambda path: True):
            self.broker._cached_release_plan(["v3/docs/y.md"], ["v3/docs/y.md"], base, base, trusted)
        self.assertEqual(len(self.broker.plan_results._items), 1)

    def test_the_container_identities_come_from_one_short_read_without_the_environment(self):
        runner, asked = host.Runner.__new__(host.Runner), []
        row = "a" * 64 + " 2026-12-24T00:00:00Z"
        runner.command = lambda argv, **options: asked.append((argv, options)) or row + "\n" + row + "\n"
        self.assertEqual((row, row), runner.live_identities())
        self.assertEqual(1, len(asked))
        self.assertIn("--format", asked[0][0])
        self.assertLessEqual(asked[0][1]["timeout"], 5)
        runner.command = lambda argv, **options: "Error: No such object\n" + row
        with self.assertRaises(ValueError):
            runner.live_identities()

    def test_a_lookup_under_the_lock_runs_no_docker_exec(self):
        """Review 12-23: the context compares cheap identities only; the slow reads belong to the plan itself."""
        execs = []
        self.broker.runner.command = lambda *a, **k: execs.append(a) or ""
        self.broker.runner.engine_execution_modes = lambda *a, **k: execs.append("modes") or {}
        self.plan(); execs.clear()
        self.plan()
        self.assertEqual(execs, [])
