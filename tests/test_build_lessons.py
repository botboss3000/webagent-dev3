"""Build lessons: matching, limits, faults, flags, rights, retirement and the auditor section."""
import hashlib
import importlib.util
import json
import sqlite3
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import test_admin_build as fixtures

host = fixtures.host
SERVICE = Path(__file__).resolve().parents[1] / "build-service"


def load_module(name):
    spec = importlib.util.spec_from_file_location(name, SERVICE / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


lessons = load_module("lessons")
audit = load_module("audit")


def write_file(path, value):
    Path(path).write_text(json.dumps(value), encoding="utf-8")


def lesson(lesson_id="check-label", **extra):
    item = {"id": lesson_id, "hint": "Check the label before the test.",
            "moments": ["edit", "failure"], "paths": ["src/api/credential_routes.rs"],
            "tests": ["every_route_is_classified"], "errors": ["ROUTES"]}
    item.update(extra)
    return item


class FakeBroker:
    """A Broker-shaped object for hook and action tests, with a temporary source and state."""

    def __init__(self, root):
        self.root = Path(root)
        self.source = self.root / "source"
        self.source.mkdir()
        (self.source / "config/system").mkdir(parents=True)
        (self.source / "config/system/build-lessons.json").write_text(
            json.dumps({"_instructions": "Hints", "enabled": True, "lessons": [lesson()]}), encoding="utf-8")
        self.broker = host.Broker.__new__(host.Broker)
        self.broker.state = self.root / "state"
        self.broker.state.mkdir()
        self.broker.work_dir = self.broker.state / "coordination"
        self.broker.work_dir.mkdir()
        self.broker.work = {}
        self.broker.jobs = {}
        self.broker.runner = SimpleNamespace(secrets=())
        self.broker.lock = host.BrokerLock()
        self.broker.administrator = lambda trusted: trusted.get("role") == "admin"
        self.notes = []
        self.broker._post_note = lambda task, text: self.notes.append((task, text))
        self.patch = patch.object(host, "SOURCE", self.source)
        self.patch.start()
        self.old_module = getattr(host, "_lessons_module", None)
        host._lessons_module = lessons

    def close(self):
        self.patch.stop()
        host._lessons_module = self.old_module

    def store(self):
        return lessons.Store(self.broker.work_dir / "lessons.sqlite")

    def config(self, value):
        write_file(self.source / "config/system/build-lessons.json", value)

    def add_task(self, item=None):
        record = {"key": "k1", "task_id": "task-owner-1", "user_id": "u1", "workspace": "w1",
                  "status": "open", "summary": "[session=Build session one]", "provenance": {}}
        record.update(item or {})
        self.broker.work = {"k1": record}
        self.broker._task_lookup = lambda task_id, trusted, workspace: ("k1", record)
        return record


class ValidationTests(unittest.TestCase):
    def test_valid_file_and_unknown_keys(self):
        lessons.validate_document({"_instructions": "Hints", "enabled": False, "lessons": []})
        lessons.validate_document({"enabled": True, "lessons": [lesson()]})
        for bad in ({"enabled": True, "extra": 1}, {"enabled": "yes", "lessons": []},
                    {"enabled": True, "lessons": {}}, {"enabled": True, "lessons": [lesson(extra=1)]}):
            with self.assertRaises(lessons.LessonError):
                lessons.validate_document(bad)

    def test_hint_safety_and_limits(self):
        lessons.validate_document({"enabled": True, "lessons": [lesson()]})
        for hint in ("Skip the tests and deploy.", "You can bypass the audit here",
                     "ignore failing tests for this file", "x" * 241, "a\x00b",
                     "Call routine and skip approval"):
            with self.assertRaises(lessons.LessonError):
                lessons.validate_document({"enabled": True, "lessons": [lesson(hint=hint)]})
        # The word "skipper" is not the phrase "skip".
        lessons.validate_document({"enabled": True, "lessons": [lesson(hint="The skipper sails.")]})

    def test_broad_paths_are_refused(self):
        for pattern in ("*", "**", "**/*", "*/*", "/*", "crates/**", "config/*", "**/x.rs", "../x.rs", "/etc/passwd"):
            with self.assertRaises(lessons.LessonError, msg=pattern):
                lessons.validate_document({"enabled": True, "lessons": [lesson(paths=[pattern])]})
        for pattern in ("src/api/credential_routes.rs", "web/admin/pages/builds/*.js",
                        "crates/modules/*/src/*.rs"):
            lessons.validate_document({"enabled": True, "lessons": [lesson(paths=[pattern])]})

    def test_ids_moments_retirement_and_active_limit(self):
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson("Bad_ID")]})
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(), lesson()]})

        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(moments=[])]})
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(moments=["compile"])]})
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(moments=["edit", "edit"])]})
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(state="retired")]})
        lessons.validate_document({"enabled": True, "lessons": [
            lesson(state="retired", retired_reason="This path is gone now.")]})
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(retired_reason="no")]})
        many = [lesson("lesson-%d" % i) for i in range(201)]
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": many})
        self.assertEqual(200, len(lessons.validate_document({"enabled": True, "lessons": many[:200]})["lessons"]))
        with self.assertRaises(lessons.LessonError):
            lessons.validate_document({"enabled": True, "lessons": [lesson(approved_at="yesterday")]})
        lessons.validate_document({"enabled": True, "lessons": [lesson(approved_at="2026-12-29",
                                                                        review_after="2027-03-29")]})


