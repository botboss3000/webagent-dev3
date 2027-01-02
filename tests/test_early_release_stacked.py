"""Early release work, stage 2 (build-service/README.md "Early release work", early_release_work "stacked", off by
default): while a Rust release runs, the one that would start next is compiled and tested on its candidate. Rule under
test: the result is used only when that release really builds the same source; everything else builds itself."""
import json
import threading
import time
import types
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

import test_admin_build as fixtures
import test_broker_speed_overlap as overlap
import test_early_release as stage1
import test_queue_merge as qm
import test_warm_target as warm

host = qm.host
executor_module = host.executor_module
Executor = executor_module.Executor
LIVE = {"v3/live-files.json": json.dumps({"version": 1, "files": ["config/x/*.json", "abilities/*/*/*.json"]}),
        "v3/config/x/limits.json": '{"limit": 1}', "v3/abilities/A/b/plugin.json": '{"v": 1}'}
A, B, C, D = ("v3/crates/%s/src/lib.rs" % name for name in "abcd")
PASSED = {"status": "passed", "check_task": "test", "route": "test"}


def stacked(mode="stacked", **extra):
    return patch.dict(host.CONFIG["scheduler"], {"early_release_work": mode, "sidekick": {"enabled": True, "compile_ahead": "on"},
                                                "merge_precheck": True, **extra})


