"""Early release work, stage 1 (build-service/README.md "Early release work", scheduler.early_release_work, off by
default). Rule under test: nothing goes live unless the full suite passed and the binaries were compiled on exactly the
released inputs; the early job only writes the record a release already checks, and any mismatch means the release
compiles and tests itself."""
import hashlib
import json
import tempfile
import threading
import time
import types
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

import test_queue_merge as qm
import test_admin_build as fixtures
import test_broker_speed_overlap as overlap
import test_warm_target as warm
import test_then_release

host = qm.host
executor_module = host.executor_module
Executor = executor_module.Executor
SERVICE = Path(__file__).resolve().parents[1] / "build-service"
MAIN, LIB, NOTE = "v3/src/main.rs", "v3/src/lib.rs", "v3/docs/note.md"
SOURCE = {MAIN: "fn main() {}", LIB: "pub fn a() {}", NOTE: "one"}


def early(mode="on", **extra):
    return patch.dict(host.CONFIG["scheduler"], {"early_release_work": mode, **extra})


class Compiled(Exception):
    """The release went past the kept record and compiles itself."""


class EvidenceTests(unittest.TestCase):
    """What a release reuses of a finished early job: the real record writer and the real lookup, on real files."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.image = "sha256:" + "7" * 64
        self.config = {"state_root": str(self.root), "scheduler": {}}
        self.program = b"sidekick program"
        self.phases = []
        self.runner = types.SimpleNamespace(
            execution_application_blob=host.Runner.execution_application_blob, execution_entries=host.Runner.execution_entries,
            execution_source_digest=lambda root: "same", execution_source_digest_blob=lambda blob: "same",
            compiler_runtime=lambda *a: {"image": self.image}, resource_progress=lambda job: None)
        self.worker = Executor(self.runner, None, self.config)
        self.worker.sidekick_program = lambda: self.program
        for name in ("validate_compiler_recipe", "test_manifest", "restore_test_support", "attest_release_base"):
            setattr(self.worker, name, Mock(return_value=False))
        # These kept outputs have no test manifest, so the check and copy run here with it mocked, not in the helper process.
        self.worker.take_kept_output = self.worker.check_and_copy_kept_output
        self.worker.focused_tests = Mock(return_value="")
        self.worker.sidekick = Mock(return_value=None)
        self.worker.dependencies = Mock(side_effect=Compiled)
        def phase(job, name, *args, **kwargs):
            self.phases.append(name)
            return "test result: ok. 1 passed; 0 failed; 0 ignored"
        self.worker.phase = phase
        self.early_id = str(uuid.uuid4())
        self.keep(self.blob())

    def blob(self):
        return fixtures.context(extra=SOURCE)

    def keep(self, blob, log="Tests: 9 passed"):
        """The record a finished early job leaves (retain_engine), as _engine writes it."""
        artifacts = self.root / "execution" / self.early_id / "output/artifacts"
        (artifacts / "stable").mkdir(parents=True)
        (artifacts / "tests").mkdir()
        (artifacts / "webagent-v3").write_bytes(b"early binary")
        (artifacts / "tests/webagent_v3-0123456789abcdef").write_bytes(b"test binary")
        for name in ("smoke", "mode-equivalence", "linker-proof"):
            (artifacts / "stable" / (name + ".json")).write_text("{}")
        self.artifacts = artifacts
        self.worker.retain_engine({"job_id": self.early_id}, self.worker.runner.execution_application_blob(blob),
                                  ["src/main.rs", "src/lib.rs"], self.worker.artifact_hashes(artifacts), log)

    def release(self, blob):
        """A release's own engine step on blob: its job record, or Compiled when it builds itself."""
        job = {"job_id": str(uuid.uuid4()), "operation": "build_deploy"}
        artifacts, tests = self.worker.engine(job, blob, lambda root, data: (root / "v3").mkdir(parents=True, exist_ok=True),
                                              lambda data: host.context_digest(data)[0], defer_tests=True)
        tests.result()
        self.assertEqual(b"early binary", (artifacts / "webagent-v3").read_bytes())
        return job

    def test_matching_release_reuses_compile_and_tests(self):
        job = self.release(self.blob())
        self.assertEqual(self.early_id, job["compiler_artifact_reuse"])
        self.assertEqual((self.early_id, "reused_completed_workspace_suite"),
                         (job["test_reuse"]["source_job_id"], job["test_reuse"]["decision"]))
        self.assertEqual([], self.phases)  # no compile and no test ran

    def test_release_with_other_inputs_ignores_the_early_result(self):
        # Each case differs in one input: the release never takes the early job's tests.
        def replayed(blob):
            self.phases.clear()
            job = self.release(blob)
            self.assertNotIn("test_reuse", job)
            self.assertEqual(["test"], self.phases)  # every kept test executable ran again on this release's source
        replayed(fixtures.context(extra={**SOURCE, NOTE: "two"}))
        self.program = b"another sidekick program"
        self.keep_again()
        self.program = b"changed after the early run"
        replayed(self.blob())

    def keep_again(self):
        import shutil
        shutil.rmtree(self.root / "engine-artifacts")
        shutil.rmtree(self.root / "execution" / self.early_id)
        self.keep(self.blob())

    def test_another_executor_kernel_or_thread_count_replays_the_tests(self):
        proof = self.worker.test_proof
        for field in ("executor_sha256", "kernel", "toolchain", "test_threads", "sidekick_program_sha256"):
            self.keep_again()
            with patch.object(self.worker, "test_proof", lambda blob, job=None, field=field: {**proof(blob), field: "changed"}):
                self.assertNotIn("test_reuse", self.release(self.blob()), field)

    def test_changed_rust_file_recompiles(self):
        with self.assertRaises(Compiled):
            self.release(fixtures.context(extra={**SOURCE, LIB: "pub fn a() { }"}))

    def test_another_compiler_image_recompiles(self):
        self.image = "sha256:" + "8" * 64
        with self.assertRaises(Compiled):
            self.release(self.blob())

    def test_tampered_early_artifact_is_refused(self):
        (self.artifacts / "webagent-v3").write_bytes(b"other bytes")
        with self.assertRaisesRegex(ValueError, "Cached compiler output changed"):
            self.release(self.blob())

    def test_an_early_job_adds_nothing_to_a_kept_record_and_replays_no_test_here(self):
        job = {"job_id": str(uuid.uuid4()), "operation": "check", "check_task": "early_release"}
        with self.assertRaisesRegex(executor_module.EarlyReleaseUnused, "already kept"):
            self.worker.engine(job, self.blob(), lambda root, data: (root / "v3").mkdir(parents=True, exist_ok=True), lambda data: "d")
        self.assertEqual([], self.phases)


