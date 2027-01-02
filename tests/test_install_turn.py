"""#530: the releases that already wait get one turn between two broker installs. On 2027-01-01 four installs in a row
kept release 65caa525 and seven more waiting from 19:36 to 20:26: each install passed its trial and held the queue while the
release of the one before still ran, so no moment was free (build-service/README.md "One turn between installs")."""
import contextlib
import importlib.util
import json
import subprocess
import tempfile
import time
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
import test_waiting_reasons as reasons

host = fixtures.host
ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("install_turn_lifecycle", ROOT / "build-service/lifecycle.py")
lifecycle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lifecycle)
spec = importlib.util.spec_from_file_location("install_turn_buildctl", ROOT / "build-service/buildctl.py")
buildctl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(buildctl)
A, C = ({"v3/crates/%s/src/lib.rs" % name: "new"} for name in "ac")


class TurnTests(unittest.TestCase):
    queued = reasons.WaitingReasonTests.queued
    start = reasons.WaitingReasonTests.start
    tearDown = reasons.WaitingReasonTests.tearDown

    def setUp(self):
        reasons.WaitingReasonTests.setUp(self)  # a real broker in enforce mode with a recording pool
        self.owners, self.now = [], time.time()
        for target in (patch.object(host.Broker, "_install_owner_times", lambda broker: tuple(self.owners)),
                       patch.object(host.Broker, "_wake_queue_at", lambda broker, deadline: None),
                       patch.object(host.time, "time", lambda: self.now)):
            target.start()
            self.addCleanup(target.stop)

    def ask(self, task="next-install"):
        """What the trial of this task's install is told, through the real maintenance request."""
        answer = self.broker.handle({"id": "ask", "name": "build_service_maintenance", "timeout_seconds": 60,
                                     "arguments": {"action": "status", "task_id": task}, "trusted": self.operator(), "workspace": self.operator()["session_id"]})
        return (answer.get("install_turn") or {}).get("reason")

    @staticmethod
    def operator():
        return {"local_caller": True, "user_id": sorted(host.scheduler_module.LOCAL_OPERATORS)[0],
                "session_id": str(fixtures.uuid.uuid5(fixtures.uuid.NAMESPACE_URL, "operator"))}

    def own_release(self, task, status="running"):
        job = {"job_id": "own-" + task, "task_id": task, "operation": "host_service_deploy", "status": status,
               "created_at": self.now, "log": ""}
        self.broker.jobs[job["job_id"]] = job
        return job

    def installed(self, task, status="running"):
        self.owners.append((task, self.now))
        return self.own_release(task, status)

    def released(self, job):
        job["status"] = "completed"
        self.owners = [row for row in self.owners if row[0] != job["task_id"]]

    def maintenance(self, **state):
        self.broker.maintenance_file.parent.mkdir(parents=True, exist_ok=True)
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None, **state}))

    def started(self, *jobs):
        """Whether each release was started (the recording pool runs nothing, so its status stays queued)."""
        return [job["job_id"] in self.broker.active_jobs for job in jobs]

    def end(self, job):
        job["status"] = "completed"
        self.broker.active_jobs.discard(job["job_id"])

    def restart(self):
        """The turn as a new broker process finds it: only what is on disk."""
        self.broker._install_turn_kept = None

    def test_the_evening_of_2027_01_01_replayed(self):
        """Installs asked one after another, two app releases queued from the first on: the first release starts after the
        first install's release, and the second after the next one's, instead of after the last install."""
        first = self.queued(A)
        second = self.queued(A)  # same crate: cannot be built beside the first
        own = self.installed("unknown-setting-keys")
        self.start()
        self.assertEqual([False, False], self.started(first, second))
        self.assertIn("for the release of task unknown-setting-keys", self.ask("stack-handed-in"))
        self.released(own)
        reason = self.ask("stack-handed-in")
        self.assertIn(first["job_id"][:8], reason)
        self.assertIn("one turn first", reason)
        self.assertIn(time.strftime("%H:%M:%S", time.localtime(self.now + 600)), reason)
        self.start()
        self.assertEqual([True, False], self.started(first, second))
        # One turn: the release behind the running one does not keep the install waiting.
        self.assertIsNone(self.ask("stack-handed-in"))
        self.maintenance(held=True, task_id="stack-handed-in", since=self.now)
        self.end(first)
        self.start()
        self.assertEqual([False], self.started(second))
        self.maintenance()
        own = self.installed("stack-handed-in")
        self.released(own)
        self.assertIn(second["job_id"][:8], self.ask("hint-limit-broker"))
        self.start()
        self.assertEqual([True], self.started(second))
        self.assertIsNone(self.ask("hint-limit-broker"))

    def test_no_waiting_release_means_no_turn(self):
        self.released(self.start_with(self.installed("one")))
        self.start()
        self.assertIsNone(self.ask())
        self.queued(A)  # queued after the turn would have opened: it gets none
        self.assertIsNone(self.ask())

    def start_with(self, job):
        self.start()
        return job

    def test_a_release_queued_later_does_not_extend_the_turn(self):
        first = self.queued(A)
        self.released(self.start_with(self.installed("one")))
        self.start()
        self.assertEqual([True], self.started(first))
        with patch.object(host.Broker, "_prepared_start", lambda *a: False):  # stays queued although it could start
            self.queued(C)
            self.start()
            self.assertIsNone(self.ask())

    def test_a_release_that_cannot_start_ends_with_the_limit(self):
        with patch.object(host.Broker, "_prepared_start", lambda *a: False):
            job = self.queued(A)
            self.released(self.start_with(self.installed("one")))
            self.start()
            self.assertIn("one turn first", self.ask())
            with self.broker.events.connect() as db:
                rows = [json.loads(row[0]) for row in db.execute("SELECT detail FROM events WHERE kind='install_turn'")]
            self.assertEqual([[job["job_id"]]], [row["releases"] for row in rows])
            self.now += 599
            self.assertIsNotNone(self.ask())
            self.now += 2
            self.assertIsNone(self.ask())
            self.assertEqual({}, json.loads((self.state / host.INSTALL_TURN).read_text()))

    def test_what_waits_for_something_else_does_not_hold_the_install(self):
        job = self.queued(A)
        self.released(self.start_with(self.installed("one")))
        self.assertIsNotNone(self.ask())
        for name, value in (("_audit_queue_wait", "waits for the build audit"), ("_stack_waiting", {"task_id": "x"}),
                            ("_queue_pause", "the queue is paused"), ("_queue_hold", {"job_id": "uncertain"})):
            with self.subTest(name), patch.object(host.Broker, name, lambda *a, value=value, **k: value):
                self.assertIsNone(self.ask())
        job["build_clash"] = {"build": "running-build", "task": "t", "files": []}
        self.broker.active_jobs.add("running-build")
        self.assertIsNone(self.ask())
        self.broker.active_jobs.clear()
        for state in ({"drained": True, "task_id": "x"}, {"held": True, "task_id": "x", "since": self.now}):
            self.maintenance(**state)
            self.assertIsNone(self.ask())

    def test_a_full_build_slot_keeps_the_turn(self):
        self.queued(A)
        self.released(self.start_with(self.installed("one")))
        with patch.dict(host.CONFIG["scheduler"], {"max_phases": 1}):
            self.broker.active_jobs.add("check")
            self.broker.jobs["check"] = {"job_id": "check", "operation": "check", "status": "running", "created_at": 0, "log": ""}
            self.start()
            self.assertIn("one turn first", self.ask())

    def test_the_turn_survives_a_restart(self):
        job = self.queued(A)
        own = self.start_with(self.installed("one"))
        self.restart()  # the restart of the install itself
        self.assertIn("for the release of task one", self.ask())
        self.released(own)
        self.restart()  # between the release's end and the next queue pass
        before = self.ask()
        self.assertIn(job["job_id"][:8], before)
        self.now += 60
        self.restart()  # in the middle of the turn: it keeps its end time
        self.assertEqual(before, self.ask())
        for broken in ("{", "[]", '{"turn": {"until": "x"}}', '{"turn": 5}'):
            (self.state / host.INSTALL_TURN).write_text(broken)
            self.restart()
            self.assertIsNone(self.ask())

    def test_stacking_is_kept(self):
        self.queued(A)
        own = self.start_with(self.installed("one", status="queued"))
        self.assertIn("unless it starts", self.ask())
        self.assertIsNone(self.ask("one"))  # the same task installs again: never behind itself
        self.now += 301  # its release never started within the grace: the next install goes over it, as before
        self.assertIsNone(self.ask())
        own["status"] = "running"
        self.assertIsNotNone(self.ask())
        del self.broker.jobs[own["job_id"]]
        self.assertIsNone(self.ask())
        # Two live installs: the turn comes once both are gone.
        newer = self.installed("two")
        self.start()
        self.released(newer)
        self.assertIsNone(self.ask())
        self.owners = []
        self.assertIn("install of task one went live", self.ask())

    def test_an_ordered_release_is_waited_for_within_the_grace(self):
        self.owners.append(("one", self.now))
        self.assertIsNone(self.ask())
        self.broker.work["k"] = {"task_id": "one", "install_release": {"state": "pending"}}
        self.assertIn("for the release of task one", self.ask())
        self.now += 301
        self.assertIsNone(self.ask())

    def test_an_unwritable_file_never_stops_the_queue(self):
        job = self.queued(A)
        with patch.object(host.scheduler_module.Scheduler, "write_record", side_effect=OSError("full")), patch.object(host, "broker_log"):
            self.released(self.start_with(self.installed("one")))
            self.assertIn("one turn first", self.ask())
            self.start()
        self.assertEqual([True], self.started(job))


    def test_a_fault_in_the_turn_never_stops_the_queue(self):
        job = self.queued(A)
        with patch.object(host.Broker, "_install_turn", side_effect=KeyError("x")), patch.object(host, "broker_log"):
            self.start()
        self.assertEqual([True], self.started(job))

    def test_a_clock_set_back_does_not_lengthen_the_turn(self):
        self.queued(A)
        self.released(self.start_with(self.installed("one")))
        self.assertIsNotNone(self.ask())
        self.now -= 3600
        self.assertIsNone(self.ask())