class StackedTests(unittest.TestCase):
    """The broker's side on the real queue: real candidates, real merges, a stand-in for the engine step."""
    group_of = qm.QueueMergeTests.group_of
    tearDown = qm.QueueMergeTests.tearDown
    start = qm.QueueMergeTests.start

    def setUp(self):
        qm.QueueMergeTests.setUp(self)
        self.base = fixtures.context(extra={**qm.CRATES, **LIVE})
        self.runner.blob = self.base
        self.runner.execution_application_blob = host.Runner.execution_application_blob
        self.runner.job_context = threading.local()
        self.broker.EARLY_REVIEW_SECONDS = 0.05
        setting = stacked()
        setting.start()
        self.addCleanup(setting.stop)
        self.addCleanup(self.stop)
        # Each test runs the tick itself; the watcher thread is covered on its own.
        self.real_ensure = host.Broker._stack_ensure_watch
        watch = patch.object(host.Broker, "_stack_ensure_watch", lambda self: None)
        watch.start()
        self.addCleanup(watch.stop)
        self.go, self.engine_calls, self.outcome = threading.Event(), [], None
        worker = self.runner.executor
        worker.sidekick = lambda job: {"host": "h"}
        worker.early_target_state = lambda job=None, older=False: ("slot", None)
        def engine(job, blob, extract, digest, defer_tests=False):
            self.engine_calls.append((job, blob))
            event = self.runner.job_context.event
            while not self.go.wait(0.02):
                if event.is_set():
                    raise PermissionError("cancelled")
            if self.outcome:
                raise self.outcome(job)
            return "artifacts", "suite log"
        worker.engine = engine

    def stop(self):
        self.go.set()
        handle = self.broker.__dict__.get("_early_running")
        if handle is not None:
            handle["done"].wait(5)

    def queued(self, edits, session="s", checked=False, drop=(), **extra):
        """A queued release; checked: with check evidence, so it may join a merged build (a direct one has none)."""
        job = qm.QueueMergeTests.queued(self, {}, session=session + str(self.count), **extra)
        files = {**qm.CRATES, **LIVE, **edits}
        (self.state / job["job_id"] / "task.tar").write_bytes(fixtures.context(extra={k: v for k, v in files.items() if k not in drop}))
        job["check_evidence"] = dict(PASSED) if checked else None
        return job

    def running_front(self, edits=None, **extra):
        """A release that has started and is done with its compile and suite."""
        front = self.queued(edits or {A: "pub fn a() { front(); }\n"}, **extra)
        self.start()
        self.assertEqual("queued", front["status"])
        self.assertIn(front["job_id"], self.broker.active_jobs)
        front.update(status="running", warm_target={"returned": "adopted"})
        return front

    def finish(self, front, status="completed"):
        front.update(status=status, finished_at=time.time())
        self.broker.active_jobs.discard(front["job_id"])
        if status == "completed":
            # Promotion: the checkout now holds the release's own files.
            candidate = (self.state / front["job_id"] / "candidate.tar").read_bytes()
            self.runner.blob = candidate

    def early(self):
        self.broker._stack_tick()
        handle = self.broker.__dict__.get("_early_running")
        if handle is not None:
            self.until(lambda: self.engine_calls and self.engine_calls[-1][0]["job_id"] == handle["job_id"] or handle["done"].is_set())
        return handle

    def until(self, condition, seconds=5):
        end = time.time() + seconds
        while not condition():
            self.assertLess(time.time(), end, "timed out")
            time.sleep(0.01)

    def started(self, job):
        """The release (or its group) as the queue really started it, and the digest its engine step will ask for."""
        self.start()
        member = job.get("merge") or {}
        real = self.broker.jobs[member["group"]] if member.get("group") else job
        real["status"] = "running"
        blob = (self.state / real["job_id"] / "candidate.tar").read_bytes()
        return real, host.context_digest(host.Runner.execution_application_blob(blob))[0]

    def joined(self, job, inputs, handle=None, used=False):
        settle = self.broker._early_join(job, inputs)
        if used:
            job.update(compiler_artifact_reuse=handle["job_id"], test_reuse={"source_job_id": handle["job_id"]})
        settle()
        return job["early_release"]

    # ---- the source ------------------------------------------------------------------------------------------------

    def test_stacked_source_equals_the_next_release_candidate(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.finish(front)
        real, inputs = self.started(following)
        self.assertIs(following, real)
        self.assertEqual(inputs, handle["inputs"])
        self.assertIsNone(self.broker._early_running["reason"])  # its own start is not a queue change

    def test_it_is_equal_when_the_front_release_changes_settings_and_ability_files(self):
        # Live files come from the checkout, which the running release has not written yet.
        front = self.running_front({A: "pub fn a() { front(); }\n", "v3/config/x/limits.json": '{"limit": 2}',
                                    "v3/config/x/added.json": "{}"}, drop=("v3/abilities/A/b/plugin.json",))
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        built = host.release.entries(self.engine_calls[-1][1], host.context_digest)
        self.assertEqual(b'{"limit": 2}', built["v3/config/x/limits.json"][1])
        self.assertIn("v3/config/x/added.json", built)
        self.assertNotIn("v3/abilities/A/b/plugin.json", built)
        self.finish(front)
        self.assertEqual(self.started(following)[1], handle["inputs"])

    def test_an_app_save_to_a_live_file_meanwhile_is_not_hidden(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.finish(front)
        saved = host.release.entries(self.runner.blob, host.context_digest)
        saved["v3/config/x/limits.json"] = (0o644, b'{"limit": 9}')
        self.runner.blob = host.release.archive(saved, host.context_digest)
        real, inputs = self.started(following)
        self.assertNotEqual(inputs, handle["inputs"])
        record = self.joined(real, inputs)
        self.assertEqual("not_used", record["decision"])
        self.assertIn("config/x/limits.json", record["reason"])

    # ---- one run, used or ignored -----------------------------------------------------------------------------------

    def test_a_release_uses_it_and_says_how_long_it_waited(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.finish(front)
        real, inputs = self.started(following)
        threading.Timer(0.3, self.go.set).start()
        record = self.joined(real, inputs, handle, used=True)
        self.assertEqual(("used", "used", "used", handle["job_id"]), (record["decision"], record["compile"], record["tests"], record["job_id"]))
        self.assertGreater(record["waited_seconds"], 0)
        job = self.broker.jobs[handle["job_id"]]
        self.assertEqual((front["job_id"], [following["job_id"]]), (job["early_release"]["front"], job["early_release"]["members"]))

    def test_the_wait_is_bounded_by_the_setting(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.finish(front)
        real, inputs = self.started(following)
        with patch.dict(host.CONFIG["scheduler"], {"early_release_wait_seconds": 1}):
            record = self.joined(real, inputs)
        self.assertEqual("not_used", record["decision"])
        self.assertLess(record["waited_seconds"], 3)
        self.assertIn("still running after the release waited 1 s", handle["reason"])

    def test_front_failure_ignores_the_stacked_result(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.go.set()  # it passed: a finished result exists when the front release fails
        self.until(handle["done"].is_set)
        self.assertTrue(handle["passed"])
        self.finish(front, "failed")
        real, inputs = self.started(following)
        self.assertNotEqual(inputs, handle["inputs"])  # it builds on what is really live
        record = self.joined(real, inputs)
        self.assertEqual("not_used", record["decision"])
        self.assertIn("crates/a/src/lib.rs", record["reason"])
        self.assertNotIn("waited_seconds", record)

    def test_front_failure_stops_a_running_one(self):
        for status in ("failed", "cancelled", "uncertain"):
            front = self.running_front()
            following = self.queued({C: "pub fn c() { %s(); }\n" % status})
            handle = self.early()
            front["status"] = status
            self.assertTrue(handle["done"].wait(5))
            self.assertIn("ended " + status, self.broker.jobs[handle["job_id"]]["reason"])
            following["status"] = "cancelled"
            self.broker.active_jobs.clear()

    def test_other_inputs_ignore_the_stacked_result(self):
        # Another change goes live between the front release and this one (a page release, for example).
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.finish(front)
        page = {"job_id": str(uuid.uuid4()), "operation": "ui_deploy", "isolated": True, "status": "completed", "created_at": 2,
                "finished_at": time.time() + 1, "task_id": "page"}
        files = host.release.entries(self.runner.blob, host.context_digest)
        files["v3/README.md"] = (0o644, b"page release")
        blob = host.release.archive(files, host.context_digest)
        (self.state / page["job_id"]).mkdir()
        (self.state / page["job_id"] / "candidate.tar").write_bytes(blob)
        page["inputs_sha256"] = host.context_digest(blob)[0]
        self.broker.jobs[page["job_id"]] = page
        self.runner.blob = blob
        real, inputs = self.started(following)
        self.assertNotEqual(inputs, handle["inputs"])
        record = self.joined(real, inputs)
        self.assertEqual("not_used", record["decision"])
        self.assertIn("README.md", record["reason"])

    # ---- the queue -------------------------------------------------------------------------------------------------

    def test_queue_change_cancels_and_retargets(self):
        self.running_front()
        first = self.queued({C: "pub fn c() { first(); }\n"})
        handle = self.early()
        self.assertEqual([first["job_id"]], handle["members"])
        urgent = self.queued({D: "pub fn d() { urgent(); }\n"})
        urgent["created_at"] = 0.5  # moved to the front of the queue
        self.broker._stack_tick()
        self.assertTrue(handle["done"].wait(5))
        self.assertIn("the next release changed", self.broker.jobs[handle["job_id"]]["reason"])
        again = self.early()
        self.assertEqual([urgent["job_id"]], again["members"])
        # A release queued behind it changes nothing.
        self.queued({B: "pub fn b() { behind(); }\n"})
        self.broker._stack_tick()
        self.assertFalse(again["event"].is_set())

    def test_only_queued_releases_are_ordered(self):
        # Every 2 s under the broker lock: the thousands of finished records are never sorted.
        for number in range(50):
            self.broker.jobs["old%d" % number] = {"job_id": "old%d" % number, "operation": "build_deploy", "status": "completed", "created_at": number}
        later, sooner = self.queued({C: "x"}), self.queued({D: "y"})
        sooner["created_at"] = 0.5
        ordered = []
        order = host.Broker._start_order
        with patch.object(host.Broker, "_start_order", staticmethod(lambda job, first: ordered.append(job["job_id"]) or order(job, first))):
            self.assertEqual([sooner, later], self.broker._stack_queue())
        self.assertEqual({sooner["job_id"], later["job_id"]}, set(ordered))

    def test_a_target_that_leaves_the_queue_cancels(self):
        self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        following["status"] = "cancelled"
        self.assertTrue(handle["done"].wait(5))
        self.assertIn("left the queue", handle["reason"])

    def test_another_kind_of_release_next_means_no_run(self):
        self.running_front()
        self.queued({"v3/README.md": "page"}, operation="ui_deploy")
        following = self.queued({C: "pub fn c() { next(); }\n"})
        self.assertIsNone(self.early())
        self.assertEqual([], self.engine_calls)
        self.assertNotIn(following["job_id"], self.broker._stack_why)

    def test_a_fast_release_next_means_no_run(self):
        self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"}, release_mode="light")
        self.assertIsNone(self.early())
        self.assertEqual([], self.engine_calls)
        self.assertEqual("another kind of release starts first", self.broker._stack_why[following["job_id"]])

    def test_merged_group_gets_one_run_and_uses_it(self):
        front = self.running_front()
        c, d = (self.queued({path: "pub fn x() { %s(); }\n" % name}, session=name, checked=True) for path, name in ((C, "c"), (D, "d")))
        handle = self.early()
        self.assertEqual([c["job_id"], d["job_id"]], handle["members"])
        self.broker._stack_tick()
        self.assertEqual(1, len(self.engine_calls))
        self.finish(front)
        group, inputs = self.started(c)
        self.assertEqual([c["job_id"], d["job_id"]], group["merge_members"])
        self.assertEqual(inputs, handle["inputs"])
        with self.broker.lock:
            self.broker._early_review()
        self.assertFalse(handle["event"].is_set())
        threading.Timer(0.1, self.go.set).start()
        self.assertEqual("used", self.joined(group, inputs, handle, used=True)["decision"])

    def test_direct_and_checked_releases_are_both_covered(self):
        for checked, ahead, behind in ((False, A, C), (True, B, D)):
            front = self.running_front({ahead: "pub fn ahead() { more(); }\n"})
            following = self.queued({behind: "pub fn behind() { more(); }\n"}, checked=checked)
            handle = self.early()
            self.finish(front)
            real, inputs = self.started(following)
            self.assertEqual(inputs, handle["inputs"])
            self.go.set()
            self.assertTrue(handle["done"].wait(5))
            self.go.clear()
            self.finish(real)

    def test_a_finished_run_is_not_repeated_for_the_same_next_release(self):
        self.running_front()
        self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.go.set()
        self.assertTrue(handle["done"].wait(5))
        self.queued({B: "pub fn b() { behind(); }\n"})
        for _ in range(3):
            self.broker._stack_tick()
        self.assertEqual(1, len(self.engine_calls))

    # ---- when it starts and stops ----------------------------------------------------------------------------------

    def test_suite_waits_for_the_front_suite(self):
        front = self.running_front()
        front.pop("warm_target")
        front["sidekick"] = {"decision": "passed"}  # the suite passed, its compile is still being settled
        self.queued({C: "pub fn c() { next(); }\n"})
        self.assertIsNone(self.early())
        for settled in ({"warm_target": {"returned": "discarded"}}, {"compiler_checkpoint": {"x": 1}}, {"test_reuse": {"decision": "r"}}):
            self.assertTrue(host.Broker._stack_front_settled({**front, **settled}))
        self.assertFalse(host.Broker._stack_front_settled({**front, "warm_target": {"decision": "used"}}))

    def test_the_compile_gate_opens_after_the_last_image_or_when_the_front_is_over(self):
        front = self.running_front()
        self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        time.sleep(0.2)
        self.assertFalse(handle["images"].is_set())
        front["image_receipts"] = {"api": {}}
        time.sleep(0.2)
        self.assertFalse(handle["images"].is_set())
        front["image_receipts"]["loop"] = {}
        self.until(handle["images"].is_set)
        self.assertTrue(host.Broker._stack_images_built({"status": "completed"}))

    def test_install_cancel_and_restart_end_it(self):
        front = self.running_front()
        self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        with patch.object(host.Broker, "_install_hold", lambda self: "broker-task"):
            self.assertTrue(handle["done"].wait(5))
            self.assertIn("a broker install is waiting", handle["reason"])
            self.broker._stack_done.clear()
            self.assertIsNone(self.early())
        self.broker._stack_done.clear()
        handle = self.early()
        with stacked("off"):
            self.assertTrue(handle["done"].wait(5))
        self.assertIn("switched off", handle["reason"])
        job = dict(self.broker.jobs[handle["job_id"]], status="running")
        (self.state / (job["job_id"] + ".json")).write_text(json.dumps(job))
        front["status"] = "failed"
        self.broker.shutdown()
        with patch.object(host.Broker, "_remove_job_containers", lambda self, job_id: True):
            self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("cancelled", self.broker.jobs[job["job_id"]]["status"])
        self.assertNotIn(job["job_id"], self.broker.check_runs)

    def test_a_busy_sidekick_or_missing_folder_is_told_on_the_release_and_tried_again(self):
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        self.runner.executor.sidekick = lambda job: None
        self.assertIsNone(self.early())
        (until,) = self.broker._stack_done.values()
        self.assertLess(until, time.monotonic() + 21)
        self.finish(front)
        real, inputs = self.started(following)
        self.assertEqual("no early job was started: the sidekick is off or paused", self.joined(real, inputs)["reason"])

    def test_a_failed_early_suite_tells_every_waiting_task_and_holds_nobody(self):
        posts, board = [], self.broker.scheduler.board
        self.enterContext(patch.object(board, "call", lambda request: posts.append(request) if "early full" in str(request.get("text")) else None))
        def failed(job):
            job["early_end"] = {"reason": "its full suite failed: a::b", "failing_tests": ["a::b"]}
            return executor_module.EarlyReleaseUnused("its full suite failed: a::b")
        self.outcome = failed
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        handle = self.early()
        self.go.set()
        self.assertTrue(handle["done"].wait(5))
        self.assertEqual([following["task_id"]], [post["to_task"] for post in posts])
        self.assertIn("a::b", posts[0]["text"])
        self.assertEqual("queued", following["status"])
        self.finish(front)
        real, inputs = self.started(following)
        self.assertEqual("its full suite failed: a::b", self.joined(real, inputs)["reason"])

    def test_the_watcher_lives_only_while_a_rust_release_runs(self):
        self.real_ensure(self.broker)
        self.assertIsNone(self.broker.__dict__.get("_stack_thread"))
        front = self.running_front()
        self.queued({C: "pub fn c() { next(); }\n"})
        self.real_ensure(self.broker)
        thread = self.broker._stack_thread
        self.until(lambda: self.engine_calls)
        self.finish(front)
        thread.join(5)
        self.assertFalse(thread.is_alive())

    # ---- the other settings ----------------------------------------------------------------------------------------

    def test_precheck_and_compile_ahead_stand_still_only_while_stacked(self):
        self.running_front()
        self.queued({C: "pub fn c() { next(); }\n"}, checked=True)
        reached = []
        with patch.object(host.Broker, "_ahead_on", lambda self, settings=None: reached.append("ahead") or False), \
                patch.object(host.scheduler_module, "merge_policy", lambda settings: reached.append("precheck") or (False, 1)):
            self.broker._precheck_tick()
            self.broker._ahead_tick()
            self.assertEqual([], reached)
            for mode in ("off", "on"):
                reached.clear()
                with stacked(mode):
                    self.broker._precheck_tick()
                    self.broker._ahead_tick()
                self.assertEqual({"ahead", "precheck"}, set(reached), mode)

    def test_off_and_on_are_unchanged(self):
        # Off and on (stage 1) start nothing for a queued release; stage 1's own tests cover the rest of "on".
        front = self.running_front()
        following = self.queued({C: "pub fn c() { next(); }\n"})
        for mode in ("off", "on"):
            with stacked(mode):
                self.real_ensure(self.broker)
                self.assertIsNone(self.broker.__dict__.get("_stack_thread"), mode)
        self.finish(front)
        real, inputs = self.started(following)
        with stacked("off"):
            self.assertIsNone(self.broker._early_join(real, inputs))
        self.assertNotIn("early_release", real)
        with stacked("on"):
            self.assertEqual("it was not requested with a check (then_release)", self.joined(real, inputs)["reason"])
        defaults = host._config_module.scheduler_defaults()
        self.assertEqual("off", defaults["early_release_work"])

    def test_a_check_starts_no_stage_one_job_while_stacked(self):
        check = {"job_id": "c", "then_release": {"requested_at": 1}, "check_task": "test"}
        with self.broker.lock:
            self.broker._early_consider(check, (check, None, None, None))
        self.assertNotIn("early_release", check)


class EngineTests(unittest.TestCase):
    """The engine step: what a stacked job does differently, and that a release's own path decides nothing new."""
    engine = overlap.EarlyPackagingTests.engine
    STACKED = {"operation": "check", "check_task": "early_release", "early_release": {"front": "f"}}

    def test_compile_waits_for_the_front_images_and_runs_at_lowest_shares(self):
        gate, order = threading.Event(), []
        def prepare(worker, job, seen):
            worker.early_target_take = lambda job, output: True
            worker.runner.job_context.event = threading.Event()
            worker.runner.job_context.compile_gate = gate
            phase = worker.phase
            def ordered(job, name, *args, **kwargs):
                order.append((name, gate.is_set()))
                return phase(job, name, *args, **kwargs)
            worker.phase = ordered
            context = worker.runner.job_context
            run = worker.engine
            def bound(*args, **kwargs):
                context.event, context.compile_gate = threading.Event(), gate
                return run(*args, **kwargs)
            worker.engine = bound
            threading.Timer(1.0, gate.set).start()
        seen = self.engine(sidekick=True, extra=dict(self.STACKED), prepare=prepare)
        self.assertNotIn("error", seen)
        self.assertIn(("compile_release", True), order)
        started = [name for name, _, _ in seen["phases"]]
        self.assertLess(started.index("test"), started.index("compile_release"))  # its suite did not wait
        self.assertGreaterEqual(seen["job"]["early_compile_waited_seconds"], 0.5)

    def shares(self, phase, job, **priority):
        worker = Executor(types.SimpleNamespace(job_context=None), None, {"state_root": "/nonexistent", "scheduler": {}})
        worker.release_priority = lambda: {"check_shares": 128, **priority}
        return worker.cpu_weight_args(phase, job)

    def test_only_a_stacked_job_gets_the_lowest_shares(self):
        low = ["--cpu-shares", "2"]
        for phase in ("compile_release", "linked_smoke", "live_smoke", "engine_metadata", "dependency"):
            self.assertEqual(low, self.shares(phase, dict(self.STACKED, sidekick={"decision": "passed"})))
        # Unchanged: a release's compile with its suite on the sidekick, and here; a check; a stage 1 early job.
        self.assertEqual([], self.shares("compile_release", {"operation": "build_deploy", "sidekick": {"decision": "passed"}}))
        self.assertEqual(low, self.shares("compile_release", {"operation": "build_deploy"}))
        self.assertEqual([], self.shares("live_smoke", {"operation": "build_deploy"}))
        self.assertEqual(["--cpu-shares", "128"], self.shares("compile_test", {"operation": "check"}))
        self.assertEqual([], self.shares("compile_release", {"operation": "check", "check_task": "early_release", "early_release": {"check": "c"},
                                                             "sidekick": {"decision": "passed"}}))

    def test_a_normal_release_takes_the_same_path_and_never_the_early_branches(self):
        # Every early-only helper fails the test if a release (or a plain engine job) reaches it, even with a closed gate.
        def prepare(worker, job, seen):
            for name in ("early_compile_wait", "early_target_take", "early_target_return", "early_half_failed", "early_target_state"):
                setattr(worker, name, Mock(side_effect=AssertionError(name)))
            worker.runner.job_context.compile_gate = threading.Event()
            worker.runner.early_release_join = lambda job, inputs: None
        for sidekick in (False, True):
            plain = self.engine(sidekick=sidekick)
            seen = self.engine(sidekick=sidekick, extra={"operation": "build_deploy"}, prepare=prepare)
            self.assertNotIn("error", seen)
            self.assertTrue(seen["verified"])
            names = lambda row: sorted(name for name, _, _ in row["phases"])
            self.assertEqual(names(plain), names(seen))
            self.assertEqual(1, len(seen["kept"]))


class FolderTests(warm.WarmTargetTests):
    """The folder of a stacked job: an older backup will do, and a warm folder is never replaced by an older result."""
    early_job = stage1.WarmFolderTests.early_job
    sound = stage1.WarmFolderTests.sound

    def stacked_job(self):
        job, source, output = self.job()
        job.update(check_task="early_release", early_release={"front": "f"})
        self.worker.early_target_take(job, output)
        self.worker.warm_target_prepare(job, self.blob, source, output, True)
        return job, source, output

    def aged(self):
        """The front release has just returned the warm folder; the backup is still the build before it."""
        first, _, _, _ = self.cycle()
        real, self.worker.warm_backup_start = self.worker.warm_backup_start, lambda slot, record: None
        front, _, _, _ = self.cycle()
        self.worker.warm_backup_start = real
        self.assertEqual(first["job_id"], json.loads((self.slot() / "backup/state.json").read_text())["last_job_id"])
        return first, front

    def test_older_backup_is_used_and_the_warm_folder_is_untouched(self):
        first, front = self.aged()
        inode = (self.slot() / "target").stat().st_ino
        self.worker.warm_backup_start = lambda slot, record: None  # still copying
        self.assertIsNotNone(self.worker.early_target_state()[1])          # stage 1 waits for the fresh copy
        self.assertIsNone(self.worker.early_target_state(older=True)[1])
        job, _, output = self.stacked_job()
        self.assertEqual(first["job_id"], job["warm_target"]["older_backup_of_job"])
        self.assertEqual(inode, (self.slot() / "target").stat().st_ino)
        self.compile(output, body=b"half written")
        self.worker.warm_target_return(job, PermissionError("cancelled"))
        following, _, following_output = self.job()
        self.assertTrue(self.worker.warm_target_take(following, following_output))
        self.assertEqual(("used", inode), (following["warm_target"]["decision"], (following_output / "target").stat().st_ino))

    def test_its_result_replaces_the_folder_it_started_beside_and_the_third_release_finds_it(self):
        _, front = self.aged()
        job, _, output = self.stacked_job()
        self.compile(output, body=b"second release")
        self.worker.warm_target_return(job, None)
        self.assertEqual("adopted", job["warm_target"]["returned"])
        self.join_backup()
        self.sound(job["job_id"])
        third, _, output = self.stacked_job()
        self.assertEqual("used_backup", third["warm_target"]["decision"])
        self.assertEqual(b"second release", (output / "target/release/deps/webagent_v3-aa").read_bytes())

    def test_a_fresh_copy_it_replaces_is_set_aside_not_deleted_under_the_lock(self):
        self.aged()
        job, _, output = self.stacked_job()
        self.worker.warm_backup_start(self.slot(), {})  # the front release's own copy, finished before this job ends
        self.join_backup()
        self.compile(output, body=b"second release")
        self.worker.warm_backup_start = lambda slot, record: None
        self.worker.warm_target_return(job, None)
        self.assertEqual("adopted", job["warm_target"]["returned"])
        self.assertEqual(1, len(list(self.slot().glob("backup.old-*/target"))))
        self.assertTrue((self.slot() / "backup/target").is_dir())

    def test_a_newer_warm_folder_is_never_replaced(self):
        self.aged()
        job, _, output = self.stacked_job()
        newer, source, newer_output = self.job()   # another build uses and returns the warm folder meanwhile
        self.assertTrue(self.worker.warm_target_take(newer, newer_output))
        self.worker.warm_target_prepare(newer, self.blob, source, newer_output, True)
        self.compile(newer_output, body=b"newer build")
        self.worker.warm_target_return(newer, None)
        self.compile(output, body=b"stacked")
        self.worker.warm_target_return(job, None)
        self.join_backup()
        self.assertEqual("a_release_used_the_warm_folder_meanwhile", job["warm_target"]["return_reason"])
        self.assertEqual(b"newer build", (self.slot() / "target/release/deps/webagent_v3-aa").read_bytes())
        self.sound(newer["job_id"])

    def test_a_copy_still_running_when_it_ends_leaves_nothing_broken(self):
        self.aged()
        self.worker.warm_backup_start(self.slot(), {})  # the front release's own background copy
        job, _, output = self.stacked_job()
        self.compile(output, body=b"second release")
        self.worker.warm_target_return(job, None)
        self.join_backup()
        self.until_quiet()
        self.sound(job["job_id"])

    def until_quiet(self):
        end = time.time() + 30
        while any(p.name.startswith("backup.") for p in self.slot().iterdir()):
            self.assertLess(time.time(), end)
            time.sleep(0.02)


for _name in [n for n in dir(warm.WarmTargetTests) if n.startswith("test_")]:
    setattr(FolderTests, _name, None)

if __name__ == "__main__":
    unittest.main()
