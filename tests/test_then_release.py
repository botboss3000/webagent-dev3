"""Release when passed (build-service/README.md "Release when passed", design work/combined-check/design-merge-wait.md,
planner-approved 12-21): a check sent with then_release freezes the task's draft, and on a pass with unchanged inputs
the broker sends the task's own finish --if-checked through handle() under the requester's identity. Anything else
ends the intent with a reason; it also ends by the clock. Also: combined checks carry across an independent re-merge."""
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm
from test_build_service import DraftRemergeTests

host = qm.host
scheduler = qm.scheduler


class ThenReleaseTests(unittest.TestCase):
    from test_merge_light_route import FinishEvidenceTests as _evidence
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write

    def setUp(self):
        self._evidence.setUp(self)
        # The watcher thread stays off: each test runs the pass itself.
        watch = patch.object(host.Broker, "_then_release_ensure_watch", lambda self: None)
        watch.start()
        self.addCleanup(watch.stop)

    def digest(self, item):
        return self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))

    def pending(self, label, status="completed", **check):
        """A task with a then_release check (the record cargo_request writes), as the broker holds it."""
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        digest = self.digest(item)
        job_id = str(uuid.uuid4())
        job = {"job_id": job_id, "operation": "check", "status": status, "inputs_sha256": digest, "check_task": "test",
               "rust_tests": {"status": "passed"}, "task_id": item["task_id"], "created_at": time.time(),
               "started_at": time.time() - 60, "check_timeout": 600, "user_id": self.trusted["user_id"],
               "workspace": self.workspace, "lease_until": time.time() + 600, "access_fingerprint": self.trusted["access_fingerprint"],
               "check_result": {"inputs_sha256": digest, "status": status},
               "then_release": {"requested_at": time.time(), "administrator": False, "local": True,
                                "session_name": "Tests", "ownership_epoch": item.get("ownership_epoch")}, **check}
        self.broker.jobs[job_id] = job
        item["last_check_job_id"] = job_id
        item["then_release"] = {"check": job_id, "at": time.time()}
        self.broker.pool = qm.Recorder()
        return item, job

    def releases(self, item):
        return [j for j in self.broker.jobs.values() if j.get("task_id") == item["task_id"] and j.get("operation") != "check"]

    # ---- request ------------------------------------------------------------------------------------------------

    def check(self, item, **extra):
        return self.call("build_work", {"action": "check", "task_id": item["task_id"], "expected_inputs_sha256": self.digest(item),
                                        "request_id": "req-" + uuid.uuid4().hex[:12], **extra})

    def test_only_an_evidence_kind_may_carry_it(self):
        item = self.begin("then-release-kinds")
        self.write(item, "README.md", "kinds\n")
        with self.assertRaisesRegex(ValueError, "then_release goes only with a check finish --if-checked takes"):
            self.check(item, check="fmt", then_release=True)
        with patch.object(self.broker.resources, "enabled", True), \
                self.assertRaisesRegex(ValueError, "then_release needs check=check with the default or live profile"):
            self.check(item, check="check", feature_profile="light", then_release=True)
        self.assertFalse([job for job in self.broker.jobs.values() if job.get("feature_profile") == "light"])
        with self.assertRaisesRegex(ValueError, "then_release must be true"):
            self.check(item, check="test", then_release=False)
        with self.assertRaisesRegex(ValueError, "only together with then_release"):
            self.check(item, check="fmt", intent={"raw_messages": []})

    def test_a_combined_check_without_compile_core_is_refused_at_request_time(self):
        """#399 (12-22 check fd57c780): accepted, then refused by finish after the whole check ran."""
        item = self.begin("then-release-core")
        self.write(item, "README.md", "core\n")
        enabled = patch.object(self.broker.resources, "enabled", True)
        enabled.start()
        self.addCleanup(enabled.stop)
        with self.assertRaisesRegex(ValueError, "needs a compile:core part too"):
            self.check(item, check="combined", parts=["compile:default", "test:administration"], then_release=True)
        self.assertNotIn("then_release", item)
        self.broker.pool = qm.Recorder()
        result = self.check(item, check="combined", parts=["compile:default", "compile:core"], then_release=True)
        self.assertEqual(result["job_id"], item["then_release"]["check"])

    def test_a_finish_keeps_its_decisions_on_the_task_and_refuses_bad_ones(self):
        item = self.begin("then-release-decisions")
        self.write(item, "README.md", "decisions\n")
        with self.assertRaisesRegex(ValueError, "decisions must be"):
            self.check(item, check="test", then_release=True, decisions=["x" * 1001])
        self.assertNotIn("then_release", item)
        self.broker.pool = qm.Recorder()
        finish = lambda decisions: self.call("build_work", {"action": "finish", "task_id": item["task_id"],
                                                            "expected_inputs_sha256": self.digest(item), "decisions": decisions})
        with self.assertRaisesRegex(ValueError, "decisions must be"):
            finish("keep it")
        self.assertEqual("open", item["status"])
        finish(["User: keep the old name"])
        self.assertEqual(("closed", ["User: keep the old name"]), (item["status"], item["decisions"]))

    def test_the_request_records_the_intent_and_freezes_the_draft(self):
        item = self.begin("then-release-freeze")
        self.write(item, "README.md", "freeze\n")
        self.broker.pool = qm.Recorder()
        result = self.check(item, check="test", then_release=True, requests=["u3"], decisions=["User: keep it"])
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual(job["job_id"], item["then_release"]["check"])
        self.assertEqual({"requests": ["u3"], "decisions": ["User: keep it"]}, job["then_release"]["finish"])
        self.assertIs(True, job["then_release"]["local"])
        # Every way the draft could change is refused, naming the way out.
        with self.assertRaisesRegex(ValueError, "release-when-passed is pending on check " + job["job_id"][:8]
                                    + ".*check_release_cancel"):
            self.write(item, "README.md", "edited after the check\n")
        with self.assertRaisesRegex(ValueError, "release-when-passed is pending"):
            self.broker.rebase_draft(item)
        # The owner drops it: the check keeps running, edits are accepted again.
        reply = self.call("build_work", {"action": "check_release_cancel", "task_id": item["task_id"]})
        self.assertEqual("cancelled", reply["then_release"])
        self.assertNotIn("then_release", item)
        self.assertEqual("not released: cancelled by the task's owner", job["then_release_outcome"])
        self.assertIn(job["status"], ("queued", "running"))
        self.write(item, "README.md", "edited after the cancel\n")

    # ---- submit ---------------------------------------------------------------------------------------------------

    def test_a_pass_on_unchanged_inputs_sends_exactly_one_finish(self):
        item, job = self.pending("then-release-pass")
        self.broker._then_release_pass()
        released = self.releases(item)
        self.assertEqual(1, len(released))
        release = released[0]
        self.assertEqual(("then_release", job["job_id"]), (release["submitted_by"], release["then_release_check"]))
        self.assertEqual(("passed", job["job_id"]), (release["check_evidence"]["status"], release["check_evidence"]["job_id"]))
        self.assertEqual(release["job_id"], job["then_release_job"])
        self.assertTrue(job["then_release_outcome"].startswith("released as job " + release["job_id"][:8]))
        self.assertEqual("closed", item["status"])
        self.assertNotIn("then_release", item)
        # A second pass (and a pass repeated after a restart mid-submit) adds nothing.
        self.broker._then_release_pass()
        job["then_release_outcome"] = "submitting"
        item["then_release"] = {"check": job["job_id"], "at": time.time()}
        self.broker._then_release_pass()
        self.assertEqual(1, len(self.releases(item)))
        self.assertNotIn("then_release", item)

    def test_waiting_for_memory_or_the_sidekick_is_not_the_checks_own_time(self):
        """12-30: a check that waits for the sidekick while a release compiles kept its lease but lost its release."""
        item, job = self.pending("then-release-waits")
        job.update(status="running", check_task="check", check_timeout=600, started_at=time.time() - 1000, admission_wait_seconds=600)
        self.broker._then_release_pass()
        self.assertIn("then_release", item)
        job["admission_wait_seconds"] = 0
        self.broker._then_release_pass()
        self.assertNotIn("then_release", item)
        self.assertIn("ran past its own time limit", job["then_release_outcome"])

    def merges(self, during=None):
        """Each merge a finish makes, as whether it ran under the broker lock; during runs before the locked step."""
        made, real, locked = [], host.release.candidate, self.broker._handle
        def candidate(*args, **kwargs):
            made.append(self.broker.lock.held_here())
            return real(*args, **kwargs)
        def handle(request):
            if during: during()
            return locked(request)
        for each in (patch.object(host.release, "candidate", candidate), patch.object(self.broker, "_handle", handle),
                     patch.object(host, "TREE_SETTLE_SECONDS", 0)):
            each.start();self.addCleanup(each.stop)
        return made

    def test_the_auditors_brief_takes_the_draft_read_before_the_lock(self):
        """#563 (12-25): the brief read the whole draft twice under the lock (held 27.0 s once)."""
        item, job = self.pending("then-release-brief")
        time.sleep(0.05)
        reads, sent, real = [], [], host.release.snapshot
        def snapshot(tree, *args):
            reads.append(self.broker.lock.held_here())
            return real(tree, *args)
        launch = self.broker.audit.enqueue_launch
        def enqueue(audit_id, role, agent, message, **kwargs):
            if role == "prebuild": sent.append((self.broker.lock.held_here(), message))
            return launch(audit_id, role, agent, message, **kwargs)
        with patch.object(self.broker, "_start_next"), patch.object(host, "TREE_SETTLE_SECONDS", 0), \
                patch.object(self.broker, "_audit_config", lambda: {"prebuild": "agent-pre"}), \
                patch.object(self.broker, "_audit_stages", lambda: {"prebuild": True}), \
                patch.object(self.broker.audit, "enqueue_launch", enqueue), patch.object(host.release, "snapshot", snapshot):
            self.broker._then_release_pass()
        self.assertEqual(1, len(self.releases(item)))
        self.assertEqual([True], [held for held, _ in sent])
        self.assertIn("README.md", sent[0][1])
        self.assertTrue(reads)
        self.assertNotIn(True, reads)

    def test_the_install_gates_brief_takes_the_draft_read_before_the_lock(self):
        """#563 (12-25): a broker install's gate starts the same auditor, under the lock too."""
        item = self.begin("install-gate-brief")
        self.write(item, "README.md", "gate\n")
        time.sleep(0.05)
        reads, sent, real = [], [], host.release.snapshot
        def snapshot(tree, *args):
            reads.append(self.broker.lock.held_here())
            return real(tree, *args)
        launch = self.broker.audit.enqueue_launch
        def enqueue(audit_id, role, agent, message, **kwargs):
            sent.append(message)
            return launch(audit_id, role, agent, message, **kwargs)
        with patch.object(host, "TREE_SETTLE_SECONDS", 0), patch.object(host.release, "snapshot", snapshot), \
                patch.object(self.broker, "_audit_config", lambda: {"prebuild": "agent-pre"}), \
                patch.object(self.broker, "_audit_stages", lambda: {"prebuild": True}), \
                patch.object(self.broker.audit, "enqueue_launch", enqueue):
            gate = self.broker.handle({"id": "gate", "name": "v3_build_audit", "workspace": self.workspace,
                                       "trusted": {**self.trusted, "local_caller": True},
                                       "arguments": {"action": "install_gate", "task_id": item["task_id"]}})
        self.assertEqual("hold", gate["decision"])
        self.assertIn("README.md", sent[0])
        self.assertTrue(reads)
        self.assertNotIn(True, reads)

    def test_the_finish_merges_its_draft_before_the_lock(self):
        """#563 (12-24): a finish sent by release-when-passed held the broker lock 6.0 s merging its draft three times."""
        item, job = self.pending("then-release-ahead")
        time.sleep(0.05)
        with patch.object(self.broker, "_start_next"):
            made = self.merges()
            self.broker._then_release_pass()
        self.assertEqual([False], sorted(set(made)))
        self.assertEqual(1, len(self.releases(item)))
        self.assertIsNone(getattr(host._FINISH_AHEAD, "value", None))
        taken = [host._FINISH_SLOTS.acquire(blocking=False) for _ in range(2)]
        for each in taken:
            if each: host._FINISH_SLOTS.release()
        self.assertEqual([True, True], taken)

    def test_waiting_finishes_leave_the_closeouts_places_alone(self):
        self.pending("then-release-slots")
        time.sleep(0.05)
        free, handle = [], self.broker._handle
        def locked(request):
            taken = [host._TREE_AHEAD_SLOTS.acquire(blocking=False) for _ in range(4)]
            for each in taken:
                if each: host._TREE_AHEAD_SLOTS.release()
            free.append((getattr(host._TREE_AHEAD, "value", None) is not None, taken))
            return handle(request)
        with patch.object(self.broker, "_start_next"), patch.object(self.broker, "_handle", locked), patch.object(host, "TREE_SETTLE_SECONDS", 0):
            self.broker._then_release_pass()
        self.assertEqual([(True, [True] * 4)], free)

    def test_live_source_that_moved_meanwhile_is_merged_again_under_the_lock(self):
        item, job = self.pending("then-release-moved")
        time.sleep(0.05)
        files = host.release.entries(self.runner.blob, host.context_digest)
        def move():
            files["v3/Dockerfile"] = (0o644, files["v3/Dockerfile"][1] + b"# released meanwhile\n")
            self.runner.blob = host.release.archive(files, host.context_digest)
        with patch.object(self.broker, "_start_next"):
            made = self.merges(move)
            self.broker._then_release_pass()
        self.assertEqual([False, True], sorted(set(made)))
        self.assertEqual(1, len(self.releases(item)))

    def compared(self, item, during=None):
        """Where a finish's comparison with the checkout ran (True: under the lock), its report, and the same report made anew."""
        ran, anew, real, report = [], [], host.release.checkout_drift, self.broker._sync_report
        def drift(*args, **kwargs):
            ran.append(self.broker.lock.held_here())
            return real(*args, **kwargs)
        def reported(live, candidate, changed, offset=0, base=None, checkout=None):
            made = report(live, candidate, changed, offset, base, checkout)
            if checkout is None:
                anew.append((made, real(live, self.runner.snapshot(), candidate, changed, host.context_digest, offset, base)))
            return made
        with patch.object(self.broker, "_start_next"), patch.object(host.release, "checkout_drift", drift), \
                patch.object(self.broker, "_sync_report", reported):
            self.merges(during)
            self.broker._then_release_pass()
        for made, again in anew:
            self.assertEqual(again, made)
        return ran, [made for made, _ in anew]

    def test_the_finish_compares_the_checkout_before_the_lock(self):
        """#563 (12-25): 5.2 s under the lock. It still reads the checkout there and takes the report only for the same bytes."""
        item, job = self.pending("then-release-sync")
        time.sleep(0.05)
        ran, reports = self.compared(item)
        self.assertEqual(([False], 1), (ran, len(reports)))
        self.assertEqual(1, len(self.releases(item)))

    def test_a_checkout_that_moved_meanwhile_is_compared_again_under_the_lock(self):
        item, job = self.pending("then-release-sync-moved")
        time.sleep(0.05)
        files = host.release.entries(self.runner.blob, host.context_digest)
        real, moved = self.runner.snapshot, []
        def snapshot(*args, **kwargs):  # the checkout alone moves; the live release stays as it is
            return host.release.archive({**files, "v3/Cargo.toml": (0o644, b"edited in the checkout\n")}, host.context_digest) if moved else real(*args, **kwargs)
        with patch.object(self.runner, "snapshot", snapshot), patch.object(self.broker, "_current_release_blob", return_value=self.runner.blob):
            ran, reports = self.compared(item, lambda: moved.append(1))
        self.assertEqual([False, True], ran)
        self.assertEqual(["Cargo.toml"], [row["path"] for row in reports[0]["files"]])

    def test_the_reports_key_covers_every_input(self):
        blob, other = (host.release.archive({"v3/a": (0o644, body)}, lambda _: None) for body in (b"1", b"2"))
        base = [blob, blob, blob, ["v3/a"], 0, blob]
        keys = [self.broker._sync_key(*base)]
        for place, value in enumerate((other, other, other, ["v3/b"], 40, other)):
            keys.append(self.broker._sync_key(*[value if i == place else each for i, each in enumerate(base)]))
        keys.append(self.broker._sync_key(*base[:5], None))
        self.assertEqual(len(keys), len({repr(key) for key in keys}))

    def test_a_draft_edited_meanwhile_is_refused_as_before(self):
        item, job = self.pending("then-release-edited")
        time.sleep(0.05)
        with patch.object(self.broker, "_start_next"):
            self.merges(lambda: self.write(item, "README.md", "edited meanwhile\n"))
            self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))

    def test_an_in_app_requester_releases_through_the_app_entry(self):
        item, job = self.pending("then-release-in-app")
        job["then_release"]["local"] = False
        seen = []
        handle = self.broker.handle
        self.broker.handle = lambda request: seen.append(request) or handle(request)
        self.broker._then_release_pass()
        self.assertEqual("build_work", seen[0]["name"])
        self.assertNotIn("local_caller", seen[0]["trusted"])
        self.assertLessEqual(seen[0]["trusted"]["lease_until"], time.time() + 200)  # never longer than the app allows
        self.assertEqual(1, len(self.releases(item)))

    def test_a_failed_check_releases_nothing_and_says_why(self):
        item, job = self.pending("then-release-failed", status="failed")
        self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))
        self.assertEqual("open", item["status"])
        self.assertNotIn("then_release", item)
        self.assertEqual("not released: the check ended failed", job["then_release_outcome"])

    def test_a_changed_owner_or_revoked_authority_releases_nothing(self):
        item, job = self.pending("then-release-owner")
        job["then_release"]["ownership_epoch"] = (item.get("ownership_epoch") or 0) + 1
        self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))
        self.assertEqual("not released: the task changed owner", job["then_release_outcome"])
        item, job = self.pending("then-release-revoked")
        job["revoked"] = True
        self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))
        self.assertIn("authority changed", job["then_release_outcome"])

    def test_it_ends_by_the_clock_when_the_check_is_lost(self):
        item, job = self.pending("then-release-lease", status="running")
        job["lease_until"] = time.time() - 1
        self.broker._then_release_pass()
        self.assertIn("lease lapsed", job["then_release_outcome"])
        self.assertNotIn("then_release", item)
        item, job = self.pending("then-release-overrun", status="running")
        job["started_at"] = time.time() - 600 - host.THEN_RELEASE_GRACE_SECONDS - 5
        # A page test check may run longer, also after a sidekick attempt that did not count: only its lease ends it.
        kind = job["check_task"]; job["check_task"] = "ui_test"
        self.broker._then_release_pass()
        self.assertNotIn("then_release_outcome", job)
        job["check_task"] = kind
        self.broker._then_release_pass()
        self.assertEqual("not released: the check ran past its own time limit", job["then_release_outcome"])
        item, job = self.pending("then-release-still-running", status="running")
        self.broker._then_release_pass()
        self.assertIn("then_release", item)  # a running check inside its limit keeps the intent

    def test_a_refused_finish_is_the_outcome(self):
        item, job = self.pending("then-release-refused")
        job["inputs_sha256"] = job["check_result"]["inputs_sha256"] = "e" * 64  # finish refuses: digest does not match
        self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))
        self.assertTrue(job["then_release_outcome"].startswith("not released: finish refused: "))
        self.assertNotIn("then_release", item)

    def test_a_take_over_ends_it(self):
        item, job = self.pending("then-release-takeover", status="running")
        self.broker._then_release_end(item, "not released: the task was taken over")
        self.assertEqual("not released: the task was taken over", job["then_release_outcome"])
        self.assertNotIn("then_release", item)