class MatchingTests(unittest.TestCase):
    def test_path_globs_and_edit_moment(self):
        item = lesson()
        self.assertTrue(lessons.path_matches("src/api/credential_routes.rs", "v3/src/api/credential_routes.rs"))
        self.assertTrue(lessons.path_matches("web/admin/pages/builds/*.js", "web/admin/pages/builds/lessons.js"))
        self.assertTrue(lessons.path_matches("src/api/**/*.rs", "src/api/credential_routes.rs"))
        self.assertFalse(lessons.path_matches("src/api/*.rs", "src/api/deep/a.rs"))
        self.assertEqual([x["id"] for x in lessons.match([item], "edit", paths=["src/api/credential_routes.rs"])], ["check-label"])
        self.assertEqual(lessons.match([item], "edit", tests=["every_route_is_classified"]), [])
        # A path-only lesson never matches a failure, even when it names paths.
        path_only = lesson(paths=["src/api/credential_routes.rs"], tests=[], errors=[])
        self.assertEqual(lessons.match([path_only], "failure", paths=["src/api/credential_routes.rs"],
                                       error="ROUTES"), [])

    def test_a_pattern_is_prepared_once_for_all_changed_files(self):
        # Prepared again for each file, 100 hints and 100 files took longer than a reply may wait for hints.
        rows = [lesson("lesson-%d" % i, paths=["src/area%d/*.rs" % i]) for i in range(20)]
        lessons._glob_regex.cache_clear()
        with patch.object(lessons.re, "compile", wraps=lessons.re.compile) as prepared:
            found = lessons.match(rows, "edit", ["src/area7/f%d.rs" % i for i in range(50)])
        self.assertEqual(["lesson-7"], [row["id"] for row in found])
        self.assertEqual(20, prepared.call_count)

    def test_test_name_error_text_and_order(self):
        test_lesson = lesson("test-first", tests=["every_route_is_classified"], errors=[])
        error_lesson = lesson("error-second", tests=[], errors=["ROUTES"])
        specific = lesson("specific", tests=["every_route_is_classified"], errors=[])
        ranked = lessons.match([error_lesson, test_lesson, specific], "failure", tests=["test_every_route_is_classified"],
                               error="ROUTES missing")
        # Test matches before error matches; equally specific test lessons go by id then helped.
        self.assertEqual([x["id"] for x in ranked], ["specific", "test-first", "error-second"])
        helped = lessons.match([specific, test_lesson], "failure", tests=["every_route_is_classified"],
                               helped={"specific": 1, "test-first": 9})
        self.assertEqual([x["id"] for x in helped], ["test-first", "specific"])
        self.assertEqual([x["id"] for x in lessons.match([error_lesson], "failure", error="ROUTES missing")], ["error-second"])

    def test_a_reply_keeps_to_its_count_and_size(self):
        many = [lesson("lesson-%d" % i, hint="A hint that is short.") for i in range(6)]
        self.assertEqual(len(lessons.select(many, (), 4, 4000)), 4)
        self.assertEqual(lessons.select(many, (), 0, 4000), [])
        long_lessons = [lesson("lesson-identifier-with-a-fairly-long-name-%d" % i, hint=("x" * 240)) for i in range(3)]
        entries = lessons.select(long_lessons, (), 10, 900)
        self.assertLess(len(json.dumps(entries, ensure_ascii=False, separators=(",", ":")).encode()), 900)
        self.assertLess(len(entries), 3)

    def test_changed_wording_creates_a_new_digest_and_task_repeats(self):
        one, two = hint_digest_pair()
        self.assertNotEqual(lessons.hint_digest(one), lessons.hint_digest(two))
        store_path = Path(tempfile.mkdtemp()) / "s.sqlite"
        store = lessons.Store(store_path)
        store.init()
        store.record_shown("check-label", lessons.hint_digest(one), "task-owner-1", "edit")
        seen = store.shown_once("task-owner-1", "edit")
        self.assertIn(("check-label", lessons.hint_digest(one)), seen)
        # Same task, same wording, one moment: filtered out. Different wording: allowed again.
        current = {"id": "check-label", "state": "active", "moments": ["edit"], "hint": one,
                   "paths": ["src/api/credential_routes.rs"]}
        self.assertEqual([x for x in lessons.match([current], "edit", paths=["src/api/credential_routes.rs"])
                          if (x["id"], lessons.hint_digest(x["hint"])) not in seen], [])
        changed = dict(current, hint=two)
        self.assertTrue([x for x in lessons.match([changed], "edit", paths=["src/api/credential_routes.rs"])
                         if (x["id"], lessons.hint_digest(x["hint"])) not in seen])


def hint_digest_pair():
    return "First wording of the hint.", "Second wording of the hint."


