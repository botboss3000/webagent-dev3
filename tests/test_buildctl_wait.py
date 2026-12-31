"""Read-only shared build result polling for the Codex client."""
import importlib.util
import json
import unittest
import io
from unittest.mock import patch
from pathlib import Path

PATH = Path(__file__).resolve().parents[1] / "build-service/buildctl.py"
spec = importlib.util.spec_from_file_location("buildctl", PATH)
client = importlib.util.module_from_spec(spec)
spec.loader.exec_module(client)


class FakeBroker:
    def __init__(self, receipts, jobs=(), healthy=True):
        self.receipts = list(receipts)
        self.jobs = list(jobs)
        self.healthy = healthy
        self.calls = []

    def __call__(self, name, arguments):
        self.calls.append((name, arguments))
        if name == "v3_build_work":
            return {"own": [self.receipts.pop(0) if len(self.receipts) > 1 else self.receipts[0]]}
        if name == "v3_worker_job":
            value = self.jobs.pop(0) if len(self.jobs) > 1 else self.jobs[0]
            if isinstance(value, Exception):
                raise value
            return value
        if name == "v3_build_status":
            health = "healthy" if self.healthy else "unhealthy"
            return {"containers": {role: {"state": "running", "health": health}
                                   for role in ("api", "loop")}}
        raise AssertionError("polling attempted to create or deploy work")


def receipt(job_id=None):
    return {"task_id": "task-1", "status": "closed", "job_id": job_id}


def job(status="completed", phase="finished", reason="inputs unchanged", log=""):
    return {"job_id": "job-1", "status": status, "phase": phase,
            "reason": reason, "log": log}