class CombinedCarryTests(unittest.TestCase):
    """12-21: combined was missing from the kinds a re-merge keeps, so a combined check never survived one."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp = DraftRemergeTests.setUp
    tearDown = DraftRemergeTests.tearDown
    call = DraftRemergeTests.call
    begin = DraftRemergeTests.begin
    write = DraftRemergeTests.write
    publish = DraftRemergeTests.publish
    notes = DraftRemergeTests.notes
    stored = DraftRemergeTests.stored
    digest = DraftRemergeTests.digest

    def test_a_ui_release_keeps_a_combined_check(self):
        open_draft = self.begin("carry-combined-open")
        released = self.begin("carry-combined-ui")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(open_draft, "src/open_extra.rs", "fn open() {}\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        self.write(released, "web/carry.js", "export const x = 1;\n")
        before = self.digest(open_draft)
        job, _ = self.publish(released)
        job["changed_paths"] = ["v3/docs/r.md", "v3/web/carry.js"]
        self.broker._remerge_open_drafts(job, released, self.runner.blob)
        carried = self.stored(open_draft)["checks_carried"]
        self.assertIn("combined", carried["kinds"])
        self.assertIn(before, host.checked_digests(self.stored(open_draft), carried["inputs_sha256"], "combined"))


if __name__ == "__main__":
    unittest.main()