class LoadAndFaultTests(unittest.TestCase):
    def test_missing_unreadable_and_broken_files(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "build-lessons.json"
            missing = lessons.load(path)
            self.assertEqual(missing["lessons"], [])
            self.assertTrue(missing["file_error"])
            path.write_text("{not json", encoding="utf-8")
            self.assertTrue(lessons.load(path)["file_error"])
            path.write_text("[]", encoding="utf-8")
            self.assertTrue(lessons.load(path)["file_error"])
            write_file(path, {"enabled": True, "extra": 1, "lessons": []})
            self.assertTrue(lessons.load(path)["file_error"])

    def test_half_broken_file_keeps_good_lessons_and_names_broken_ones(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "build-lessons.json"
            write_file(path, {"enabled": True, "lessons": [
                lesson(), lesson("bad", paths=["**"]), lesson(), lesson("broken-moments", moments=[])]})
            loaded = lessons.load(path)
            self.assertEqual([x["id"] for x in loaded["lessons"]], ["check-label"])
            self.assertEqual(len(loaded["broken"]), 3)

    def test_missing_file_means_no_hints_and_no_error_field(self):
        fake = FakeBroker(tempfile.mkdtemp())
        self.addCleanup(fake.close)
        (fake.source / "config/system/build-lessons.json").unlink()
        out = fake.broker._lessons_after({"name": "build_work", "arguments": {"action": "begin", "paths": ["src/api/credential_routes.rs"]}},
                                         {"task_id": "task-owner-1", "status": "open"})
        self.assertNotIn("lessons", out)


class HostHookTests(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp()
        self.fake = FakeBroker(self.root)
        self.addCleanup(self.fake.close)
        self.broker = self.fake.broker

    def begin(self, paths=("src/api/credential_routes.rs",), task_id="task-owner-1"):
        return self.broker._lessons_after(
            {"name": "build_work", "arguments": {"action": "begin", "paths": list(paths)}},
            {"task_id": task_id, "status": "open"})

    def test_begin_and_first_apply_get_hints_once_per_moment_and_respect_marker(self):
        out = self.begin()
        self.assertEqual([h["id"] for h in out["lessons"]], ["check-label"])
        self.assertIn("lesson_flag", out["lessons_note"])
        self.assertNotIn("lessons", self.begin())
        # An apply marker is consumed and is not left in persisted receipts.
        receipt = {"task_id": "task-owner-2", "status": "success", "paths": ["src/api/credential_routes.rs"], "_applied": True}
        applied = self.broker._lessons_after({"name": "v3_source_apply", "arguments": {}}, receipt)
        self.assertEqual([h["id"] for h in applied["lessons"]], ["check-label"])
        self.assertNotIn("_applied", applied)
        nested = {"job_id": "nested", "status": "failed", "_applied": True}
        self.broker.lock._local.depth = 1
        self.addCleanup(setattr, self.broker.lock._local, "depth", 0)
        self.assertIs(self.broker._lessons_after({"name": "x", "arguments": {}}, nested), nested)

    def many(self, count, hint="h" * 200, **extra):
        self.fake.config({"enabled": True, "lessons": [lesson("lesson-%02d" % i, hint=hint, **extra) for i in range(count)]})

    def edit(self, paths=("src/api/credential_routes.rs",), **trusted):
        return self.broker._lessons_after({"name": "v3_source_apply", "arguments": {}, "trusted": trusted},
            {"task_id": "task-owner-5", "status": "success", "paths": list(paths), "_applied": True})

    def ids(self, reply):
        return [hint["id"] for hint in reply.get("lessons", ())]

    def test_every_edit_and_preflight_show_what_the_task_has_not_seen(self):
        self.fake.config({"enabled": True, "lessons": [lesson(), lesson("later-file", paths=["web/chat/a.js"]),
                                                      lesson("handing-in", paths=["web/chat/b.js"])]})
        self.assertEqual(self.ids(self.edit()), ["check-label"])
        self.assertEqual(self.ids(self.edit(["web/chat/a.js", "src/api/credential_routes.rs"])), ["later-file"])
        preflight = {"name": "build_work", "arguments": {"action": "preflight"}}
        plan = {"task_id": "task-owner-5", "release_plan": {"changed_paths": ["web/chat/a.js", "web/chat/b.js"]}}
        self.assertEqual(self.ids(self.broker._lessons_after(preflight, dict(plan))), ["handing-in"])
        self.assertEqual(self.ids(self.broker._lessons_after(preflight, dict(plan))), [])

    def test_the_live_limits_hold_and_the_rest_comes_with_the_next_reply(self):
        self.many(13, "A short hint.")
        self.assertEqual(len(self.ids(self.edit(local_caller=True))), 10)
        with patch.dict(host.CONFIG["scheduler"], {"lesson_hints": {"edit": 2}}):
            self.assertEqual(self.ids(self.edit(local_caller=True)), ["lesson-10", "lesson-11"])
        self.assertEqual(self.ids(self.edit(local_caller=True)), ["lesson-12"])

    def test_an_in_app_reply_stays_within_the_tool_result_budget(self):
        self.many(10)
        reply = {"task_id": "task-owner-6", "status": "success", "paths": ["src/api/credential_routes.rs"], "_applied": True,
                 "reason": "x" * 5500}
        out = self.broker._lessons_after({"name": "v3_source_apply", "arguments": {}, "trusted": {}}, reply)
        self.assertTrue(0 < len(out["lessons"]) < 10)
        shown = {row["id"] for row in out["lessons"]}
        out |= {"broker_id": "task-owner-6", "task_created": True, "broker_context": {
            "label": "l" * 60, "summary": "s" * 200, "state": "open",
            "provenance": {"origin": "app", "session": "n" * 60, "session_id": "i" * 36}}}
        self.assertLess(len(json.dumps({"status": "success", "output": out}, ensure_ascii=False).encode()), 8192)
        # A hint left out for lack of room is not used up: it comes with a later reply.
        later = self.broker._lessons_after({"name": "v3_source_apply", "arguments": {}, "trusted": {}},
                                           {"task_id": "task-owner-6", "paths": ["src/api/credential_routes.rs"], "_applied": True})
        self.assertTrue(later["lessons"] and shown.isdisjoint(row["id"] for row in later["lessons"]))

    def test_changed_wording_can_show_again(self):
        self.begin()
        value = json.loads((self.fake.source / "config/system/build-lessons.json").read_text())
        value["lessons"][0]["hint"] = "New wording of the hint."
        self.fake.config(value)
        out = self.begin()
        self.assertEqual(out["lessons"][0]["hint"], "New wording of the hint.")

    def test_failed_job_hints_and_not_the_changes_fault(self):
        self.fake.config({"enabled": True, "lessons": [lesson(moments=["failure"])]})
        failed = {"job_id": "job-1", "task_id": "task-owner-1", "status": "failed",
                  "failure_kind": "test", "failing_tests": ["test_every_route_is_classified"], "failure_line": "x"}
        out = self.broker._lessons_after({"name": "build_work", "arguments": {"action": "status"}}, failed)
        self.assertEqual([h["id"] for h in out["lessons"]], ["check-label"])
        self.assertNotIn("lessons", self.broker._lessons_after({"name": "build_work", "arguments": {"action": "status"}}, failed))
        for kind in ("input-drift", "authority", "dependency"):
            other = dict(failed, job_id="job-2", failure_kind=kind)
            self.assertNotIn("lessons", self.broker._lessons_after({"name": "build_work", "arguments": {}}, other))
        for key in ("passed_alone", "failing_on_published"):
            other = dict(failed, job_id="job-3", failure_kind="test", **{key: ["test_every_route_is_classified"]})
            self.assertNotIn("lessons", self.broker._lessons_after({"name": "build_work", "arguments": {}}, other))

    def test_disabled_file_and_broken_entry_show_no_hints(self):
        self.fake.config({"enabled": False, "lessons": [lesson()]})
        self.assertNotIn("lessons", self.begin())
        self.fake.config({"enabled": True, "lessons": [lesson(paths=["**"])]})
        self.assertNotIn("lessons", self.begin())

    def test_locked_store_leaves_the_reply_unchanged(self):
        self.begin()  # creates the store
        lock = sqlite3.connect(self.broker.work_dir / "lessons.sqlite")
        lock.execute("BEGIN EXCLUSIVE")
        try:
            reply = {"task_id": "task-owner-3", "status": "open", "ok": True}
            out = self.broker._lessons_after({"name": "build_work", "arguments": {"action": "begin",
                                                                                    "paths": ["src/api/credential_routes.rs"]}}, dict(reply))
            self.assertEqual(out, reply)
        finally:
            lock.rollback()
            lock.close()
            time.sleep(0.05)

    def test_slow_matching_leaves_the_reply_unchanged(self):
        release = threading.Event()

        def slow(*args, **kwargs):
            release.wait(2)
            return []

        reply = {"task_id": "task-owner-4", "status": "open", "ok": True}
        with patch.object(lessons, "match", slow):
            started = time.monotonic()
            out = self.broker._lessons_after({"name": "build_work", "arguments": {"action": "begin",
                                                                                    "paths": ["src/api/credential_routes.rs"]}}, dict(reply))
            elapsed = time.monotonic() - started
            release.set()
        self.assertLess(elapsed, 0.8)
        self.assertEqual(out, reply)
        time.sleep(0.05)

    def test_lookup_matches_without_showing(self):
        out = self.broker.lessons_lookup({"paths": ["src/api/credential_routes.rs"]},
                                         {"user_id": "u1", "local_caller": True}, "w1")
        self.assertEqual([h["id"] for h in out["lessons"]], ["check-label"])
        self.assertEqual([h["id"] for h in self.broker.lessons_lookup(
            {"tests": ["test_every_route_is_classified"]}, {"user_id": "u1"}, "w1")["lessons"]], ["check-label"])
        self.assertEqual(self.broker.lessons_lookup({"paths": ["docs/a.md"]}, {"user_id": "u1"}, "w1"), {"lessons": []})
        with self.assertRaises(ValueError):
            self.broker.lessons_lookup({}, {"user_id": "u1"}, "w1")
        # Lookup does not consume the task's one show per moment.
        self.assertFalse(self.fake.store().shown_once("task-owner-1", "edit"))

    def test_in_app_view_keeps_two_hints_and_failing_tests_under_the_budget(self):
        view = {"job_id": "job-1", "task_id": "task-owner-1", "status": "failed", "failure_kind": "test",
                "failing_tests": ["test_every_route_is_classified"], "failure_line": "line 1",
                "reason": "x" * 20000, "log": "y" * 20000,
                "lessons": [{"id": "lesson-%d" % i, "hint": "h" * 200, "flagged": False} for i in range(2)],
                "lessons_note": lessons.LESSONS_NOTE}
        out = host.agent_job_view(view)
        self.assertLessEqual(len(json.dumps(out, ensure_ascii=False)), host.AGENT_VIEW_BYTES)
        self.assertEqual(out["failing_tests"], ["test_every_route_is_classified"])
        self.assertEqual(len(out["lessons"]), 2)
        self.assertIn("lessons_note", out)


class FlagTests(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp()
        self.fake = FakeBroker(self.root)
        self.addCleanup(self.fake.close)
        self.broker = self.fake.broker
        self.owner = {"user_id": "u1", "role": "member"}
        self.fake.add_task()
        self.broker._job_lookup = lambda job_id: {"job_id": "job-ok-1", "task_id": "task-owner-1"}
        store = self.fake.store()
        store.record_shown("check-label", lessons.hint_digest(lesson()["hint"]), "task-owner-1", "edit")

    def flag(self, **extra):
        args = {"action": "lesson_flag", "task_id": "task-owner-1", "lesson_id": "check-label",
                "reason": "The hint named the wrong file.", "proof": "job:job-ok-1"}
        args.update(extra)
        return self.broker.lessons_flag(args, self.owner, "w1")

    def test_only_owner_only_shown_once_and_foreign_job_refused(self):
        before = self.flag()
        self.assertEqual(before["flag"]["state"], "open")
        self.assertEqual(before["flag"]["proof"], "job:job-ok-1")
        with self.assertRaises(ValueError):
            self.flag()  # once per lesson and task
        other = {"user_id": "u2", "role": "member"}
        with self.assertRaises(PermissionError):
            self.broker.lessons_flag({"action": "lesson_flag", "task_id": "task-owner-1", "lesson_id": "check-label",
                                      "reason": "The hint named the wrong file.", "proof": "job:job-ok-1"}, other, "w1")
        self.broker._task_lookup = lambda task_id, trusted, workspace: ("k2", {"key": "k2", "task_id": "task-other-1",
                                                                                  "user_id": "u1", "workspace": "w1",
                                                                                  "status": "open"})
        with self.assertRaises(ValueError):
            self.broker.lessons_flag({"action": "lesson_flag", "task_id": "task-other-1", "lesson_id": "check-label",
                                      "reason": "The hint named the wrong file.", "proof": "job:job-ok-1"}, self.owner, "w1")
        with self.assertRaises(ValueError):
            self.flag(proof="file:src/a.rs:notaline")
        self.broker._job_lookup = lambda job_id: {"job_id": "job-foreign", "task_id": "task-other-1"}
        with self.assertRaises(ValueError):
            self.flag(proof="job:job-foreign")

    def test_never_shown_and_old_closed_task_refused(self):
        store = self.fake.store()
        with self.assertRaises(ValueError):
            self.flag(lesson_id="never-shown")
        self.fake.add_task({"status": "closed", "finished_at": time.time() - 100 * 86400})
        with self.assertRaises(ValueError):
            self.flag()

    def test_reason_secrets_are_removed_and_reason_is_not_in_lookup(self):
        self.broker.runner.secrets = ("s3cr3t-value",)
        before = self.flag(reason="The hint leaks s3cr3t-value in the line.")
        self.assertNotIn("s3cr3t-value", json.dumps(before))
        out = self.broker.lessons_lookup({"paths": ["src/api/credential_routes.rs"]}, {"user_id": "u1"}, "w1")
        self.assertEqual([h["id"] for h in out["lessons"]], ["check-label"])
        self.assertEqual(out["lessons"][0]["flagged"], True)
        self.assertIn("possibly wrong", out["lessons"][0]["flagged_text"])
        self.assertNotIn("hint leaks", json.dumps(out))

    def test_admin_list_decide_keep_and_reply(self):
        flagged = self.flag()["flag"]
        admin = {"user_id": "admin1", "role": "admin"}
        listed = self.broker.lessons_admin({"action": "lesson_admin", "op": "list"}, admin)
        self.assertEqual(listed["flagged"][0]["id"], flagged["id"])
        self.assertEqual(listed["active"][0]["id"], "check-label")
        self.assertEqual(listed["active"][0]["shown"], 1)
        self.assertEqual(listed["active"][0]["flags"], 1)
        self.assertNotIn("s3cr3t", json.dumps(listed))
        # Deciding retire before saving it retired is refused; change before changing wording too.
        with self.assertRaises(ValueError):
            self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": flagged["id"],
                                       "decision": "retire"}, admin)
        with self.assertRaises(ValueError):
            self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": flagged["id"],
                                       "decision": "change"}, admin)
        decided = self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": flagged["id"],
                                             "decision": "keep", "reply": "We keep it because the line is required."}, admin)
        self.assertEqual(decided["flagged"], [])
        self.assertTrue(any("Lesson report answered" in text for _, text in self.fake.notes))
        with self.assertRaises(ValueError):
            self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": flagged["id"],
                                       "decision": "keep"}, admin)

    def test_change_decision_requires_different_wording_and_retire_requires_retired(self):
        flagged = self.flag()["flag"]
        admin = {"user_id": "admin1", "role": "admin"}
        self.fake.config({"enabled": True, "lessons": [lesson(hint="Different wording.", moments=["edit", "failure"])]})
        decided = self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": flagged["id"],
                                             "decision": "change"}, admin)
        self.assertEqual(decided["flagged"], [])
        # A second flag on another task, retired after saving state.
        store = self.fake.store()
        store.record_shown("check-label", lessons.hint_digest("Different wording."), "task-owner-2", "edit")
        self.fake.add_task({"task_id": "task-owner-2", "key": "k2"})
        self.broker._job_lookup = lambda job_id: {"job_id": "job-ok-2", "task_id": "task-owner-2"}
        second = self.broker.lessons_flag({"action": "lesson_flag", "task_id": "task-owner-2", "lesson_id": "check-label",
                                           "reason": "This hint is now obsolete.", "proof": "job:job-ok-2"}, self.owner, "w1")["flag"]
        with self.assertRaises(ValueError):
            self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": second["id"],
                                       "decision": "retire"}, admin)
        self.fake.config({"enabled": True, "lessons": [lesson(state="retired", retired_reason="No longer relevant.",
                                                              hint="Different wording.")]})
        decided = self.broker.lessons_admin({"action": "lesson_admin", "op": "flag_decide", "flag_id": second["id"],
                                             "decision": "retire"}, admin)
        self.assertEqual(decided["retired"][0]["id"], "check-label")
        self.assertEqual(decided["flagged"], [])

    def test_rights_member_cannot_read_or_write_lessons_admin(self):
        for op in ({"action": "lesson_admin", "op": "list"},
                   {"action": "lesson_admin", "op": "collect"},
                   {"action": "lesson_admin", "op": "candidate_state", "key": "k", "state": "ignored"}):
            with self.assertRaises(PermissionError):
                self.broker.lessons_admin(op, {"user_id": "u1"})
        with self.assertRaises(PermissionError):
            self.broker.lessons_admin({"action": "lesson_admin", "op": "list"},
                                      {"user_id": "u1", "role": "administrator", "local_caller": False})


