"""A waiting check runs on the newest draft, and a check the broker stopped comes back before those ordered after it
(build-service/README.md "A waiting check uses the newest draft", "Release priority"): real tasks, drafts, records and queue passes;
only the compiler is a stand-in."""
import unittest
from pathlib import Path
from unittest.mock import patch

import test_check_groups as groups

host = groups.host
LIB = "v3/crates/%s/src/lib.rs"
TASKS = {"a": "task-aaaa", "b": "task-bbbb", "c": "task-cccc", "d": "task-dddd"}


class CheckOrderTests(unittest.TestCase):
    _base = groups.CheckGroupTests
    _shared = _base._base
    tearDown, call, begin = _base.tearDown, _base.call, _base.begin
    compiler, draft, check, drain = _base.compiler, _base.draft, _base.check, _base.drain
    wait_behind, three, group = _base.wait_behind, _base.three, _base.group

    def setUp(self):
        real, self._base = self._base, self._shared
        real.setUp(self)
        self._base = real

    def end(self, job):
        """Only this running check ends, whatever was started before it."""
        call = next(c for c in self.pool.calls if c[1][0] is job)
        self.pool.calls.remove(call); getattr(self.broker, call[0])(*call[1])

    def places(self, rust, slots=8):
        target = patch.dict(host.CONFIG["scheduler"], {"max_rust_checks": rust, "max_phases": slots, "check_merge_max_members": 1})
        target.start(); self.addCleanup(target.stop)

    def one(self, crate, **extra):
        name = TASKS[crate]
        if name not in self.items:
            self.draft(name, {LIB % crate: "pub fn %s() { 1; }\n" % crate})
        return self.check(name, test_filter=crate + "_works", **extra)

    def edit(self, crate, text="pub fn later() {}\n", path=None):
        """An edit as the broker takes it: applied to the draft under its lock, then the running checks are looked at."""
        item = self.items[TASKS[crate]]; tree = Path(item["workspace_path"]).parent
        with self.broker.lock:
            (tree / (path or LIB % crate)).write_text(text)
            return self.broker._stop_stale_checks(item, tree, "edit-request", [path or LIB % crate])

    def digest(self, crate):
        tree = Path(self.items[TASKS[crate]]["workspace_path"]).parent
        return self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))

    def pass_queue(self):
        with self.broker.lock: self.broker._start_next()

    def release(self, **extra):
        job = self.broker.jobs["r" * 36] = {"job_id": "r" * 36, "task_id": "rel", "operation": "build_deploy", "status": "running",
                                            "created_at": 1., **extra}
        return job

    def stop(self, job, release):
        """The broker stops this running check for a release, as it does for memory; its thread then ends."""
        self.broker._preempt_checks([job["job_id"]], release)
        self.end(job)

    # --- 1. the newest draft
    def test_an_edited_draft_is_what_a_waiting_check_runs_on_at_its_old_place(self):
        self.places(1); blocker = self.wait_behind(); a = self.one("a"); ordered, place = a["inputs_sha256"], a["created_at"]
        later = self.one("b")
        self.assertEqual([], self.edit("a")); self.edit("a", "pub fn x() {}\n", "v3/crates/a/src/x.rs")
        self.end(blocker)
        self.assertEqual((place, "running", "queued"), (a["created_at"], a["status"], later["status"]))
        self.drain()
        files = next(files for job, _, files in self.runs if job is a)
        self.assertEqual("pub fn later() {}\n", files[LIB % "a"])
        self.assertEqual(("completed", self.digest("a")), (a["status"], a["inputs_sha256"]))
        self.assertEqual(a["inputs_sha256"], a["check_result"]["inputs_sha256"])
        self.assertEqual((ordered, ["v3/crates/a/src/lib.rs", "v3/crates/a/src/x.rs"]), (a["newer_draft"]["ordered"], a["changed_paths"]))
        self.assertIn("newer than the one it was ordered with", a["reason"])
        self.assertNotIn("newer_draft", later)

    def test_the_result_answers_only_for_the_bytes_it_ran_on(self):
        self.places(1); blocker = self.wait_behind(); a = self.one("a"); old = (Path(self.items["task-aaaa"]["workspace_path"]).parent / (LIB % "a")).read_text()
        self.edit("a"); self.end(blocker); self.drain()
        self.assertTrue(self.call("build_work", {"action": "check", "task_id": "task-aaaa", "check": "test", "test_filter": "a_works",
                        "expected_inputs_sha256": self.digest("a"), "timeout_seconds": 600, "request_id": "same-bytes-1"}).get("reused"))
        self.edit("a", old)                                                     # back to what it was ordered with, never run
        again = self.one("a"); self.assertNotEqual(a["job_id"], again["job_id"]); self.assertEqual("running", again["status"])

    def test_an_edit_between_the_start_and_the_reading_of_the_draft_still_counts(self):
        self.places(1); a = self.one("a"); self.assertEqual("running", a["status"])
        self.assertEqual([], self.edit("a")); self.drain()
        self.assertEqual(("completed", self.digest("a")), (a["status"], a["inputs_sha256"])); self.assertNotIn("takes_draft", a)

    def test_an_edit_after_the_start_makes_it_stale_as_before(self):
        self.places(1); a = self.one("a"); ran = a["inputs_sha256"]
        self.verdict = lambda job, files: self.assertEqual([a["job_id"]], self.edit("a"))
        self.drain()
        self.assertEqual(("stale", ran), (a["status"], a["inputs_sha256"])); self.assertIn("Stopped early by edit", a["reason"])

    def test_a_check_that_carries_a_release_keeps_the_bytes_it_was_ordered_with(self):
        self.places(1); blocker = self.wait_behind(); a = self.one("a"); ordered = a["inputs_sha256"]
        a["then_release"] = {"local": True}; self.items["task-aaaa"]["then_release"] = {"check": a["job_id"]}
        with self.assertRaisesRegex(ValueError, "release"): self.broker._then_release_frozen(self.items["task-aaaa"], "This edit")
        self.edit("a")                                                          # past the refusal: it must not be released
        with patch.object(self.broker, "_then_release_pass"): self.end(blocker); self.drain()
        self.assertEqual((ordered, "stale"), (a["inputs_sha256"], a["status"])); self.assertNotIn("newer_draft", a)

    def test_once_the_release_is_called_off_the_waiting_check_follows_its_draft(self):
        self.places(1); blocker = self.wait_behind(); a = self.one("a"); item = self.items["task-aaaa"]
        a["then_release"] = {"local": True}; item["then_release"] = {"check": a["job_id"]}
        self.broker._then_release_end(item, "not released: called off"); self.edit("a")
        with patch.object(self.broker, "_then_release_pass"): self.end(blocker); self.drain()
        self.assertEqual(("completed", self.digest("a")), (a["status"], a["inputs_sha256"]))

    def test_a_shared_run_takes_each_newest_draft_and_a_later_edit_makes_that_one_stale(self):
        blocker, a, c = self.three(); self.edit("a"); self.end(blocker)
        self.edit("c", "pub fn c2() {}\n")                                      # the run is claimed, its drafts not read yet
        self.verdict = lambda job, files: self.edit("c", "pub fn c3() {}\n")
        self.drain()
        _, _, files = self.runs[-1]
        self.assertEqual(("pub fn later() {}\n", "pub fn c2() {}\n"), (files[LIB % "a"], files[LIB % "c"]))
        self.assertEqual(("completed", "stale"), (a["status"], c["status"])); self.assertEqual(self.digest("a"), a["inputs_sha256"])

    def test_a_closed_task_keeps_what_was_ordered(self):
        self.places(1); blocker = self.wait_behind(); a = self.one("a"); ordered = a["inputs_sha256"]
        call = self.broker.check_runs[a["job_id"]]; self.edit("a"); self.items["task-aaaa"]["status"] = "closed"
        self.assertIs(call, self.broker._check_take_draft(call, shared=True)); self.assertEqual(ordered, a["inputs_sha256"])
        self.items["task-aaaa"]["status"] = "open"; self.end(blocker)

    # --- 2. a stopped check
    def stopped(self, rust=2, slots=8):
        """12-31, 5ed80a1b: a runs, a release stops it, newer checks arrive while that release runs."""
        self.places(rust, slots); a = self.one("a"); release = self.release(); self.stop(a, release)
        self.assertEqual("queued", a["status"]); self.assertIn("stopped for release", a["waiting_reason"])
        return a, release

    def test_later_checks_leave_a_stopped_check_its_place(self):
        a, release = self.stopped(); b, c = self.one("b"), self.one("c")
        self.assertEqual(("queued", "running", "queued"), (a["status"], b["status"], c["status"]))
        self.assertIn("waits behind check %s (task task-aaaa)" % a["job_id"][:8], c["waiting_reason"])
        self.assertRegex(c["waiting_reason"], host.scheduler_module.ownership.SLOT_WAITS)  # no blocker for the Steward
        release["effects_started"] = True; self.pass_queue()
        self.assertEqual(("running", "running", "queued"), (a["status"], b["status"], c["status"]))  # back first, c after it
        self.drain(); self.assertEqual({"completed"}, {j["status"] for j in (a, b, c)})

    def test_stopped_checks_come_back_in_their_own_order_before_a_later_one(self):
        self.places(2); older, a = self.one("d"), self.one("a"); release = self.release()
        self.stop(older, release)                                               # the older one stopped, a (later) runs on
        newer = self.one("c"); self.assertEqual("queued", newer["status"])
        self.stop(a, release); self.assertEqual(["queued"] * 3, [j["status"] for j in (older, a, newer)])
        release["status"] = "completed"; self.pass_queue()
        self.assertEqual(["running", "running", "queued"], [j["status"] for j in (older, a, newer)])

    def test_it_waits_while_the_release_needs_the_memory_and_page_checks_go_on(self):
        a, release = self.stopped(rust=1); b = self.one("b"); self.assertEqual("queued", b["status"])
        for _ in range(3): self.pass_queue()
        self.assertEqual(("queued", "queued"), (a["status"], b["status"]))
        self.assertIsNone(self.broker._behind_stopped({"operation": "check", "check_task": "ui_test"}, {a["job_id"]: a}, 8))
        self.assertIsNotNone(self.broker._behind_stopped({"operation": "check", "check_task": "ui_test"}, {a["job_id"]: a}, 1))

    def test_checks_stopped_together_keep_one_place(self):
        blocker, a, c = self.three(); self.end(blocker); group = self.group(); release = self.release()
        self.assertEqual(min(a["created_at"], c["created_at"]), group["line_place"])
        with patch.object(self.broker.resources, "stopped_need", lambda job_id: {"phase": "compile_test", "estimate": 9, "component": "x"}):
            self.broker._preempt_checks([group["job_id"]], release)
        name, args = self.pool.calls.pop(0); getattr(self.broker, name)(*args)
        self.assertEqual({group["job_id"]}, {j["preemptions"][-1]["group"] for j in (a, c)})
        self.assertEqual([True, False], ["stopped_need" in j for j in (a, c)])  # one compile for both
        self.places(2); b, d = self.one("b"), self.one("d")
        self.assertEqual(("running", "queued"), (b["status"], d["status"]))

    def test_its_memory_is_kept_only_while_nothing_else_holds_it(self):
        a, release = self.stopped(); line = self.broker._stopped_checks_line
        self.assertEqual([], line())                                            # it had not begun to compile
        a["stopped_need"] = {"phase": "compile_test", "estimate": 9, "component": "x"}
        self.assertEqual([(a["job_id"], a["created_at"], 9)], [(w["job_id"], w["place"], w["estimate"]) for w in line()])
        for change, count in (({"waiting_reason": "broker install pending (task t): new checks wait"}, 0), ({"waiting_reason": None}, 1),
                              ({"check_group": {"job_id": "g"}}, 0), ({"status": "cancelled"}, 0), ({"status": "running"}, 1),
                              ({"status": "running", "sidekick": {"decision": "started"}}, 0)):
            with self.subTest(**change), patch.dict(a, change): self.assertEqual(count, len(line()))

    def test_an_edit_while_it_waits_to_come_back_is_taken_too(self):
        a, release = self.stopped(); a.update(check_audit_id="old", audit_timing={"when": "early"}, phase_timings=[{"phase": "compile_test"}])
        self.edit("a"); release["status"] = "completed"; self.pass_queue(); self.drain()
        self.assertEqual(("completed", self.digest("a")), (a["status"], a["inputs_sha256"]))
        self.assertEqual(set(), {"check_audit_id", "audit_send_back"} & set(a))      # the old draft's audit judges this one no more

    def test_ordering_a_stopped_check_again_keeps_it_waiting_for_that_release(self):
        a, release = self.stopped(); again = self.one("a")
        self.assertEqual(("cancelled", "queued", a["created_at"]), (a["status"], again["status"], again["created_at"]))
        self.assertIn("stopped for release", again["waiting_reason"])
        release["status"] = "completed"; self.pass_queue(); self.assertEqual("running", again["status"])

    def test_later_checks_still_share_a_build_beside_a_kept_place(self):
        a, release = self.stopped(); b = self.one("b"); c, d = self.one("c"), self.one("d")
        with patch.dict(host.CONFIG["scheduler"], {"check_merge_max_members": 3}): self.end(b)
        self.assertEqual({c["job_id"], d["job_id"]}, set(self.group()["check_group_members"]))

    def test_a_check_that_is_just_being_stopped_leaves_the_others_their_memory(self):
        a, release = self.stopped(); need = {"phase": "compile_test", "estimate": 9, "component": "x"}; a["stopped_need"] = need
        b = self.one("b")
        with patch.object(self.broker.resources, "stopped_need", lambda job_id: need): self.broker._preempt_checks([b["job_id"]], release)
        self.assertEqual({a["job_id"], b["job_id"]}, {w["job_id"] for w in self.broker._stopped_checks_line()})


if __name__ == "__main__":
    unittest.main()