class RealInstallListTests(unittest.TestCase):
    """The change from live install to released, read from install-lineage.json and the task and job records."""
    queued = reasons.WaitingReasonTests.queued
    start = reasons.WaitingReasonTests.start
    setUp = reasons.WaitingReasonTests.setUp
    tearDown = reasons.WaitingReasonTests.tearDown
    ask = TurnTests.ask
    operator = staticmethod(TurnTests.operator)

    def test_the_turn_opens_when_the_installs_release_completes(self):
        root = Path(self.temp.name) / "install"
        root.mkdir()
        (root / "install-lineage.json").write_text(json.dumps([{"release": "r1", "tree": "k", "at": time.time(), "files": {}}]))
        job = self.queued(A)
        with patch.dict(host.CONFIG, {"install_root": str(root), "service_dir": "/releases/r1"}), \
                patch.object(host.Broker, "_install_watch_loop", lambda broker: None), \
                patch.object(host.Broker, "_wake_queue_at", lambda broker, deadline: None):
            own = {"job_id": "own", "task_id": "one", "operation": "host_service_deploy", "status": "running", "created_at": 1, "log": ""}
            self.broker.jobs["own"] = own
            self.broker.work["k"] = {"task_id": "one", "status": "closed", "job_id": "own"}
            self.start()
            self.assertNotIn(job["job_id"], self.broker.active_jobs)
            self.assertIn("for the release of task one", self.ask())
            own["status"] = "completed"
            self.assertIn(job["job_id"][:8], self.ask())
            self.start()
            self.assertIn(job["job_id"], self.broker.active_jobs)
            self.assertIsNone(self.ask())