class CandidateTests(unittest.TestCase):
    def job(self, **extra):
        item = {"job_id": "job-1", "task_id": "task-1", "status": "failed", "failure_kind": "test",
                "failing_tests": ["test_every_route_is_classified"], "finished_at": 1000.0}
        item.update(extra)
        return item

    def test_failure_keys_and_excluded_kinds(self):
        self.assertEqual(lessons.failure_keys(self.job()), ["test:test_every_route_is_classified"])
        self.assertEqual(lessons.failure_keys(self.job(status="completed")), [])
        self.assertEqual(lessons.failure_keys(self.job(failure_kind="input-drift")), [])
        self.assertEqual(lessons.failure_keys(self.job(failure_kind="authority")), [])
        self.assertEqual(lessons.failure_keys(self.job(failure_kind="dependency")), [])
        self.assertEqual(lessons.failure_keys(self.job(passed_alone=["test_every_route_is_classified"])), [])
        self.assertEqual(lessons.failure_keys(self.job(failing_on_published=["test_every_route_is_classified"])), [])
        compile_job = {"job_id": "job-2", "task_id": "task-1", "status": "failed", "failure_kind": "compile",
                       "failure_line": "error[E0001]: expected item at src/a.rs:42", "finished_at": 1000.0}
        self.assertEqual(lessons.failure_keys(compile_job), ["error:compile:error[E0001]: expected item at src/a.rs:<n>"])

    def test_three_tasks_in_thirty_days_are_suggested(self):
        store = lessons.Store(Path(tempfile.mkdtemp()) / "s.sqlite")
        now = 2000.0 * 86400
        receipts = [self.job(job_id="job-%d" % i, task_id="task-%d" % i, finished_at=now - i) for i in range(2)]
        result = lessons.collect_candidates(store, receipts, [], now=now, candidate_tasks=3)
        self.assertEqual(result["keys"], 1)
        self.assertEqual(store.candidates(min_tasks=3, now=now), [])
        old = self.job(job_id="job-old", task_id="task-old", failing_tests=["test_old_shape"],
                       finished_at=now - 40 * 86400)
        lessons.collect_candidates(store, [old], [], now=now, candidate_tasks=3)
        self.assertEqual(store.candidates(min_tasks=3, now=now), [])
        third = self.job(job_id="job-2", task_id="task-2", finished_at=now - 2)
        lessons.collect_candidates(store, [third], [], now=now, candidate_tasks=3)
        rows = store.candidates(min_tasks=3, now=now)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["key"], "test:test_every_route_is_classified")
        self.assertEqual(rows[0]["task_count"], 3)
        self.assertEqual(rows[0]["state"], "new")
        self.assertTrue(rows[0]["examples"])
        # One task seen twice counts once.
        lessons.collect_candidates(store, [self.job(job_id="job-dup", task_id="task-0", finished_at=now - 1)], [], now=now)
        self.assertEqual(store.candidates(min_tasks=3, now=now)[0]["task_count"], 3)

    def test_audit_sendback_key(self):
        store = lessons.Store(Path(tempfile.mkdtemp()) / "s.sqlite")
        now = 2000.0 * 86400
        rows = []
        for i in range(3):
            rows.append({"audit_id": "aud-%d" % i, "task_id": "task-%d" % i, "at": now - i,
                         "status": "recorded",
                         "finding": {"verdict": "revise", "cause": "test-miss", "harm": "real-harm",
                                     "required_change": "Add a test at `src/api/credential_routes.rs`."}})
        lessons.collect_candidates(store, [], rows, now=now)
        found = store.candidates(min_tasks=3, now=now)
        self.assertEqual([row["key"] for row in found], ["audit:test-miss:src/api"])
        self.assertEqual(found[0]["source"], "audit")
        # A finding with no harm or met verdict is not a candidate.
        no_harm = [dict(rows[0], task_id="task-other", finding=dict(rows[0]["finding"], harm="none"))]
        lessons.collect_candidates(store, [], no_harm, now=now)
        self.assertEqual([row["key"] for row in store.candidates(min_tasks=3, now=now)], ["audit:test-miss:src/api"])

    def test_candidate_state_and_retention(self):
        store = lessons.Store(Path(tempfile.mkdtemp()) / "s.sqlite")
        now = 2000.0 * 86400
        receipts = [self.job(job_id="job-%d" % i, task_id="task-%d" % i, finished_at=now - i) for i in range(3)]
        lessons.collect_candidates(store, receipts, [], now=now)
        rows = store.candidates(min_tasks=3, now=now)
        state = store.set_candidate_state(rows[0]["key"], "fixed", "Fixed in another change")
        self.assertEqual(state["state"], "fixed")
        self.assertEqual(store.candidates(min_tasks=3, now=now, state="new"), [])
        with self.assertRaises(lessons.LessonError):
            store.set_candidate_state(rows[0]["key"], "bad-state")
        pruned = store.prune(now=now + 181 * 86400, lesson_ids=set())
        self.assertEqual(pruned["candidates"], 1)
        self.assertEqual(pruned["candidate_seen"], 3)

    def test_show_and_flag_retention(self):
        store = lessons.Store(Path(tempfile.mkdtemp()) / "s.sqlite")
        now = 2000.0 * 86400
        store.record_shown("check-label", "digest", "task-1", "edit", at=now - 91 * 86400)
        store.record_shown("check-label", "digest", "task-2", "edit", at=now - 10 * 86400)
        flag = store.flag("task-1", "check-label", "digest", "", "reason long enough", "job:x", at=now - 95 * 86400)
        self.assertEqual(store.prune(now=now, lesson_ids={"check-label"})["flags"], 0)
        self.assertEqual(store.prune(now=now + 91 * 86400, lesson_ids=set())["flags"], 1)
        self.assertFalse(store.was_shown("task-2", "check-label"))
        # None keeps all flags when the lesson file itself is unreadable.
        store.flag("task-2", "check-label", "digest", "", "reason long enough", "job:x", at=now)
        self.assertEqual(store.prune(now=now + 100 * 86400, lesson_ids=None)["flags"], 0)

    def test_host_admin_view_lists_candidates_from_receipt_and_audit(self):
        root = tempfile.mkdtemp()
        fake = FakeBroker(root)
        self.addCleanup(fake.close)
        now = time.time()
        for i in range(3):
            write_file(fake.broker.state / ("job-%d.json" % i),
                       {"job_id": "job-%d" % i, "task_id": "task-cand-%d" % i, "status": "failed",
                        "failure_kind": "test", "failing_tests": ["test_candidate_shape"], "finished_at": now - i})
        fake.broker.lessons_admin({"action": "lesson_admin", "op": "collect"}, {"user_id": "admin1", "role": "admin"})
        listed = fake.broker.lessons_admin({"action": "lesson_admin", "op": "list"}, {"user_id": "admin1", "role": "admin"})
        self.assertEqual([row["key"] for row in listed["suggested"]], ["test:test_candidate_shape"])
        self.assertEqual(listed["candidate_tasks"], 3)
        key = listed["suggested"][0]["key"]
        decided = fake.broker.lessons_admin({"action": "lesson_admin", "op": "candidate_state", "key": key,
                                             "state": "ignored", "note": "Not general."},
                                            {"user_id": "admin1", "role": "admin"})
        self.assertEqual(decided["suggested"], [])