class WaitTests(unittest.TestCase):
    def assert_read_only(self, broker):
        self.assertTrue(all(name in {"v3_build_work", "v3_worker_job", "v3_build_status"}
                            for name, _ in broker.calls))
        self.assertTrue(all(args == {"action": "status"} for name, args in broker.calls
                            if name == "v3_build_work"))

    def host_cli(self, *argv, reply=None, code=0, **record):
        sent = []
        with patch.object(client, "host_call", side_effect=lambda m: sent.append(m) or {"id": "r1", "state": "cancelled", "args": {"tree_hash": "a" * 64}, **record}), \
                patch.object(client, "call", return_value=reply or {}) as request, \
                patch("sys.argv", ["buildctl", "host", *argv]), patch("sys.stdout", new_callable=io.StringIO) as out, \
                patch("sys.stderr", new_callable=io.StringIO):
            self.assertEqual(code, client.main())
        return sent, request, out.getvalue()

    def test_host_withdraw_names_task_and_session_and_drops_the_release_order(self):
        sent, request, out = self.host_cli("withdraw", "r1", "--task", "t-1", "--session", "chat-1", reply={"withdrawn": True})
        self.assertEqual([{"op": "withdraw", "id": "r1", "task_id": "t-1", "session": "chat-1"}], sent)
        self.assertEqual("install_release_withdraw", request.call_args.args[1]["action"])
        self.assertEqual(("t-1", "r1"), (request.call_args.args[1]["task_id"], request.call_args.args[1]["install_request"]))
        self.assertIn('"withdrawn": true', out)
        self.assertEqual("a" * 64, request.call_args.args[1]["install_tree"])
        ask = ("withdraw", "r1", "--task", "t-1", "--session", "chat-1")
        self.assertNotIn("install_tree", self.host_cli(*ask, other_install=True)[1].call_args.args[1])
        self.assertIn('"state": "cancelled"', self.host_cli(*ask, reply={"error": "older broker"}, code=1)[2])

    def test_host_request_keeps_the_asking_session_only_when_given(self):
        with patch.dict("os.environ", {"WEBAGENT_OPERATOR": "ar"}):
            self.assertEqual({"identity": "ar", "session": "chat-1"}, self.host_cli("request", "noop", "--session", "chat-1")[0][0]["requester"])
            self.assertEqual({"identity": "ar"}, self.host_cli("request", "noop")[0][0]["requester"])

    def test_cancel_cli_targets_one_job_with_stable_identity(self):
        with patch.object(client, "call", side_effect=[{"cancellation":{"affected_job_ids":["job-1"]}}, {"job":{"status":"cancelled"}}]) as request, patch("sys.argv", ["buildctl", "cancel", "job-1", "--request-id", "cancel-one"]), patch("sys.stdout", new_callable=io.StringIO):
            self.assertEqual(0, client.main())
        self.assertEqual(2, request.call_count)
        self.assertEqual(("v3_build_cancel", {"job_id":"job-1", "request_id":"cancel-one", "expected_job_ids":["job-1"]}), request.call_args.args)

    def test_check_cli_offers_python_tests_and_the_dependencies_step(self):
        """12-20: both were reachable only by hand-built broker requests (Root split 2 sent one for a new crate)."""
        for argv, extra in ((["--check", "python_test", "--python-test", "tests/test_a.py", "--python-test", "tests/test_b.py::C.t"],
                             {"check": "python_test", "python_tests": ["tests/test_a.py", "tests/test_b.py::C.t"]}),
                            (["--check", "dependencies"], {"check": "dependencies"})):
            with patch.object(client, "call", return_value={"job_id": "j", "status": "queued"}) as request, \
                    patch("sys.argv", ["buildctl", "check", "task-a", "--expected", "e" * 64, "--request-id", "r1", *argv]), \
                    patch("sys.stdout", new_callable=io.StringIO):
                self.assertEqual(0, client.main())
            sent = request.call_args.args[1]
            self.assertEqual({k: sent[k] for k in extra}, extra)
            if "python_tests" not in extra:
                self.assertNotIn("python_tests", sent)

    def test_a_queue_held_by_an_uncertain_release_names_the_reconcile_action(self):
        line = client.status_line({"status": "queued", "queued_behind": [{"job_id": "6dd9d958-0000", "task_id": "t-x", "session": "S2",
            "status": "uncertain", "next": "call build_work action=reconcile job_id=6dd9d958-0000 with reconcile=adopt"}]})
        self.assertIn('t-x (session "S2", job 6dd9d958, uncertain, holds the queue until reconciled: call build_work action=reconcile', line)

    def test_cli_requires_explicit_shared_batch_stop(self):
        with patch.object(client, "call", return_value={"cancellation":{"affected_job_ids":["job-1","peer"]}}) as request, patch("sys.argv", ["buildctl", "cancel", "job-1"]):
            with self.assertRaisesRegex(ValueError, "include-batch"):
                client.main()
        self.assertEqual(1, request.call_count)

    def test_early_finisher_discovers_shared_job_on_next_turn(self):
        broker = FakeBroker([receipt(), receipt("job-1")], [job()])
        pending, code = client.wait_task("task-1", 1800, request=broker)
        self.assertEqual(3, code)
        self.assertEqual("waiting for other registered tasks", pending["reason"])
        self.assertEqual(["v3_build_work"], [name for name, _ in broker.calls])
        complete, code = client.wait_task("task-1", 0, request=broker)
        self.assertEqual(0, code)
        self.assertEqual(("job-1", "completed", "finished"),
                         (complete["job_id"], complete["status"], complete["phase"]))
        self.assertEqual("success", complete["result"])
        self.assert_read_only(broker)

    def test_paused_job_returns_decision_report_without_submitting(self):
        report={"total":1,"digest":"f"*64,"choices":["synchronize","proceed","cancel"]}
        broker=FakeBroker([receipt("job-1")],[job("needs_decision","checking_checkout") | {"synchronization":report}])
        result,code=client.wait_task("task-1",30,request=broker)
        self.assertEqual(client.DECISION_EXIT,code)
        self.assertEqual("needs_decision",result["result"])
        self.assertEqual(report,result["synchronization"])
        self.assert_read_only(broker)

    def test_last_finisher_waits_for_terminal_success(self):
        broker = FakeBroker([receipt("job-1")],
                            [job("queued", "queued"), job("running", "building"), job()])
        now = [0]
        delays = []

        def clock():
            return now[0]

        def pause(seconds):
            delays.append(seconds)
            now[0] += seconds

        result, code = client.wait_task("task-1", 30, request=broker, clock=clock, pause=pause)
        self.assertEqual(0, code)
        self.assertEqual([15, 15], delays)
        self.assertEqual("success", result["result"])
        self.assert_read_only(broker)

    def test_failed_job_is_terminal_and_excerpt_is_bounded(self):
        broker = FakeBroker([receipt("job-1")],
                            [job("failed", "building", "error", "x" * 2000)])
        result, code = client.wait_task("task-1", 0, request=broker)
        self.assertEqual(1, code)
        self.assertEqual(("failed", "building"), (result["status"], result["phase"]))
        self.assertLessEqual(len(result["log_excerpt"].encode()), 1024)
        self.assertNotIn("v3_build_status", [name for name, _ in broker.calls])
        self.assert_read_only(broker)

    def test_disconnect_then_resume_from_same_task(self):
        broker = FakeBroker([receipt("job-1")],
                            [ConnectionError("socket closed"), job()])
        pending, code = client.wait_task("task-1", 0, request=broker)
        self.assertEqual((3, "still_pending"), (code, pending["result"]))
        result, code = client.wait_task("task-1", 0, request=broker)
        self.assertEqual((0, "success"), (code, result["result"]))
        self.assert_read_only(broker)

    def test_timeout_and_duplicate_polling_do_not_schedule(self):
        broker = FakeBroker([receipt("job-1")], [job("running", "building")])
        for _ in range(2):
            result, code = client.wait_task("task-1", 0, request=broker)
            self.assertEqual((3, "still_pending"), (code, result["result"]))
            self.assertEqual("job-1", result["job_id"])
        self.assert_read_only(broker)

    def test_completed_job_requires_both_healthy(self):
        broker = FakeBroker([receipt("job-1")], [job()], healthy=False)
        result, code = client.wait_task("task-1", 0, request=broker)
        self.assertEqual((1, "failed"), (code, result["result"]))
        self.assert_read_only(broker)


if __name__ == "__main__":
    unittest.main()


class FeatureProfileCLITests(unittest.TestCase):
    def test_check_forwards_only_bounded_profile_and_receipt_arguments(self):
        argv=["buildctl","check","fixture-task","--expected","a"*64,"--request-id","fixture-request","--feature-profile","live"]
        with patch("sys.argv",argv),patch.object(client,"call",return_value={"status":"queued"})as call,patch("sys.stdout",new=io.StringIO()):
            self.assertEqual(client.main(),0)
        self.assertEqual(call.call_args.args[0],"build_work")
        self.assertEqual(call.call_args.args[1]["feature_profile"],"live")
        self.assertEqual(call.call_args.args[1]["request_id"],"fixture-request")
    def test_a_check_first_says_what_changed_under_the_draft(self):
        argv=["buildctl","check","fixture-task","--expected","a"*64,"--request-id","fixture-request"]
        for notes,shown in ({"notices":["Your note to X was cleared"],"notes":[{"id":"n1","author":"broker","text":"Task x released","passive":True}]},True),(OSError("board away"),False):
            def call(name,request):
                if request["action"]!="notes":return {"status":"queued"}
                if isinstance(notes,Exception):raise notes
                return notes
            with patch("sys.argv",argv),patch.object(client,"call",call),patch("sys.stdout",new=io.StringIO())as out,patch("sys.stderr",new=io.StringIO())as err:
                self.assertEqual(client.main(),0)
            self.assertEqual("Task x released"in err.getvalue(),shown);self.assertEqual("notice: Your note to X was cleared"in err.getvalue(),shown);self.assertEqual(json.loads(out.getvalue()),{"status":"queued"})
    def test_cli_rejects_unsupported_profile_before_contacting_broker(self):
        argv=["buildctl","check","fixture-task","--expected","a"*64,"--request-id","fixture-request","--feature-profile","all"]
        with patch("sys.argv",argv),patch.object(client,"call")as call,patch("sys.stderr",new=io.StringIO()):
            with self.assertRaises(SystemExit):client.main()
        call.assert_not_called()


