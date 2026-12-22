"""The broker's automatic check of an uncertain release holding the queue (README "Uncertain release check").

Each case builds a hot plugin release that ended uncertain with a queued release behind it, sets what the
fake runtime serves, and asserts the decision, what it records on the receipt and what it changes."""
import json
import tempfile
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
REAL_PROCESS_SCAN = host.Broker.__dict__["_install_process_running"]
OBSERVE = {"mode": "observe", "alert_seconds": 300, "repeat_seconds": 1800}
ON = {**OBSERVE, "mode": "on"}
HELD, PREV, WAIT = ("%d1d0c0a5-0000-4000-8000-000000000000" % n for n in (1, 2, 3))


class UncertainCheckTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.runner = fixtures.FakeRunner()
        self.base = fixtures.context(extra={"v3/web/page.js": "old\n"})
        self.candidate = fixtures.context(extra={"v3/web/page.js": "new\n"})
        self.runner.blob = self.base
        self.broker = host.Broker(self.root / "jobs", self.runner)
        self.posted = []
        self.board = [patch.object(self.broker.scheduler.board, "call", side_effect=self.posted.append),
                      patch.object(self.broker.scheduler.board, "notes", return_value={"notes": []}),
                      patch.object(host.Broker, "_install_process_running", return_value=False)]
        for item in self.board:
            item.start()
        self.held, self.queued = self.hold()

    def tearDown(self):
        for item in self.board:
            item.stop()
        self.broker.shutdown()
        self.temporary.cleanup()

    def hold(self, operation="plugin_deploy", finished_ago=600):
        """A hot release that switched assets and ended uncertain, its completed predecessor, and a queued job."""
        now = time.time()
        images = {role: self.runner.containers[name]["Image"] for role, name in zip(("api", "loop"), host.TARGETS)}
        previous = {"job_id": PREV, "status": "completed", "isolated": True, "effects_started": True,
                    "operation": "plugin_deploy", "created_at": now - 7200, "finished_at": now - 7000,
                    "user_id": "admin-user", "task_id": "earlier-task", "request_key": "r-prev"}
        held = {"job_id": HELD, "status": "uncertain", "isolated": True, "effects_started": True,
                "operation": operation, "phase": "promoting_checkout", "hot_assets": True,
                "asset_previous": PREV, "images": images, "changed_paths": ["v3/web/page.js"],
                "inputs_sha256": host.context_digest(self.candidate)[0], "created_at": now - finished_ago - 60,
                "finished_at": now - finished_ago, "reason": "checkout changed during release", "task_id": "docs-task",
                "workspace": str(uuid.uuid4()), "user_id": "admin-user", "request_key": "r-held"}
        queued = {"job_id": WAIT, "status": "queued", "operation": "plugin_deploy", "created_at": now,
                  "user_id": "admin-user", "task_id": "waiting-task", "request_key": "r-wait"}
        folder = self.broker.state / HELD
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "candidate.tar").write_bytes(self.candidate)
        (folder / "base.tar").write_bytes(self.base)
        self.broker.jobs.update({job["job_id"]: job for job in (previous, held, queued)})
        return held, queued

    def serve(self, asset):
        self.runner.asset_id = asset

    def preview(self, error=None):
        return patch.object(self.runner, "promotion_preview", create=True,
                            side_effect=error or (lambda *args, **kwargs: 1))

    def settle(self, policy=OBSERVE):
        with patch.object(self.broker, "_uncertain_policy", return_value=policy):
            return self.broker.uncertain_watch()

    # Case 3: this build is served and healthy, promotion clean.
    def test_served_build_observe_records_would_adopt_and_changes_nothing(self):
        self.serve(HELD)
        with self.preview():
            decided = self.settle()
        self.assertEqual(decided[0]["decision"], "adopt")
        record = self.held["uncertain_auto"][-1]
        self.assertEqual((record["decision"], record["would"], record["mode"]), ("adopt", True, "observe"))
        self.assertTrue(record["evidence"]["serves_this_build"])
        self.assertEqual(record["evidence"]["candidate_sha256"], self.held["inputs_sha256"])
        self.assertEqual(self.held["status"], "uncertain")
        self.assertNotIn("operator_adopted_at", self.held)
        self.assertEqual(self.broker._queue_hold()["job_id"], HELD)
        note = next(p for p in self.posted if p["to_task"] == "docs-task" and "Automatic uncertain check" in p["text"])
        self.assertIn("would adopt it as the live release", note["text"])
        self.assertIn("buildctl.py adopt " + HELD, note["text"])

    def test_served_build_on_adopts_promotes_and_releases_the_hold(self):
        self.serve(HELD)
        with self.preview(), patch.object(self.broker, "_sync_report", return_value={}), \
                patch.object(self.broker, "_rebuild_closeout"), \
                patch.object(self.broker, "_notify_hold_cleared") as cleared:
            self.settle(ON)
        cleared.assert_called_once()
        self.assertEqual(cleared.call_args.args[1], "automatic adopt")
        self.assertEqual(self.held["status"], "completed")
        self.assertTrue(self.held["uncertain_auto"][-1]["acted"]["ok"])
        self.assertIn(("promote", ("v3/web/page.js",)), self.runner.calls)
        self.assertIsNone(self.broker._queue_hold())

    def test_promotion_conflict_keeps_the_hold_in_both_modes(self):
        self.serve(HELD)
        with self.preview(ValueError("checkout changed during release: v3/web/page.js")):
            self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertEqual(record["decision"], "hold")
        self.assertIn("checkout promotion cannot complete", record["why"])
        self.assertNotIn("acted", record)
        self.assertEqual(self.held["status"], "uncertain")
        self.assertNotIn("operator_adopted_at", self.held)

    def test_strict_adopt_raises_on_a_conflict_instead_of_adopting_as_queue_base(self):
        self.serve(HELD)
        with patch.object(self.runner, "promote_checkout", side_effect=ValueError("checkout changed during release")):
            with self.assertRaisesRegex(ValueError, "checkout changed"):
                self.broker._adopt_verified_release(self.held, strict=True)
        self.assertNotIn("operator_adopted_at", self.held)

    # Case 2: the release before it is served and healthy.
    def test_previous_release_served_observe_then_on_marks_not_installed(self):
        self.serve(PREV)
        self.settle()
        record = self.held["uncertain_auto"][-1]
        self.assertEqual((record["decision"], record["would"]), ("not_installed", True))
        self.assertEqual(record["evidence"]["health"], {"api": True, "loop": True})
        self.assertEqual(self.held["status"], "uncertain")
        self.settle(ON)
        self.assertEqual(self.held["status"], "failed")
        self.assertIn("operator_not_installed_at", self.held)
        self.assertEqual(self.held["uncertain_auto_resolved"]["decision"], "not_installed")
        self.assertIsNone(self.broker._queue_hold())

    # Case 4: anything not provable keeps the hold.
    def test_neither_build_served_keeps_the_hold(self):
        self.serve("some-other-release")
        self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertEqual(record["decision"], "hold")
        self.assertIn("neither this release nor its predecessor", record["why"])
        self.assertEqual(self.held["status"], "uncertain")

    def test_unhealthy_app_keeps_the_hold(self):
        self.serve(PREV)
        self.runner.containers[host.TARGETS[1]]["Image"] = "sha256:" + "9" * 64
        self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertEqual(record["decision"], "hold")
        self.assertIn("not healthy", record["why"])

    def test_comparison_that_raises_keeps_the_hold(self):
        self.serve(PREV)
        self.runner.fail_verify_ui = True
        self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertEqual(record["decision"], "hold")
        self.assertIn("comparison failed (RuntimeError", record["why"])
        with patch.object(self.runner, "current_asset_id", side_effect=OSError("asset pointer unreadable")):
            decision = self.broker.uncertain_decision(HELD)
        self.assertEqual(decision["decision"], "hold")
        self.assertIn("OSError", decision["why"])
        self.assertEqual(self.held["status"], "uncertain")

    def test_missing_predecessor_record_keeps_the_hold(self):
        self.serve(PREV)
        del self.broker.jobs[PREV]
        self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertEqual(record["decision"], "hold")
        self.assertIn("predecessor's record %s is missing" % PREV, record["why"])

    def test_checkout_holding_this_release_with_the_previous_served_is_mixed(self):
        self.serve(PREV)
        self.runner.blob = self.candidate
        self.assertEqual(self.broker.uncertain_decision(HELD)["decision"], "hold")

    def test_build_release_is_never_marked_not_installed_automatically(self):
        self.held.update(operation="build_deploy", hot_assets=False)
        self.serve(PREV)
        decision = self.broker.uncertain_decision(HELD)
        self.assertEqual(decision["decision"], "hold")
        self.assertIn("no not-installed path", decision["why"])

    def build_stopped_in_ui_check(self):
        """A Rust release whose containers and assets were switched when its UI check phase failed (12-22 f80ab483)."""
        rollback = {"api": "old-api", "loop": "old-loop"}
        for name in rollback.values():
            self.runner.containers[name] = {"Image": "sha256:old", "State": {"Status": "exited"}}
        self.held.update(operation="build_deploy", phase="checking_ui", hot_assets=False, rollback=rollback)
        (self.broker.state / HELD / "rollback-images.tar").write_bytes(b"images")
        self.serve(HELD)

    def test_build_stopped_in_its_ui_check_is_compared_and_adopted_when_served(self):
        self.build_stopped_in_ui_check()
        with self.preview(), patch.object(self.broker, "_current_release_blob", return_value=self.base):
            decided = self.broker.uncertain_decision(HELD)
        self.assertEqual(decided["decision"], "adopt", decided["why"])
        self.assertTrue(decided["evidence"]["serves_this_build"])
        self.assertIn(("verify_ui", ("v3/web/page.js",)), self.runner.calls)
        with self.preview(), patch.object(self.broker, "_current_release_blob", return_value=self.base), \
                patch.object(self.broker, "_reconcile_build_ui_check", return_value={"status": "completed"}) as adopt:
            self.settle(ON)
        adopt.assert_called_once()
        self.assertTrue(self.held["uncertain_auto"][-1]["acted"]["ok"])

    def test_build_stopped_in_its_ui_check_holds_when_any_proof_is_missing(self):
        def fails(name):
            return lambda: patch.object(self.runner, name, side_effect=ValueError("not proven"))
        cases = {
            "files served differently": fails("verify_ui"),
            "engines on another release": fails("engine_execution_modes"),
            "another snapshot active": lambda: patch.object(self.runner, "asset_id", PREV),
            "app unhealthy": lambda: patch.object(self.runner, "healthy", return_value=False),
            "rollback container running": lambda: patch.dict(
                self.runner.containers, {"old-api": {"Image": "sha256:old", "State": {"Status": "running"}}}),
            "shared build": lambda: patch.dict(self.held, {"batch_members": ["x"]}),
            "effects not recorded": lambda: patch.dict(self.held, {"effects_started": False}),
        }
        self.build_stopped_in_ui_check()
        for name, broken in cases.items():
            with self.subTest(name), broken(), self.preview(), \
                    patch.object(self.broker, "_current_release_blob", return_value=self.base):
                self.assertFalse(self.broker._runtime_release_matches(self.held))
                self.assertNotEqual(self.broker.uncertain_decision(HELD)["decision"], "adopt")

    def test_phase_without_a_comparison_is_not_reported_as_a_difference(self):
        self.held.update(operation="build_deploy", phase="packaging", hot_assets=False)
        decided = self.broker.uncertain_decision(HELD)
        self.assertEqual(decided["decision"], "hold")
        self.assertIn("was not compared", decided["why"])
        self.assertIn("packaging", decided["evidence"]["not_compared"])

    def test_adopt_refused_by_a_drain_names_the_drain_and_when_to_repeat(self):
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text('{"drained": true, "task_id": "installing-task"}')
        self.assertRegex(self.broker._drained_refusal(), "drained.*installing-task.*repeat the call")

    def test_host_only_release_needs_a_broker_that_predates_it(self):
        self.held.update(operation="host_service_deploy")
        self.serve(PREV)
        self.broker.broker_started_at = time.time()
        self.assertIn("running broker started after", self.broker.uncertain_decision(HELD)["why"])
        self.broker.broker_started_at = self.held["created_at"] - 10
        self.assertEqual(self.broker.uncertain_decision(HELD)["decision"], "not_installed")

    def test_unchanged_decision_is_counted_not_recorded_again(self):
        self.serve("some-other-release")
        self.settle()
        self.settle()
        self.assertEqual(len(self.held["uncertain_auto"]), 1)
        self.assertEqual(self.held["uncertain_auto"][0]["checks"], 2)
        notes = [p for p in self.posted if "Automatic uncertain check" in p["text"]]
        self.assertEqual(len(notes), 1)

    def test_running_release_defers_the_check_but_a_running_check_does_not(self):
        self.serve(HELD)
        self.queued["status"] = "running"
        self.assertEqual(self.settle(ON), [])
        self.assertNotIn("uncertain_auto", self.held)
        self.queued.update(status="running", operation="check")
        self.broker.active = WAIT
        try:
            with self.preview():
                self.assertEqual(self.settle()[0]["decision"], "adopt")
            # Not installed waits for no running check, as the operator command does; nothing is recorded meanwhile.
            self.serve(PREV)
            self.settle(ON)
            self.assertEqual(self.held["uncertain_auto"][-1]["decision"], "adopt")
            self.assertEqual(self.held["status"], "uncertain")
        finally:
            self.broker.active = None
        self.settle(ON)
        self.assertEqual(self.held["status"], "failed")

    def test_watch_runs_on_its_own_thread_one_pass_at_a_time(self):
        import threading
        gate = threading.Event()
        with patch.object(self.broker, "uncertain_watch", side_effect=lambda: gate.wait(5)):
            self.assertTrue(self.broker.uncertain_watch_start())
            self.assertFalse(self.broker.uncertain_watch_start())
            gate.set()
            self.broker._uncertain_thread.join(5)
        self.assertFalse(self.broker._uncertain_thread.is_alive())

    # Alerts (item 6).
    def test_alert_waits_for_the_alert_time_then_repeats_on_its_interval(self):
        self.held["finished_at"] = time.time() - 60
        self.serve("some-other-release")
        self.settle()
        self.assertFalse([p for p in self.posted if p["text"].startswith("Queue held")])
        self.held["finished_at"] = time.time() - 400
        self.settle()
        alerts = [p for p in self.posted if p["text"].startswith("Queue held")]
        self.assertEqual({p["to_task"] for p in alerts}, {"docs-task", "waiting-task"})
        text = alerts[0]["text"]
        for part in (HELD, "plugin_deploy", "task docs-task", "1 builds wait", "buildctl.py uncertain-check " + HELD):
            self.assertIn(part, text)
        self.settle()
        self.assertEqual(len([p for p in self.posted if p["text"].startswith("Queue held")]), 2)
        # Repeats reach the owner only; a task that queued after the first alert hears once, at the next repeat.
        self.held["uncertain_alerts"]["last_at"] -= 1801
        late = {**self.queued, "job_id": "41d0c0a5-0000-4000-8000-000000000000", "task_id": "late-task", "request_key": "r-late"}
        self.broker.jobs[late["job_id"]] = late
        self.settle()
        repeat = [p["to_task"] for p in self.posted if p["text"].startswith("Queue held")][2:]
        self.assertEqual(sorted(repeat), ["docs-task", "late-task"])
        self.held["uncertain_alerts"]["last_at"] -= 1801
        self.settle()
        third = [p["to_task"] for p in self.posted if p["text"].startswith("Queue held")][4:]
        self.assertEqual(third, ["docs-task"])
        self.assertEqual(self.held["uncertain_alerts"]["count"], 3)
        self.assertEqual(self.held["uncertain_alerts"]["told"], ["late-task", "waiting-task"])

    def test_off_mode_decides_nothing_but_still_alerts(self):
        self.serve(HELD)
        self.settle({**OBSERVE, "mode": "off"})
        self.assertNotIn("uncertain_auto", self.held)
        alert = next(p for p in self.posted if p["text"].startswith("Queue held"))
        self.assertIn("automatic check is off", alert["text"])

    def test_steward_incident_names_the_hold_for_the_builds_page(self):
        self.serve("some-other-release")
        with patch.object(self.broker, "_uncertain_policy", return_value=OBSERVE):
            found = self.broker._uncertain_incidents(time.time())
        incident = found["uncertain_hold:" + HELD]
        self.assertEqual((incident["rule"], incident["task"], incident["waiting_on_user"]), ("uncertain_hold", "docs-task", True))
        self.assertIn("buildctl.py", incident["detail"]["next"])
        self.held["finished_at"] = time.time()
        with patch.object(self.broker, "_uncertain_policy", return_value=OBSERVE):
            self.assertEqual(self.broker._uncertain_incidents(time.time()), {})

    # U1: the act compares again under the lock with fresh probes.
    def test_fresh_comparison_under_the_lock_must_prove_the_same_decision(self):
        self.serve(PREV)
        decision = self.broker.uncertain_decision(HELD)
        self.assertEqual(decision["decision"], "not_installed")
        self.serve("some-other-release")  # served state changed after the unlocked read
        acted = self.broker._uncertain_act(HELD, "not_installed")
        self.assertFalse(acted["ok"])
        self.assertIn("fresh comparison under the lock found hold", acted["error"])
        self.assertEqual(acted["evidence"]["active_assets"], "some-other-release")
        self.assertEqual(self.held["status"], "uncertain")

    def test_act_record_carries_the_fresh_evidence(self):
        self.serve(PREV)
        self.settle(ON)
        record = self.held["uncertain_auto"][-1]
        self.assertTrue(record["acted"]["ok"])
        self.assertEqual(record["evidence"]["active_assets"], PREV)
        self.assertIn("evidence_unlocked", record)

    # U2: identical failed acts are counted, then acting pauses until something changes.
    def test_identical_failed_acts_pause_after_three_and_note_once(self):
        self.serve(PREV)
        with patch.object(self.broker, "_mark_not_installed", side_effect=ValueError("refused for the test")):
            for _ in range(5):
                self.settle(ON)
            records = self.held["uncertain_auto"]
            self.assertEqual(len(records), 1)
            self.assertEqual(records[0]["failures"], 3)
            self.assertTrue(records[0]["act_paused"])
            self.assertEqual(records[0]["checks"], 5)
        notes = [p["text"] for p in self.posted if "Automatic uncertain check" in p["text"]]
        self.assertEqual(len(notes), 2)  # the first failure, then the pause
        self.assertIn("stopped trying to not installed after 3 identical failures", notes[1])
        # A changed decision acts again.
        self.serve(HELD)
        with self.preview():
            self.settle(ON)
        self.assertEqual(self.held["uncertain_auto"][-1]["decision"], "adopt")
        self.assertTrue(self.held["uncertain_auto"][-1]["acted"]["ok"])

    # U4: never decide or act while stopping, drained, or an install/trial runs.
    def test_stopping_drained_or_install_running_blocks_deciding_and_acting(self):
        self.serve(PREV)
        cases = [("stopping", lambda: setattr(self.broker, "stopping", True), lambda: setattr(self.broker, "stopping", False)),
                 ("drained", lambda: self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
                  or self.broker.maintenance_file.write_text('{"drained": true, "task_id": "x"}'),
                  lambda: self.broker.maintenance_file.unlink()),
                 ("install", None, None)]
        for name, on, off in cases:
            if name == "install":
                guard = patch.object(host.Broker, "_install_process_running", return_value=True)
                guard.start(); off = guard.stop
            else:
                on()
            try:
                self.assertTrue(self.broker._uncertain_blocked(), name)
                self.assertEqual(self.settle(ON), [], name)
                self.assertEqual(self.broker._uncertain_act(HELD, "not_installed"), "defer", name)
            finally:
                off()
        self.assertNotIn("uncertain_auto", self.held)
        self.assertEqual(self.held["status"], "uncertain")
        self.assertIsNone(self.broker._uncertain_blocked())

    def test_install_process_scan_matches_lifecycle_subcommands(self):
        import types
        fake = [types.SimpleNamespace(name="12", path="/proc/12"), types.SimpleNamespace(name="self", path="/proc/self")]
        argv = {"/proc/12/cmdline": b"python3\0-B\0/var/lib/x/lifecycle.py\0trial\0--config\0c\0"}
        def read(path):
            return argv[str(path)]
        with patch.object(host.Broker, "_install_process_running", REAL_PROCESS_SCAN), \
                patch.object(host.os, "scandir", return_value=fake), \
                patch.object(host.Path, "read_bytes", lambda self: read(self)):
            self.assertTrue(host.Broker._install_process_running())
            argv["/proc/12/cmdline"] = b"python3\0lifecycle.py\0status\0"
            self.assertFalse(host.Broker._install_process_running())

    # U6: decision-change notes are rate limited per job; the record keeps every change.
    def test_flapping_decision_records_every_change_but_notes_once_per_ten_minutes(self):
        for asset in ("some-other-release", PREV, "some-other-release", PREV):
            self.serve(asset)
            self.settle()
        self.assertEqual(len(self.held["uncertain_auto"]), 4)
        notes = [p for p in self.posted if "Automatic uncertain check" in p["text"]]
        self.assertEqual(len(notes), 1)
        self.held["uncertain_note_at"] -= 601
        self.serve("some-other-release")
        self.settle()
        self.assertEqual(len([p for p in self.posted if "Automatic uncertain check" in p["text"]]), 2)

    # U7 / user decision: on_conflict_adopt.
    def test_conflict_only_is_recorded_as_needing_on_conflict_adopt_and_on_keeps_the_hold(self):
        self.serve(HELD)
        with self.preview(ValueError("checkout changed during release: v3/web/page.js")):
            self.settle()
            record = self.held["uncertain_auto"][-1]
            self.assertEqual((record["decision"], record["needs_mode"]), ("hold", "on_conflict_adopt"))
            self.assertTrue(record["evidence"]["conflict_only"])
            self.settle(ON)
        self.assertNotIn("acted", self.held["uncertain_auto"][-1])
        self.assertEqual(self.held["status"], "uncertain")

    def test_on_conflict_adopt_adopts_as_queue_base_and_lists_every_path(self):
        self.serve(HELD)
        conflict = ValueError("checkout changed during release: v3/web/page.js")
        with self.preview(conflict), patch.object(self.runner, "promote_checkout", side_effect=conflict), \
                patch.object(self.broker, "_promote_clean_files", return_value=["v3/web/page.js"]):
            self.settle({**OBSERVE, "mode": "on_conflict_adopt"})
        record = self.held["uncertain_auto"][-1]
        self.assertTrue(record["acted"]["ok"])
        self.assertEqual(record["acted"]["action"], "adopt_queue_base")
        self.assertIn("operator_adopted_at", self.held)
        self.assertEqual(self.held["unpromoted_paths"], ["v3/web/page.js"])
        self.assertEqual(record["acted"]["unpromoted_paths"], ["v3/web/page.js"])
        self.assertIsNone(self.broker._queue_hold())
        note = next(p["text"] for p in self.posted if "adopt it as the queue base" in p["text"])
        self.assertIn("Merge these 1 paths by hand: v3/web/page.js", note)

    def test_on_conflict_adopt_never_acts_on_unhealthy_or_mixed_state(self):
        conflict = ValueError("checkout changed during release: v3/web/page.js")
        mode = {**OBSERVE, "mode": "on_conflict_adopt"}
        self.serve(HELD)
        self.runner.containers[host.TARGETS[0]]["Image"] = "sha256:" + "9" * 64
        with self.preview(conflict):
            self.settle(mode)
        self.assertNotIn("conflict_only", self.held["uncertain_auto"][-1]["evidence"])
        self.assertNotIn("acted", self.held["uncertain_auto"][-1])
        self.assertEqual(self.held["status"], "uncertain")
        self.assertNotIn("operator_adopted_at", self.held)

    # Restart recovery while a hold is in place.
    def test_restart_keeps_the_hold_records_and_alert_schedule(self):
        self.serve("some-other-release")
        self.settle()
        for job in self.broker.jobs.values():
            self.broker._save(job)
        sent = len(self.posted)
        self.broker.shutdown()
        restarted = host.Broker(self.root / "jobs", self.runner)
        try:
            held = restarted.jobs[HELD]
            self.assertEqual(held["status"], "uncertain")
            self.assertEqual(held["uncertain_auto"][-1]["decision"], "hold")
            self.assertEqual(restarted._queue_hold()["job_id"], HELD)
            with patch.object(restarted.scheduler.board, "call", side_effect=self.posted.append), \
                    patch.object(restarted.scheduler.board, "notes", return_value={"notes": []}), \
                    patch.object(restarted, "_uncertain_policy", return_value=OBSERVE):
                restarted.uncertain_watch()
                self.assertEqual(len(self.posted), sent)  # alerted before the restart, repeat not due
                self.assertEqual(len(held["uncertain_auto"]), 1)
                held["uncertain_alerts"]["last_at"] -= 1801
                self.serve(HELD)
                with patch.object(self.runner, "promotion_preview", create=True, return_value=1):
                    restarted.uncertain_watch()
            self.assertEqual(held["uncertain_auto"][-1]["decision"], "adopt")
            self.assertTrue(any(p["text"].startswith("Queue held") for p in self.posted[sent:]))
        finally:
            restarted.shutdown()
            self.broker = host.Broker(self.root / "jobs2", fixtures.FakeRunner())

    # The read-only command (item 7).
    def test_uncertain_check_request_reads_settled_jobs_and_is_admin_only(self):
        self.serve("some-other-release")
        self.held["operator_adopted_at"] = time.time()
        self.held["session_reconcile"] = {"mode": "adopt"}
        local = {"user_id": host.scheduler_module.LOCAL_OPERATOR, "session_id": host.LOCAL_WORKSPACE, "local_caller": True}
        with patch.object(self.broker, "_uncertain_policy", return_value=OBSERVE):
            result = self.broker.uncertain_check_request({"job_id": HELD[:8]}, local, host.LOCAL_WORKSPACE)
            self.assertEqual(result["checks"][0]["decision"], "none")
            self.assertIn("already adopted", result["checks"][0]["why"])
            self.assertEqual(result["checks"][0]["if_held"]["decision"], "hold")
            self.assertEqual(self.broker.uncertain_check_request({}, local, host.LOCAL_WORKSPACE)["checks"], [])
            member = {"user_id": "member-user", "session_id": str(uuid.uuid4())}
            with self.assertRaises(PermissionError):
                self.broker.uncertain_check_request({}, member, member["session_id"])
        self.assertNotIn("uncertain_auto", self.held)

    def test_settings_are_bounded_and_default_to_observe(self):
        self.assertEqual(host._config_module.uncertain_policy({}), OBSERVE)
        self.assertEqual(host._config_module.uncertain_policy({"uncertain_auto_resolve": "on_conflict_adopt"})["mode"],
                         "on_conflict_adopt")
        for bad in ({"uncertain_auto_resolve": "yes"}, {"uncertain_alert_minutes": 0},
                    {"uncertain_alert_repeat_minutes": 2}):
            with self.assertRaises(ValueError):
                host._config_module.uncertain_policy(bad)
        self.assertEqual(json.loads((Path(host.__file__).parent / "scheduler-defaults.json").read_text())
                         ["uncertain_auto_resolve"], "observe")
        self.assertTrue(host._config_module.UNCERTAIN_KEYS <= host._config_module.LIVE_KEYS)


if __name__ == "__main__":
    unittest.main()
