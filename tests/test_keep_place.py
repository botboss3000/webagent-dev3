"""A failed release keeps its queue place for its fix (README "A failed release keeps its place") and what a session may
set for its own build (README "Settings for one build"), through the real begin, finish, reopen and queue code."""
import threading
import time
import types
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_audit_timing as timing
import test_queue_merge as qm

host = timing.host
config = timing.config
buildctl = timing.buildctl
scheduler = timing.scheduler


class Base(unittest.TestCase):
    from test_merge_light_route import FinishEvidenceTests as _evidence
    tearDown = _evidence.tearDown
    call = _evidence.call
    begin = _evidence.begin
    action = _evidence.action
    write = _evidence.write
    finish = timing.BrokerTests.finish
    digest = timing.BrokerTests.digest

    def setUp(self):
        self._evidence.setUp(self)
        self.notes = []
        for name, value in (("_audit_config", lambda _: None), ("_post_note", lambda _, task, text: self.notes.append((task, text))),
                            ("_audit_draft_edited", lambda *_: None)):
            fake = patch.object(host.Broker, name, value)
            fake.start()
            self.addCleanup(fake.stop)
        self.broker.pool = qm.Recorder()

    def policy(self, name, **changes):
        fake = patch.dict(host.CONFIG["scheduler"], {name: {**config.scheduler_defaults()[name], **changes}})
        fake.start()
        self.addCleanup(fake.stop)

    def release(self, label, text=None):
        item = self.broker_item(label) or self.begin(label)
        self.write(item, "README.md", (text or label) + "\n")
        return item, self.finish(item)

    def broker_item(self, label):
        return next((item for item in self.broker.work.values() if item["task_id"] == label), None)

    def end_failed(self, job, ago=0, **extra):
        job.update(status="failed", phase="finished", started_at=time.time() - ago - 60, finished_at=time.time() - ago,
                   reason="error[E0308]: mismatched types", **extra)
        with self.broker.lock:
            self.broker._save(job)

    def again(self, item, text):
        self.action(item["task_id"], "reopen")
        self.write(item, "README.md", text + "\n")
        return self.finish(item)

    def order(self):
        with self.broker.lock:
            return [job["job_id"] for job in self.broker._queue_order()[0]]


class KeepPlaceTests(Base):
    def test_a_fixed_release_takes_its_old_place_and_passes_nobody_that_was_ahead(self):
        _, ahead = self.release("place-ahead")
        item, failed = self.release("place-failed")
        _, behind = self.release("place-behind")
        self.end_failed(failed)
        self.assertEqual([ahead["job_id"], behind["job_id"]], self.order())  # nobody waits for the place
        fixed = self.again(item, "fixed")
        self.assertEqual([ahead["job_id"], fixed["job_id"], behind["job_id"]], self.order())
        self.assertEqual({"from": failed["job_id"], "tries": 1}, fixed["kept_place"])
        # The gates are those of any release: no result of the failed one is carried over by this.
        self.assertFalse({"rust_tests", "audit_passed"} & {k for k in fixed if fixed[k] == "passed"})

    def test_the_place_is_lost_after_the_hold_the_tries_a_cancel_or_an_effect(self):
        self.policy("failed_release_hold", hold_minutes=10, tries=2)
        item, failed = self.release("place-lost")
        place = lambda: self.broker._kept_place("place-lost", "build_deploy")
        for change in ({"ago": 601}, {"kept_place": {"from": "x", "tries": 2}}, {"cancel_request": {"by": "user"}},
                       {"effects_started": True}, {"queued_since": time.time() - host.PLACE_LIMIT - 1}):
            kept = dict(failed)
            self.end_failed(failed, **change)
            self.assertEqual({}, place(), change)
            failed.clear(); failed.update(kept)
        for status in ("cancelled", "uncertain", "interrupted", "completed"):
            self.end_failed(failed); failed["status"] = status
            self.assertEqual({}, place(), status)
        self.end_failed(failed, kept_place={"from": "x", "tries": 1})
        self.assertEqual(2, place()["kept_place"]["tries"])
        self.policy("failed_release_hold", hold_minutes=0)
        self.assertEqual({}, place())

    def test_the_owner_is_told_reminded_and_told_of_the_loss_once_each_also_across_a_restart(self):
        self.policy("failed_release_hold", hold_minutes=10, reminder_minutes=5)
        item, failed = self.release("place-notes")
        self.end_failed(failed, failing_tests=["tests::adds"])
        self.broker._place_holds(); self.broker._place_holds()
        self.assertEqual(1, len(self.notes)); task, text = self.notes[0]
        self.assertEqual("place-notes", task)
        for part in ("mismatched types", "tests::adds", "keeps its queue place for 10 min", "reopen"):
            self.assertIn(part, text)
        self.end_failed(failed, ago=301)
        with self.broker.lock:
            self.broker._save_work()
        self.broker.shutdown()
        self.broker = host.Broker(self.broker.state, self.broker.runner)  # the record is on the job, not in memory
        failed = self.broker.jobs[failed["job_id"]]
        self.broker._place_holds(); self.broker._place_holds()
        self.assertEqual(2, len(self.notes)); self.assertIn("Reminder: release", self.notes[1][1])
        self.assertIn("5 min more", self.notes[1][1])
        self.end_failed(failed, ago=601)
        self.broker._place_holds(); self.broker._place_holds()
        self.assertEqual(3, len(self.notes)); self.assertIn("no longer kept: the hold time ended", self.notes[2][1])
        self.assertEqual({}, self.broker._kept_place("place-notes", "build_deploy"))

    def test_no_reminder_once_somebody_reopened_it_and_none_for_old_failures(self):
        item, failed = self.release("place-taken")
        self.end_failed(failed)
        self.broker._place_holds()
        self.action(item["task_id"], "reopen")
        self.end_failed(failed, ago=400)
        self.broker._place_holds()
        self.assertEqual(1, len(self.notes))
        _, old = self.release("place-old")
        self.end_failed(old, ago=self.broker.PLACE_NOTE_SECONDS + 1)
        self.broker._place_holds()
        self.assertEqual(1, len(self.notes))

    def test_an_audits_send_back_keeps_its_own_longer_hold_and_costs_no_try(self):
        item, sent = self.release("place-audit")
        self.end_failed(sent, ago=3600, ended_by_audit=True, kept_place={"from": "x", "tries": 9})
        self.assertEqual(9, self.broker._kept_place("place-audit", "build_deploy")["kept_place"]["tries"])