class EngineRunTests(unittest.TestCase):
    """The early job is the release's own _engine run; these are its differences."""
    engine = overlap.EarlyPackagingTests.engine

    def early(self, prepare=None, **options):
        def ready(worker, job, seen):
            worker.early_target_take = lambda job, output: True
            worker.runner.job_context.event = threading.Event()
            seen["worker"] = worker
            if prepare is not None:
                prepare(worker, job, seen)
        return self.engine(sidekick=True, extra={"operation": "check", "check_task": "early_release"}, prepare=ready, **options)

    def test_a_passed_early_job_leaves_the_record_with_its_test_log(self):
        seen = self.early()
        self.assertNotIn("error", seen)
        self.assertIn("1 passed", seen["kept"][0])

    def test_failed_early_suite_leaves_no_test_evidence(self):
        seen = self.early(suite_error=overlap.FAILED)
        self.assertEqual([], seen["kept"])  # nothing at all, not even the compile without proof
        self.assertFalse(seen["verified"])
        self.assertIn("full suite failed", seen["job"]["early_end"]["reason"])

    def test_failed_core_check_keeps_nothing(self):
        def core(worker, job, seen):
            half = worker.sidekick_test_half
            def failing(job, blob, application, output, settings, state):
                try:
                    return half(job, blob, application, output, settings, state)
                finally:
                    state["core"] = ("", RuntimeError("error[E0433]: core features"))
            worker.sidekick_test_half = failing
        seen = self.early(core)
        self.assertIn("core features", seen["error"])
        self.assertEqual([], seen["kept"])

    def test_early_job_never_tests_on_the_server(self):
        def off(worker, job, seen):
            worker.sidekick = Mock(return_value=None)
        def busy(worker, job, seen):
            worker.sidekick_claim = Mock(side_effect=executor_module.SidekickDeclined("sidekick busy: job x"))
        def lost(worker, job, seen):
            worker.sidekick_test_half = Mock(side_effect=OSError("connection lost"))
        def taken(worker, job, seen):
            def half(*args):
                worker.preempted[job["job_id"]] = "r" * 36
                raise RuntimeError("cancelled there")
            worker.sidekick_test_half = half
        for prepare, words in ((off, "off or paused"), (busy, "not free"), (lost, "did not finish"), (taken, "took the sidekick")):
            seen = self.early(prepare)
            told = (seen["job"].get("early_end") or {}).get("reason") or seen["error"]
            self.assertIn(words, told)
            self.assertNotIn("test", [name for name, _, _ in seen["phases"]])
            self.assertEqual([], seen["kept"])

    def test_a_pre_empted_early_job_is_no_sidekick_failure(self):
        notes = []
        def taken(worker, job, seen):
            worker.sidekick_note = lambda *a, **k: notes.append(a)
            def half(*args):
                worker.preempted[job["job_id"]] = "r" * 36
                raise RuntimeError("cancelled there")
            worker.sidekick_test_half = half
        self.early(taken)
        self.assertEqual([], notes)

    def test_it_adopts_no_compile_ahead_result(self):
        def ahead(worker, job, seen):
            worker.ahead_adopt = Mock(side_effect=AssertionError("adopted"))
        self.assertNotIn("error", self.early(ahead))

    def test_its_check_leaves_the_sidekick_to_it(self):
        worker = Executor(types.SimpleNamespace(), None, {"state_root": "/nonexistent", "scheduler": {}})
        worker.sidekick_checks_on = lambda job=None: True
        worker.sidekick = Mock(return_value=None)
        self.assertIsNone(worker.sidekick_for_check({"job_id": "c", "early_release": {"state": "running"}}))
        worker.sidekick.assert_not_called()
        worker.free_own_hold = Mock()
        worker.sidekick_for_check({"job_id": "c", "early_release": {"state": "stopped"}})
        worker.sidekick.assert_called_once()