class CursorCliTests(unittest.TestCase):
    def test_job_cursor_is_forwarded_without_mutating_work(self):
        with patch.object(client,"call",return_value={}) as call, patch("sys.argv",["buildctl","job","job-1","--log-cursor","42"]), patch("sys.stdout",new_callable=io.StringIO):
            self.assertEqual(client.main(),0)
        call.assert_called_once_with("v3_worker_job",{"job_id":"job-1","log_cursor":42})


class OperatorCycleTests(unittest.TestCase):
    """Server-side operator release steps: install, close, heartbeat and the stage table."""
    def setUp(self):
        import tempfile
        self.folder = tempfile.TemporaryDirectory();root = Path(self.folder.name)
        self.tree = root / "trees" / ("a" * 64);(self.tree / "v3/src").mkdir(parents=True)
        self.checkout = root / "checkout";(self.checkout / "src").mkdir(parents=True)
        import tarfile
        with tarfile.open(self.tree / "baseline.tar", "w") as archive:
            for name, body in {"v3/src/same.rs": b"same", "v3/src/edit.rs": b"old", "v3/src/gone.rs": b"x", "ui/x.css": b"ui"}.items():
                info = tarfile.TarInfo(name);info.size = len(body);archive.addfile(info, io.BytesIO(body))
        for name, body in {"src/same.rs": b"same", "src/edit.rs": b"new", "src/added.rs": b"add"}.items():
            (self.tree / "v3" / name).write_bytes(body);(self.checkout / name).write_bytes(body)
        self.calls = []
    def tearDown(self):self.folder.cleanup()
    def broker(self, job_status="completed", busy=False, refusal=None, state="complete", task=None):
        def request(name, args):
            self.calls.append((name, args))
            if name == "v3_build_work" and args["action"] == "status":
                return {"own": [{"task_id": "task-1", "job_id": "job-1", "workspace_path": str(self.tree / "v3"), **(task or {})}]}
            if name == "v3_build_work" and args["action"] == "preflight":
                return {"release_plan": {"refusal": refusal}, "synchronization": {"affected": 0}}
            if name == "v3_worker_job":return {"status": job_status}
            if name == "v3_build_status":return {"busy": busy, "containers": {r: {"health": "healthy"} for r in ("api", "loop")}}
            if name == "build_service_maintenance":return {"task_id": None}
            if args.get("action") == "reservations":
                held = not any(isinstance(a, dict) and a.get("action") == "release_claims" for _, a in self.calls)
                return {"tasks": [{"label": "task-1", "scopes": ["module:broker"], "revision": 7, "epoch": 1}] if held else []}
            if args.get("action") == "release_claims":return {"state": state, "scopes": []}
            raise AssertionError(name)
        return request
    def runner(self, fail=(), committed=False):
        """committed: the checkout already holds the released bytes committed, so `git add` stages nothing."""
        from types import SimpleNamespace
        def run(argv, **kwargs):
            self.calls.append(("run", argv))
            if any(word in argv for word in fail):return SimpleNamespace(returncode=1, stdout="", stderr="refused stale tree")
            added = any(name == "run" and "add" in a for name, a in self.calls[:-1])
            staged = "--cached" in argv and added and not committed
            return SimpleNamespace(returncode=0, stdout="abc123\n" if "rev-parse" in argv else "src/edit.rs\n" if staged else "", stderr="")
        return run
    def test_task_changes_match_the_broker_definition(self):
        self.assertEqual(client.task_changes(self.tree), ["src/added.rs", "src/edit.rs", "src/gone.rs"])
    def test_close_commits_exact_paths_then_releases_claims_with_the_commit(self):
        with patch.dict(client.CONFIG, {"checkout_root": str(self.checkout)}), patch.object(client, "heartbeat") as beat:
            result = client.close("task-1", "Change", self.broker(), self.runner())
        add = next(argv for name, argv in self.calls if name == "run" and "add" in argv)
        self.assertEqual(add[-3:], ["src/added.rs", "src/edit.rs", "src/gone.rs"])
        release = next(args for name, args in self.calls if args and isinstance(args, dict) and args.get("action") == "release_claims")
        self.assertEqual((release["commit"], release["scopes"], release["expected_revision"]), ("abc123", ["module:broker"], 7))
        self.assertEqual(result["state"], "complete");beat.assert_called_once_with("task-1", "stop")
    def test_task_changes_ignore_bytecode(self):
        """12-20: the install trial left build-service/__pycache__/*.pyc in a task tree and close refused it."""
        (self.tree / "v3/build-service/__pycache__").mkdir(parents=True)
        (self.tree / "v3/build-service/__pycache__/release.cpython-314.pyc").write_bytes(b"bytecode")
        self.assertEqual(client.task_changes(self.tree), ["src/added.rs", "src/edit.rs", "src/gone.rs"])
    def test_close_accepts_a_release_the_broker_already_committed(self):
        """12-20: the broker commits a broker install's release itself; close then failed on an empty commit."""
        with patch.dict(client.CONFIG, {"checkout_root": str(self.checkout)}), patch.object(client, "heartbeat") as beat:
            done = client.close("task-1", "m", self.broker(task={"state": "complete", "release_commit": "d5fa1f84"}), self.runner(committed=True))
        self.assertEqual((done["commit"], done["state"], done["already_committed"]), ("d5fa1f84", "complete", True))
        self.assertFalse(any(name == "run" and "commit" in argv for name, argv in self.calls));beat.assert_called_once_with("task-1", "stop")
        # Not yet complete: the claims are still released, with the commit that holds the bytes.
        self.calls.clear()
        with patch.dict(client.CONFIG, {"checkout_root": str(self.checkout)}), patch.object(client, "heartbeat"):
            result = client.close("task-1", "m", self.broker(), self.runner(committed=True))
        release = next(args for name, args in self.calls if isinstance(args, dict) and args.get("action") == "release_claims")
        self.assertEqual((release["commit"], result["state"]), ("abc123", "complete"))
        self.assertFalse(any(name == "run" and "commit" in argv for name, argv in self.calls))
    def test_close_puts_the_job_on_the_subject_not_the_trailer(self):
        messages = []
        def run(argv, **kwargs):
            if "commit" in argv:messages.append(kwargs["input"])
            return self.runner()(argv, **kwargs)
        with patch.dict(client.CONFIG, {"checkout_root": str(self.checkout)}), patch.object(client, "heartbeat"):
            client.close("task-1", "Subject\n\nCo-Authored-By: Someone <a@example.test>\n", self.broker(), run)
        self.assertEqual(messages[0], "Subject (broker job job-1)\n\nCo-Authored-By: Someone <a@example.test>\n")
    def test_close_refuses_unfinished_job_or_drifted_checkout(self):
        with patch.dict(client.CONFIG, {"checkout_root": str(self.checkout)}):
            with self.assertRaisesRegex(ValueError, "reconcile"):client.close("task-1", "m", self.broker("failed"), self.runner())
            (self.checkout / "src/edit.rs").write_bytes(b"other writer")
            with self.assertRaisesRegex(ValueError, "differs"):client.close("task-1", "m", self.broker(), self.runner())
        self.assertFalse(any(name == "run" and "commit" in argv for name, argv in self.calls))
    def test_install_restarts_the_service_even_when_install_is_refused(self):
        with patch.dict("os.environ", {"WEBAGENT_BUILD_CONFIG": "/etc/fixture.json"}):
            with self.assertRaisesRegex(RuntimeError, "stale"):client.install_broker("task-1", False, self.broker(), self.runner(fail=("install",)))
            commands = [argv[3] if argv[:3] == ["sudo", "-n", "systemctl"] else "install" for name, argv in self.calls if name == "run" and "is-active" not in argv]
            self.assertEqual(commands, ["stop", "install", "start"])
            # Root runs the installed release's lifecycle.py, never the task tree's own (12-23).
            install = [argv for name, argv in self.calls if name == "run" and "install" in argv][0]
            self.assertEqual(install[4], str(Path(client.CONFIG["service_dir"]) / "lifecycle.py"))
            self.calls.clear()
            from types import SimpleNamespace
            installed = lambda argv, **kwargs: SimpleNamespace(returncode=0, stdout='{"installed": true, "version": "abc"}\n' if "install" in argv else "active\n", stderr="")
            self.assertEqual(client.install_broker("task-1", False, self.broker(), installed)["installed_version"], "abc")
            self.calls.clear()
            with self.assertRaisesRegex(ValueError, "busy"):client.install_broker("task-1", False, self.broker(busy=True), self.runner())
            with self.assertRaisesRegex(ValueError, "refused"):client.install_broker("task-1", False, self.broker(refusal="Possible credentials"), self.runner())
        self.assertFalse(any(name in ("run", "build_service_maintenance") for name, _ in self.calls))
    def test_install_broker_refuses_release_when_live(self):
        """README "Release when live": the manual install has no health test to go by."""
        with self.assertRaisesRegex(ValueError, "only with the Host Admin broker_install"):
            client.install_broker("task-1", False, self.broker(), self.runner(), release_when_live=True)
        self.assertEqual([], self.calls)
    def test_stage_table_and_watch_step(self):
        running = {"status": "running", "stage": "compile tests", "stage_index": 2, "stage_count": 3, "job_seconds": 90, "job_normal": [60, 120],
                   "finished_stages": [{"stage": "dependencies", "seconds": 6, "normal": [6, 12]}],
                   "running_stages": [{"stage": "compile tests", "seconds": 84, "normal": None}],
                   "upcoming_stages": [{"stage": "run tests", "normal": [300, 600]}]}
        table = client.stage_table(running)
        self.assertIn("| 1. Dependencies ✅ | 0.1m (0.1-0.2m) |", table)
        self.assertIn("| 2. Compile tests ⏳ | 1.4m (no baseline) |", table)
        self.assertIn("| 3. Run tests | TBD (5.0-10.0m) |", table)
        later = {**running, "stage": "run tests", "finished_stages": running["finished_stages"] * 2}
        with patch("sys.stdout", new_callable=io.StringIO):
            replies = iter([running, running, later])
            self.assertEqual(client.watch("job-1", True, lambda n, a: next(replies), lambda s: None), 3)
            self.assertEqual(client.watch("job-1", False, lambda n, a: {**running, "status": "completed"}, lambda s: None), 0)