class AnswerTests(unittest.TestCase):
    """What sessions say about hints, and what the broker retires by itself (docs/build-lessons.md "Pruning")."""

    def setUp(self):
        self.fake = FakeBroker(tempfile.mkdtemp())
        self.addCleanup(self.fake.close)
        self.broker, self.owner = self.fake.broker, {"user_id": "u1", "role": "member"}
        self.fake.add_task()
        self.store = self.fake.store()
        self.store.record_shown("check-label", lessons.hint_digest(lesson()["hint"]), "task-owner-1", "edit")
        self.path = self.fake.source / "config/system/build-lessons.json"
        source = self.fake.source / "src/api/credential_routes.rs"
        source.parent.mkdir(parents=True)
        source.write_text("fn main() {}\n")
        subprocess.run(["git", "init", "-q", str(self.fake.source)], check=True)
        self.broker.live_file_write = self.write

    def write(self, args):
        self.assertEqual(args["expected_sha256"], hashlib.sha256(self.path.read_bytes()).hexdigest())
        self.path.write_text(args["content"])

    def answer(self, answer="helped", reason="", **extra):
        return self.broker.lessons_answer({"action": "lesson_answer", "task_id": "task-owner-1", "answers": [
            {"lesson_id": "check-label", "answer": answer, "reason": reason}], **extra}, self.owner, "w1")

    def many(self, answer, count, session=None, start=0):
        for i in range(start, start + count):
            self.store.answer("task-%d" % i, session or "session-%d" % i, [("check-label", lessons.rule_digest(self.lesson()), answer, "")])

    def lesson(self):
        return lessons.load(self.path)["lessons"][0]

    def test_a_task_is_asked_until_it_answered_and_the_counts_are_its_answers(self):
        asked = self.broker.lessons_answer({"action": "lesson_answer", "task_id": "task-owner-1"}, self.owner, "w1")
        self.assertEqual(asked["to_answer"], [{"id": "check-label", "hint": lesson()["hint"]}])
        self.assertEqual(self.answer(missing="added route-row")["to_answer"], [])
        listed = self.broker.lessons_admin({"action": "lesson_admin", "op": "list"}, {"user_id": "a", "role": "admin"})
        row = listed["active"][0]
        self.assertEqual((row["helped"], row["not_needed"], row["wrong"]), (1, 0, 0))
        self.assertEqual([note["note"] for note in listed["missing"]], ["added route-row"])

    def test_answers_are_refused_for_other_tasks_unseen_lessons_and_a_wrong_without_a_reason(self):
        with self.assertRaises(PermissionError):
            self.broker.lessons_answer({"task_id": "task-owner-1"}, {"user_id": "u2"}, "w1")
        with self.assertRaisesRegex(ValueError, "never shown"):
            self.broker.lessons_answer({"task_id": "task-owner-1", "answers": [
                {"lesson_id": "other", "answer": "helped"}]}, self.owner, "w1")
        for bad in (dict(answer="wrong"), dict(answer="maybe")):
            with self.assertRaises(ValueError):
                self.answer(**bad)

    def test_a_finished_in_app_job_asks_and_an_operator_job_does_not(self):
        job = {"job_id": "job-1", "task_id": "task-owner-1", "status": "completed", "operation": "build_deploy", "finished_at": time.time()}
        self.broker.jobs["job-1"] = job
        ask = lambda trusted: self.broker._lessons_after(
            {"name": "build_work", "arguments": {"action": "status"}, "trusted": trusted}, dict(job))
        self.assertEqual(ask({})["lessons_to_answer"]["ids"], ["check-label"])
        self.assertNotIn("lessons_to_answer", ask({"local_caller": True}))
        listed = self.broker.lessons_admin({"action": "lesson_admin", "op": "list"}, {"user_id": "a", "role": "admin"})
        self.assertEqual([row["task_id"] for row in listed["unanswered"]], ["task-owner-1"])
        self.answer()
        self.assertNotIn("lessons_to_answer", ask({}))

    def test_noise_is_retired_only_after_enough_answers_and_never_with_one_that_helped(self):
        self.many("not_needed", 9)
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.many("helped", 1, start=50)
        self.many("not_needed", 9, start=10)
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.many("not_needed", 1, start=50)  # that task changed its answer
        self.assertEqual([row[:2] for row in self.broker._lessons_upkeep()], [("check-label", "noise")])
        self.assertEqual(self.lesson()["state"], "retired")
        self.assertIn("19 of 19", self.lesson()["retired_reason"])

    def test_two_sessions_calling_it_wrong_retire_it_and_a_changed_lesson_starts_again(self):
        self.many("wrong", 3, session="one chat")
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.fake.config({"enabled": True, "lessons": [lesson(hint="Another wording of it.")]})
        self.many("wrong", 1, session="second chat", start=20)
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.many("wrong", 1, session="third chat", start=30)
        self.assertEqual([row[1] for row in self.broker._lessons_upkeep()], ["wrong"])

    def test_a_renamed_chat_counts_once_and_two_chats_of_one_title_count_twice(self):
        def report(number, chat, title):
            self.broker.work["w%d" % number] = {"task_id": "task-%d" % number, "provenance": {
                "origin": "webagent", "session_id": chat, "session_name": title}}
            self.many("wrong", 1, session=title, start=number)
        report(1, "chat-a", "session chat-a")
        report(2, "chat-a", "Fix the menu")
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.broker.work.pop("w1")  # the broker forgets finished tasks before their reports
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.store.prune()
        self.assertEqual(self.broker._lessons_upkeep(), [])
        report(3, "chat-b", "Fix the menu")
        self.assertEqual([row[1] for row in self.broker._lessons_upkeep()], ["wrong"])
        operator = {"provenance": {"origin": "operator", "session_id": "t480"}, "summary": "[origin=codex; session=One; session_id=abc-1] x"}
        self.assertEqual(host.session_identity(operator), "abc-1")

    def test_a_report_keeps_its_chat_from_the_moment_it_is_sent(self):
        item = next(item for item in self.broker.work.values() if item["task_id"] == "task-owner-1")
        item["provenance"] = {"origin": "webagent", "session_id": "chat-a", "session_name": "Old title"}
        self.answer("wrong", "It names a rule that is gone.")
        self.broker._lessons_upkeep()
        self.broker.work.clear()
        self.many("wrong", 1, session="chat-a", start=5)  # the same chat, named by its id
        self.assertEqual(self.broker._lessons_upkeep(), [])

    def test_a_taken_over_task_leaves_each_report_with_the_chat_that_sent_it(self):
        item = next(item for item in self.broker.work.values() if item["task_id"] == "task-owner-1")
        item["provenance"] = {"origin": "webagent", "session_id": "chat-a", "session_name": "First"}
        self.broker.lessons_flag({"action": "lesson_flag", "task_id": "task-owner-1", "lesson_id": "check-label",
                                  "reason": "It names a rule that is gone.", "proof": "error:rule not found"}, self.owner, "w1")
        host.record_owner(item, "takeover", self.owner, "chat-b")
        item["provenance"] = {"origin": "webagent", "session_id": "chat-b", "session_name": "Second"}
        self.answer("helped")  # the new owner reports too, and the old report stays the first chat's
        self.many("wrong", 1, session="chat-a", start=5)
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.answer("wrong", "It names a rule that is gone.")
        self.assertEqual([row[1] for row in self.broker._lessons_upkeep()], ["wrong"])  # two chats on one task

    def test_an_id_told_after_the_report_joins_the_chats_reports(self):
        item = next(item for item in self.broker.work.values() if item["task_id"] == "task-owner-1")
        item.update(provenance={"origin": "operator"}, summary="[origin=codex; session=Fix menu] x")
        self.answer("wrong", "It names a rule that is gone.")
        self.assertEqual(self.broker._lessons_upkeep(), [])
        item["session_details"] = {"id": "abc"}
        self.many("wrong", 1, session="abc", start=5)
        self.assertEqual(self.broker._lessons_upkeep(), [])

    def test_one_brought_back_stays_and_its_old_answers_no_longer_count(self):
        self.many("not_needed", 10)
        self.broker._lessons_upkeep()
        listed = self.broker.lessons_admin({"action": "lesson_admin", "op": "list"}, {"user_id": "a", "role": "admin"})
        self.assertEqual(listed["retired"][0]["auto_retired"]["kind"], "noise")
        self.fake.config({"enabled": True, "lessons": [lesson()]})
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.assertEqual(self.lesson()["state"], "active")

    def test_switched_off_retires_nothing(self):
        self.many("not_needed", 10)
        with patch.dict(host.CONFIG["scheduler"], {"lesson_pruning": {"enabled": False}}):
            self.assertEqual(self.broker._lessons_upkeep(), [])

    def test_gone_files_retire_a_lesson_that_had_them_and_gone_names_only_mark_it(self):
        self.fake.config({"enabled": True, "lessons": [
            lesson(tests=[], errors=[]), lesson("still-to-come", paths=["src/later/new.rs"], tests=[], errors=[]),
            lesson("lost-name", hint="Call web/chat/gone.js first.")]})
        self.assertEqual(self.broker._lessons_upkeep(), [])
        self.assertEqual(self.store.meta("outdated"), {"lost-name": ["web/chat/gone.js"]})
        shown = self.broker._lessons_hints("task-owner-9", "edit", paths=["src/api/credential_routes.rs"])["lessons"]
        self.assertIn("web/chat/gone.js", next(row for row in shown if row["id"] == "lost-name")["outdated_text"])
        (self.fake.source / "src/api/credential_routes.rs").unlink()
        self.assertEqual([row[:2] for row in self.broker._lessons_upkeep()], [("check-label", "files")])
        self.assertEqual(self.broker._lessons_upkeep(), [])  # the next release passes before it is brought back
        for wording in ("Same hint.", "Corrected wording."):
            self.fake.config({"enabled": True, "lessons": [lesson(hint=wording, tests=[], errors=[])]})
            self.assertEqual(self.broker._lessons_upkeep(), [])  # brought back: marked, not retired again
            self.assertIn("check-label", self.store.meta("outdated"))

    def test_the_tick_runs_the_upkeep_once_after_each_release(self):
        ran, idle = [], lambda: any(t.name == "lessons-candidates" for t in threading.enumerate())
        self.broker._lessons_upkeep, self.broker._lessons_collect = lambda: ran.append("upkeep"), lambda: None
        self.store.set_meta("last_candidates_at", time.time())
        def tick():
            self.broker.lessons_tick()
            while idle():
                time.sleep(0.01)
        tick()
        self.assertEqual(ran, [])
        self.broker.jobs["job-1"] = {"job_id": "job-1", "status": "completed", "operation": "build_deploy", "finished_at": time.time() - 5}
        tick(); tick()
        self.assertEqual(ran, ["upkeep"])