class OwnSettingsTests(Base):
    def set(self, task, reason="a slow suite", **chosen):
        return self.call("build_work", {"action": "build_settings", "task_id": task, "reason": reason, **chosen})

    def test_they_reach_the_queued_and_the_next_job_and_the_views(self):
        item, job = self.release("own-build")
        other = self.release("other-build")[1]
        self.assertTrue(scheduler.merge_eligible({**job, "check_evidence": {"status": "passed"}, "audit_id": None}))
        reply = self.set("own-build", more_minutes=20, build_alone=True, early_audit=True)
        self.assertEqual([job["job_id"]], reply["applied_to"])
        self.assertEqual(1200, host.more_seconds(job)); self.assertEqual("a slow suite", job["build_settings"]["reason"])
        self.assertFalse(scheduler.merge_eligible({**job, "check_evidence": {"status": "passed"}, "audit_id": None}))
        self.assertNotIn("build_settings", other)
        self.assertEqual("early", self.broker._audit_timing(job)); self.assertIn("a slow suite", job["audit_timing"]["why"])
        view = self.call("v3_build_progress", {"job_id": job["job_id"]})
        self.assertEqual(20, view["build_settings"]["more_minutes"])
        self.assertIn("more minutes 20, early audit, build alone (a slow suite)", buildctl.own_clause(view))
        self.end_failed(job)
        self.assertEqual(20, self.again(item, "fixed")["build_settings"]["more_minutes"])
        self.assertIsNone(self.set("own-build", more_minutes=0, build_alone=False, early_audit=False)["build_settings"])

    def test_only_with_a_reason_within_the_maximum_and_on_ones_own_build(self):
        _, job = self.release("own-build")
        before = dict(job)
        for wrong in ({"more_minutes": 31}, {"extra_tries": 3}, {"more_minutes": True}, {"build_alone": 1}, {"more_minutes": -1},
                      {}, {"skip_tests": True}, {"reason": " ", "build_alone": True}):
            with self.subTest(wrong), self.assertRaises(ValueError):
                self.set("own-build", **wrong)
        self.policy("build_settings_max", build_alone=False)
        with self.assertRaisesRegex(ValueError, "limited to false"):
            self.set("own-build", build_alone=True)
        with self.assertRaisesRegex(ValueError, "its own session's to change"):
            self.broker.build_settings({"task_id": "own-build", "reason": "not mine", "more_minutes": 5},
                                       {**self.trusted, "user_id": "someone-else"}, str(uuid.uuid4()))
        self.assertEqual(before, job)

    def test_a_maximum_lowered_later_holds_for_the_next_job(self):
        item, job = self.release("own-build")
        self.set("own-build", more_minutes=20)
        self.policy("build_settings_max", more_minutes=5)
        self.end_failed(job)
        self.assertEqual(5, self.again(item, "fixed")["build_settings"]["more_minutes"])

    def test_another_try_gives_a_used_up_place_back(self):
        self.policy("failed_release_hold", tries=1)
        item, job = self.release("own-build")
        self.end_failed(job, kept_place={"from": "x", "tries": 1})
        self.broker._place_holds()
        self.assertIn("not kept: its tries are used up", self.notes[-1][1])
        self.set("own-build", extra_tries=1)
        self.assertNotIn("ended", job["place_hold"])
        self.assertEqual(2, self.again(item, "fixed")["kept_place"]["tries"])

    def test_a_running_job_keeps_its_limits(self):
        _, job = self.release("own-build")
        job["status"] = "running"
        self.assertEqual([job["job_id"]], self.set("own-build", more_minutes=5)["unchanged_running"])
        self.assertEqual(0, host.more_seconds(job))

    def test_a_check_runs_with_the_added_time(self):
        item = self.begin("own-check")
        self.write(item, "README.md", "x\n")
        tree = Path(item["workspace_path"]).parent
        self.set("own-check", more_minutes=10)
        job = {"job_id": str(uuid.uuid4()), "task_id": "own-check", "operation": "check", "check_task": "check", "status": "queued",
               "lease_until": time.time() + 9000, "created_at": time.time(), "images": {}, "log": "", "check_timeout": 600}
        self.broker._apply_build_settings(item, job)
        self.broker.jobs[job["job_id"]] = job
        seen = []
        self.broker.runner.executor = types.SimpleNamespace(check=lambda job, blob, task, timeout, extract: seen.append(
            (timeout, round(job["lease_until"] - time.time(), -1))) or "ok")
        with patch.object(self.broker, "_lease"), patch.object(self.broker, "resources", types.SimpleNamespace(
                enabled=True, AdmissionTimeout=TimeoutError, reconcile_stopped=lambda _: None)), patch.object(self.broker, "_start_next"):
            self.broker._execute_check(job, item, tree, self.broker._tree_snapshot(tree), self.digest(item), "check", 600, threading.Event())
        self.assertEqual([(1200, 1320)], seen)

    def test_a_check_and_a_page_test_check_take_the_limits_set_for_the_task(self):
        seconds = host.Broker._check_seconds
        chosen = {"check_minutes": 40, "page_test_minutes": 50, "more_minutes": 5}
        self.assertEqual(45 * 60, seconds({"check_task": "clippy", "check_timeout": 1200, "default_limit": True, "build_settings": chosen}))
        self.assertEqual(65 * 60 // 5, seconds({"check_task": "clippy", "check_timeout": 480, "build_settings": chosen}))  # asked for 8 minutes
        self.assertEqual(55 * 60, seconds({"check_task": "ui_test", "check_timeout": 600, "build_settings": chosen}))
        self.assertEqual(30 * 60, seconds({"check_task": "ui_test", "check_timeout": 600}))

    def test_a_task_may_set_its_own_times_up_to_the_administrators_maximum(self):
        self.begin("own-times")
        said = self.set("own-times", page_test_file_seconds=500, more_time_times=2, step_minutes=90, audit_tries=6)
        self.assertEqual((500, 2, 90, 6), tuple(said["build_settings"][k] for k in (
            "page_test_file_seconds", "more_time_times", "step_minutes", "audit_tries")))
        for bad, why in (({"step_minutes": 500}, "limited to 120"), ({"audit_tries": 11}, "limited to 10"), ({"page_test_file_seconds": 5}, "at least 60")):
            with self.assertRaisesRegex(ValueError, why):
                self.set("own-times", **bad)
        job = {"build_settings": said["build_settings"]}
        self.assertEqual((500, 240, 50), (host.time_limit(job, "page_test_file_seconds"), host.time_limit({}, "page_test_file_seconds"),
                                          host.time_limit(job, "more_time_percent")))
        self.assertIn("stopped after 500 s:", host.ui_tracer(job))
        self.assertIn("}, 500000).unref()", host.ui_tracer(job))
        self.assertEqual(host.UI_TRACER, host.ui_tracer({}))


class PolicyTests(unittest.TestCase):
    def test_both_groups_are_live_and_bounded(self):
        uids = {}
        account = lambda name: types.SimpleNamespace(pw_name=name, pw_uid=uids.setdefault(name, 2300 + len(uids)), pw_gid=2300, pw_dir="/srv/x")
        def validated(name, **changes):
            value = config.defaults()
            value["scheduler"] = {**value["scheduler"], name: changes}
            with patch.object(config.pwd, "getpwnam", side_effect=account):
                return config.validate(value)["scheduler"][name]
        for name, good, bads in (("failed_release_hold", {"tries": 5}, ({"tries": 21}, {"hold_minutes": True}, {"reminder_minutes": -1}, {"other": 1})),
                                 ("lesson_hints", {"edit": 20}, ({"edit": 61}, {"failure": True}, {"reply_bytes": 100}, {"x": 1})),
                                 ("lesson_pruning", {"enabled": False}, ({"enabled": 1}, {"min_answers": 2}, {"not_needed_percent": 40}, {"x": 1})),
                                 ("build_settings_max", {"more_minutes": 60}, ({"more_minutes": 121}, {"build_alone": 1}, {"memory": 1})),
                                 ("time_limits", {"page_test_minutes": 45}, ({"page_test_minutes": 4}, {"more_time_times": 0}, {"step_minutes": 60.5}, {"x": 1}))):
            self.assertEqual("live", config.how_applied(name))
            self.assertEqual({**config.scheduler_defaults()[name], **good}, validated(name, **good))
            for bad in bads:
                with self.subTest(bad), self.assertRaisesRegex(ValueError, name):
                    validated(name, **bad)




class SessionDetailsTests(Base):
    LINK = "https://claude.ai/code/session_7"

    def tell(self, task, **given):
        return self.call("build_work", {"action": "session_details", "task_id": task, **given})

    def operator(self, label, summary="a fix [origin=claude-code; session=Mine; session_id=u-1]"):
        item, job = self.release(label)
        item.update(summary=summary, provenance={"origin": "operator", "session_id": None, "session_name": None})
        return item, job

    def test_missing_details_are_asked_for_and_refuse_nothing(self):
        item, job = self.operator("told-build")
        asked = host.session_notice(item)["session_missing"]
        self.assertEqual(["computer", "link"], asked["missing"])
        self.assertIn("session-details told-build --computer COMPUTER --link LINK", asked["note"])
        reply = self.tell("told-build", computer="T480", link=self.LINK, name="Mine, renamed")
        self.assertNotIn("session_missing", reply)
        self.assertEqual({"computer": "T480", "harness": "claude-code", "name": "Mine, renamed", "id": "u-1", "link": self.LINK},
                         reply["session_details"])
        self.assertEqual(["Mine, renamed"] * 2, [host.task_session(item), self.broker.scheduler.session(item["key"])])
        rows = self.broker._describe_task_rows({"tasks": [{"label": "told-build"}]})["tasks"]  # an open task without a job
        self.assertEqual(self.LINK, rows[0]["session_details"]["link"])
        row = self.broker._session_row(job)
        self.assertEqual(("told-build", self.LINK), (row["task_id"], row["session_details"]["link"]))
        self.assertEqual("", self.tell("told-build", link="none")["session_details"]["link"])
        self.assertEqual({}, host.session_notice(item))  # it has none, and said so

    def test_the_summary_still_serves_and_a_chat_of_the_app_is_never_asked(self):
        item, _ = self.operator("old-build", "a fix [origin=claude-code; session=Mine; session_id=session_7]")
        self.assertEqual(self.LINK, host.session_details(item)["link"])
        item["provenance"] = {"origin": "webagent", "session_id": "s", "session_name": "Chat"}
        self.assertEqual(({}, {}), (host.session_details(item), host.session_notice(item)))

    def test_only_the_operator_and_only_plain_values(self):
        self.operator("told-build")
        for wrong in ({}, {"link": "http://claude.ai/x"}, {"link": "https://a@evil.test/x"}, {"name": "two\nlines"}, {"name": "x" * 81},
                      {"computer": " "}, {"id": 5}, {"owner": "me"}):
            with self.subTest(wrong), self.assertRaises(ValueError):
                self.tell("told-build", **wrong)
        with self.assertRaisesRegex(ValueError, "not registered"):
            self.tell("another-build", name="x")
        with self.assertRaisesRegex(ValueError, "fills in the session"):
            self.broker.session_details({"task_id": "told-build", "name": "x"}, {**self.trusted, "local_caller": False}, str(uuid.uuid4()))


if __name__ == "__main__":
    unittest.main()