class WarmFolderTests(warm.WarmTargetTests):
    """Stopping an early job in mid compile costs the next release nothing: it works on the backup copy."""

    def early_job(self):
        job, source, output = self.job()
        job["check_task"] = "early_release"
        self.worker.early_target_take(job, output)
        self.worker.warm_target_prepare(job, self.blob, source, output, True)
        return job, source, output

    def test_a_stop_in_mid_compile_leaves_the_warm_folder_for_the_next_release(self):
        self.cycle()
        slot, inode = self.slot(), (self.slot() / "target").stat().st_ino
        job, _, output = self.early_job()
        self.compile(output, body=b"half written")
        self.worker.warm_target_return(job, PermissionError("cancelled"))
        self.join_backup()
        self.assertEqual(("discarded", "stopped"), (job["warm_target"]["returned"], job["warm_target"]["return_reason"]))
        self.assertFalse((output / "target").exists())
        self.assertTrue((slot / "backup/target").is_dir())  # copied again for the next early job
        following, _, following_output = self.job()
        self.assertTrue(self.worker.warm_target_take(following, following_output))
        self.assertEqual("used", following["warm_target"]["decision"])
        self.assertEqual(inode, (following_output / "target").stat().st_ino)  # the very folder it would have had

    def test_a_release_can_take_the_warm_folder_while_an_early_job_runs(self):
        self.cycle()
        job, _, output = self.early_job()
        releasing, source, release_output = self.job()
        self.assertTrue(self.worker.warm_target_take(releasing, release_output))
        self.compile(output)
        self.worker.warm_target_return(job, None)
        self.assertEqual("a_release_used_the_warm_folder_meanwhile", job["warm_target"]["return_reason"])
        self.assertEqual(releasing["job_id"], json.loads((self.slot() / "in-use.json").read_text())["job_id"])
        self.worker.warm_target_prepare(releasing, self.blob, source, release_output, True)
        self.worker.warm_target_return(releasing, None)
        self.assertEqual("adopted", releasing["warm_target"]["returned"])

    def test_a_finished_early_folder_becomes_the_warm_folder_and_the_old_one_its_backup(self):
        first, _, _, _ = self.cycle()
        self.worker.warm_backup_start = lambda slot, record: None
        old = (self.slot() / "target").stat().st_ino
        job, _, output = self.early_job()
        self.compile(output, body=b"newer")
        self.worker.warm_target_return(job, None)
        slot = self.slot()
        self.assertEqual("adopted", job["warm_target"]["returned"])
        self.assertEqual(b"newer", (slot / "target/release/deps/webagent_v3-aa").read_bytes())
        # The previous warm folder is the backup at once, before any copy could have been made.
        self.assertEqual(old, (slot / "backup/target").stat().st_ino)
        self.assertEqual(first["job_id"], json.loads((slot / "backup/state.json").read_text())["last_job_id"])
        self.assertFalse((slot / "in-use.json").exists())
        following, _, following_output = self.job()
        self.assertTrue(self.worker.warm_target_take(following, following_output))
        self.assertEqual("used", following["warm_target"]["decision"])

    def sound(self, last_job):
        """The warm folder and its backup are complete, identical and both from last_job; nothing is left over."""
        slot = self.slot()
        for folder in (slot, slot / "backup"):
            self.assertEqual(last_job, json.loads((folder / "state.json").read_text())["last_job_id"])
            self.assertEqual(self.worker.warm_inventory(folder / "target"), json.loads((folder / "inventory.json").read_text())["files"])
        self.assertEqual({"target", "backup", "state.json", "sources.json", "inventory.json"}, {p.name for p in slot.iterdir()})

    def test_two_early_jobs_in_a_row_both_start_and_are_both_adopted(self):
        # The release after each one reuses its record and compiles nothing, so no release refreshes the backup.
        self.cycle()
        for body in (b"first early", b"second early"):
            self.assertIsNone(self.worker.early_target_state()[1])
            job, _, output = self.early_job()
            self.compile(output, body=body)
            self.worker.warm_target_return(job, None)
            self.join_backup()
            self.assertEqual("adopted", job["warm_target"]["returned"])
            self.assertEqual("made", job["warm_target"]["backup"])
            self.assertEqual(body, (self.slot() / "target/release/deps/webagent_v3-aa").read_bytes())
            self.assertEqual(body, (self.slot() / "backup/target/release/deps/webagent_v3-aa").read_bytes())
            self.sound(job["job_id"])
        self.assertEqual(3, json.loads((self.slot() / "state.json").read_text())["builds"])

    def test_a_stale_backup_is_copied_again_when_nothing_else_does(self):
        # For example the copy after an adoption was lost to a broker restart.
        first, _, _, _ = self.cycle()
        last, _, _, _ = self.cycle()
        state = self.slot() / "backup/state.json"
        state.write_text(json.dumps({**json.loads(state.read_text()), "last_job_id": first["job_id"]}))
        self.assertIn("being copied", self.worker.early_target_state()[1])
        self.join_backup()
        self.assertIsNone(self.worker.early_target_state()[1])
        self.sound(last["job_id"])

    def test_without_a_ready_backup_it_does_not_start(self):
        with self.assertRaisesRegex(executor_module.EarlyReleaseUnused.__mro__[1], "no warm release folder"):
            self.early_job()
        self.cycle()
        (self.slot() / "in-use.json").write_text("{}")
        self.assertIn("using the warm release folder", self.worker.early_target_state()[1])