class FailureDisplayTests(unittest.TestCase):
    def test_table_names_failed_tests_and_excerpt_comes_from_the_newest_run_entry(self):
        table = client.stage_table({"status": "failed", "failed_tests": ["a::one", "b::two"]})
        self.assertIn("Failed tests: a::one, b::two", table)
        job = {"status": "failed", "focused_verification": {"runs": [{"failure_excerpt": "older"}]},
               "phase_timings": [{"failure_excerpt": "newer"}, {"phase": "test"}]}
        self.assertEqual(client.failure_excerpt(job), "newer")
        self.assertEqual(client.failure_excerpt({**job, "status": "completed"}), "")
        self.assertEqual(client.failure_excerpt({"status": "failed"}), "")
        # An empty excerpt on the newest run is skipped for the last one that has text, and all empty gives "".
        self.assertEqual(client.failure_excerpt({"status": "failed", "phase_timings": [{"failure_excerpt": "real"}, {"failure_excerpt": ""}]}), "real")
        self.assertEqual(client.failure_excerpt({"status": "failed", "phase_timings": [{"failure_excerpt": ""}]}), "")


class MonitorTests(unittest.TestCase):
    """buildctl monitor: one wake per event, state kept between relaunches."""
    def setUp(self):
        import tempfile
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.state = Path(self.temp.name) / "monitor"
        self.clock = [0.0]

    def progress(self, status="running", finished=(), running=(), upcoming=(), **extra):
        return {"status": status, "stage": running[0]["stage"] if running else "queued", "stage_id": running[0]["id"] if running else None,
                "stage_seconds": running[0].get("seconds", 0) if running else 0, "verdict": "on track",
                "finished_stages": list(finished), "running_stages": list(running), "upcoming_stages": list(upcoming),
                "job_seconds": 100, "job_normal": None, "remaining_seconds": [60, 120], **extra}

    def run_monitor(self, replies, task=None, job="job-1", **kwargs):
        replies = iter(replies)
        def request(name, arguments):
            if name == "v3_build_progress":
                return next(replies)
            if name == "v3_worker_job":
                return {"reason": None, "images": {"api": "sha256:a"}}
            if name == "v3_build_status":
                return {"containers": {"api": {"health": "healthy"}, "loop": {"health": "healthy"}}}
            if name == "v3_build_work":
                return {"own": [next(replies)]}
            raise AssertionError(name)
        def pause(seconds):
            self.clock[0] += seconds
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.monitor(task, job, request, pause, lambda: self.clock[0], self.state, **kwargs)
        return code, out.getvalue()

    def test_a_closed_task_with_a_queued_release_is_not_reported_completed(self):
        """12-19 (check-budget-flaky-3, job 6b787fea): exit 0 came while the release was still queued. Exit 0 only once
        the job's own receipt says completed; a terminal progress read over a queued receipt keeps following."""
        receipts = iter([{"job_id": "job-1", "status": "queued"}, {"job_id": "job-1", "status": "completed"}])
        replies = iter([{"task_id": "t-1", "status": "closed", "job_id": "job-1"}, self.progress(status="completed"),
                        self.progress(status="completed")])
        def request(name, arguments):
            if name == "v3_build_work":
                return {"own": [next(replies)]}
            if name == "v3_build_progress":
                return next(replies)
            if name == "v3_worker_job":
                return next(receipts)
            if name == "v3_build_status":
                return {"containers": {"api": {"health": "healthy"}, "loop": {"health": "healthy"}}}
            raise AssertionError(name)
        pauses = []
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.monitor("t-1", None, request, pauses.append, lambda: 0.0, self.state)
        self.assertEqual(code, 0)
        self.assertEqual(len(pauses), 1)
        self.assertIn('"status": "completed"', out.getvalue())

    def test_a_reopened_task_waits_for_its_new_release_not_the_old_job(self):
        """Root cause of the early exit 0: an open task (after continue or reopen) still carries its previous
        release's job_id. The watcher must not report that old job; it waits for finish to bind a new one."""
        replies = iter([{"task_id": "t-1", "status": "open", "job_id": "old-job"},
                        {"task_id": "t-1", "status": "closed", "job_id": "new-job"}, self.progress(status="completed")])
        followed = []
        def request(name, arguments):
            if name == "v3_build_work":
                return {"own": [next(replies)]}
            if name == "v3_build_progress":
                followed.append(arguments["job_id"]);return next(replies)
            if name == "v3_worker_job":
                return {"job_id": arguments["job_id"], "status": "completed"}
            if name == "v3_build_status":
                return {"containers": {"api": {"health": "healthy"}, "loop": {"health": "healthy"}}}
            raise AssertionError(name)
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.monitor("t-1", None, request, lambda s: None, lambda: 0.0, self.state)
        self.assertEqual(code, 0)
        self.assertEqual(followed, ["new-job"])
        self.assertIn('"job_id": "new-job"', out.getvalue())

    def test_starts_and_finished_stages_are_shown_but_only_the_outcome_wakes(self):
        compile_tests = {"stage": "compile tests", "id": "2", "seconds": 60}
        first = self.progress(running=[compile_tests], upcoming=[{"stage": "run tests", "id": "3a"}, {"stage": "release build", "id": "3b"}])
        tests = {"stage": "run tests", "id": "3a", "seconds": 1}
        only_tests = self.progress(finished=[compile_tests], running=[tests], upcoming=[{"stage": "release build", "id": "3b"}])
        both = self.progress(finished=[compile_tests], running=[tests, {"stage": "release build", "id": "3b", "seconds": 1}])
        code, out = self.run_monitor([self.progress(status="queued"), first, only_tests, both, self.progress(status="completed", finished=[compile_tests, tests])])
        self.assertEqual(code, 0); self.assertIn("run tests", out); self.assertIn('"healthy": true', out)
        self.assertFalse((self.state / "job-1.json").exists())

    def test_stall_wakes_with_four_but_a_slow_stage_or_long_queue_does_not(self):
        slow = {"stage": "release build", "id": "3b", "seconds": 5000, "late": 600, "samples": 30}
        code, out = self.run_monitor([self.progress(running=[slow]), self.progress(status="failed")])
        self.assertEqual(code, 1); self.assertNotIn("past its normal range", out)
        self.state.joinpath("job-1.json").unlink(missing_ok=True)
        queued = self.progress(status="queued", job_seconds=4000)
        code, out = self.run_monitor([queued, queued, self.progress(status="failed")])
        self.assertEqual(code, 1); self.assertNotIn("without starting", out)
        stuck = {"stage": "compile tests", "id": "2", "seconds": 1000, "late": 600, "samples": 2}
        code, out = self.run_monitor([self.progress(running=[stuck], idle_seconds=901)], job="job-2")
        self.assertEqual(code, 4); self.assertIn("no progress for 901s", out)

    def test_unresponsive_broker_backs_off_then_wakes_with_four_and_names_it(self):
        calls, pauses = [], []
        def request(name, arguments):
            calls.append(name)
            raise client.BrokerUnresponsive("broker unresponsive: no reply to v3_build_progress within 75s")
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.monitor(None, "job-1", request, pauses.append, lambda: 0.0, self.state)
        self.assertEqual(code, 4)
        self.assertEqual(client.UNRESPONSIVE_TRIES, len(calls))
        self.assertEqual([30, 60], pauses)  # growing pauses, not an immediate retry
        self.assertIn("broker unresponsive", out.getvalue())
        self.assertNotIn("past its normal range", out.getvalue())

    def test_no_command_between_stages_wakes_once_with_four(self):
        done = {"stage": "run tests", "id": "3a", "seconds": 8}
        quiet = self.progress(finished=[done], idle_seconds=client.STALL_SECONDS + 1)
        code, out = self.run_monitor([quiet])
        self.assertEqual(code, 4); self.assertIn("no command or progress for", out)
        code, _ = self.run_monitor([quiet, self.progress(status="failed", finished=[done])])
        self.assertEqual(code, 1)

    def test_task_without_a_job_times_out_and_abandoned_task_fails(self):
        code, _ = self.run_monitor([{"task_id": "t", "status": "open", "job_id": None}] * 3, task="t", job=None, timeout=20)
        self.assertEqual(code, 2)
        code, _ = self.run_monitor([{"task_id": "t", "status": "abandoned"}], task="t", job=None)
        self.assertEqual(code, 1)

    def test_check_only_task_follows_its_check_and_never_reports_a_release(self):
        def request(name, arguments):
            if name == "v3_build_work":
                return {"own": [{"task_id": "t", "status": "open", "job_id": None, "last_check_job_id": "check-1"}]}
            if name == "v3_worker_job":
                return {"job_id": "check-1", "status": "completed", "reason": "Tests: 2 passed"}
            raise AssertionError(name)
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.monitor("t", None, request, lambda _: None, lambda: 0.0, self.state, timeout=20)
        self.assertEqual(code, 4)
        text = out.getvalue()
        self.assertIn('"check": true', text)
        self.assertIn('"released": false', text)
        self.assertIn("follow it with --job check-1", text)
        self.assertIn("check_completed", text)

    def test_a_finished_check_is_judged_by_its_own_result_never_by_the_apps_health(self):
        """#833: a passed python_test check printed healthy false and exited 1."""
        passed = {"status": "passed", "ran": 3357, "new_failures": []}
        for label, job, code in (("passed", {"status": "completed", "python_test_result": passed}, 0),
                                 ("no test applies", {"status": "completed", "python_test_result": {"status": "not_applicable", "ran": 0}}, 0),
                                 ("compile only", {"status": "completed"}, 0),
                                 ("failed", {"status": "failed", "python_test_result": {**passed, "status": "failed"}}, 1),
                                 ("completed with a failed result", {"status": "completed", "ui_test_result": {"status": "failed"}}, 1),
                                 ("stale", {"status": "stale", "python_test_result": passed}, 1)):
            with self.subTest(label):
                def request(name, arguments):
                    if name == "v3_build_progress":
                        return self.progress(status=job["status"])
                    if name == "v3_worker_job":
                        return {"job_id": "check-1", "operation": "check", **job}
                    raise AssertionError(name)  # the containers are never asked about
                with patch("sys.stdout", new_callable=io.StringIO) as out:
                    self.assertEqual(code, client.monitor(None, "check-1", request, lambda _: None, lambda: 0.0, self.state))
                self.assertNotIn("healthy", out.getvalue())
                self.assertIn(f'"passed": {"true" if code == 0 else "false"}', out.getvalue())

    def test_an_unhealthy_release_still_exits_one(self):
        def request(name, arguments):
            return {"v3_build_progress": self.progress(status="completed"),
                    "v3_worker_job": {"job_id": "job-1", "operation": "build_deploy", "status": "completed"},
                    "v3_build_status": {"containers": {"api": {"health": "healthy"}, "loop": {"health": "starting"}}}}[name]
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            self.assertEqual(1, client.monitor(None, "job-1", request, lambda _: None, lambda: 0.0, self.state))
        self.assertIn('"healthy": false', out.getvalue())

    def test_failed_background_work_never_wakes_the_release_does_it_again(self):
        failed = self.progress(running=[{"stage": "run tests", "id": "3a", "seconds": 60}],
                               background=[{"name": "early UI tests", "status": "failed", "seconds": 250, "needed_by": "5",
                                            "result": "\u2716 activity groups render (timeout waiting for .v2-activity-group)"}])
        code, out = self.run_monitor([failed, failed, self.progress(status="failed")])
        self.assertEqual(code, 1); self.assertIn("activity groups render", out)

    def test_queued_job_names_what_it_waits_behind(self):
        ahead = [{"job_id": "abcdef12-0000", "task_id": "other-task", "session": "Fix login", "phase": "building_api"}]
        queued = self.progress(status="queued", queued_behind=ahead, job_seconds=10)
        code, out = self.run_monitor([queued, self.progress(running=[{"stage": "dependencies", "id": "1", "seconds": 1}]), self.progress(status="failed")])
        self.assertEqual(code, 1)
        self.assertIn('queued behind other-task (session "Fix login", job abcdef12, building_api)', out)

    def test_queue_change_while_queued_is_silent(self):
        a = [{"job_id": "abcdef12-0000", "task_id": "other-task", "session": "Fix login", "phase": "building_api"}]
        b = [{"job_id": "99999999-0000", "task_id": "mover", "session": "M", "phase": "queued"}] + a
        code, out = self.run_monitor([self.progress(status="queued", queued_behind=a), self.progress(status="queued", queued_behind=b),
                                      self.progress(status="queued", queued_behind=[]), self.progress(status="failed")])
        self.assertEqual(code, 1)  # no exit 3 for the move or for the job ahead leaving; only the outcome

    def test_queued_job_names_an_uncertain_release_holding_the_queue(self):
        ahead = [{"job_id": "575893ae-0000", "task_id": "ui-shared-folders2", "session": "UI shared", "status": "uncertain", "phase": "checking_ui"}]
        line = client.status_line(self.progress(status="queued", queued_behind=ahead))
        self.assertEqual(line, 'queued behind ui-shared-folders2 (session "UI shared", job 575893ae, uncertain, holds the queue until reconciled)')

    def test_new_note_and_wait_cycle_wake_once_with_their_text(self):
        note = {"id": "n1", "from_task": "other-task", "session": "Fix login", "author": "t480/codex", "verified": True, "text": "I need module:broker"}
        cycle = {"job_id": "575893ae-0000", "task_id": "holder-task", "text": "Wait cycle: task-1 is queued behind other-task"}
        queued = self.progress(status="queued", job_seconds=5, notes=[note])
        code, out = self.run_monitor([self.progress(status="queued", job_seconds=5), queued], task="task-1")
        self.assertEqual(code, 4)
        self.assertIn("job job-1 is still queued: this wake is a board note, not its outcome", out)
        self.assertIn('note n1 from other-task (session "Fix login", t480/codex): I need module:broker', out)
        self.assertIn(' note task-1 "your reply" --to other-task', out)  # the exact answer, from this task
        code, out = self.run_monitor([dict(queued, wait_cycles=[cycle])], task="task-1")
        self.assertEqual(code, 4)  # the note was already shown; the new cycle wakes
        self.assertIn("Wait cycle: task-1 is queued behind other-task", out)
        self.assertIn(' note task-1 "your reply" --to holder-task', out)
        self.assertNotIn("I need module:broker", out)
        code, _ = self.run_monitor([dict(queued, wait_cycles=[cycle]), self.progress(status="failed")], task="task-1")
        self.assertEqual(code, 1)  # neither wakes again

    def test_shown_notes_survive_stage_changes_and_own_notes_do_not_wake(self):
        note = {"id": "n2", "from_task": "other-task", "session": "s", "author": "o", "text": "ping"}
        own = {"id": "n3", "from_task": "task-1", "session": "s", "author": "o", "text": "mine"}
        queued = self.progress(status="queued", job_seconds=5, notes=[note, own])
        code, out = self.run_monitor([self.progress(status="queued", job_seconds=5), queued], task="task-1")
        self.assertEqual(code, 4);self.assertIn("ping", out);self.assertNotIn("mine", out)
        moved = self.progress(running=[{"stage": "dependencies", "id": "1", "seconds": 1}], notes=[note, own])
        code, _ = self.run_monitor([moved, moved, self.progress(status="failed", notes=[note])], task="task-1")
        self.assertEqual(code, 1)  # the note does not wake again

    def test_the_outcome_carries_the_audits_follow_ups(self):
        note = {"id": "n5", "session": "unknown", "author": "broker", "text": "Released. Build audit: a follow-up", "passive": True}
        code, out = self.run_monitor([self.progress(), self.progress(status="completed", notes=[note])], task="task-1")
        self.assertEqual(code, 0);self.assertIn("Released. Build audit: a follow-up", out)
        # The board archives a closed task's notes: the audit's own answer still carries them.
        code, out = self.run_monitor([self.progress(), self.progress(status="completed", audit_note="a follow-up")], task="task-1")
        self.assertEqual(code, 0);self.assertIn("Build audit: a follow-up", out)

    def test_notes_open_before_the_job_is_followed_are_shown_without_waking(self):
        """12-22 (fix 10 c7791489, fix 9 461939af, 8b 0d28dda7): the broker's earlier install notices were on the board
        when the monitor first read the running release, and it exited at once. They are shown, not woken on."""
        old = {"id": "n9", "from_task": None, "session": "unknown", "author": "broker", "text": "your broker install is live"}
        running = self.progress(running=[{"stage": "broker tests", "id": "3", "seconds": 1}], notes=[old])
        code, out = self.run_monitor([running, running, self.progress(status="failed", notes=[old])], task="task-1")
        self.assertEqual(code, 1)  # the outcome, not the old note
        self.assertIn("already open: note n9", out)

    def test_status_line_between_stages_and_short_time_left(self):
        between = self.progress(finished=[{"stage": "compile tests", "id": "2", "seconds": 60}], remaining_seconds=[20, 40])
        self.assertEqual(client.status_line(between), "running, between stages after compile tests; about 0.3-0.7 min left")

    def test_tables_show_letters_legend_and_background(self):
        value = self.progress(finished=[{"stage": "run tests", "id": "3a", "seconds": 150, "normal": [120, 180]}],
                              running=[{"stage": "release build", "id": "3b", "seconds": 190, "normal": None}],
                              upcoming=[{"stage": "package release", "id": "4", "normal": [60, 90]}],
                              background=[{"name": "early UI tests", "status": "completed", "seconds": 170, "needed_by": "5", "result": "ran 47"}])
        table = client.stage_table(value)
        self.assertIn("| 3a. Run tests ✅ | 2.5m (2.0-3.0m) |", table)
        self.assertIn("| 4. Package release (api ‖ loop) | TBD (1.0-1.5m) |", table)
        self.assertIn(client.LEGEND, table)
        self.assertIn("| Early UI tests ✅ | 2.8m | 5 | ran 47 |", table)