class CommandTests(unittest.TestCase):
    """buildctl maintenance status --install-turn: a busy broker is asked again, one that is down lets its repair go on."""
    def answer(self, request):
        import io
        out, pauses = io.StringIO(), []
        with contextlib.redirect_stdout(out):
            self.assertEqual(0, buildctl.install_turn_command("task-a", request, pauses.append))
        return json.loads(out.getvalue())["install_turn"], len(pauses)

    def test_busy_restarting_and_down(self):
        def fails(error, times=99):
            left = [times]
            def request(name, arguments):
                left[0] -= 1
                if left[0] >= 0:
                    raise error
                return {"drained": False, "install_turn": {"reason": "until 20:10", "until": 1}}
            return request
        for error in (buildctl.BrokerUnresponsive("slow"), buildctl.BrokerRestarting("closed")):
            self.assertIn("asked again", self.answer(fails(error))[0]["reason"])
        self.assertEqual(("until 20:10", 2), (lambda wait, n: (wait["reason"], n))(*self.answer(fails(ConnectionRefusedError(), 2))))
        self.assertEqual((None, 12), self.answer(fails(ConnectionRefusedError())))
        self.assertEqual((None, 0), self.answer(lambda name, arguments: {"drained": False}))


class TrialTests(unittest.TestCase):
    """lifecycle.trial asks last, before the host helper holds anything."""
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.tree, self.other = "a" * 64, "b" * 64
        (self.root / "state/coordination/trees" / self.tree / "v3/build-service").mkdir(parents=True)
        self.value = {"state_root": str(self.root / "state"), "install_root": str(self.root / "install"), "scheduler": {},
                      "service_dir": str(self.root), "checkout_root": str(self.root), "runtime_root": str(self.root / "run")}

    def trial(self, wait):
        code = self.root / "state/coordination/trees" / self.tree / "v3/build-service"
        tasks = {self.tree: ("task-a", "open"), self.other: ("task-b", "open")}
        args = types.SimpleNamespace(install_tree=self.tree, config="unused", allow_stale_tree=True)
        with contextlib.ExitStack() as stack:
            for name, new in (("task_states", lambda root: tasks), ("audit_gate", lambda *a: {"decision": "allow", "reason": ""}),
                              ("front_turn", lambda *a, **k: (code, {"passed": True})), ("config_dry_run", lambda *a: {}),
                              ("ensure_trial", lambda *a: {"passed": True}), ("turn_wait", lambda *a: wait)):
                stack.enter_context(patch.object(lifecycle, name, new))
            stack.enter_context(patch.object(lifecycle.os, "geteuid", lambda: 0))
            stack.enter_context(patch.object(lifecycle.os, "fchown", lambda *a: None))
            stack.enter_context(patch.object(lifecycle.cfg, "load", lambda path: self.value))
            return lifecycle.trial(args)

    def test_a_waiting_install_keeps_its_front_place(self):
        path = self.root / "state" / lifecycle.INSTALL_QUEUE
        self.assertEqual({"waiting": "for the turn"}, self.trial("for the turn"))
        line = json.loads(path.read_text())
        line[0]["front_since"] -= 800
        line.append({"tree": self.other, "task_id": "task-b", "queued_at": 1})
        path.write_text(json.dumps(line))
        self.trial("for the turn")
        line = json.loads(path.read_text())
        self.assertEqual([self.tree, self.other], [e["tree"] for e in line])
        self.assertLess(time.time() - line[0]["front_since"], 60)
        self.assertTrue(self.trial(None)["passed"])

    def test_the_question_and_its_answers(self):
        def answer(returncode=0, stdout="{}"):
            return lambda command, **k: (self.assertEqual(["maintenance", "status", "--task-id", "task-a", "--install-turn"], command[-5:]),
                                         types.SimpleNamespace(returncode=returncode, stdout=stdout, stderr=""))[1]
        ask = lambda run: self.ask(run)
        self.assertEqual("until 20:10", ask(answer(stdout=json.dumps({"install_turn": {"reason": "until 20:10"}}))))
        for free in (answer(), answer(1, ""), answer(stdout="no json"), answer(stdout="[]"), answer(stdout='{"install_turn": 1}')):
            self.assertIsNone(ask(free))  # free, a broker that is down, or one older than the question
        def slow(command, **k):
            raise subprocess.TimeoutExpired(command, 300)
        self.assertIn("asked again", ask(slow))
        def missing(command, **k):
            raise FileNotFoundError("runuser")
        self.assertIsNone(ask(missing))  # the question itself never stops an install

    def ask(self, run):
        # The install's own test container runs as an account without a name there, so the owner's name is given.
        with patch.object(lifecycle.subprocess, "run", run), \
                patch.object(lifecycle.pwd, "getpwuid", lambda uid: types.SimpleNamespace(pw_name="operator")):
            return lifecycle.turn_wait(self.value, "/config", "task-a")


if __name__ == "__main__":
    unittest.main()