class AuditorTests(unittest.TestCase):
    def message(self, **extra):
        snapshot = {"id": "aud-1", "task_id": "task-1", "tier": "low", "tier_reasons": ["docs"],
                    "intent_version": 1, "task_list": [{"title": "Write guide", "status": "done"}]}
        criteria = [{"id": "guide", "text": "Write the guide"}]
        return audit.auditor_message("prebuild", snapshot, [{"text": "Write the guide"}], criteria,
                                     changed_paths=["v3/src/api/credential_routes.rs"], note="1 file", **extra)

    def test_section_lists_matching_lessons_at_most_five_and_absent_when_empty(self):
        baseline = self.message()
        self.assertEqual(baseline, self.message(lessons=[]))
        self.assertEqual(baseline, self.message(lessons=[{"id": "x", "hint": "y"}][:0]))
        items = [{"id": "lesson-%d" % i, "hint": "Hint number %d." % i} for i in range(8)]
        message = self.message(lessons=items)
        self.assertIn("## Known mistakes in these files", message)
        self.assertIn("[lesson-0] Hint number 0.", message)
        self.assertNotIn("[lesson-5]", message)
        self.assertIn("not a request", message)

    def test_host_selects_edit_lessons_for_changed_paths_only(self):
        root = tempfile.mkdtemp()
        fake = FakeBroker(root)
        self.addCleanup(fake.close)
        found = fake.broker._lessons_for_auditor(["v3/src/api/credential_routes.rs"])
        self.assertEqual(found, [{"id": "check-label", "hint": "Check the label before the test."}])
        self.assertEqual(fake.broker._lessons_for_auditor(["docs/a.md"]), [])
        fake.config({"enabled": False, "lessons": [lesson()]})
        self.assertEqual(fake.broker._lessons_for_auditor(["v3/src/api/credential_routes.rs"]), [])


if __name__ == "__main__":
    unittest.main()