# Only the early cases of the shared fixture run here.
for _name in [n for n in dir(warm.WarmTargetTests) if n.startswith("test_")]:
    setattr(WarmFolderTests, _name, None)


class BrokerTests(unittest.TestCase):
    """The broker side: when it starts, what stops it, how long a release waits, what is recorded."""
    tearDown = test_then_release.ThenReleaseTests.tearDown
    call = test_then_release.ThenReleaseTests.call
    begin = test_then_release.ThenReleaseTests.begin
    action = test_then_release.ThenReleaseTests.action
    write = test_then_release.ThenReleaseTests.write
    digest = test_then_release.ThenReleaseTests.digest
    check = test_then_release.ThenReleaseTests.check
    releases = test_then_release.ThenReleaseTests.releases
    _evidence = test_then_release.ThenReleaseTests._evidence

    def setUp(self):
        test_then_release.ThenReleaseTests.setUp(self)
        self.broker.pool = qm.Recorder()
        self.broker.scheduler.mode = "enforce"
        self.broker.EARLY_REVIEW_SECONDS = 0.05
        runner = self.broker.runner
        runner.execution_application_blob = host.Runner.execution_application_blob
        runner.job_context = threading.local()
        self.engine_calls, self.go = [], threading.Event()
        self.outcome = None
        worker = runner.executor
        worker.sidekick = lambda job: {"host": "h"}
        worker.early_target_state = lambda job=None: ("slot", None)
        def engine(job, blob, extract, digest, defer_tests=False):
            self.engine_calls.append((job, blob))
            event = runner.job_context.event
            while not self.go.wait(0.02):
                if event.is_set():
                    raise PermissionError("cancelled")
            if self.outcome:
                raise self.outcome(job)
            return "artifacts", "suite log"
        worker.engine = engine
        plan = patch.object(host.Broker, "_release_plan", lambda *a, **k: {"operation": self.operation, "refusal": None})
        self.operation = "build_deploy"
        self.plan = plan

    def started(self, label="early-work", setting="on", **extra):
        """A then_release check that starts under the setting; its task, check job and early handle."""
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        with early(setting, **extra), self.plan:
            result = self.check(item, check="test", then_release=True)
            # An early job that ends at once is already the last one here, not the running one.
            handle = next((h for h in (self.broker.__dict__.get("_early_running"), self.broker.__dict__.get("_early_last"))
                           if h is not None and h["check"] == result["job_id"]), None)
            self.until(lambda: handle is None or handle["done"].is_set() or self.engine_calls)
        return item, self.broker.jobs[result["job_id"]], handle

    def until(self, condition, seconds=5):
        end = time.time() + seconds
        while not condition():
            self.assertLess(time.time(), end, "timed out")
            time.sleep(0.01)

    def release_of(self, item, check, **extra):
        job = {"job_id": str(uuid.uuid4()), "operation": "build_deploy", "status": "running", "isolated": True, "task_id": item["task_id"],
               "created_at": time.time(), "check_evidence": {"job_id": check["job_id"], "status": "passed"}, "user_id": "u", "workspace": "w", **extra}
        self.broker.jobs[job["job_id"]] = job
        return job

    def ended(self, handle):
        self.assertTrue(handle["done"].wait(5))
        return self.broker.jobs.get(handle["job_id"])

    def test_off_changes_nothing(self):
        # Default and explicit off: no job, thread, wait or record field. The one difference left is the sidekick
        # program in test_proof (test below), a stricter match for every release.
        before = {t.name for t in threading.enumerate()}
        item, check, handle = self.started(setting="off")
        self.assertIsNone(handle)
        self.assertNotIn("early_release", check)
        self.assertEqual([], self.engine_calls)
        self.assertNotIn("_early_last", self.broker.__dict__)
        self.assertFalse({t.name for t in threading.enumerate()} - before & {"early-release", "early-release-watch"})
        release = self.release_of(item, check)
        with early("off"):
            self.assertIsNone(self.broker._early_join(release, "i"))
        self.assertNotIn("early_release", release)
        self.assertNotIn("early_release", {j.get("check_task") for j in self.broker.jobs.values()})
        defaults = host._config_module.scheduler_defaults()
        self.assertEqual(("off", 300), (defaults["early_release_work"], defaults["early_release_wait_seconds"]))
        with patch.object(host.Broker, "_merge_settings", lambda self: None):
            self.assertEqual("off", self.broker._early_setting()[0])  # an unreadable file reads as off
        with patch.object(host.Broker, "_merge_settings", lambda self: {}):
            self.assertEqual(("off", 300), self.broker._early_setting())

    def test_the_only_change_with_the_setting_off_is_the_sidekick_program_in_the_test_proof(self):
        worker = Executor(types.SimpleNamespace(execution_entries=lambda blob: {}, compiler_runtime=lambda *a: {"image": "i"}), None,
                          {"state_root": "/nonexistent", "scheduler": {}})
        self.assertEqual({"policy", "source_sha256", "toolchain", "compiler_recipe", "architecture", "kernel", "executor_sha256", "identities",
                          "test_threads", "suite_side_threads", "sidekick_program_sha256"}, set(worker.test_proof(b"")))
        self.assertEqual(hashlib.sha256((SERVICE / "sidekick.py").read_bytes()).hexdigest(), worker.test_proof(b"")["sidekick_program_sha256"])

    def test_the_settings_are_validated_and_read_live(self):
        config = host._config_module
        self.assertLessEqual({"early_release_work", "early_release_wait_seconds"}, config.LIVE_KEYS & config.SCHEDULER_KEYS)
        source = (SERVICE / "config.py").read_text()
        self.assertIn('policy.get("early_release_work","off")not in("off","on","stacked")', source)

    def test_early_source_equals_the_release_candidate(self):
        item, check, handle = self.started()
        job, blob = self.engine_calls[0]
        self.assertEqual(("early_release", "running", None), (job["check_task"], job["status"], job["task_id"]))
        self.go.set()
        self.ended(handle)
        # The release the check leads to, started by the queue itself.
        check.update(status="completed", check_result={"inputs_sha256": check["inputs_sha256"], "status": "completed"},
                     rust_tests={"status": "passed"})
        with early("on"):
            self.broker._then_release_pass()
        (release,) = self.releases(item)
        candidate = self.broker.state / release["job_id"] / "candidate.tar"
        self.assertTrue(candidate.is_file())
        self.assertEqual(host.context_digest(blob)[0], host.context_digest(candidate.read_bytes())[0])
        self.assertEqual(handle["inputs"], host.context_digest(host.Runner.execution_application_blob(candidate.read_bytes()))[0])

    def test_check_failure_cancels_the_early_job_and_releases_nothing(self):
        item, check, handle = self.started()
        with early("on"):
            check["status"] = "failed"
            job = self.ended(handle)
            self.broker._then_release_pass()
        self.assertEqual(("cancelled", "stopped"), (job["status"], job["early_release"]["state"]))
        self.assertIn("the check ended failed", job["reason"])
        self.assertEqual([], self.releases(item))

    def test_a_passed_early_job_alone_never_releases(self):
        item, check, handle = self.started()
        self.go.set()
        job = self.ended(handle)
        self.assertEqual("completed", job["status"])
        check["status"] = "failed"
        with early("on"):
            self.broker._then_release_pass()
        self.assertEqual([], self.releases(item))

    def test_dropping_release_when_passed_cancels_it(self):
        item, check, handle = self.started()
        with early("on"):
            self.call("build_work", {"action": "check_release_cancel", "task_id": item["task_id"]})
            job = self.ended(handle)
        self.assertIn("release-when-passed ended", job["reason"])

    def test_release_or_install_cancels_early_work(self):
        _, _, handle = self.started()
        other = {"job_id": str(uuid.uuid4()), "operation": "build_deploy", "status": "queued", "task_id": "other-task", "created_at": 1}
        with early("on"), self.broker.lock:
            self.broker.jobs[other["job_id"]] = other
            self.broker._early_review()  # as at the top of every _start_next
            self.assertTrue(handle["event"].is_set())
        self.assertIn("release %s of task other-task" % other["job_id"][:8], self.ended(handle)["reason"])
        del self.broker.jobs[other["job_id"]]
        self.engine_calls.clear()
        _, _, handle = self.started("early-install")
        with early("on"), patch.object(host.Broker, "_install_hold", lambda self: "broker-task"):
            self.assertIn("a broker install is waiting", self.ended(handle)["reason"])

    def test_its_own_release_does_not_cancel_it_even_before_the_check_names_it(self):
        item, check, handle = self.started()
        check["status"] = "completed"
        self.release_of(item, check, status="queued")  # finish queued it; then_release_job is written after that
        with early("on"):
            self.broker._early_review()
            self.assertFalse(handle["event"].is_set())
        self.go.set()
        self.ended(handle)

    def test_it_does_not_start_beside_other_work_and_the_check_says_why(self):
        self.broker.jobs["o"] = {"job_id": "o" * 8, "operation": "ui_deploy", "status": "queued", "task_id": "page-task", "created_at": 1}
        _, check, handle = self.started()
        self.assertIsNone(handle)
        self.assertEqual({"state": "not_started", "reason": "release oooooooo of task page-task is queued or running"}, check["early_release"])
        del self.broker.jobs["o"]
        self.broker.runner.executor.sidekick = lambda job: None
        self.assertEqual("the sidekick is off or paused", self.started("early-two")[1]["early_release"]["reason"])
        self.broker.runner.executor.sidekick = lambda job: {"host": "h"}
        self.broker.runner.executor.early_target_state = lambda job=None: ("slot", "the backup copy is not ready")
        # The two checks above still run: a third needs a third place (max_rust_checks).
        with patch.dict(self.broker.scheduler.config.setdefault("scheduler", {}), {"max_rust_checks": 3}):
            self.assertEqual("the backup copy is not ready", self.started("early-three")[1]["early_release"]["reason"])

    def test_a_release_that_compiles_nothing_gets_no_early_job(self):
        self.operation = "plugin_deploy"
        _, check, handle = self.started()
        self.assertIsNone(self.ended(handle))
        self.assertIn("compiles nothing (plugin_deploy)", check["early_release"]["reason"])

    def test_the_early_job_holds_no_build_slot_and_waits_for_nobody(self):
        _, _, handle = self.started()
        self.assertNotIn(handle["job_id"], self.broker.active_jobs)
        queued = {"job_id": "q" * 36, "operation": "build_deploy", "status": "queued", "task_id": "t", "created_at": time.time() + 5}
        self.broker.jobs[queued["job_id"]] = queued
        self.assertNotIn(handle["job_id"][:8], [row["job_id"] for row in self.broker._queue_block(queued).get("ahead", [])])
        resources = (SERVICE / "resources.py").read_text()
        # The running release waits for this very compile, so it must not wait for the release's.
        self.assertIn('job.get("check_task")!="early_release"and self.release_compile_ahead(job)', resources)
        self.go.set()
        self.ended(handle)

    # ---- the release's side ---------------------------------------------------------------------------------------

    def joined(self, release, inputs, evidence=(), **settings):
        with early("on", **settings):
            settle = self.broker._early_join(release, inputs)
        release.update(evidence)
        settle()
        return release["early_release"]

    def test_a_release_waits_for_its_early_job_and_records_what_it_used(self):
        item, check, handle = self.started()
        check["status"] = "completed"
        release = self.release_of(item, check)
        threading.Timer(0.3, self.go.set).start()
        record = self.joined(release, handle["inputs"], {"compiler_artifact_reuse": handle["job_id"],
                                                         "test_reuse": {"source_job_id": handle["job_id"]}})
        self.assertEqual(("used", "used", "used"), (record["decision"], record["compile"], record["tests"]))
        self.assertGreater(record["waited_seconds"], 0)
        self.assertNotIn("reason", record)

    def test_release_waits_then_builds_itself(self):
        # At the limit from the setting, not a fixed number.
        item, check, handle = self.started()
        check["status"] = "completed"
        started = time.time()
        record = self.joined(self.release_of(item, check), handle["inputs"], early_release_wait_seconds=1)
        self.assertLess(time.time() - started, 4)
        self.assertEqual("not_used", record["decision"])
        self.ended(handle)
        self.assertIn("still running after the release waited 1 s", handle["reason"])

    def test_an_early_failure_ends_the_wait_at_once(self):
        def failed(job):
            job["early_end"] = {"reason": "its full suite failed: a::b", "failing_tests": ["a::b"]}
            return executor_module.EarlyReleaseUnused("its full suite failed: a::b")
        self.outcome = failed
        item, check, handle = self.started()
        check["status"] = "completed"
        threading.Timer(0.2, self.go.set).start()
        started = time.time()
        record = self.joined(self.release_of(item, check), handle["inputs"])
        self.assertLess(time.time() - started, 3)
        self.assertEqual(("not_used", "its full suite failed: a::b"), (record["decision"], record["reason"]))
        job = self.broker.jobs[handle["job_id"]]
        self.assertEqual(("failed", "tests_failed", ["a::b"]), (job["status"], job["early_release"]["state"], job["early_release"]["failing_tests"]))
        self.assertEqual("tests_failed", check["early_release"]["state"])

    def test_a_release_on_other_source_does_not_wait_and_names_the_files(self):
        item, check, handle = self.started()
        check["status"] = "completed"
        release = self.release_of(item, check)
        (self.broker.state / release["job_id"]).mkdir()
        (self.broker.state / release["job_id"] / "candidate.tar").write_bytes(fixtures.context(extra={"v3/src/other.rs": "x"}))
        started = time.time()
        record = self.joined(release, "f" * 64)
        self.assertLess(time.time() - started, 2)
        self.assertEqual("not_used", record["decision"])
        self.assertIn("src/other.rs", record["reason"])
        self.ended(handle)

    def test_every_unused_release_says_why_in_words(self):
        item = self.begin("early-reasons")
        self.assertEqual("it was not requested with a check (then_release)", self.joined(self.release_of(item, {"job_id": "x"}), "i")["reason"])
        check = {"job_id": "c1", "operation": "check", "status": "completed", "then_release": {}, "created_at": 1,
                 "early_release": {"state": "not_started", "reason": "the sidekick is off or paused"}}
        self.broker.jobs["c1"] = check
        self.assertEqual("no early job was started: the sidekick is off or paused", self.joined(self.release_of(item, check), "i")["reason"])
        for job in list(self.broker.jobs.values()):
            job["status"] = "completed"  # nothing else is queued or running
        # Finished and matching, but the release's own evidence check took nothing.
        item, check, handle = self.started("early-no-match")
        self.go.set()
        self.ended(handle)
        self.assertIn("did not match this release", self.joined(self.release_of(item, check), handle["inputs"])["reason"])

    def test_restart_drops_early_work(self):
        _, _, handle = self.started()
        job = dict(self.broker.jobs[handle["job_id"]])
        self.go.set()
        self.ended(handle)
        job["status"] = "running"
        (self.broker.state / (job["job_id"] + ".json")).write_text(json.dumps(job))
        state, runner = self.broker.state, self.broker.runner
        self.broker.shutdown()
        with patch.object(host.Broker, "_remove_job_containers", lambda self, job_id: True):
            again = self.broker = host.Broker(state, runner)
        self.assertEqual("cancelled", again.jobs[job["job_id"]]["status"])
        self.assertNotIn(job["job_id"], again.check_runs)
        self.assertIsNone(again.__dict__.get("_early_running"))


if __name__ == "__main__":
    unittest.main()
