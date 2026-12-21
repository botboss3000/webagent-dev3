"""Manual queue order (build-service/README.md "Manual queue order"): moving queued jobs and bumping a running
release back into the queue.

Covers: the default order is unchanged; front, back, before and after; the place survives a broker restart and
is what _start_next and merged-group formation follow; a live broker install's release still goes first; who may
move what (own jobs back freely, passing other sessions needs an administrator, an in-app agent also a reason);
the board notes; bumping a single release, one member of a merged build and a whole merged build, never after
deployment effects began; a bump that lost the race is dropped and recorded."""
import os
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_admin_build as fixtures
from test_queue_merge import CRATES, Recorder, job_pool, merge_on

host = fixtures.host
scheduler = host.scheduler_module


class QueueOrderTests(unittest.TestCase):
    def setUp(self):
        self.temp = fixtures.tempfile.TemporaryDirectory()
        self.state = Path(self.temp.name) / "jobs"
        self.runner = fixtures.FakeRunner()
        self.base = fixtures.context(extra=CRATES)
        self.runner.blob = self.base
        self.notes = []
        for target in (patch.object(host.Broker, "_audit_config", lambda self: None),
                       patch.object(host.Broker, "_remove_job_containers", lambda self, job_id: True),
                       patch.dict(os.environ, {"WEBAGENT_BUILD_CONFIG": ""}),
                       patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": False, "merge_max_members": 4})):
            target.start()
            self.addCleanup(target.stop)
        os.environ.pop("WEBAGENT_BUILD_CONFIG", None)
        self.broker = host.Broker(self.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.broker.scheduler.board.call = self.notes.append
        self.pool = Recorder()
        self.broker.pool = self.pool
        self.count = 0

    def tearDown(self):
        self.broker.shutdown()
        self.temp.cleanup()

    def queued(self, edits, session="session-one", **extra):
        job_id = str(uuid.uuid4())
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "base.tar").write_bytes(self.base)
        (folder / "task.tar").write_bytes(fixtures.context(extra={**CRATES, **edits}))
        self.count += 1
        job = {"job_id": job_id, "request_key": "fixture-" + job_id, "status": "queued", "phase": "waiting",
               "operation": "build_deploy", "isolated": True, "created_at": self.count, "user_id": "fixture-user",
               "workspace": self.workspace(session), "access_fingerprint": "f" * 64,
               "lease_until": time.time() + 600, "check_evidence": {"status": "passed"}, "images": {}, "log": "",
               "task_id": "task-" + str(self.count), **extra}
        self.broker.jobs[job_id] = job
        return job

    @staticmethod
    def workspace(session):
        return str(uuid.uuid5(uuid.NAMESPACE_URL, session))

    def move(self, job, place, target=None, session="session-one", admin=False, local=False, agent=True, **extra):
        trusted = {"user_id": "fixture-user", "session_id": self.workspace(session), "lease_until": time.time() + 60,
                   "access_fingerprint": "f" * 64, **({"administrator": True} if admin else {}),
                   **({"local_caller": True} if local else {})}
        action = "queue_bump" if extra.pop("bump", False) else "queue_move"
        args = {"action": action, "job_id": job["job_id"], "place": place,
                **({"target_job_id": target["job_id"]} if target else {}), **extra}
        return self.broker.queue_move(args, trusted, self.workspace(session), agent=agent and not local)

    def order(self):
        with self.broker.lock:
            return [job["job_id"] for job in self.broker._queue_order()[0]]

    def start(self):
        with self.broker.lock:
            self.broker._start_next()
        return self.pool.calls

    # Order

    def test_default_order_is_unchanged_hot_first_then_age(self):
        a = self.queued({"v3/README.md": "a"})
        hot = self.queued({"v3/README.md": "h"}, operation="ui_deploy")
        b = self.queued({"v3/README.md": "b"})
        self.assertEqual([hot["job_id"], a["job_id"], b["job_id"]], self.order())

    def test_front_back_before_after(self):
        a, b, c, d = (self.queued({"v3/README.md": name}) for name in "abcd")
        ids = lambda *jobs: [j["job_id"] for j in jobs]
        self.move(d, "front", local=True, reason="ops")
        self.assertEqual(ids(d, a, b, c), self.order())
        self.move(d, "back", local=True, reason="ops")
        self.assertEqual(ids(a, b, c, d), self.order())
        self.move(a, "after", c, local=True, reason="ops")
        self.assertEqual(ids(b, c, a, d), self.order())
        self.move(d, "before", b, local=True, reason="ops")
        self.assertEqual(ids(d, b, c, a), self.order())
        # Each move is recorded on the job, newest last.
        self.assertEqual(["front", "back", "before"], [m["place"] for m in d["queue_moves"]])
        # A job queued after a move to the back goes behind it.
        self.move(b, "back", local=True, reason="ops")
        e = self.queued({"v3/README.md": "e"}, created_at=time.time() + 5)
        self.assertEqual(ids(d, c, a, b, e), self.order())

    def test_keys_renumber_when_no_room_is_left(self):
        a, b, c = (self.queued({"v3/README.md": name}) for name in "abc")
        a["queue_key"] = b["queue_key"] = 5.0   # no key fits between them
        self.move(c, "before", b, local=True, reason="ops")
        self.assertEqual([a["job_id"], c["job_id"], b["job_id"]], self.order())
        self.assertIsNone(scheduler.queue_keys("after", [5.0, 5.0], 0))

    def test_place_survives_a_restart_and_start_next_follows_it(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        b = self.queued({"v3/crates/c/src/lib.rs": "c1"}, session="other")
        self.move(b, "front", local=True, reason="ops")
        # Every caller needs a reason to pass another session's job, the local operator too.
        with self.assertRaisesRegex(PermissionError, "needs a reason"):
            self.move(a, "front", local=True)
        with self.broker.lock:
            for job in (a, b):
                self.broker._save(job)
        self.broker.shutdown()
        recorder = Recorder()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", job_pool(recorder)):
            self.broker = host.Broker(self.state, self.runner)
        self.assertEqual(b["queue_key"], self.broker.jobs[b["job_id"]]["queue_key"])
        self.assertEqual(b["job_id"], recorder.calls[0][1][0]["job_id"])

    def test_merged_group_forms_in_the_new_order(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a1"}, session="one")
        b = self.queued({"v3/crates/b/src/lib.rs": "b1"}, session="two")
        c = self.queued({"v3/crates/c/src/lib.rs": "c1"}, session="three")
        self.move(c, "front", local=True, reason="ops")
        with merge_on(size=2):
            calls = self.start()
        group = calls[0][1][0]
        self.assertEqual([c["job_id"], a["job_id"]], group["merge_members"])
        self.assertEqual(("queued", "waiting"), (b["status"], b["phase"]))

    def test_live_broker_install_release_keeps_going_first(self):
        install = self.queued({"v3/README.md": "i"}, operation="host_service_deploy")
        b = self.queued({"v3/README.md": "b"})
        with patch.object(host.Broker, "_install_owner", lambda broker: (install["task_id"],)):
            self.move(b, "front", local=True, reason="ops")
            with self.broker.lock:
                first = set(self.broker._install_owner())
                self.assertLess(self.broker._start_order(install, first), self.broker._start_order(b, first))
            with self.assertRaisesRegex(ValueError, "live uncommitted broker install"):
                self.move(install, "back", local=True, reason="ops")
            with self.assertRaisesRegex(ValueError, "must be a queued job"):
                self.move(b, "after", install, local=True, reason="ops")

    # Who may move what

    def test_own_jobs_move_back_and_past_own_jobs_freely(self):
        a = self.queued({"v3/README.md": "a"})
        b = self.queued({"v3/README.md": "b"})
        other = self.queued({"v3/README.md": "o"}, session="other")
        c = self.queued({"v3/README.md": "c"})
        self.move(b, "before", a)                   # passes only its own session's job
        self.move(a, "back")                        # passes nobody
        self.assertEqual([b["job_id"], other["job_id"], c["job_id"], a["job_id"]], self.order())
        with self.assertRaisesRegex(PermissionError, "needs an administrator"):
            self.move(c, "front")                   # would pass the other session's job
        with self.assertRaisesRegex(PermissionError, "needs an administrator"):
            self.move(other, "back")                # another session's job
        self.assertEqual([], self.notes)

    def test_passing_other_sessions_needs_admin_and_agent_reason_and_notes_each_session(self):
        a = self.queued({"v3/README.md": "a"}, session="one")
        b = self.queued({"v3/README.md": "b"}, session="two")
        a2 = self.queued({"v3/README.md": "a2"}, session="one")
        c = self.queued({"v3/README.md": "c"}, session="two")
        with self.assertRaisesRegex(PermissionError, "needs a reason"):
            self.move(c, "front", session="three", admin=True)
        result = self.move(c, "front", session="three", admin=True, reason="hotfix for the login outage")
        self.assertEqual([a["job_id"], b["job_id"], a2["job_id"]], result["passed"])
        self.assertEqual(1, result["position"])
        targets = [note["to_task"] for note in self.notes]
        # One note for session one (two of its jobs passed), none for b (same session as c), one to c's owner.
        self.assertEqual([a["task_id"], c["task_id"]], targets)
        self.assertIn("hotfix for the login outage", self.notes[0]["text"])
        self.assertIn(a2["job_id"][:8], self.notes[0]["text"])
        self.assertIn("(in-app agent)", self.notes[0]["text"])
        self.assertEqual("hotfix for the login outage", c["queue_moves"][-1]["reason"])
        # A local operator needs no reason.
        self.move(b, "front", local=True, reason="ops")

    # Bump

    def admitted(self, *edits):
        jobs = [self.queued({path: body}, session="session-%d" % n) for n, (path, body) in enumerate(edits)]
        self.start()
        head = self.pool.calls[-1][1]
        head[0]["status"] = "running"        # as _run sets it
        return jobs, head

    def test_bump_returns_a_running_release_to_its_place_with_its_queued_record(self):
        (a, b), (job, blob) = self.admitted(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.assertIs(a, job)
        self.assertTrue((self.state / a["job_id"] / "queued.json").is_file())
        a["images"] = {"api": "sha256:" + "1" * 64}    # run state that must not survive the bump
        with self.assertRaisesRegex(ValueError, "with queue_move"):
            self.move(b, "front", local=True, bump=True, reason="ops")
        result = self.move(a, "after", b, local=True, bump=True, reason="ops")
        self.assertEqual("bump_requested", result["disposition"])
        self.assertTrue(self.broker.job_cancellations[a["job_id"]].is_set())
        self.broker._run(a, blob)
        self.assertEqual(("queued", "waiting"), (a["status"], a["phase"]))
        self.assertEqual({}, a["images"])
        self.assertNotIn("bump_request", a)
        self.assertNotIn("release_root", a)
        self.assertFalse((self.state / a["job_id"] / "candidate.tar").exists())
        self.assertEqual("bumped back to the queue", a["queue_moves"][-1]["outcome"])
        self.assertIn("bumped back to the queue", a["reason"])
        # The slot went to b, which now precedes a.
        self.assertIs(b, self.pool.calls[-1][1][0])
        self.assertLess(scheduler.queue_key(b, host.HOT_OPERATIONS), scheduler.queue_key(a, host.HOT_OPERATIONS))

    def test_bump_is_refused_after_deployment_effects_and_dropped_when_it_loses_the_race(self):
        (a, b), (job, blob) = self.admitted(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        a["effects_started"] = True
        with self.assertRaisesRegex(ValueError, "deployment has started"):
            self.move(a, "back", local=True, bump=True, reason="ops")
        a["effects_started"] = False
        self.move(a, "back", local=True, bump=True, reason="ops")
        with self.assertRaisesRegex(ValueError, "already bumped"):
            self.move(a, "back", local=True, bump=True, reason="ops")
        # The lease check refuses the bumped job only before effects.
        with self.assertRaises(PermissionError):
            self.broker._lease(a)
        a["effects_started"] = True
        self.broker._lease(a)
        a.update(status="completed")
        with self.broker.lock:
            self.broker._bump_dropped(a)
        self.assertNotIn("bump_request", a)
        self.assertEqual("not bumped: the build ended completed first", a["queue_moves"][-1]["outcome"])

    def test_bumping_another_sessions_build_needs_admin(self):
        (a, b), _ = self.admitted(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        with self.assertRaisesRegex(PermissionError, "needs an administrator"):
            self.move(a, "back", session="session-1", bump=True)
        self.move(a, "back", session="session-0", bump=True)     # its own session
        self.assertEqual([], self.notes)

    def formed(self, *edits):
        jobs = [self.queued({path: body}, session="session-%d" % n) for n, (path, body) in enumerate(edits)]
        with merge_on():
            self.start()
        group = self.broker.jobs[jobs[0]["merge"]["group"]]
        return jobs, group, (self.state / group["job_id"] / "candidate.tar").read_bytes()

    def test_bumped_member_leaves_the_merged_build_and_the_rest_rebuild(self):
        (a, c), group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.move(a, "back", session="session-0", bump=True)
        self.assertTrue(self.broker.job_cancellations[group["job_id"]].is_set())
        with merge_on():
            self.broker._run(group, blob)
        self.assertEqual("cancelled", group["status"])
        self.assertEqual(("queued", "rebuilding_after_merge"), (a["status"], a["phase"]))
        self.assertIsNone(a["merge"]["cohort"])         # it left the merged build
        self.assertEqual("bumped back to the queue", a["queue_moves"][-1]["outcome"])
        self.assertNotIn("bump_request", a)
        self.assertNotIn("queue_moves", c)
        # The slot went to c, which builds without a: a is never pulled ahead of its place into c's build.
        self.assertIs(c, self.pool.calls[-1][1][0])
        self.assertEqual(("queued", "rebuilding_after_merge"), (a["status"], a["phase"]))

    def test_whole_merged_build_bumps_as_one_and_keeps_its_cohort_and_order(self):
        (a, c), group, blob = self.formed(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        with self.assertRaisesRegex(PermissionError, "needs an administrator"):
            self.move(group, "front", session="session-0", bump=True)
        self.move(group, "front", local=True, bump=True, reason="ops")
        with merge_on():
            self.broker._run(group, blob)
        for member in (a, c):
            self.assertEqual("bumped back to the queue", member["queue_moves"][-1]["outcome"])
        self.assertEqual(group["job_id"] + ":bumped", a["merge"]["cohort"])
        self.assertEqual(a["merge"]["cohort"], c["merge"]["cohort"])
        self.assertLess(scheduler.queue_key(a, host.HOT_OPERATIONS), scheduler.queue_key(c, host.HOT_OPERATIONS))
        # With the slot free again they rebuild together, in their order.
        regroup = self.pool.calls[-1][1][0]
        self.assertEqual([a["job_id"], c["job_id"]], regroup["merge_members"])
        self.broker.active_jobs.clear()
        for member in (a, c):
            member.update(status="completed")
        (b, d), group, _ = self.formed(("v3/crates/b/src/lib.rs", "b1"), ("v3/crates/d/src/lib.rs", "d1"))
        group.update(effects_started=True)
        with self.assertRaisesRegex(ValueError, "deployment has started"):
            self.move(b, "back", session="session-0", bump=True)

    def test_restart_finishes_a_bump_the_broker_stopped_in_the_middle_of(self):
        (a, b), (job, blob) = self.admitted(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.move(a, "after", b, local=True, bump=True, reason="ops")
        # The run handler had put it back to queued, then the broker stopped before _bump_back.
        a.update(status="queued", images={"api": "sha256:" + "2" * 64})
        with self.broker.lock:
            for value in (a, b):
                self.broker._save(value)
        self.broker.shutdown()
        recorder = Recorder()
        with patch.object(host.concurrent.futures, "ThreadPoolExecutor", job_pool(recorder)):
            self.broker = host.Broker(self.state, self.runner)
        restored = self.broker.jobs[a["job_id"]]
        self.assertEqual(("queued", {}), (restored["status"], restored["images"]))
        self.assertNotIn("bump_request", restored)
        self.assertEqual(b["job_id"], recorder.calls[0][1][0]["job_id"])

    def test_build_work_route_and_buildctl_arguments(self):
        a = self.queued({"v3/README.md": "a"})
        b = self.queued({"v3/README.md": "b"})
        result = self.broker.handle({"id": "m", "name": "build_work", "workspace": host.LOCAL_WORKSPACE,
                                     "trusted": {"user_id": "t480", "session_id": host.LOCAL_WORKSPACE, "local_caller": True,
                                                 "lease_until": time.time() + 60, "access_fingerprint": "f" * 64},
                                     "arguments": {"action": "queue_move", "job_id": b["job_id"][:8], "place": "front",
                                                   "reason": "operator test"}})
        self.assertEqual(("moved", 1), (result["disposition"], result["position"]))
        self.assertEqual("local operator", b["queue_moves"][-1]["by"])
        self.assertFalse(b["queue_moves"][-1]["agent"])

    # Review fixes (planning session 12-20)

    def test_plain_move_keeps_merging_and_a_bumped_job_waits_until_it_starts_itself(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a1"}, session="one")
        b = self.queued({"v3/crates/b/src/lib.rs": "b1"}, session="two")
        c = self.queued({"v3/crates/c/src/lib.rs": "c1"}, session="three")
        self.move(c, "before", b, local=True, reason="ops")       # a plain move: still joins a's build
        b["bump_hold"] = True                                    # as left by a bump
        with merge_on():
            group = self.start()[0][1][0]
        self.assertEqual([a["job_id"], c["job_id"]], group["merge_members"])
        self.assertEqual(("queued", "waiting"), (b["status"], b["phase"]))
        # Once it starts as head (or alone) the hold is gone.
        self.broker.active_jobs.clear()
        for value in (a, c):
            value.update(status="completed")
        with merge_on():
            self.start()
        self.assertIs(b, self.pool.calls[-1][1][0])
        self.assertNotIn("bump_hold", b)

    def test_respacing_never_crosses_the_hot_tier(self):
        hot = self.queued({"v3/README.md": "h"}, operation="ui_deploy")
        a, b, c = (self.queued({"v3/README.md": name}) for name in "abc")
        a["queue_key"] = b["queue_key"] = 5.0
        self.move(c, "before", b, local=True, reason="ops")
        late = self.queued({"v3/README.md": "late"}, operation="ui_deploy", created_at=100)
        self.assertEqual([hot["job_id"], late["job_id"], a["job_id"], c["job_id"], b["job_id"]], self.order())
        keys, free = scheduler.queue_spread([1.0, 2.0, 2.0, 2.0, 9.0], 1, 2)
        self.assertEqual(1.0, keys[0])
        self.assertEqual(9.0, keys[-1])
        merged = sorted(keys[:2] + free + keys[2:])
        self.assertEqual(merged, keys[:2] + free + keys[2:])
        self.assertTrue(all(x < y for x, y in zip(merged, merged[1:])))

    def test_passed_count_limits_in_app_agents_only(self):
        a = self.queued({"v3/README.md": "a"}, session="one")
        b = self.queued({"v3/README.md": "b"}, session="two")
        for n in range(3):
            self.move(b, "front", session="three", admin=True, reason="urgent %d" % n)
            self.move(b, "back", local=True, reason="put back")
        self.assertEqual(3, a["passed_count"])
        self.assertTrue(any(a["job_id"][:8] in note["text"] and "passed 3 times" in note["text"] for note in self.notes))
        with self.assertRaisesRegex(PermissionError, "already passed 3 times"):
            self.move(b, "front", session="three", admin=True, reason="again")
        self.move(b, "front", local=True, reason="the operator may")
        self.assertEqual(4, a["passed_count"])

    def test_a_bump_whose_stop_surfaced_as_another_error_still_requeues(self):
        (a, b), (job, blob) = self.admitted(("v3/crates/a/src/lib.rs", "a1"), ("v3/crates/c/src/lib.rs", "c1"))
        self.move(a, "back", session="session-0", bump=True)
        with patch.object(host.Broker, "_batch_lease", side_effect=RuntimeError("container killed")):
            self.broker._run(a, blob)
        self.assertEqual(("queued", "waiting"), (a["status"], a["phase"]))
        self.assertEqual("bumped back to the queue", a["queue_moves"][-1]["outcome"])

    def test_a_stale_bump_request_is_dropped_at_admission_and_a_resumed_release_is_not_bumpable(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        a["queue_moves"] = [{"id": "x1", "outcome": "bump requested"}]
        a["bump_request"] = {"id": "x1", "place": "back"}
        self.start()
        self.assertIs(a, self.pool.calls[-1][1][0])
        self.assertNotIn("bump_request", a)
        self.assertEqual("not bumped: the job came back to the queue another way", a["queue_moves"][-1]["outcome"])
        (self.state / a["job_id"] / "queued.json").unlink()   # as after a resumed admission
        a["status"] = "running"
        with self.assertRaisesRegex(ValueError, "without a queued record"):
            self.move(a, "back", session="session-one", bump=True)

    def test_a_moved_job_does_not_start_while_an_uncertain_release_holds_the_queue(self):
        a = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        b = self.queued({"v3/crates/c/src/lib.rs": "c1"})
        self.move(b, "front", local=True, reason="ops")
        with patch.object(host.Broker, "_show_queue_hold", lambda broker: {"job_id": "held"}):
            self.assertEqual([], self.start())
        self.assertIs(b, self.start()[0][1][0])

    def test_unknown_or_bad_arguments(self):
        a = self.queued({"v3/README.md": "a"})
        for args, message in (({"place": "top"}, "place is"), ({"place": "before"}, "target_job_id"),
                              ({"place": "front", "bump": True}, "not bump"), ({"place": "front", "extra": 1}, "not extra"),
                              ({"place": "front", "action": "queue_jump"}, "action is")):
            with self.assertRaisesRegex(ValueError, message):
                self.broker.queue_move({"action": "queue_move", "job_id": a["job_id"], **args},
                                       {"user_id": "u", "session_id": a["workspace"], "local_caller": True,
                                        "lease_until": time.time() + 60, "access_fingerprint": "f" * 64},
                                       a["workspace"], agent=False)


if __name__ == "__main__":
    unittest.main()
