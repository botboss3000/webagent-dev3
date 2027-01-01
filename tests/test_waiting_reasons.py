"""Waiting reasons (build-service/README.md "Waiting reasons"): a queued release that does not start carries
why, in plain words naming the holder, saved on its record and cleared at admission."""
import json
import os
import time
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

import test_admin_build as fixtures
from test_queue_merge import CRATES, Recorder

host = fixtures.host


class WaitingReasonTests(unittest.TestCase):
    def setUp(self):
        self.temp = fixtures.tempfile.TemporaryDirectory()
        self.state = fixtures.Path(self.temp.name) / "jobs"
        self.runner = fixtures.FakeRunner()
        self.base = fixtures.context(extra=CRATES)
        self.runner.blob = self.base
        for target in (patch.object(host.Broker, "_audit_config", lambda self: None),
                       patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": ""}),
                       patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": False})):
            target.start()
            self.addCleanup(target.stop)
        os.environ.pop("WEBAGENT_BUILD_CONFIG", None)
        self.broker = host.Broker(self.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.broker.pool = self.pool = Recorder()
        self.count = 0

    def tearDown(self):
        self.broker.shutdown()
        self.temp.cleanup()

    def queued(self, edits):
        job_id = fixtures.uuid.uuid4().hex[:8] + "-0000-4000-8000-" + fixtures.uuid.uuid4().hex[:12]
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "base.tar").write_bytes(self.base)
        (folder / "task.tar").write_bytes(fixtures.context(extra={**CRATES, **edits}))
        self.count += 1
        job = {"job_id": job_id, "request_key": "fixture-" + job_id, "status": "queued", "phase": "waiting",
               "operation": "build_deploy", "isolated": True, "created_at": self.count, "user_id": "fixture-user",
               "workspace": str(fixtures.uuid.uuid5(fixtures.uuid.NAMESPACE_URL, "s")), "access_fingerprint": "f" * 64,
               "lease_until": time.time() + 600, "images": {}, "log": "", "task_id": "task-%d" % self.count}
        self.broker.jobs[job_id] = job
        return job

    def start(self):
        with self.broker.lock:
            self.broker._start_next()
        return self.pool.calls

    def test_a_drain_is_named_on_the_job_and_cleared_at_admission(self):
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": "some-install"}))
        self.assertEqual([], self.start())
        self.assertIn("maintenance drain of the broker install of task some-install", job["waiting_reason"])
        self.assertIn(" since ", job["waiting_reason"])
        saved = json.loads((self.state / (job["job_id"] + ".json")).read_text())
        self.assertEqual(job["waiting_reason"], saved["waiting_reason"])
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.assertIs(job, self.start()[0][1][0])
        self.assertNotIn("waiting_reason", job)

    def parked(self, decision):
        """A built release that stands parked for its audit, whose gate now answers decision."""
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.start()
        self.pool.calls.clear()
        self.broker.active_jobs.clear()
        job.update(status="parked", phase="parked_for_audit", audit_id="aud-1", audit_resume=True,
                   parked_at=time.time(), park_expires_at=time.time() + 600)
        state = "awaiting_user" if decision == "hold" else "prebuild_passed"
        audit = Mock(**{"snapshot.return_value": {"state": state}, "_audit.return_value": {"state": state}})
        for name, value in (("audit", audit), ("_audit_gate", lambda broker, audit_id: dict(self.gate)),
                            ("_audit_skip_unassigned", lambda *args: None), ("_audit_queue_wait", lambda *args: None),
                            ("_audit_mark_passed", lambda *args: None), ("_audit_stop_sent_back", lambda *args: None),
                            ("_audit_start_proven", lambda *args: None)):
            target = patch.object(host.Broker, name, value)
            target.start()
            self.addCleanup(target.stop)
        self.gate = {"decision": decision, "deploy": decision == "allow"}
        return job

    def test_a_parked_release_does_not_start_again_while_an_install_drains(self):
        # #926, 12-31: 02dee2ea started again 38 s into a broker install's drain; the broker stopped 16 s later and the
        # release, built, tested and audited, ended as cancelled.
        job = self.parked("allow")
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": "some-install"}))
        self.assertEqual(0, len(self.start()))
        self.assertEqual("parked", job["status"])
        self.broker.request_shutdown()  # the install's restart leaves it parked, with its authority
        self.assertEqual(("parked", None), (job["status"], job.get("revoked")))
        self.broker.stopping = False
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.assertIs(job, self.start()[0][1][0])
        self.assertTrue(job["audit_resume"])

    def asked_then_moved(self):
        """A parked release whose audit asks the user; another release goes live before the answer."""
        job = self.parked("hold")
        with patch.object(host.Broker, "_queue_pause", lambda *args: "waits for the user's answer"):
            self.assertEqual([], self.start())
        self.assertEqual("queued", job["status"])
        self.runner.blob = fixtures.context(extra={**CRATES, "v3/crates/c/src/lib.rs": "c1"})
        self.gate = {"decision": "allow", "deploy": True}
        return job

    def test_a_release_asked_about_builds_again_on_source_that_moved_meanwhile(self):
        # #926, 12-31: 73c10363 failed here with "prepared release changed across broker restart"; nothing had restarted.
        job = self.asked_then_moved()
        first = job["inputs_sha256"]
        calls = self.start()
        self.assertEqual("admitted", job["phase"], job.get("reason"))
        self.assertIs(job, calls[0][1][0])
        self.assertNotEqual(first, job["inputs_sha256"])
        root = fixtures.Path(job["release_root"])
        self.assertEqual(("a1", "c1"), tuple((root / "v3/crates" / name / "src/lib.rs").read_text() for name in "ac"))
        prepared = host.release.snapshot(root, host.CONTEXT, host.context_digest)
        self.assertEqual(job["inputs_sha256"], host.context_digest(prepared)[0])

    def built_again(self, job, blob):
        """Run the started release up to its audit gate; the sources its images and tests were built from."""
        self.runner.build_ability_artifacts = lambda *args, **kwargs: []
        job.update(rust_tests={"status": "passed"}, images={"api": "old", "loop": "old"})
        self.runner.calls.clear()
        compares = bool(job.get("rebuild_on_resume"))
        with patch.object(host.Broker, "_audit_rebuilt") as compared, \
                patch.object(host.Broker, "_audit_deploy_allowed", lambda *args, **kwargs: False), \
                patch.object(host.Broker, "_start_next", lambda *args: None):
            self.broker._run(job, blob)
        self.assertNotIn(job["status"], ("failed", "cancelled"), job.get("reason"))
        builds = [row[1:] for row in self.runner.calls if row[0] == "build"]
        self.assertEqual([call(job, blob)] if builds and compares else [], compared.mock_calls)  # its change is compared first
        return builds

    def test_a_release_rebuilt_on_newer_source_builds_and_tests_that_source(self):
        job = self.asked_then_moved()
        first = job["inputs_sha256"]
        job["python_gate"] = "passed on the older source"
        _name, (_job, blob) = self.start()[0]
        self.assertNotIn("python_gate", job)  # its broker tests run again too
        newer = host.context_digest(blob)[0]
        self.assertNotEqual(first, newer)
        # The image build of the API compiles and runs the Rust tests: both images come from the newer source.
        self.assertEqual([("api", newer), ("loop", newer)], self.built_again(job, blob))
        self.assertEqual("passed", job["rust_tests"]["status"])
        self.assertNotIn("old", job["images"].values())

    def test_a_release_whose_compiled_source_moved_while_parked_builds_the_newer_source(self):
        # #926, 12-31: 468e499a built its old source a second time here and failed "runtime build inputs changed".
        job = self.parked("allow")
        first = job["inputs_sha256"]
        self.runner.blob = fixtures.context(extra={**CRATES, "v3/crates/c/src/lib.rs": "c1"})
        _name, (_job, old) = self.start()[0]
        verified = self.first_build(job)
        self.assertEqual([], self.built_again(job, old))  # the old source is not built again
        self.assertEqual("queued", job["status"])
        self.pool.calls.clear()
        _name, (_job, blob) = self.start()[0]
        newer = host.context_digest(blob)[0]
        self.assertNotEqual(first, newer)
        self.assertEqual([("api", newer), ("loop", newer)], self.built_again(job, blob))
        self.assertFalse(verified.exists())

    def first_build(self, job):
        """What a passed first build leaves in execution/<job id>; returns its verified.json."""
        folder = self.state / "execution" / job["job_id"]
        host.release.extract(folder / "source", (self.state / job["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        (folder / "verified.json").write_text(json.dumps({"inputs_sha256": job["inputs_sha256"], "artifacts": {}, "log": ""}))
        return folder / "verified.json"

    def rebuilt_once(self):
        """A release built again on moved source, with that build's receipts; returns it, its source and verified.json."""
        job = self.asked_then_moved()
        self.first_build(job)
        _name, (_job, blob) = self.start()[0]
        self.built_again(job, blob)
        return job, blob, self.receipts(job, blob)

    def receipts(self, job, blob):
        folder = self.state / "execution" / job["job_id"]
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "verified.json").write_text(json.dumps({"inputs_sha256": host.context_digest(blob)[0]}))
        job["image_receipts"] = {role: {"source_sha256": host.image_reuse_module.digest(blob)} for role in ("api", "loop")}
        return folder / "verified.json"

    def queue_again(self, job, **fields):
        self.pool.calls.clear()
        self.broker.active_jobs.clear()
        for key in ("rebuild_on_resume", "audit_resume", "sync_resume"):
            job.pop(key, None)
        job.update(status="queued", phase="waiting", lease_until=time.time() + 600, **fields)
        calls = self.start()
        self.assertEqual(1, len(calls), job.get("reason"))
        return calls[0][1][1]

    def test_a_third_start_on_unmoved_source_keeps_the_rebuilt_build(self):
        """The audit's second finding: an accepted page test, or a second question, threw the good rebuild away."""
        for fields in ({"sync_resume": True}, {"rebuild_on_resume": "a second question"}):
            with self.subTest(fields):
                self.setUp()
                job, blob, verified = self.rebuilt_once()
                again = self.queue_again(job, **fields)
                self.assertEqual(blob, again)
                self.assertTrue(job["build_leftovers"])
                self.built_again(job, again)
                self.assertTrue(verified.exists())
                self.assertNotIn("build_leftovers", job)

    def test_a_third_start_on_source_that_moved_again_removes_the_build(self):
        job, _blob, verified = self.rebuilt_once()
        self.runner.blob = fixtures.context(extra={**CRATES, "v3/crates/c/src/lib.rs": "c2"})
        newest = self.queue_again(job, rebuild_on_resume="a second question")
        digest = host.context_digest(newest)[0]
        self.assertEqual([("api", digest), ("loop", digest)], self.built_again(job, newest))
        self.assertFalse(verified.exists())

    def test_a_rebased_release_whose_images_name_older_source_removes_the_build(self):
        job = self.asked_then_moved()
        old = (self.state / job["job_id"] / "candidate.tar").read_bytes()
        verified = self.receipts(job, old)
        job["inputs_sha256"] = host.context_digest(self.runner.snapshot())[0]  # a rebase while parked moved only this
        _name, (_job, blob) = self.start()[0]
        self.built_again(job, blob)
        self.assertFalse(verified.exists())

    def test_the_real_executor_compiles_a_release_that_builds_again(self):
        """The audit's finding: the second build stopped with "Artifact source changed" on the first one's folder."""
        job = self.asked_then_moved()
        self.first_build(job)
        _name, (_job, blob) = self.start()[0]
        runner = SimpleNamespace(execution_application_blob=host.Runner.execution_application_blob, job_context=SimpleNamespace())
        worker = host.executor_module.Executor(runner, None, {"state_root": str(self.state)})
        worker.validate_compiler_recipe = worker.compiler_recipe = lambda *args: None
        compiled = []
        def compiling(*_args):  # the step after the source is laid out: whether a finished compile of it is kept
            source = self.state / "execution" / job["job_id"] / "source/v3/crates"
            compiled.append(tuple((source / name / "src/lib.rs").read_text() for name in "ac"))
            raise RuntimeError("compiling")
        worker.cached_engine = compiling
        fake = self.runner.build
        def build(source, job_id, role):
            if role == "api":
                with self.assertRaisesRegex(RuntimeError, "^compiling$"):
                    worker.engine(job, source, lambda root, data: host.release.extract(root, data, host.context_digest),
                                  lambda data: host.context_digest(data)[0])
            return fake(source, job_id, role)
        self.runner.build = build
        self.built_again(job, blob)
        self.assertEqual([("a1", "c1")], compiled)

    def test_a_release_that_builds_again_on_unmoved_source_keeps_its_build(self):
        job = self.asked_then_moved()
        self.runner.blob = self.base
        verified = self.first_build(job)
        _name, (_job, blob) = self.start()[0]
        self.built_again(job, blob)
        self.assertTrue(verified.exists())

    def test_a_release_that_builds_again_cannot_be_bumped(self):
        """#975: a bump removes the build folder, but the queued record of a later start still names the images built there."""
        job = self.asked_then_moved()
        verified = self.receipts(job, (self.state / job["job_id"] / "candidate.tar").read_bytes())
        self.start()
        job["status"] = "running"  # as _run sets it
        self.assertIn("image_receipts", json.loads((self.state / job["job_id"] / "queued.json").read_text()))
        with self.broker.lock:
            self.assertFalse(self.broker._bump_available(job))
            with self.assertRaisesRegex(ValueError, "rebuild or decision path and cannot be bumped"):
                self.broker._queue_move_subject(job, True, [], "back", None)
        self.assertTrue(verified.exists())

    def test_an_earlier_build_that_cannot_be_removed_ends_the_release_with_the_reason(self):
        job = self.asked_then_moved()
        _name, (_job, blob) = self.start()[0]
        with patch.object(host.Broker, "_clear_check_scratch", lambda *args: False), \
                patch.object(host.Broker, "_start_next", lambda *args: None):
            self.broker._run(job, blob)
        self.assertEqual("failed", job["status"])
        self.assertIn("earlier build could not be removed", job["reason"])

    def test_a_changed_release_folder_is_still_refused(self):
        job = self.asked_then_moved()
        self.start()
        root = fixtures.Path(job["release_root"])
        for change in ("marked", "unmarked"):
            self.pool.calls.clear()
            self.broker.active_jobs.clear()
            job.update(status="queued", phase="waiting", lease_until=time.time() + 600)
            if change == "unmarked":  # never went back to the queue for an answer: its first folder must match
                job.pop("rebuild_on_resume")
            else:
                (root / "v3/crates/a/src/lib.rs").chmod(0o600)
                (root / "v3/crates/a/src/lib.rs").write_text("other")
            self.assertEqual([], self.start())
            self.assertEqual(("failed", "admission_failed"), (job["status"], job["phase"]))
            self.assertIn("no longer matches", job["reason"])

    def test_a_scope_wait_names_the_running_holder(self):
        first = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        second = self.queued({"v3/crates/c/src/lib.rs": "c1"})
        self.start()
        first["status"] = "running"
        self.start()
        self.assertEqual(("queued", "waiting"), (second["status"], second["phase"]))
        self.assertIn(first["job_id"][:8], second["waiting_reason"])
        self.assertIn("task-1", second["waiting_reason"])


    def test_the_next_start_records_the_gap_since_the_slot_freed(self):
        # 12-21: release 7d5dfce4 started 79 s after e3e27546 freed the slot and nothing said why.
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.broker._slot_freed = {"at": time.time() - 79, "job": "e3e27546-0000-4000-8000-000000000000",
                                   "closeout_seconds": 1.2, "steps": {"finish_to_free": 2.0}}
        self.assertIs(job, self.start()[0][1][0])
        gap = job["start_gap"]
        self.assertGreaterEqual(gap["seconds"], 79)
        self.assertEqual("e3e27546-0000-4000-8000-000000000000", gap["after_job"])
        self.assertEqual(1.2, gap["closeout_seconds"])
        for step in ("finish_to_free", "housekeeping", "watchers", "lock_wait", "merge_and_precheck", "other"):
            self.assertIn(step, gap["steps"])
        self.assertAlmostEqual(gap["seconds"], sum(gap["steps"].values()), delta=0.01)
        self.assertNotIn("_slot_freed", self.broker.__dict__)

    def test_every_slot_job_notes_the_freed_slot_but_a_check_does_not(self):
        # 12-21: release fa5cca1b started 16 s after broker install cb02ab25 left the slot, with no start_gap.
        for operation in ("build_deploy", "host_service_deploy", "plugin_deploy", "ui_deploy"):
            self.broker.__dict__.pop("_slot_freed", None)
            self.broker._note_slot_freed({"job_id": "j-" + operation, "operation": operation,
                                          "finished_at": time.time() - 3, "closeout_seconds": 0.5})
            freed = self.broker._slot_freed
            self.assertEqual(("j-" + operation, 0.5), (freed["job"], freed["closeout_seconds"]))
            self.assertGreaterEqual(freed["steps"]["finish_to_free"], 3)
        self.broker.__dict__.pop("_slot_freed", None)
        self.broker._note_slot_freed({"job_id": "c", "operation": "check", "finished_at": time.time()})
        self.broker._note_slot_freed({"job_id": "u", "operation": "ui_deploy", "parallel_ui": True})
        self.assertNotIn("_slot_freed", self.broker.__dict__)

    def test_a_release_admitted_before_the_previous_runner_freed_the_slot_still_gets_its_gap_once(self):
        # 12-21: 893778b6 started 10 s after broker release 3b7a11e2 finished, before 3b7a11e2's runner thread freed
        # the slot, and had no start_gap; the slot freed afterwards must not open a second gap for the next start.
        done = {"job_id": "3b7a11e2-0000-4000-8000-000000000000", "operation": "host_service_deploy", "status": "completed",
                "finished_at": time.time() - 10, "closeout_seconds": 2.0, "finish_steps": {"lock_wait": 1.2}, "created_at": 1}
        self.broker.jobs[done["job_id"]] = done
        self.broker.__dict__.pop("_slot_freed", None)
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.assertIs(job, self.start()[0][1][0])
        gap = job["start_gap"]
        self.assertEqual((gap["after_job"], gap["closeout_seconds"], gap["finish_steps"], gap["before_slot_freed"]),
                         (done["job_id"], 2.0, {"lock_wait": 1.2}, True))
        self.assertGreaterEqual(gap["seconds"], 10)
        self.broker._note_slot_freed(done)  # the runner thread frees the slot afterwards
        self.assertNotIn("_slot_freed", self.broker.__dict__)

    def test_a_release_queued_after_the_slot_freed_shows_the_idle_part(self):
        # 12-21: b0cfc018 started 317 s after fa5cca1b freed the slot, but was queued only 10 s before it started.
        freed = time.time() - 317
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        job["created_at"] = freed + 308
        self.broker._slot_freed = {"at": freed, "job": "fa5cca1b-0000-4000-8000-000000000000",
                                   "closeout_seconds": 5.3, "steps": {"finish_to_free": 30.8}}
        self.assertIs(job, self.start()[0][1][0])
        steps = job["start_gap"]["steps"]
        self.assertAlmostEqual(308 - 30.8, steps["idle_before_queued"], delta=0.5)
        self.assertLess(steps["other"], 15)
        self.assertAlmostEqual(job["start_gap"]["seconds"], sum(steps.values()), delta=0.01)

    def test_the_draft_re_merge_runs_after_the_slot_is_free_and_finish_steps_are_timed(self):
        # 12-21: fa5cca1b left the slot 31 s after it finished (closeout 5 s); the open-draft re-merge ran in between.
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        (name, (started, blob)), = self.start()
        started["status"] = "running"
        self.broker.job_cancellations.setdefault(job["job_id"], host.threading.Event()).set()
        self.broker.__dict__.setdefault("_after_publication", {})[job["job_id"]] = (job, {}, b"")
        seen = []
        def remerge(*pending):
            seen.append((job["job_id"] in self.broker.active_jobs, self.broker.__dict__.get("_slot_freed", {}).get("job")))
        with patch.object(self.broker, "_remerge_open_drafts", remerge):
            self.broker._run(job, blob)
        self.assertEqual([(False, job["job_id"])], seen)
        self.assertIn("after_publication_seconds", job)
        for step in ("join_early", "publication_release", "reconcile", "lock_wait"):
            self.assertIn(step, job["finish_steps"])
        self.assertEqual(job["finish_steps"], self.broker._slot_freed["finish_steps"])

    def test_a_release_starting_during_the_draft_re_merge_starts_on_the_published_source(self):
        # The re-merge runs after the slot is free, so the next release may start while it runs. A queued release
        # never starts from a draft: finish sealed its base and edits, and admission merges them onto the live
        # (just published) source, so the re-merge of open drafts cannot leave it on old source.
        import threading
        clash = self.queued({"v3/crates/c/src/lib.rs": "c1"})           # same lines as the publication; first in line
        stale = self.queued({"v3/crates/a/src/lib.rs": "a1"})           # sealed before the publication
        self.runner.blob = fixtures.context(extra={**CRATES, "v3/crates/c/src/lib.rs": "published"})
        prev = {"job_id": "prev"}
        self.broker.__dict__.setdefault("_after_publication", {})["prev"] = (prev, {}, self.runner.blob)
        entered, go = threading.Event(), threading.Event()
        def remerge(*pending):
            entered.set()
            go.wait(5)
        with patch.object(self.broker, "_remerge_open_drafts", remerge):
            worker = threading.Thread(target=self.broker._after_publication_work, args=(prev,))
            worker.start()
            self.assertTrue(entered.wait(5))
            calls = self.start()                                        # does not wait for the re-merge
            self.assertTrue(worker.is_alive())
            go.set()
            worker.join(5)
        (_, (started, candidate)), = calls
        self.assertIs(stale, started)
        files = host.release.entries(candidate, host.context_digest)
        self.assertEqual(b"published", files["v3/crates/c/src/lib.rs"][1])
        self.assertEqual(b"a1", files["v3/crates/a/src/lib.rs"][1])
        # A sealed edit on the same lines is refused with its conflict named, never built on the old source.
        self.assertEqual(("failed", "admission_failed"), (clash["status"], clash["phase"]))
        self.assertEqual(["crates/c/src/lib.rs"], [c["path"] for c in clash["promotion_conflict"]["conflicts"]])

    def test_a_merged_group_start_records_the_gap(self):
        first = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        second = self.queued({"v3/crates/c/src/lib.rs": "c1"})
        for job in (first, second):
            job["check_evidence"] = {"status": "passed"}
            job["workspace"] = str(fixtures.uuid.uuid4())
        self.broker._slot_freed = {"at": time.time() - 16, "job": "cb02ab25-0000-4000-8000-000000000000",
                                   "closeout_seconds": None, "steps": {"finish_to_free": 0.1}}
        with patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": True, "merge_max_members": 4}):
            calls = self.start()
        group = calls[0][1][0]
        self.assertEqual([first["job_id"], second["job_id"]], group["merge_members"])
        self.assertGreaterEqual(group["start_gap"]["seconds"], 16)
        self.assertEqual("cb02ab25-0000-4000-8000-000000000000", group["start_gap"]["after_job"])
        saved = json.loads((self.state / (group["job_id"] + ".json")).read_text())
        self.assertEqual(group["start_gap"], saved["start_gap"])
        self.assertNotIn("_slot_freed", self.broker.__dict__)

if __name__ == "__main__":
    unittest.main()