class WorkcopyTests(unittest.TestCase):
    def test_workcopy_and_patch_round_trip_without_build_output(self):
        import tempfile, subprocess
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        root = Path(temp.name); tree = root / "tree"; (tree / "v3/src").mkdir(parents=True)
        (tree / "v3/src/main.rs").write_text("fn main() {}\n"); (tree / "v3/old.txt").write_text("gone\n")
        request = lambda name, arguments: {"own": [{"task_id": "t", "workspace_path": str(tree / "workspace")}]}
        copy = root / "copy"
        client.workcopy("t", copy, request)
        (copy / "src/main.rs").write_text("fn main() { println!(); }\n"); (copy / "old.txt").unlink()
        (copy / "new.txt").write_text("new\n"); (copy / "__pycache__").mkdir(); (copy / "__pycache__/x.pyc").write_bytes(b"x")
        with patch.object(client, "BEATS", root / "beats"), patch.object(client, "credential_findings", lambda paths, folder: []):
            result = client.make_patch("t", copy, request)
        self.assertEqual(result["files"], ["new.txt", "old.txt", "src/main.rs"])
        check = subprocess.run(["git", "apply", "--check", result["patch"]], cwd=tree / "v3", capture_output=True, text=True)
        self.assertEqual(check.returncode, 0, check.stderr)
        with self.assertRaisesRegex(ValueError, "exists"):client.workcopy("t", copy, request)
        with patch.object(client, "credential_findings", lambda paths, folder: ["src/main.rs"]):
            with self.assertRaisesRegex(ValueError, "credential guard blocked"):client.make_patch("t", copy, request)

    def test_beat_ends_when_the_broker_no_longer_keeps_the_task_alive(self):
        import tempfile
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        answers = [RuntimeError("connection lost"), ValueError("This task is no longer kept alive: nobody has edited it")]
        with patch.object(client, "BEATS", Path(temp.name)), patch.object(client, "reservation", side_effect=answers) as read:
            client.beat("t", pause=lambda seconds: None)
        self.assertEqual(read.call_count, 2)  # one lost call is retried, the refusal ends the loop


class SidekickWaitTests(unittest.TestCase):
    """buildctl sidekick off --wait: returns once no job holds the sidekick, or names it on timeout."""

    def run_wait(self, replies, timeout=30):
        replies, now, slept = list(replies), [0.0], []
        def sleep(seconds):
            slept.append(seconds)
            now[0] += seconds
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.sidekick_wait(timeout, poll=10, status=lambda: replies.pop(0) if len(replies) > 1 else replies[0],
                                        clock=lambda: now[0], sleep=sleep)
        return code, out.getvalue(), slept

    def test_returns_once_the_running_job_ends(self):
        busy = {"sidekick": {"reachable": True, "busy": {"job_id": "abc", "kind": "check"}}}
        code, out, slept = self.run_wait([busy, busy, {"sidekick": {"reachable": True, "busy": None}}])
        self.assertEqual((0, [10, 10]), (code, slept))
        self.assertIn("sidekick empty", out)

    def test_timeout_names_the_job(self):
        code, out, _ = self.run_wait([{"sidekick": {"reachable": True, "busy": {"job_id": "abc", "kind": "check"}}}], timeout=25)
        self.assertEqual(1, code)
        self.assertIn("timeout: sidekick still runs job abc (check)", out)

    def test_an_unreachable_sidekick_at_the_deadline_is_called_unreachable(self):
        code, out, _ = self.run_wait([{"sidekick": {"reachable": False, "error": "ssh timed out"}}], timeout=25)
        self.assertEqual(1, code)
        self.assertIn("timeout: sidekick unreachable (ssh timed out)", out)
        self.assertNotIn("job None", out)

    def test_the_brokers_own_status_reply_is_waited_on(self):
        # The real build_service_sidekick status reply (host.Broker.sidekick_switch) with the sidekick's job lock.
        import types
        import test_admin_build
        host = test_admin_build.host
        locks = [{"job_id": "abc", "kind": "check"}, {"job_id": "abc", "kind": "check"}, None]
        executor = types.SimpleNamespace(
            sidekick_settings=lambda: {"enabled": True, "host": "h", "user": "u", "key": "k", "known_hosts": "n"},
            sidekick_state=lambda: {}, sidekick_program=lambda: b"program",
            sidekick_status=lambda settings, record, timeout: {"busy": locks.pop(0) if len(locks) > 1 else locks[0],
                                                              "accepting": False, "free_bytes": 0})
        broker = types.SimpleNamespace(runner=types.SimpleNamespace(executor=executor))
        status = lambda: host.Broker.sidekick_switch(broker, {"local_caller": True}, {"action": "status"})
        now = [0.0]
        def sleep(seconds):
            now[0] += seconds
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            code = client.sidekick_wait(60, poll=10, status=status, clock=lambda: now[0], sleep=sleep)
        self.assertEqual(0, code, out.getvalue())
        self.assertEqual(20, now[0])
        self.assertIn("sidekick empty", out.getvalue())

    def test_unconfigured_sidekick_needs_no_wait(self):
        self.assertEqual(0, self.run_wait([{"sidekick": None}])[0])
