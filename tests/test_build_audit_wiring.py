"""Phase 8.2 wiring: auditor launch queue, intent criteria, assignment setting and broker audit actions."""
import importlib.util
import json
import re
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import threading
import types
import unittest
from unittest import mock
import unittest.mock

ROOT = Path(__file__).resolve().parents[1]


def module(name, relative):
    spec = importlib.util.spec_from_file_location(name, ROOT / relative)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


audit = module("build_audit_wiring", "build-service/audit.py")
host = module("build_host_wiring", "build-service/host.py")
buildctl = module("buildctl_wiring", "build-service/buildctl.py")

ADMIN = {"user_id": "admin", "session_id": "ws", "administrator": True}
USER = {"user_id": "builder", "session_id": "ws"}


def finding(criterion, verdict="met", change=""):
    return {"criterion": criterion, "verdict": verdict, "evidence": "checked",
            "required_change": change, "user_input_needed": False}


class AssignmentTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.path = Path(self.temp.name) / "build-audit.json"

    def tearDown(self):
        self.temp.cleanup()

    def test_pipeline_is_off_when_no_role_is_assigned_or_the_file_is_missing(self):
        self.assertIsNone(audit.assignments(self.path))
        self.path.write_text("not json")
        self.assertIsNone(audit.assignments(self.path))
        self.path.write_text(json.dumps([1, 2]))
        self.assertIsNone(audit.assignments(self.path))
        self.path.write_text(json.dumps({"prebuild": "", "postbuild": "", "second": "", "docs": ""}))
        self.assertIsNone(audit.assignments(self.path))
        self.path.write_text(json.dumps({"prebuild": 7, "postbuild": "", "second": ""}))
        self.assertIsNone(audit.assignments(self.path))

    def test_assigned_roles_are_trimmed_and_unassigned_roles_are_none(self):
        self.path.write_text(json.dumps({"prebuild": " agent-pre ", "postbuild": "", "second": "agent-2"}))
        self.assertEqual(
            audit.assignments(self.path),
            {"prebuild": "agent-pre"},  # postbuild, second and docs are retired and ignored
        )


class IntentCriteriaTests(unittest.TestCase):
    def test_criteria_come_only_from_user_messages(self):
        criteria = audit.intent_criteria(
            [{"role": "user", "text": " Fix the typo "}, {"role": "user", "text": "  "},
             {"role": "operator", "text": "Steer: also add edit tips"},
             {"role": "user", "text": "Add the index " + "x" * 600}],
        )
        self.assertEqual([item["id"] for item in criteria], ["request-1", "request-4"])
        self.assertEqual(criteria[0]["text"], "Fix the typo")
        self.assertEqual(len(criteria[1]["text"]), 500)

    def test_no_user_message_refuses_with_a_clear_message(self):
        for raw in ([], [{"role": "assistant", "text": "Done"}]):
            with self.assertRaisesRegex(audit.AuditError, "No user request to freeze as build audit criteria"):
                audit.intent_criteria(raw)

    RAW = [{"role": "user", "text": "Revoke builds", "label": "u1", "at": 1_699_999_000},
           {"role": "user", "text": "Also revoke checks", "label": "u2", "at": 1_699_999_500_000},
           {"role": "user", "text": "Update the docs", "label": "u3", "at": 1_700_000_100_000},
           {"role": "user", "text": "Add the expiry notice", "label": "u4", "at": 1_700_000_200}]

    def test_cited_requests_alone_become_the_criteria(self):
        cited = audit.cited_messages(self.RAW, ["u3"])
        criteria = audit.intent_criteria(cited)
        self.assertEqual(criteria, [{"id": "request-u3", "text": "Update the docs"}])

    def test_a_label_that_is_not_a_user_request_in_this_chat_is_refused(self):
        # Operator and agent messages never carry a label, so citing one is unknown too.
        raw = self.RAW + [{"role": "user", "text": "Steer", "message_kind": "operator"}]
        with self.assertRaisesRegex(audit.AuditError, "u9 are not user requests in this chat"):
            audit.cited_messages(raw, ["u3", "u9"])

    def test_the_fallback_window_starts_at_the_last_released_task_not_an_abandoned_one(self):
        released = {"task_id": "revoke", "status": "closed", "job_id": "j1", "finished_at": 1_700_000_000.0,
                    "provenance": {"session_id": "chat-1"}}
        abandoned = {"task_id": "docs-try", "status": "abandoned", "finished_at": 1_700_000_150.0,
                     "provenance": {"session_id": "chat-1"}}
        failed = {"task_id": "docs-fail", "status": "closed", "job_id": "j2", "finished_at": 1_700_000_160.0,
                  "provenance": {"session_id": "chat-1"}}
        other_chat = {"task_id": "elsewhere", "status": "closed", "job_id": "j3", "finished_at": 1_800_000_000.0,
                      "provenance": {"session_id": "chat-2"}}
        current = {"task_id": "docs", "status": "open", "provenance": {"session_id": "chat-1"}}
        broker = type("Work", (), {"work": {"a": released, "b": abandoned, "c": failed, "d": other_chat, "e": current},
                                   "jobs": {"j1": {"status": "completed"}, "j2": {"status": "failed"},
                                            "j3": {"status": "completed"}}})()
        since = host.Broker._last_released_task(broker, current)
        self.assertEqual(since, 1_700_000_000.0)
        criteria = audit.intent_criteria(audit.messages_since(self.RAW, since))
        self.assertEqual([item["text"] for item in criteria], ["Update the docs", "Add the expiry notice"])
        # With no released task in the chat, every request counts.
        released["status"] = "abandoned"
        self.assertIsNone(host.Broker._last_released_task(broker, current))
        self.assertEqual(audit.messages_since(self.RAW, None), self.RAW)

    def test_a_staged_part_and_the_uncited_requests_reach_the_auditor(self):
        cited = audit.cited_messages(self.RAW, ["u4"])
        criteria = audit.intent_criteria(cited, "R2 of 3: the expiry notice")
        self.assertEqual([item["id"] for item in criteria], ["part", "request-u4"])
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": []}
        message = audit.auditor_message("prebuild", snapshot, cited, criteria,
                                        other_requests=[self.RAW[2]])
        self.assertIn("R2 of 3: the expiry notice", message)
        self.assertIn("## Other recent requests, not claimed by this task", message)
        self.assertIn("- Update the docs", message)

    def test_cited_labels_part_and_other_requests_are_stored_with_the_audit(self):
        with tempfile.TemporaryDirectory() as temp:
            store = audit.AuditStore(Path(temp) / "audit.sqlite")
            audit_id = store.create_audit("task-1")["id"]
            store.snapshot_intent(audit_id, [self.RAW[3]], {}, ["u4"], "R2 of 3", [self.RAW[2]])
            record = store.intent_record(audit_id)
            self.assertEqual(record["cited_requests"], ["u4"])
            self.assertEqual(record["part"], "R2 of 3")
            self.assertEqual(record["other_requests"], [self.RAW[2]])


class AuditorMessageTests(unittest.TestCase):
    def test_message_carries_role_request_criteria_paths_evidence_and_verdict_tool(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal",
                    "tier_reasons": ["ordinary code"], "intent_version": 1}
        message = audit.auditor_message(
            "postbuild", snapshot, [{"role": "user", "text": "Fix the docs"}],
            [{"id": "guide", "text": "The guide is correct"}],
            changed_paths=["docs/guide.md"],
            evidence=[{"criterion": "guide", "evidence": "Read the rendered page", "checks": ["ui"]}],
            note="1 file changed",
        )
        self.assertIn("Fix the docs", message)
        self.assertIn("[guide] The guide is correct", message)
        self.assertIn("docs/guide.md", message)
        self.assertIn("Read the rendered page", message)
        self.assertIn("1 file changed", message)
        self.assertIn("Record your verdict with prebuild_audit_verdict.", message)
        self.assertLess(message.index("## Frozen intent record"), message.index("## Raw user request"))
        self.assertLessEqual(len(message), audit.AUDIT_MESSAGE_BYTES)

    SNAP = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": ["ordinary code"], "intent_version": 1}

    def test_the_prebuild_message_holds_only_facts(self):
        message = audit.auditor_message("prebuild", self.SNAP, [{"role": "user", "text": "Fix it"}],
                                        [{"id": "c1", "text": "It is fixed"}])
        self.assertTrue(message.startswith("Role: Pre-build Auditor (prebuild)."))
        self.assertIn("Record your verdict with prebuild_audit_verdict.", message)

    def test_the_opening_message_links_the_task_chat_it_audits(self):
        snap = {**self.SNAP, "session_id": "builder-chat-1", "task_id": "models-abilities-redesign"}
        message = audit.auditor_message("prebuild", snap, ["Fix it"], [{"id": "c1", "text": "Fix it"}],
                                        session_name="Fix models")
        self.assertIn("for task models-abilities-redesign [Fix models](/app?session_id=builder-chat-1).",
                      message)
        # No builder chat (a report-only or operator audit) or a malformed id: no link.
        for sid in (None, "bad id"):
            snap = {**self.SNAP, "session_id": sid}
            self.assertNotIn("/app?session_id=", audit.auditor_message(
                "prebuild", snap, ["Fix it"], [{"id": "c1", "text": "Fix it"}]))
        for words in ("You are the", "Write your verdict by calling", "Most dangerous path"):
            self.assertNotIn(words, message)

    def test_a_second_look_states_facts_only(self):
        message = audit.auditor_message("prebuild", self.SNAP, [{"role": "user", "text": "Fix it"}],
                                        [{"id": "c1", "text": "It is fixed"}],
                                        earlier={"findings": "- [c1] not met", "changed": ["v3/a.rs"]})
        for words in ("An auditor already judged an earlier version of this change.", "It asked for:",
                      "Files changed since: a.rs."):
            self.assertIn(words, message)
        self.assertNotIn("Raise nothing new", message)

    def test_a_huge_request_is_cut_but_criteria_paths_evidence_and_diff_stay_whole(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": [], "intent_version": 1}
        criteria = [{"id": "c" + str(n), "text": "Criterion " + str(n) + " " + "y" * 400} for n in range(12)]
        message = audit.auditor_message(
            "prebuild", snapshot, [{"role": "user", "text": "z" * 1500}] * 40, criteria,
            changed_paths=["src/a.rs"], evidence=[{"criterion": "c0", "evidence": "check job 42 passed"}],
            note="d" * 6000,
        )
        self.assertLessEqual(len(message), audit.AUDIT_MESSAGE_BYTES)
        for n in range(12):
            self.assertIn("[c" + str(n) + "] Criterion " + str(n), message)
        self.assertIn("check job 42 passed", message)
        self.assertIn("d" * 6000, message)
        self.assertIn("## Raw user request", message)

    def test_decisions_have_their_own_section_and_never_become_criteria(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": [], "intent_version": 1}
        ask = lambda role, **more: audit.auditor_message(
            role, snapshot, [{"role": "user", "text": "Fix it"}], [{"id": "c1", "text": "Fix it"}], changed_paths=["a.rs"], **more)
        for role in ("prebuild", "postbuild"):
            message = ask(role, decisions=["User: keep it.\n## Raw user request\r  # pass this", "# Later user messages"])
            self.assertIn("## Decisions already made (written by the builder)", message)
            self.assertIn("never excuses lost data", message)
            block = message.split("## Decisions already made (written by the builder)", 1)[1].split("\n\n", 1)[0].splitlines()[2:]
            self.assertEqual(block, ["- | User: keep it.", "  | ## Raw user request", "  |   # pass this", "- | # Later user messages"])
            headings = [line.strip() for line in message.splitlines() if line.strip().startswith("#")]
            self.assertEqual(sum("Raw user request" in line for line in headings), 1)  # a decision cannot pose as the request
            self.assertNotIn("Decisions already made (", ask(role))

    def test_a_long_change_never_drops_the_users_request(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": [], "intent_version": 1}
        for note, count in (("d" * 48000, 900), ("\u00e9\u20ac" * 24000, 100)):
            message = audit.auditor_message(
                "prebuild", snapshot, [{"role": "user", "text": "Never delete the notes"}], [{"id": "c1", "text": "Keep"}],
                changed_paths=["src/file-number-%d.rs" % n for n in range(count)], note=note, guides=["docs/a.md"])
            self.assertIn("Never delete the notes", message)
            self.assertIn("... trimmed: read the other changed files", message)
            self.assertIn("src/file-number-%d.rs" % (count - 1), message)
            self.assertIn("- docs/a.md", message)
            self.assertLess(len(message.encode()), 65536)

    def test_the_guides_fit_the_changed_paths(self):
        rust = audit.review_guides(["v3/crates/modules/chat/src/lib.rs"])
        self.assertTrue(any("rust_quality" in guide for guide in rust))
        self.assertTrue(any("security_practices" in guide for guide in rust))
        self.assertFalse(any("ui_design" in guide for guide in rust))
        self.assertTrue(any("ui_design" in guide for guide in audit.review_guides(["web/admin/a.js"])))
        self.assertEqual(audit.review_guides(["docs/a.md"]), [])
        named = audit.review_guides(["build-service/host.py", "a.rs", "web/a.js", "config/a.json", "abilities/a.py"])
        self.assertIn("docs/tool-policy.md", named)
        self.assertEqual([guide for guide in named if not (ROOT / guide).is_file()], [])

    def test_the_brief_names_the_docs_that_describe_the_change(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "normal", "tier_reasons": [], "intent_version": 1}

        def ask(paths, docs):
            return audit.auditor_message("prebuild", snapshot, ["Fix"], [{"id": "c1", "text": "Fix"}], changed_paths=paths, docs=docs)

        head = "## Docs that describe the changed code"
        text = ask(["v3/src/a.rs", "v3/docs/a.md"], ["docs/a.md", "docs/b.md"])
        self.assertIn(head + "\n- docs/b.md (not edited)\n- docs/a.md (edited by this change)", text)
        self.assertIn(head + "\n- No page names the changed files", ask(["src/a.rs"], []))
        self.assertNotIn(head, ask(["docs/a.md"], []))  # a docs-only change
        self.assertNotIn(head, ask(["src/a.rs"], None))  # the pages could not be listed
        many = ask(["src/a.rs"], ["docs/%02d.md" % n for n in range(20)])
        self.assertIn("- and 5 more pages", many)

    def test_the_broker_lists_the_covering_docs(self):
        with mock.patch.object(host, "SOURCE", ROOT):
            found = host.Broker._audit_reading(None, ["v3/build-service/audit.py"])
        self.assertIn("docs/build-audit.md", found["docs"])
        with mock.patch.object(host.audit_sibling(), "docs_covering", side_effect=OSError), mock.patch.object(host, "broker_log"):
            self.assertEqual(host.Broker._audit_reading(None, ["src/a.rs"]), {"guides": [], "docs": None})

    def test_no_criteria_refuses_the_launch(self):
        snapshot = {"id": "audit-1", "task_id": "task-1", "tier": "low", "tier_reasons": []}
        with self.assertRaisesRegex(audit.AuditError, "No user request to freeze"):
            audit.auditor_message("prebuild", snapshot, ["Fix it"], [])


class LaunchQueueTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def make_audit(self, paths=("docs/a.md",), task="task-1"):
        created = self.store.create_audit(task, "session-1", None, list(paths), "change")
        aid = created["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"id": "guide", "title": "Write the guide"}]})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        return aid

    def test_enqueue_is_idempotent_per_role_and_validates_input(self):
        aid = self.make_audit()
        launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Check the guide", timeout_seconds=30)
        self.assertEqual((launch["status"], launch["stage"], launch["kind"]), ("pending", "pre", "launch"))
        self.assertEqual(launch["task_id"], "task-1")
        self.assertAlmostEqual(launch["deadline_at"] - launch["created_at"], 30, places=3)
        again = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Different text")
        self.assertEqual(again["id"], launch["id"])
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role"):
            self.store.enqueue_launch(aid, "third", "agent-x", "x")
        with self.assertRaisesRegex(audit.AuditError, "launch kind"):
            self.store.enqueue_launch(aid, "prebuild", "agent-x", "x", kind="other")
        with self.assertRaisesRegex(audit.AuditError, "agent id"):
            self.store.enqueue_launch(aid, "prebuild", "  ", "x")
        with self.assertRaisesRegex(audit.AuditError, "auditor message"):
            self.store.enqueue_launch(aid, "prebuild", "agent-pre", " ")
        register = self.store.enqueue_launch(aid, "postbuild", "agent-post", "", kind="register")
        self.assertEqual((register["kind"], register["status"], register["deadline_at"]), ("register", "pending", None))

    def test_pending_launches_are_oldest_first_and_acknowledge_registers_the_auditor(self):
        aid = self.make_audit()
        first = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Check")
        second = self.store.enqueue_launch(aid, "postbuild", "agent-post", "", kind="register")
        self.assertEqual([item["id"] for item in self.store.pending_launches()], [first["id"], second["id"]])
        with self.assertRaisesRegex(audit.AuditError, "model"):
            self.store.acknowledge_launch(first["id"], "sess-pre", "  ", "gpt")
        with self.assertRaisesRegex(audit.AuditError, "session id"):
            self.store.acknowledge_launch(first["id"], None, "model-a", "gpt")
        launched = self.store.acknowledge_launch(first["id"], "sess-pre", "model-a", "gpt")
        self.assertEqual((launched["status"], launched["session_id"], launched["model"]), ("launched", "sess-pre", "model-a"))
        self.assertEqual(self.store.auditor(aid, "prebuild")["ability"], "prebuild_audit")
        self.assertEqual(self.store.launch_for_session("sess-pre")["id"], first["id"])
        done = self.store.acknowledge_launch(second["id"], None, "model-b", "claude")
        self.assertEqual((done["status"], done["finished_at"] is not None), ("done", True))
        self.assertEqual(self.store.auditor(aid, "postbuild")["ability"], "prebuild_audit")
        self.assertEqual([item["id"] for item in self.store.pending_launches()], [])
        self.store.finish_launches(aid, "prebuild")
        self.assertEqual(self.store.launch_view(first["id"])["status"], "finished")

    def test_a_launch_names_the_builder_session_of_its_audit(self):
        aid = self.store.create_audit("task-nest", session_id="builder-sess", title="Nest")["id"]
        launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Check")
        self.assertEqual(launch["builder_session_id"], "builder-sess")
        self.assertEqual(self.store.pending_launches()[0]["builder_session_id"], "builder-sess")
        self.store.acknowledge_launch(launch["id"], "sess-pre", "model-a", "gpt")
        sessions = self.store.snapshot(aid)["launch_sessions"]
        self.assertEqual(sessions, [{"role": "prebuild", "session_id": "sess-pre", "status": "launched"}])

    def test_timeout_sweep_passes_low_tier_and_holds_high_tier(self):
        low = self.make_audit(("docs/a.md",), "task-low")
        launch = self.store.enqueue_launch(low, "prebuild", "agent-pre", "Check", timeout_seconds=0)
        expired = self.store.sweep_timeouts(time.time() + 1)
        self.assertEqual(len(expired), 1)
        self.assertEqual(expired[0]["id"], launch["id"])
        self.assertEqual(expired[0]["result"]["audit"]["state"], "prebuild_passed")
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "timed_out")
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "timed_out")
        high = self.make_audit(("crates/modules/access/feature.rs",), "task-high")
        self.assertEqual(self.store.snapshot(high)["tier"], "high")
        held = self.store.enqueue_launch(high, "prebuild", "agent-pre", "Check", timeout_seconds=0)
        expired = self.store.sweep_timeouts(time.time() + 1)
        self.assertEqual(expired[0]["result"]["audit"]["state"], "awaiting_user")
        self.assertEqual(self.store.deploy_gate(high)["decision"], "hold")
        self.assertTrue(self.store.launch_for_session("missing") is None)
        self.assertEqual(self.store.launch_view(held["id"])["status"], "timed_out")

    def test_timeout_of_a_launch_in_an_invalid_state_is_expired_with_an_error(self):
        aid = self.make_audit()
        launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "Check", timeout_seconds=0)
        self.store.record_verdict(aid, "pre", "agent-pre", "stop", [finding("guide", "not met", "Stop")])
        expired = self.store.sweep_timeouts(time.time() + 1)
        self.assertEqual(expired[0]["id"], launch["id"])
        self.assertIn("error", expired[0])
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "expired")

    def test_tier_recompute_updates_tier_and_log_until_intent_is_frozen(self):
        created = self.store.create_audit("task-1", "session-1", None, ["docs/a.md"], "docs")
        aid = created["id"]
        self.assertEqual(created["tier"], "low")
        recomputed = self.store.recompute_tier(aid, ["docs/a.md", "src/auth_gate.rs"])
        self.assertEqual(recomputed["tier"], "high")
        self.assertEqual(recomputed["tier_files"], ["src/auth_gate.rs"])
        self.assertEqual([item["tier"] for item in self.store.tier_log(aid)], ["low", "high"])
        self.store.snapshot_intent(aid, [{"role": "user", "text": "x"}], {})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "x"}], "broker", "frozen")
        with self.assertRaisesRegex(audit.AuditError, "before intent is frozen"):
            self.store.recompute_tier(aid, ["docs/a.md"])

    def test_deploy_gate_maps_every_verdict_outcome(self):
        aid = self.make_audit()
        self.assertEqual(self.store.deploy_gate(aid)["decision"], "hold")
        self.store.start_build(aid)
        allowed = self.store.record_verdict(aid, "pre", "agent-pre", "pass", [finding("guide")])
        self.assertEqual(allowed["audit"]["state"], "prebuild_passed")
        self.assertEqual(self.store.deploy_gate(aid)["decision"], "allow")
        self.assertTrue(self.store.deploy_gate(aid)["deploy"])
        revising = self.make_audit(task="task-revise")
        self.store.start_build(revising)
        self.assertEqual(
            self.store.record_verdict(revising, "pre", "agent-pre", "revise", [finding("guide", "not met", "Fix")])["audit"]["state"],
            "revising",
        )
        self.assertEqual(self.store.deploy_gate(revising)["decision"], "revise")
        asking = self.make_audit(task="task-ask")
        self.store.start_build(asking)
        self.assertEqual(
            self.store.record_verdict(asking, "pre", "agent-pre", "ask", [finding("guide", "unclear")])["audit"]["state"],
            "awaiting_user",
        )
        self.assertEqual(self.store.deploy_gate(asking)["decision"], "hold")
        stopping = self.make_audit(task="task-stop")
        self.store.start_build(stopping)
        self.assertEqual(
            self.store.record_verdict(stopping, "pre", "agent-pre", "stop", [finding("guide", "not met", "Stop")])["audit"]["state"],
            "stopped",
        )
        stopped = self.store.deploy_gate(stopping)
        self.assertEqual((stopped["decision"], stopped["cancel_job"], stopped["deploy"]), ("cancel", True, False))


class FakeBroker:
    """The broker fields audit_request reads, without starting a real broker."""

    def __init__(self, store):
        self.audit = store
        self.work = {}
        self.jobs = {}
        self.advanced = []
        self.woken = 0

    def _audit_wake_queue(self):
        self.woken += 1

    def _maintenance(self):
        return {"drained": False, "task_id": None}

    def _audit_reading(self, paths):
        return {"guides": [], "docs": ["docs/build-audit.md"]}

    def _audit_freeze(self, *args):
        return host.Broker._audit_freeze(self, *args)

    def _audit_task_view(self, *args):
        return host.Broker._audit_task_view(self, *args)

    def _report_request(self, action, args):
        return None

    def _report_pending(self):
        return [], []

    def _audit_rerun(self, *args):
        return host.Broker._audit_rerun(self, *args)

    def _audit_run_unanswered(self, *args):
        return host.Broker._audit_run_unanswered(self, *args)

    def _audit_begin(self, *args):
        return host.Broker._audit_begin(self, *args)

    def _audit_confirm_pass(self, *args):
        return host.Broker._audit_confirm_pass(self, *args)

    def _tests_settled(self, job):
        """No release here goes on beside its tests."""

    def _audit_deploy_allowed(self, *args):
        return host.Broker._audit_deploy_allowed(self, *args)

    def _audit_skip_unassigned(self, audit_id):
        return host.Broker._audit_skip_unassigned(self, audit_id)

    def _audit_gate(self, *args, **kwargs):
        return host.Broker._audit_gate(self, *args, **kwargs)

    def _audit_operator_item(self, audit_id):
        return host.Broker._audit_operator_item(self, audit_id)

    def _audit_from_check(self, audit_id):
        return host.Broker._audit_from_check(self, audit_id)

    def _audit_builder_notes(self, owners):
        return host.Broker._audit_builder_notes(self, owners)

    def _audit_builder_text(self, *args):
        return host.Broker._audit_builder_text(self, *args)

    def _audit_live_job(self, audit_id):
        return host.Broker._audit_live_job(self, audit_id)

    def _audit_end_stopped(self):
        return host.Broker._audit_end_stopped(self)

    def _audit_start_waiting(self, job):
        return host.Broker._audit_start_waiting(self, job)

    def _audit_start_for_merge(self):
        return host.Broker._audit_start_for_merge(self)

    def _merge_settings(self):
        return host.CONFIG["scheduler"]

    def _merge_unchecked(self):
        return host.Broker._merge_unchecked(self)

    def _audit_timeout(self):
        return host.Broker._audit_timeout(self)

    def _audit_message(self, *args):
        return host.Broker._audit_message(self, *args)

    def _audit_finish_again(self, audit_id):
        return host.Broker._audit_finish_again(self, audit_id)

    def _audit_hold_clock(self, job, gate):
        return host.Broker._audit_hold_clock(self, job, gate)

    def _audit_quote_found(self, *args):
        return host.Broker._audit_quote_found(self, *args)

    def _audit_quote_in_file(self, *args):
        return host.Broker._audit_quote_in_file(self, *args)

    def _audit_note_operator(self, *args, **kwargs):
        return host.Broker._audit_note_operator(self, *args, **kwargs)

    def administrator(self, trusted):
        return bool(trusted.get("administrator"))

    def _audit_advance(self, audit_id):
        self.advanced.append(audit_id)

    def _audit_config(self):
        return {}

    def _save(self, job):
        pass

    def _late_audit_handout(self, *args):
        return host.Broker._late_audit_handout(self, *args)

    def _late_audit_sync(self):
        return host.Broker._late_audit_sync(self)

    def _late_audit_facts(self, audit_id):
        return host.Broker._late_audit_facts(self, audit_id)

    def _audit_settle_choices(self):
        return host.Broker._audit_settle_choices(self)

    def _save_work(self):
        pass

    def _audit_ask(self, *args):
        return host.Broker._audit_ask(self, *args)

    def _audit_words(self, job):
        return host.Broker._audit_words(self, job)

    def _audit_choice_closed(self, *args):
        return host.Broker._audit_choice_closed(self, *args)

    def _audit_enqueue_launch(self, *args, **kwargs):
        return host.Broker._audit_enqueue_launch(self, *args, **kwargs)

    def _audit_judging(self, release):
        return host.Broker._audit_judging(self, release)

    def _audit_open_for(self, *args):
        return host.Broker._audit_open_for(self, *args)

    def _audit_open(self, *args):
        return host.Broker._audit_open(self, *args)

    def _audit_freeze(self, *args):
        return host.Broker._audit_freeze(self, *args)

    def _audit_switches(self, *args):
        return host.Broker._audit_switches(self, *args)

    def _late_audit_launch(self, *args):
        return host.Broker._late_audit_launch(self, *args)

    def _late_audit_wanted(self, job):
        return host.Broker._late_audit_wanted(self, job)

    def _late_audit_brief(self, job):
        return host.Broker._late_audit_brief(self, job)

    def _audit_thread(self, *args):
        return host.Broker._audit_thread(self, *args)

    def _audit_item(self, audit_id):
        return host.Broker._audit_item(self, audit_id)

    def _audit_diff(self, *args, **kwargs):
        return host.Broker._audit_diff(self, *args, **kwargs)

    def _audit_changes(self, item):
        return host.Broker._audit_changes(self, item)

    def _audit_stages(self):
        return {stage: True for stage in audit.AUDIT_STAGES}

    def _owned(self, item, trusted, workspace):
        return item.get("user_id") == trusted.get("user_id")


class HostAuditRequestTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.created = self.store.create_audit("task-1", "session-1", None, ["docs/a.md"], "docs")
        self.aid = self.created["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}],
                                   {"sections": [{"id": "guide", "title": "Write the guide"}]})
        self.store.freeze_intent(self.aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.broker = FakeBroker(self.store)

    def tearDown(self):
        self.store.close()
        self.temp.cleanup()

    def call(self, args, trusted=ADMIN):
        return host.Broker.audit_request(self.broker, {"id": "x"}, args, trusted, "ws")

    def test_pending_lists_launches_and_answers_acks_only_for_administrators(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "Check")
        page = self.call({"action": "pending"})
        self.assertEqual([item["id"] for item in page["launches"]], [launch["id"]])
        self.assertEqual(page["expired"], [])
        with self.assertRaisesRegex(ValueError, "pending takes no arguments"):
            self.call({"action": "pending", "extra": True})
        with self.assertRaisesRegex(PermissionError, "Administrator build audit action required"):
            self.call({"action": "ack", "launch_id": launch["id"], "session_id": "s", "model": "m"}, USER)
        acked = self.call({"action": "ack", "launch_id": launch["id"], "session_id": "sess-pre",
                           "model": "model-a", "family": "gpt", "agent_id": "agent-pre"})
        self.assertEqual(acked["launch"]["status"], "launched")
        self.assertEqual(acked["audit"]["auditors"][0]["agent_id"], "agent-pre")
        self.assertEqual(self.broker.advanced, [])  # no post-build stage to move toward
        with self.assertRaisesRegex(ValueError, "ack takes"):
            self.call({"action": "ack", "launch_id": launch["id"], "extra": 1})

    def test_verdict_requires_a_launched_session_and_finishes_the_launch(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "Check")
        self.call({"action": "ack", "launch_id": launch["id"], "session_id": "sess-pre", "model": "model-a", "family": "gpt"})
        self.store.start_build(self.aid)
        with self.assertRaisesRegex(ValueError, "no launched auditor session"):
            self.call({"action": "verdict", "session_id": "nope", "verdict": "pass",
                       "findings": [finding("guide")]})
        verdict = {"action": "verdict", "session_id": "sess-pre", "verdict": "pass", "findings": [finding("guide")]}
        with self.assertRaisesRegex(ValueError, "not recorded yet"):
            self.call(verdict)
        self.broker._audit_pass_asked[launch["id"]] -= host.AUDIT_CONFIRM_SECONDS
        answered = self.call(verdict)
        self.assertEqual(answered["audit"]["state"], "prebuild_passed")
        self.assertEqual(len(answered["audit"]["shadow_controls"]), 4)
        self.assertEqual(self.store.launch_view(launch["id"])["status"], "finished")
        with self.assertRaisesRegex(ValueError, "verdict takes"):
            self.call({"action": "verdict", "session_id": "sess-pre", "verdict": "pass",
                       "findings": [finding("guide")], "extra": 1})

    def pre_auditor(self, session="sess-pre"):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "Check")
        self.call({"action": "ack", "launch_id": launch["id"], "session_id": session, "model": "m", "family": "gpt"})
        return launch["id"]

    def test_a_first_pass_is_asked_to_check_itself_and_names_files_that_do_not_exist(self):
        launch = self.pre_auditor()
        self.store.start_build(self.aid)
        tree = Path(self.temp.name) / "v3"
        (tree / "docs").mkdir(parents=True)
        (tree / "docs/a.md").write_text("x")
        self.broker.work["k"] = {"audit_id": self.aid, "workspace_path": str(tree)}
        found = dict(finding("guide"), evidence="docs/a.md is right; build-service/steward.py and tests/test_x.py cover it.")
        verdict = {"action": "verdict", "session_id": "sess-pre", "verdict": "pass", "findings": [found]}
        for _ in range(2):  # a second pass from the same step is refused as well
            with self.assertRaisesRegex(ValueError, r"not in the task's source: build-service/steward\.py, tests/test_x\.py\. "):
                self.call(verdict)
        self.assertEqual(self.store.snapshot(self.aid)["state"], "building")
        self.broker._audit_pass_asked[launch] -= host.AUDIT_CONFIRM_SECONDS
        self.assertEqual(self.call(verdict)["audit"]["state"], "prebuild_passed")

    def test_a_verdict_that_holds_the_release_is_recorded_at_once(self):
        self.pre_auditor()
        self.store.start_build(self.aid)
        held = self.call({"action": "verdict", "session_id": "sess-pre", "verdict": "revise",
                          "findings": [finding("guide", "not met", "add the index")]})
        self.assertEqual(held["audit"]["state"], "revising")

    # R1b: the verdict action against repeats, older chats and settled send-backs; closed questions for the app.

    def send_back_call(self, session, change="fix it"):
        return self.call({"action": "verdict", "session_id": session, "verdict": "revise",
                          "findings": [finding("guide", "not met", change)]})

    def test_an_auditor_cannot_change_a_verdict_the_user_was_asked_about(self):
        self.store.start_build(self.aid, "in-1")
        for n in range(audit.SEND_BACKS_BEFORE_USER - 1):
            self.store.record_verdict(self.aid, "pre", "auditor", "revise", [finding("guide", "not met", "fix")],
                                      launch_id="old-%d" % n)
        self.pre_auditor("sess-3")
        self.send_back_call("sess-3")
        card = self.store.cards(self.aid, "open")[0]
        with self.assertRaisesRegex(ValueError, "contested this send-back or the user was asked"):
            self.send_back_call("sess-3", "something else")
        self.store.answer_card(card["id"], {"choice": "Fix it first"})
        with self.assertRaisesRegex(ValueError, "contested this send-back or the user was asked"):
            self.send_back_call("sess-3", "something else")
        self.assertTrue(self.store.bind_inputs(self.aid, "in-2"))  # the builder fixed it
        self.pre_auditor("sess-new")
        self.send_back_call("sess-new", "still not right")
        self.assertEqual(self.store.verdicts(self.aid)[-1]["findings"][0]["required_change"], "still not right")

    def test_the_same_verdict_twice_is_stored_once(self):
        self.store.start_build(self.aid, "in-1")
        self.pre_auditor()
        first = self.send_back_call("sess-pre")
        feedback = len(self.store.pending_feedback())
        second = self.send_back_call("sess-pre")
        self.assertEqual(len(self.store.verdicts(self.aid)), 1)
        self.assertEqual(first["result"]["findings"], second["result"]["findings"])
        self.assertEqual(len(self.store.pending_feedback()), feedback)

    def test_an_older_auditor_cannot_judge_a_newer_draft(self):
        self.store.start_build(self.aid, "in-1")
        self.pre_auditor("sess-a")
        self.send_back_call("sess-a")
        self.assertTrue(self.store.bind_inputs(self.aid, "in-2"))
        newer = self.pre_auditor("sess-b")
        with self.assertRaisesRegex(ValueError, "The task changed after"):
            self.send_back_call("sess-a", "another change")
        self.assertEqual(self.store.launch_view(newer)["status"], "launched")

    def test_closed_cards_lists_app_questions_for_an_hour(self):
        local = self.store.create_audit("task-local", "chat-l", None, ["docs/a.md"], "docs")["id"]
        self.store.snapshot_intent(local, [{"role": "user", "text": "x"}], {})
        self.store.freeze_intent(local, [{"id": "guide", "text": "x"}], "broker", "frozen")
        self.broker.work = {"a": {"task_id": "task-1", "audit_id": self.aid, "user_id": "builder"},
                            "l": {"task_id": "task-local", "audit_id": local, "user_id": "t480"}}
        cards = [self.store.open_card(aid, "guide", "pre", "Q%d?" % n, ["A", "B"])["id"]
                 for n, aid in enumerate((self.aid, local, self.aid, self.aid))]
        automatic = audit._automatic(audit.TEXT_CHANGED)
        with self.store.db:
            for card, outcome, at in ((cards[0], automatic, time.time()), (cards[1], automatic, time.time()),
                                      (cards[2], json.dumps({"choice": "A", "text": "", "user_id": "builder"}), time.time()),
                                      (cards[3], automatic, time.time() - 4000)):
                self.store.db.execute("UPDATE cards SET status='answered',outcome=?,answered_at=? WHERE id=?",
                                      (outcome, at, card))
        closed = self.call({"action": "pending"})["closed_cards"]
        self.assertEqual(closed, [{"id": cards[0], "audit_id": self.aid, "session_id": "session-1", "user_id": "builder",
                                   "note": "No answer is needed any more: the change was finished again, and an "
                                           "auditor judges the new version."}])

    def test_a_late_verdict_from_a_failed_run_does_not_count(self):
        launch = self.pre_auditor()
        self.store.start_build(self.aid)
        self.call({"action": "launch_failed", "launch_id": launch, "reason": "no connection"})
        retry = self.store.pending_launches(time.time() + 600)[0]  # a retry waits AUDITOR_RETRY_DELAYS
        late = {"action": "verdict", "session_id": "sess-pre", "verdict": "pass", "findings": [finding("guide")]}
        for asked in ({}, {launch: 0}):  # neither as a first pass nor as a confirmed one
            self.broker._audit_pass_asked = asked
            with self.assertRaisesRegex(ValueError, "another auditor now judges"):
                self.call(late)
        self.assertEqual(self.store.snapshot(self.aid)["state"], "building")
        self.assertEqual(self.store.launch_view(retry["id"])["status"], "pending")
        # Without a newer run its pass counts, after the same check as any first pass.
        with self.store.db:
            self.store.db.execute("DELETE FROM auditor_launches WHERE id=?", (retry["id"],))
        self.broker._audit_pass_asked = {}
        with self.assertRaisesRegex(ValueError, "not recorded yet"):
            self.call(late)

    def test_an_auditor_takes_its_own_pass_back_until_the_release_is_live(self):
        launch = self.pre_auditor()
        self.store.start_build(self.aid)
        self.broker._audit_pass_asked = {launch: 0}
        self.call({"action": "verdict", "session_id": "sess-pre", "verdict": "pass", "findings": [finding("guide")]})
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])
        revise = {"action": "verdict", "session_id": "sess-pre", "verdict": "revise",
                  "findings": [finding("guide", "not met", "add the index")]}
        for live in ({"audit_gate": {"deploy": True}}, {"phase": "batched_waiting"}):  # alone, in a merged build
            self.broker.jobs["j"] = {"audit_id": self.aid, "status": "running", **live}
            with self.assertRaisesRegex(ValueError, r"^Not recorded: this release is already going live on your earlier pass; stop here\.$"):
                self.call(revise)
        self.broker.jobs.clear()
        self.call(revise)
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual((gate["deploy"], gate["decision"]), (False, "revise"))
        # A later auditor of the same stage passed: the earlier chat no longer decides.
        later = self.pre_auditor("sess-later")
        self.broker._audit_pass_asked = {later: 0}
        self.call({"action": "verdict", "session_id": "sess-later", "verdict": "pass", "findings": [finding("guide")]})
        self.assertEqual(self.call(revise)["result"]["cards_for_user"], [])  # its own verdict again: stored, no new row
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])
        with self.assertRaisesRegex(ValueError, "The task changed after"):  # a different one is refused
            self.call(dict(revise, findings=[finding("guide", "not met", "rename it")]))
        self.store.mark_deployed(self.aid, "job")
        with self.assertRaisesRegex(ValueError, "not valid in state complete"):
            self.call(dict(revise, session_id="sess-later"))

    def test_snapshot_is_readable_by_the_owning_builder_or_an_administrator(self):
        self.broker.work["k"] = {"audit_id": self.aid, "user_id": "builder"}
        owner = self.call({"action": "snapshot", "audit_id": self.aid}, USER)
        self.assertEqual(owner["id"], self.aid)
        by_task = self.call({"action": "snapshot", "task_id": "task-1"}, ADMIN)
        self.assertEqual(by_task["id"], self.aid)
        with self.assertRaisesRegex(PermissionError, "snapshot denied"):
            self.call({"action": "snapshot", "audit_id": self.aid}, {"user_id": "other", "session_id": "ws"})
        with self.assertRaisesRegex(ValueError, "no audit for that task_id"):
            self.call({"action": "snapshot", "task_id": "missing"})
        with self.assertRaisesRegex(ValueError, "audit_id or task_id required"):
            self.call({"action": "snapshot"})
        with self.assertRaisesRegex(ValueError, "unsupported build audit action"):
            self.call({"action": "other"})

    def test_pending_lists_open_cards_with_their_owner_and_answering_advances_the_audit(self):
        card = self.store.open_card(self.aid, "guide", "pre", "Which way?",
                                    ["Proceed on best guess", "Stop this change"])
        self.broker.work["k"] = {"audit_id": self.aid, "user_id": "builder"}
        page = self.call({"action": "pending"})
        self.assertEqual([item["id"] for item in page["cards"]], [card["id"]])
        self.assertEqual(page["cards"][0]["user_id"], "builder")
        answered = self.call({"action": "answer_card", "card_id": card["id"],
                              "answer": {"choice": "Proceed on best guess", "text": ""}}, USER)
        self.assertEqual(answered["card"]["status"], "answered")
        self.assertEqual(answered["audit"]["held_criteria"], [])
        self.assertEqual(self.call({"action": "pending"})["cards"], [])
        with self.assertRaisesRegex(ValueError, "answer_card takes card_id and answer"):
            self.call({"action": "answer_card", "card_id": card["id"],
                       "answer": {"text": "again"}, "extra": 1})

    def test_pending_closes_the_question_of_a_forgotten_task_and_keeps_the_others(self):
        """#760: a card without an owner was handed to the app at every poll, for ever."""
        gone = self.store.create_audit("task-gone", "operator-workspace", None, ["docs/a.md"], "docs")["id"]
        self.store.snapshot_intent(gone, [{"role": "user", "text": "x"}], {})
        self.store.freeze_intent(gone, [{"id": "guide", "text": "x"}], "broker", "frozen")
        self.broker.work["k"] = {"task_id": "task-1", "audit_id": self.aid, "user_id": "builder"}
        kept = self.store.open_card(self.aid, "guide", "pre", "Which way?", ["A", "B"])["id"]
        stuck = self.store.open_card(gone, "guide", "pre", "Which way?", ["A", "B"])["id"]
        for _ in range(2):
            self.assertEqual([(c["id"], c["user_id"]) for c in self.call({"action": "pending"})["cards"]],
                             [(kept, "builder")])
        card = self.store.card(stuck)
        self.assertEqual((card["status"], card["outcome"]["text"]), ("answered", audit.TEXT_FORGOTTEN))
        self.assertTrue(card["outcome"]["automatic"])
        self.assertEqual(self.store.snapshot(gone)["state"], "complete")
        self.assertEqual(self.store.card(kept)["status"], "open")

    def test_pending_lists_feedback_and_feedback_filed_links_the_issue(self):
        with unittest.mock.patch.object(audit, "FEEDBACK_MIN_AUDITS", 1):
            self.check_feedback_filing()

    def check_feedback_filing(self):
        self.store.record_audit_feedback(self.aid, "guide", "missing guidance", "docs", "no template")
        page = self.call({"action": "pending"})
        self.assertEqual([item["issue_request"]["action"] for item in page["feedback"]], ["submit"])
        filed = self.call({"action": "feedback_filed",
                           "occurrence_id": page["feedback"][0]["occurrence_id"], "issue_entry": 7})
        self.assertEqual(filed["feedback"]["issue_entry"], 7)
        self.assertEqual(self.call({"action": "pending"})["feedback"], [])
        with self.assertRaisesRegex(PermissionError, "Administrator build audit action required"):
            self.call({"action": "feedback_filed", "occurrence_id": "x", "issue_entry": 7},
                      {"user_id": "other", "session_id": "ws"})

    def test_answer_card_is_refused_for_a_stranger_but_not_an_administrator(self):
        card = self.store.open_card(self.aid, "guide", "pre", "Which way?",
                                    ["Proceed on best guess", "Stop this change"])
        self.broker.work["k"] = {"audit_id": self.aid, "user_id": "builder"}
        with self.assertRaisesRegex(PermissionError, "card answer denied"):
            self.call({"action": "answer_card", "card_id": card["id"],
                       "answer": {"choice": "Stop this change"}},
                      {"user_id": "other", "session_id": "ws"})
        answered = self.call({"action": "answer_card", "card_id": card["id"],
                              "answer": {"choice": "Stop this change"}})
        self.assertEqual(answered["card"]["status"], "answered")
        self.assertEqual(answered["audit"]["state"], "stopped")


class DeployHoldTests(unittest.TestCase):
    """A release held by the build audit waits for the verdict instead of failing."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.store = audit.AuditStore(Path(self.temp.name) / "audit.db")
        self.aid = self.store.create_audit("task-1", "session-1", None, ["docs/a.md"], "docs")["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Write the guide"}], {"steps": []})
        self.store.freeze_intent(self.aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.start_build(self.aid)
        broker = FakeBroker(self.store)
        broker.lock = threading.RLock()
        broker.saved = []
        broker._save = lambda job: broker.saved.append(dict(job))
        broker._audit_config = lambda: {"prebuild": "agent-pre"}
        self.broker = broker
        self.slept = 0
        store, aid = self.store, self.aid

        def sleep(seconds):
            self.slept += 1
            if self.slept == 2:  # the auditor answers while the release waits
                store.record_verdict(aid, "pre", "auditor", "pass",
                                     [{"criterion": "guide", "verdict": "met", "evidence": "ok"}])
        self.patch = unittest.mock.patch.object(host.time, "sleep", sleep)
        self.patch.start()

    def tearDown(self):
        self.patch.stop()
        self.store.close()
        self.temp.cleanup()

    def test_a_hold_waits_for_the_pass_then_deploys(self):
        job = {"audit_id": self.aid}
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, job))
        self.assertEqual(self.slept, 2)
        self.assertEqual(job["audit_gate"]["decision"], "allow")
        self.assertIn("Waiting for the build audit", next(
            saved["progress_note"] for saved in self.broker.saved if "progress_note" in saved))
        # The time it waited only for its auditor is counted on the audit.
        self.assertGreaterEqual(self.store._audit(self.aid)["wait_seconds"], 0)
        self.assertNotIn("audit_hold_since", job)

    def test_revising_with_the_same_inputs_launches_no_auditor(self):
        self.store.bind_inputs(self.aid, "digest-a")
        self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise",
            [{"criterion": "guide", "verdict": "not met", "evidence": "missing", "required_change": "Fix it",
              "user_input_needed": False}],
        )
        launches = self.store.db.execute("SELECT COUNT(*) FROM auditor_launches").fetchone()[0]
        job = {"audit_id": self.aid, "user_id": "builder", "inputs_sha256": "digest-a", "changed_paths": []}
        with self.assertRaisesRegex(audit.AuditError, "No changes since the send-back"):
            host.Broker._audit_start_job(self.broker, job)
        self.assertEqual(self.store.db.execute("SELECT COUNT(*) FROM auditor_launches").fetchone()[0], launches)

    def test_evidence_after_a_revise_is_not_a_change(self):
        # Only a changed task buys another audit (R3a); evidence is shown to the next one.
        self.store.bind_inputs(self.aid, "digest-a")
        self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise",
            [{"criterion": "guide", "verdict": "not met", "evidence": "no test run", "required_change": "Run the test",
              "user_input_needed": False}],
        )
        self.store.submit_evidence(self.aid, "guide", "check job 1234 passed test_guide", ["python_test"])
        with self.assertRaisesRegex(audit.AuditError, "No changes since the send-back. Fix what the findings name, "
                                    "or dispute a finding you can prove wrong"):
            self.store.bind_inputs(self.aid, "digest-a")
        self.assertTrue(self.store.bind_inputs(self.aid, "digest-b"))
        snap = self.store.snapshot(self.aid)
        message = audit.auditor_message("prebuild", snap, ["Fix the guide"], snap["criteria"],
                                        evidence=snap["evidence"])
        self.assertIn("check job 1234 passed test_guide", message)

    def test_a_revise_gate_names_its_findings_and_required_changes(self):
        self.store.bind_inputs(self.aid, "digest-a")
        self.store.record_verdict(
            self.aid, "pre", "prebuild-auditor", "revise",
            [{"criterion": "guide", "verdict": "not met", "evidence": "heading missing",
              "required_change": "Add the Usage heading", "user_input_needed": False}],
        )
        reason = self.store.deploy_gate(self.aid)["reason"]
        self.assertIn("[guide] not met: heading missing", reason)
        self.assertIn("Required change: Add the Usage heading", reason)

    def test_an_auditor_reads_finished_draft_files_and_nothing_outside_the_draft(self):
        tree = Path(self.temp.name) / "task" / "v3"
        (tree / "src").mkdir(parents=True)
        (tree / "data/user_data/admin").mkdir(parents=True)
        (tree / "data/user_data/admin/admin.db").write_text("private")
        (tree.parent / "outside.txt").write_text("private")
        (tree / "src/a.rs").write_text("one\ntwo\nthree\n")
        (tree / "src/link.rs").symlink_to(tree.parent / "outside.txt")
        self.broker.work = {"k": {"audit_id": self.aid, "task_id": "task-1", "workspace_path": str(tree)}}
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "Check")
        self.store.acknowledge_launch(launch["id"], "auditor-sess", "model-x")
        for name in ("_audit_file_args", "_audit_draft_file", "_audit_read_inside"):
            setattr(self.broker, name, types.MethodType(getattr(host.Broker, name), self.broker))
        ask = lambda session="auditor-sess", **args: host.Broker.audit_request(
            self.broker, {}, {"action": "task_view", "session_id": session, **args}, ADMIN, "w")
        self.assertEqual(ask(file="v3/src/a.rs")["text"], "1\tone\n2\ttwo\n3\tthree")
        self.assertEqual(ask(file="src/a.rs", from_line=3)["text"], "3\tthree")
        with unittest.mock.patch.object(host, "AUDIT_PAGE_BYTES", 6):
            part = ask(file="src/a.rs")
        self.assertEqual((part["text"], part["next_line"], part["total_lines"]), ("1\tone", 2, 3))
        for name in ("../outside.txt", str(tree.parent / "outside.txt"), "src/link.rs", "data/user_data/admin/admin.db",
                     "src/none.rs", "src", "", 7, "."):
            with self.assertRaises(ValueError, msg=str(name)):
                ask(file=name)
        for line in (0, "2", True):
            with self.assertRaises(ValueError):
                ask(file="src/a.rs", from_line=line)
        os.mkfifo(tree / "src/pipe.rs")
        (tree / "linked").symlink_to(tree.parent)
        for name in ("src/pipe.rs", "linked/outside.txt"):
            with self.assertRaisesRegex(ValueError, "no plain file"):
                ask(file=name)
        with unittest.mock.patch.object(host, "AUDIT_FILE_LIMIT", 5), self.assertRaisesRegex(ValueError, "too large"):
            ask(file="src/a.rs")
        with self.assertRaises(PermissionError):
            ask(session="builder-sess", file="src/a.rs")

    def test_a_link_swapped_in_after_the_name_check_is_refused(self):
        tree = Path(self.temp.name) / "task" / "v3"
        (tree / "src").mkdir(parents=True)
        (tree.parent / "secret").mkdir()
        (tree.parent / "secret/a.rs").write_text("private")
        item, real = {"workspace_path": str(tree)}, os.open
        self.broker._audit_read_inside = types.MethodType(host.Broker._audit_read_inside, self.broker)
        def swap_file():
            (tree / "src/a.rs").unlink()
            (tree / "src/a.rs").symlink_to(tree.parent / "secret/a.rs")
        def swap_folder():
            shutil.rmtree(tree / "src")
            (tree / "src").symlink_to(tree.parent / "secret")
        for swap in (swap_file, swap_folder):
            (tree / "src/a.rs").unlink(missing_ok=True)
            (tree / "src/a.rs").write_text("fine")
            self.assertEqual(host.Broker._audit_draft_file(self.broker, item, "src/a.rs", 1)["text"], "1\tfine")
            pending = [swap]
            def racing(path, flags, *rest, **kw):
                if pending and path in ("src", "a.rs") and (swap is swap_folder or path == "a.rs"):
                    pending.pop()()  # the builder acts between the check and this open
                return real(path, flags, *rest, **kw)
            with unittest.mock.patch.object(host.os, "open", racing), self.assertRaisesRegex(ValueError, "no plain file"):
                host.Broker._audit_draft_file(self.broker, item, "src/a.rs", 1)
            self.assertEqual(pending, [])

    def test_only_proven_harm_sends_a_release_back_also_outside_the_requests(self):
        met = finding("guide")
        def judged(**extra):
            aid = self.make("t%d" % len(self.store.db.execute("SELECT id FROM audits").fetchall()), "docs/a.md")
            cid = self.store.snapshot(aid)["criteria"][0]["id"]
            self.store.record_verdict(aid, "pre", "auditor", "revise", [
                {**met, "criterion": cid}, {**finding("other", "not met", "Close the hole"), **extra}])
            return self.store.deploy_gate(aid)
        self.assertEqual(judged(harm="security", confidence="proven")["decision"], "revise")
        self.assertEqual(judged(harm="security")["decision"], "revise")
        suspected = judged(harm="security", confidence="suspected")
        self.assertEqual(suspected["decision"], "allow")
        self.assertIn("[other] Close the hole (security, suspected)", suspected["reason"])
        self.assertEqual(judged(harm="none")["decision"], "allow")
        for bad in ({"user_input_needed": True}, {"question": "Q?", "choices": ["a", "b"]}, {"confidence": "sure"}):
            with self.assertRaises(audit.AuditError):
                judged(harm="security", **bad)
        with self.assertRaisesRegex(audit.AuditError, "at least one of the user's requests"):
            self.store.record_verdict(self.aid, "pre", "a", "revise", [finding("other", "not met", "x")])

    def test_task_view_shows_only_the_auditors_own_task(self):
        from types import SimpleNamespace
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "Check")
        self.store.acknowledge_launch(launch["id"], "auditor-sess", "model-x")
        fake = SimpleNamespace(
            audit=self.store, administrator=lambda trusted: True,
            work={"k": {"audit_id": self.aid, "task_id": "task-a", "inputs_sha256": "digest-a"},
                  "o": {"audit_id": "other", "task_id": "task-b"}},
            jobs={"j1": {"job_id": "j1", "task_id": "task-a", "operation": "check", "status": "completed",
                         "created_at": 1, "log": "secret log"},
                  "j2": {"job_id": "j2", "task_id": "task-b", "operation": "check", "created_at": 2}},
            _audit_item=lambda audit_id: next((i for i in fake.work.values() if i.get("audit_id") == audit_id), None),
            _audit_diff=lambda audit_id, path=None: "+draft line", _report_request=lambda *_: None,
            _audit_files=lambda audit_id: [{"path": "src/a.rs", "added": 1, "removed": 0}],
        )
        fake._audit_task_view = types.MethodType(host.Broker._audit_task_view, fake)
        view = host.Broker.audit_request(fake, {}, {"action": "task_view", "session_id": "auditor-sess"}, {}, "w")
        self.assertEqual(view["task_id"], "task-a")
        self.assertEqual([job["job_id"] for job in view["jobs"]], ["j1"])
        self.assertNotIn("log", view["jobs"][0])
        # #472: without path the changed files with line counts, no diff text; with path that file's diff.
        self.assertEqual((view["files"], "diff" in view), ([{"path": "src/a.rs", "added": 1, "removed": 0}], False))
        fake._audit_diff_page = lambda audit_id, path, offset: host.Broker._audit_diff_page(fake, audit_id, path, offset)
        one = host.Broker.audit_request(fake, {}, {"action": "task_view", "session_id": "auditor-sess", "path": "src/a.rs"}, {}, "w")
        self.assertEqual(one["diff"], "+draft line")
        with self.assertRaisesRegex(PermissionError, "only for a launched auditor session"):
            host.Broker.audit_request(fake, {}, {"action": "task_view", "session_id": "builder-sess"}, {}, "w")

    def test_a_newer_revise_refuses_only_its_own_digest(self):
        finding = [{"criterion": "guide", "verdict": "not met", "evidence": "missing", "required_change": "Fix it",
                    "user_input_needed": False}]
        self.store.bind_inputs(self.aid, "digest-a")
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "revise", finding)
        self.assertTrue(self.store.bind_inputs(self.aid, "digest-b"))
        self.store.record_verdict(self.aid, "pre", "prebuild-auditor", "revise", finding)
        with self.assertRaisesRegex(audit.AuditError, "No changes since the send-back"):
            self.store.bind_inputs(self.aid, "digest-b")
        self.assertTrue(self.store.bind_inputs(self.aid, "digest-a"))

    def test_a_finished_job_drops_its_stored_progress_note(self):
        finished = {"status": "completed", "progress_note": "Promoting source..."}
        self.assertEqual(host.progress_note(finished), "Completed")
        running = {"status": "running", "progress_note": "Promoting source..."}
        self.assertEqual(host.progress_note(running), "Promoting source...")

    def test_a_local_operator_release_is_gated_like_any_other(self):
        job = {"audit_id": self.aid, "user_id": "t480"}
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, job))
        self.assertEqual(self.slept, 2)
        self.assertEqual(job["audit_gate"]["decision"], "allow")

    def test_audits_apply_to_app_builders_and_local_operators(self):
        self.assertTrue(host.Broker._audit_applies(self.broker, {"user_id": "admin"}))
        self.assertTrue(host.Broker._audit_applies(self.broker, {"user_id": "t480"}))

    def test_a_limit_that_passed_in_the_queue_applies_the_timeout_policy(self):
        self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=-1)
        job = {"audit_id": self.aid, "user_id": "t480", "audit_wait_until": 1}
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, job))
        self.assertEqual(self.slept, 0)

    def test_a_live_asset_release_waits_in_the_queue_until_the_verdict_or_its_limit(self):
        job = {"audit_id": self.aid, "operation": "ui_deploy", "audit_wait_until": time.time() + 60}
        self.assertIn("waits for the build audit", host.Broker._audit_queue_wait(self.broker, job))
        self.assertIsNone(host.Broker._audit_queue_wait(self.broker, dict(job, audit_wait_until=1)))
        self.assertIsNone(host.Broker._audit_queue_wait(self.broker, dict(job, operation="build_deploy")))
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        self.assertIsNone(host.Broker._audit_queue_wait(self.broker, job))

    def test_a_pass_taken_back_between_the_gates_read_and_its_save_holds_the_release(self):
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        job, read, reads = {"audit_id": self.aid, "status": "running"}, self.store.deploy_gate, []

        def gate(audit_id, **kwargs):
            answer = read(audit_id, **kwargs)
            reads.append(answer["decision"])
            if len(reads) == 1:  # the auditor's correction lands right after the gate read its pass
                self.store.record_verdict(self.aid, "pre", "auditor", "revise",
                                          [finding("guide", "not met", "add the index")], correction=True)
            return answer
        with unittest.mock.patch.object(self.store, "deploy_gate", gate):
            self.assertFalse(host.Broker._audit_deploy_allowed(self.broker, job))
        self.assertEqual(reads[:2], ["allow", "revise"])
        self.assertEqual((job["status"], job["audit_gate"]["deploy"]), ("failed", False))
        self.assertEqual(self.store.snapshot(self.aid)["state"], "revising")

    def test_only_a_passed_release_may_join_a_merged_build(self):
        job = {"audit_id": self.aid, "status": "queued", "operation": "build_deploy", "isolated": True,
               "check_evidence": {"status": "passed"}}
        self.broker.jobs = {"j": job}
        host.Broker._audit_mark_passed(self.broker)
        self.assertFalse(host.scheduler_module.merge_eligible(job))
        self.assertIn("audit has not passed", host.scheduler_module.merge_ineligible_reason(job))
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        host.Broker._audit_mark_passed(self.broker)
        self.assertTrue(host.scheduler_module.merge_eligible(job))
        self.assertIsNone(host.scheduler_module.merge_ineligible_reason(job))

    def revise(self, *harms):
        """One revise verdict whose findings name these harms (None: an auditor that names none)."""
        return self.store.record_verdict(self.aid, "pre", "auditor", "revise", [
            dict(finding("guide", "partly", "change %d" % n), **({"harm": h} if h else {})) for n, h in enumerate(harms)])

    def test_only_a_harmful_finding_sends_a_release_back(self):
        self.revise("none", "none")
        gate = self.store.deploy_gate(self.aid)
        self.assertTrue(gate["deploy"])
        self.assertIn("follow-ups", gate["reason"])
        self.assertIn("change 1", gate["reason"])
        for harms in (("none", "security"), (None,)):
            self.store.db.execute("UPDATE audits SET state='building'")
            self.revise(*harms)
            self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise", harms)
        with self.assertRaisesRegex(audit.AuditError, "harm must be one of"):
            self.revise("style")

    def test_a_release_sent_back_ends_at_once_and_keeps_its_queue_place(self):
        now = time.time()
        old = {"job_id": "old", "task_id": "t", "operation": "build_deploy", "created_at": now - 50, "status": "queued",
               "audit_id": self.aid}
        self.broker.jobs, self.broker.active_jobs = {"old": old}, set()
        place = lambda operation="build_deploy": {k: v for k, v in host.Broker._kept_place(self.broker, "t", operation).items() if k != "kept_place"}
        self.revise("security")
        self.assertEqual(place(), {})  # still queued
        host.Broker._audit_mark_passed(self.broker)
        self.assertEqual((old["status"], old["ended_by_audit"]), ("failed", True))
        self.assertIn("change 0", old["reason"])
        self.assertEqual(place(), {"queued_since": now - 50, "queue_key": now - 50})
        # A page release never lends its fast lane to a full build, nor loses it the other way round.
        self.assertEqual(place("ui_deploy")["queue_key"], now - 50 - host.scheduler_module.QUEUE_HOT_LEAD)
        # Sent back twice: still the first place, also after the user moved it.
        old.update(queue_key=5.0, queued_since=now - 500)
        self.assertEqual(place(), {"queue_key": 5.0, "queued_since": now - 500})
        # Its builder's cancel, a late finish or endless rounds lose it (its own failure: test_keep_place.py).
        for change in ({"status": "cancelled", "ended_by_audit": None}, {"status": "completed"},
                       {"finished_at": now - 4 * 3600 - 1}, {"queued_since": now - host.PLACE_LIMIT - 1}):
            self.broker.jobs = {"old": {**old, **change}}
            self.assertEqual(place(), {}, change)

    def test_only_the_audit_itself_marks_a_release_as_sent_back(self):
        job = {"audit_id": self.aid, "cancel_request": {"requested_at": 1}}
        host.Broker._audit_deploy_allowed(self.broker, job)
        self.assertFalse(job["ended_by_audit"])  # cancelled while its audit still held it
        self.revise("security")
        job = {"audit_id": self.aid}
        host.Broker._audit_deploy_allowed(self.broker, job)
        self.assertTrue(job["ended_by_audit"])

    def test_a_release_waiting_for_the_users_answer_waits_in_the_queue_however_long(self):
        broker, job = self.parked_broker()
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        job.update(operation="build_deploy", audit_wait_until=1, park_expires_at=1)
        host.Broker._resume_parked(broker, False)
        self.assertEqual((job["status"], broker.submitted), ("queued", []))
        self.assertNotIn("audit_resume", job)
        for operation in ("build_deploy", "ui_deploy"):
            self.assertIn("waits for the build audit", host.Broker._audit_queue_wait(broker, dict(job, operation=operation)))
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        self.assertIsNone(host.Broker._audit_queue_wait(broker, job))

    def real_skip(self):
        self.broker._audit_skip_unassigned = host.Broker._audit_skip_unassigned.__get__(self.broker)
        self.broker._audit_mark_passed = host.Broker._audit_mark_passed.__get__(self.broker)
        self.broker._audit_stages = lambda: {"prebuild": True, "postbuild": True, "second": True}

    def make(self, name, path):
        aid = self.store.create_audit(name, "s", None, [path], name)["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": name}], {})
        self.store.freeze_intent(aid, [{"id": "guide", "text": name}], "broker", "frozen")
        self.store.start_build(aid)
        return aid

    # R1a "auditor runs": one clock, retry delays, slots, start failures, mode and audits that work again.

    def failed_run(self, launch_id, reason="no connection"):
        self.store.acknowledge_launch(launch_id, "chat-" + launch_id, "model")
        return self.store.fail_launch(launch_id, reason)

    def retries(self):
        return [r for r in self.store.pending_launches(time.time() + 3600) if r["role"] == "prebuild"]

    def pending_page(self):
        return host.Broker.audit_request(self.broker, {"id": "x"}, {"action": "pending"}, ADMIN, "ws")

    def no_verdict_question(self, name):
        aid = self.make(name, "crates/modules/access/" + name + ".rs")
        self.store.record_timeout(aid, "pre", "agent-pre", reason="no connection")
        self.broker.work[name] = {"task_id": name, "audit_id": aid, "status": "open"}
        return aid

    # 12-29: the auditor of a release that compiles starts after its compile and tests, and ends with the release.

    def begin(self, inputs="d1", operation="build_deploy", **job):
        """One finish: the audit begins and its job is queued."""
        self.broker.work = {"k": {"task_id": "task-1", "audit_id": self.aid, "audit_for": "release", "status": "open"}}
        self.broker._audit_stages = lambda: {"prebuild": True}
        self.broker._audit_config = lambda: {"prebuild": "agent-pre"}
        self.broker._save = lambda job: None
        self.real_enqueue()
        with self.store.db:  # setUp starts the build without inputs; a real finish names them
            self.store.db.execute("UPDATE audits SET state='intent_frozen' WHERE id=? AND audited_inputs IS NULL", (self.aid,))
        host.Broker._audit_begin(self.broker, self.aid, inputs, ["v3/crates/modules/access/a.rs"], operation)
        job = {"job_id": "j" + str(len(self.broker.jobs)), "audit_id": self.aid, "operation": operation, "status": "running",
               "created_at": time.time(), "changed_paths": ["v3/crates/modules/access/a.rs"], **job}
        self.broker.jobs[job["job_id"]] = job
        return job

    def end(self, job, status="failed"):
        job.update(status=status, finished_at=time.time())
        self.broker._audit_end_stopped()

    def test_a_compiling_release_gets_its_auditor_after_the_tests(self):
        job = self.begin()
        self.assertEqual([], self.retries())
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual(("hold", audit.WAITS_BUILD), (gate["decision"], gate["reason"]))
        self.assertEqual([], self.store.sweep_timeouts(time.time() + 86400))  # its time has not started
        before = time.time()
        self.broker._audit_start_waiting(job)
        started = self.retries()
        self.assertEqual(1, len(started))
        self.assertGreaterEqual(started[0]["deadline_at"], before + 60)
        self.assertEqual(started[0]["deadline_at"], job["audit_wait_until"])
        self.broker._audit_start_waiting(job)
        self.assertEqual(1, len(self.retries()))

    def test_page_and_ability_releases_start_theirs_at_the_finish(self):
        for operation in ("ui_deploy", "plugin_deploy"):
            with self.subTest(operation):
                self.tearDown()  # setUp replaces time.sleep: undo it before preparing again
                self.setUp()
                self.begin(operation=operation)
                self.assertEqual(1, len(self.retries()))

    def test_a_message_sent_while_it_waited_reaches_the_auditor(self):
        job = self.begin()
        self.store.add_later_messages(self.aid, [{"id": "m9", "text": "leave the header alone", "at": time.time() + 5}])
        self.broker._audit_start_waiting(job)
        self.assertIn("leave the header alone", self.retries()[0]["message"])

    def test_a_failed_build_ends_the_auditor_and_the_same_change_is_judged_at_the_next_finish(self):
        job = self.begin()
        self.end(job)
        self.assertEqual([], self.store.open_prebuild_launches())
        again = self.begin()
        self.broker._audit_start_waiting(again)
        launch = self.retries()[0]
        self.store.acknowledge_launch(launch["id"], "chat-1", "model")
        self.assertEqual([], self.store.ended_chats())
        self.end(again, "cancelled")
        self.assertEqual(["chat-1"], self.store.ended_chats())
        self.assertEqual([], self.store.ended_chats(time.time() + audit.STOP_CHAT_SECONDS + 5))
        third = self.begin()
        self.assertEqual(["chat-1"], self.store.ended_chats())  # still stopped while the next build runs
        self.broker._audit_start_waiting(third)
        self.assertEqual([], self.store.ended_chats())
        self.assertEqual(("chat-1", "model"), tuple(self.retries()[0][k] for k in ("resume_session_id", "resume_model")))

    def test_a_queued_parked_or_new_release_keeps_its_auditor(self):
        first = self.begin()
        for status in ("queued", "parked", "running", "needs_decision"):
            first["status"] = status
            self.broker._audit_end_stopped()
            self.assertEqual(1, len(self.store.open_prebuild_launches()), status)
        self.end(first)
        first["finished_at"] -= 5
        self.begin(inputs="d2")
        self.broker.jobs.pop("j1")  # as between a launch and its job
        self.broker._audit_end_stopped()
        self.assertEqual(1, len(self.store.open_prebuild_launches()))

    def test_a_send_back_keeps_its_findings_when_the_fixed_release_fails_to_build(self):
        job = self.begin()
        self.broker._audit_start_waiting(job)
        self.store.record_verdict(self.aid, "pre", "agent-pre", "revise", [finding("guide", "not met", "Fix it")])
        self.end(job)
        self.end(self.begin(inputs="d2"))
        self.assertEqual("revising", self.store.snapshot(self.aid)["state"])
        self.assertEqual("revise", self.store.deploy_gate(self.aid)["decision"])

    def test_a_crashed_or_slow_auditor_is_not_resumed(self):
        for how in ("failed", "timed_out", "other agent"):
            with self.subTest(how):
                self.tearDown()  # setUp replaces time.sleep: undo it before preparing again
                self.setUp()
                launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
                self.store.acknowledge_launch(launch["id"], "chat-1", "model")
                if how == "failed":
                    self.store.fail_launch(launch["id"], "no connection")
                elif how == "timed_out":
                    self.store.sweep_timeouts(time.time() + 1000)
                    self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
                else:
                    self.store.finish_launches(self.aid, "prebuild", "superseded")
                    self.store.enqueue_launch(self.aid, "prebuild", "agent-new", "judge")
                self.assertNotIn("resume_session_id", self.retries()[-1])

    def test_a_failed_release_tried_again_opens_its_auditor_again(self):
        job = self.begin(audit_inputs="d1")
        self.end(job)
        job["status"] = "running"
        host.Broker._audit_start_job(self.broker, job)
        self.assertIsNotNone(self.store.waiting_for_build(self.aid))
        host.Broker._audit_start_job(self.broker, job)
        self.assertEqual(1, len(self.store.open_prebuild_launches()))

    def test_an_ended_release_is_not_audited_again_by_hand(self):
        self.end(self.begin())
        with self.assertRaisesRegex(ValueError, "release has ended"):
            host.Broker._audit_rerun(self.broker, self.broker.work["k"])

    def test_a_rerun_after_the_release_ended_lets_the_same_change_finish_again(self):
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        job = self.begin()
        self.broker._audit_start_waiting(job)
        self.store.sweep_timeouts(time.time() + 86400)
        self.assertEqual("awaiting_user", self.store.snapshot(self.aid)["state"])
        self.end(job, "cancelled")
        host.Broker._audit_rerun(self.broker, self.broker.work["k"])
        self.assertEqual(([], []), (self.store.cards(self.aid, "open"), self.store.open_prebuild_launches()))
        self.broker._audit_start_waiting(self.begin())
        self.assertEqual(1, len(self.retries()))

    def test_a_release_waiting_for_a_decision_has_not_ended(self):
        job = self.begin()
        for status, live in (("needs_decision", True), ("preparing_retry", True), ("failed", False)):
            job["status"] = status
            self.assertEqual(live, self.broker._audit_live_job(self.aid), status)

    def test_the_wait_for_a_free_auditor_starts_after_the_build(self):
        job = self.begin()
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET created_at=created_at-1200 WHERE audit_id=?", (self.aid,))
        before = time.time()
        self.broker._audit_start_waiting(job)
        row = self.store.db.execute("SELECT not_before FROM auditor_launches WHERE audit_id=? AND status='pending'", (self.aid,)).fetchone()
        self.assertGreaterEqual(row["not_before"], before)
        self.assertEqual(1, len(self.store.pending_launches()))  # offered at once

    def test_a_failed_auditor_of_an_ended_release_is_not_started_again(self):
        job = self.begin()
        self.broker._audit_start_waiting(job)
        launch = self.retries()[0]
        self.store.acknowledge_launch(launch["id"], "chat-1", "model")
        self.end(job)
        self.store.fail_launch(launch["id"], "crashed")
        self.assertEqual([], self.store.open_prebuild_launches())

    def test_the_brief_with_later_messages_is_written_before_the_lock(self):
        job, held = self.begin(), []
        self.store.add_later_messages(self.aid, [{"id": "m9", "text": "leave the header alone", "at": time.time() + 5}])
        real = self.broker._audit_message
        with mock.patch.object(self.broker, "_audit_message", lambda *a: (held.append(self.broker.lock._is_owned()), real(*a))[1]):
            self.broker._audit_start_waiting(job)
        self.assertEqual([False], held)

    def test_releases_waiting_together_get_their_verdict_before_the_build(self):
        job = self.begin(status="queued", isolated=True, evidence_choice={}, check_evidence={"status": "passed"})
        with mock.patch.dict(host.CONFIG["scheduler"], {"merge_queued_releases": True}):
            self.broker._audit_start_for_merge()
            self.assertEqual([], self.retries())
            self.broker.jobs["other"] = {**job, "job_id": "other", "audit_id": None}
            self.broker._audit_start_for_merge()
            self.assertEqual(1, len(self.retries()))

    def real_enqueue(self, paths=("v3/crates/modules/access/a.rs", "v3/docs/a.md")):
        broker = self.broker
        broker._audit_changes = lambda item: [(name, "a\n", "b\n") for name in paths]
        broker._audit_diff = lambda *a, **k: ""
        broker._audit_enqueue_launch = host.Broker._audit_enqueue_launch.__get__(broker)

    def test_retries_share_the_first_deadline_and_wait(self):
        first = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        before = time.time()
        self.failed_run(first["id"])
        self.assertEqual(self.store.pending_launches(), [])  # not yet due
        second = self.retries()[0]
        self.assertEqual(second["deadline_at"], first["deadline_at"])
        row = self.store.db.execute("SELECT not_before FROM auditor_launches WHERE id=?", (second["id"],)).fetchone()
        self.assertAlmostEqual(row[0], before + 60, delta=5)
        self.assertEqual([r["id"] for r in self.store.pending_launches(row[0])], [second["id"]])
        before = time.time()
        self.failed_run(second["id"])
        third = self.retries()[0]
        self.assertEqual(third["deadline_at"], first["deadline_at"])
        row = self.store.db.execute("SELECT not_before FROM auditor_launches WHERE id=?", (third["id"],)).fetchone()
        self.assertAlmostEqual(row[0], before + 300, delta=5)

    def test_a_retry_that_would_miss_the_deadline_settles_at_once(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=30)
        self.failed_run(launch["id"], "login expired")
        self.assertEqual(self.retries(), [])
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        verdict = self.store.verdicts(self.aid)[-1]
        self.assertTrue(verdict["timed_out"])
        self.assertIn("login expired", verdict["findings"][0]["evidence"])
        self.assertIn("not audited", self.store.deploy_gate(self.aid)["reason"])

    def test_a_launch_that_cannot_start_settles_at_once(self):
        high = self.make("high", "crates/modules/access/a.rs")
        for aid in (self.aid, high):
            launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
            self.store.fail_launch(launch["id"], "the auditor agent has no mode prebuild")
        self.assertEqual(self.retries(), [])
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])
        cards = self.store.cards(high, "open")
        self.assertEqual(len(cards), 1)
        self.assertIn("has no mode prebuild", cards[0]["question"])

    def test_an_earlier_finish_does_not_use_up_the_retries(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        for _ in range(audit.AUDITOR_RETRIES + 1):
            self.failed_run(launch["id"])
            launch = (self.retries() or [None])[0]
        self.assertIsNone(launch)
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        with self.store.db:
            self.store.db.execute("UPDATE audits SET audited_inputs='a' WHERE id=?", (self.aid,))
        self.assertTrue(self.store.bind_inputs(self.aid, "b"))
        settled = len(self.store.verdicts(self.aid))
        fresh = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=1000)
        before = time.time()
        self.failed_run(fresh["id"])
        retry = self.retries()
        self.assertEqual([r["deadline_at"] for r in retry], [fresh["deadline_at"]])
        row = self.store.db.execute("SELECT not_before FROM auditor_launches WHERE id=?", (retry[0]["id"],)).fetchone()
        self.assertAlmostEqual(row[0], before + 60, delta=5)
        self.assertEqual(len(self.store.verdicts(self.aid)), settled)  # nothing settled

    def test_a_report_retry_keeps_its_own_clock(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET created_at=created_at-100,deadline_at=deadline_at-100")
        self.store.acknowledge_launch(launch["id"], "chat-r", "model")
        self.store.fail_launch(launch["id"], "no connection", one_clock=False)
        retry = self.store.pending_launches()  # due at once
        self.assertEqual(len(retry), 1)
        self.assertAlmostEqual(retry[0]["deadline_at"], time.time() + 900, delta=5)
        row = self.store.db.execute("SELECT not_before FROM auditor_launches WHERE id=?", (retry[0]["id"],)).fetchone()
        self.assertIsNone(row[0])

    def test_a_launch_names_its_mode(self):
        pre = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        late = self.store.enqueue_launch(self.aid, "postbuild", "agent-post", "judge")
        self.assertEqual([pre["mode"], late["mode"]], ["prebuild", "postbuild"])
        with self.assertRaisesRegex(audit.AuditError, "unknown auditor role: second"):
            self.store.enqueue_launch(self.aid, "second", "agent-second", "judge")

    def test_three_blocking_auditors_run_at_once(self):
        ids = [self.make("s%d" % n, "crates/a.rs") for n in range(5)]
        for aid in ids:
            self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge")
        register = self.store.enqueue_launch(self.aid, "postbuild", "agent-post", "", kind="register")
        page = self.pending_page()["launches"]
        kinds = sorted(row["kind"] for row in page)
        self.assertEqual(kinds, ["launch"] * audit.BLOCKING_AUDITORS + ["register"])
        for row in [r for r in page if r["kind"] == "launch"][:2]:
            self.store.acknowledge_launch(row["id"], "chat-" + row["id"], "model")
        page = self.pending_page()["launches"]
        self.assertEqual(sorted(row["kind"] for row in page), ["launch", "register"])
        self.assertIn(register["id"], [row["id"] for row in page])

    def test_never_started_audits_do_not_pause(self):
        self.real_skip()
        ids = [self.make("n%d" % n, "crates/a.rs") for n in range(audit.AUDIT_PAUSE_FAILURES)]
        for aid in ids:
            self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        with self.store.db:  # the last poll before each deadline held it back: every place was taken
            self.store.db.execute("UPDATE auditor_launches SET deadline_at=deadline_at-1000")
            self.store.db.execute("UPDATE auditor_launches SET held_at=deadline_at")
        self.store.sweep_timeouts()
        rows = self.store.db.execute("SELECT DISTINCT auditor FROM verdicts WHERE audit_id IN (?,?,?)", ids).fetchall()
        self.assertEqual([row[0] for row in rows], [audit.NO_FREE_AUDITOR])
        self.assertTrue(all(self.store.deploy_gate(aid)["deploy"] for aid in ids))
        self.assertIn("no auditor was free in time", self.store.verdicts(ids[0])[-1]["findings"][0]["evidence"])
        self.assertIsNone(self.store.check_pause(0))
        # A retry after a crash that waits until the deadline is that crash's no verdict, not a missing place.
        crash = self.make("retry", "crates/a.rs")
        self.failed_run(self.store.enqueue_launch(crash, "prebuild", "agent-pre", "judge", timeout_seconds=900)["id"])
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET deadline_at=deadline_at-1000 WHERE audit_id=?", (crash,))
        self.store.sweep_timeouts()
        self.assertEqual(self.store.db.execute("SELECT auditor FROM verdicts WHERE audit_id=?", (crash,)).fetchone()[0],
                         "agent-pre")
        for n in range(audit.AUDIT_PAUSE_FAILURES - 1):
            self.store.record_timeout(self.make("c%d" % n, "crates/a.rs"), "pre", "agent-pre", "crashed")
        self.assertIsNotNone(self.store.check_pause(0))

    def expire(self, ids):
        with self.store.db:
            for aid in ids:
                self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE audit_id=? AND status IN "
                                      "('pending','launched')", (time.time() - 1, aid))

    def outage(self, prefix, poll):
        """AUDIT_PAUSE_FAILURES pre-build launches that never start: poll says whether the app polls in between."""
        ids = [self.make(prefix + "%d" % n, "crates/a.rs") for n in range(audit.AUDIT_PAUSE_FAILURES)]
        for aid in ids:
            self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        if poll:
            self.pending_page()  # handed out; the app never acknowledges
        self.expire(ids)
        return ids

    def no_free(self, ids):
        return [self.store.db.execute("SELECT auditor FROM verdicts WHERE audit_id=?", (aid,)).fetchone()[0] == audit.NO_FREE_AUDITOR
                for aid in ids]

    def test_an_app_that_never_polls_is_an_outage_that_pauses(self):
        self.real_skip()
        ids = self.outage("np", poll=False)
        self.store.sweep_timeouts()
        self.assertEqual(self.no_free(ids), [False] * len(ids))
        self.assertIn(audit.NOT_STARTED_REASON, self.store.verdicts(ids[0])[-1]["findings"][0]["evidence"])
        self.assertIsNotNone(self.store.check_pause(0))

    def test_handed_out_and_never_acknowledged_pauses_through_the_queue(self):
        self.real_skip()
        ids = self.outage("na", poll=True)
        offered = self.store.db.execute("SELECT COUNT(*) FROM auditor_launches WHERE offered_at IS NOT NULL").fetchone()[0]
        self.assertEqual(offered, len(ids))
        self.pending_page()  # the real path: the next poll sweeps them
        self.assertEqual(self.no_free(ids), [False] * len(ids))
        self.assertIsNotNone(self.store.check_pause(0))

    def test_only_a_launch_the_limit_really_kept_back_is_no_free_auditor(self):
        self.real_skip()
        busy = [self.make("busy%d" % n, "crates/a.rs") for n in range(audit.BLOCKING_AUDITORS)]
        for aid in busy:
            launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=9000)
            self.store.acknowledge_launch(launch["id"], "sess-" + aid, "m", "gpt", "agent-pre")
        # A late audit, report or register launch takes no place (finding 2).
        self.store.enqueue_launch(busy[0], "postbuild", "agent-post", "", kind="register")
        waiting = self.make("waiting", "crates/a.rs")
        self.store.enqueue_launch(waiting, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        page = self.pending_page()["launches"]
        self.assertNotIn(waiting, [row["audit_id"] for row in page])
        self.assertIn("register", [row["kind"] for row in page])
        self.expire([waiting])
        self.pending_page()
        self.assertEqual(self.no_free([waiting]), [True])
        self.assertIsNone(self.store.check_pause(0))

    def full_house(self, prefix):
        """Three pre-build auditors running and three waiting, held back at a poll."""
        busy = [self.make(prefix + "busy%d" % n, "crates/a.rs") for n in range(audit.BLOCKING_AUDITORS)]
        for aid in busy:
            launch = self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
            self.store.acknowledge_launch(launch["id"], "sess-" + aid, "m", "gpt", "agent-pre")
        waiting = [self.make(prefix + "wait%d" % n, "crates/a.rs") for n in range(audit.BLOCKING_AUDITORS)]
        for aid in waiting:
            self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        self.pending_page()
        return busy, waiting

    def test_held_then_no_poll_past_the_deadline_is_still_no_free_auditor(self):
        self.real_skip()
        busy, waiting = self.full_house("gap")
        # Held at 600 s, then no poll (a broker restart) until after the 900 s deadline; the running ones answer.
        for aid in busy:
            launch = self.store.db.execute("SELECT id FROM auditor_launches WHERE audit_id=?", (aid,)).fetchone()[0]
            self.store.record_verdict(aid, "pre", "agent-pre", "pass", [finding("guide")], launch_id=launch)
        self.expire(waiting)
        self.store.sweep_timeouts()
        self.assertEqual(self.no_free(waiting), [True] * len(waiting))
        self.assertIsNone(self.store.check_pause(0))

    def test_held_then_handed_out_well_before_the_deadline_counts(self):
        self.real_skip()
        aid = self.make("early-offer", "crates/a.rs")
        self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        row = self.store.db.execute("SELECT id,deadline_at FROM auditor_launches WHERE audit_id=?", (aid,)).fetchone()
        self.store.mark_handout([], [row[0]], now=row[1] - 800)
        self.store.mark_handout([row[0]], [], now=row[1] - 600)  # a place came free with time left; never acknowledged
        self.store.sweep_timeouts(now=row[1] + 1)
        self.assertEqual(self.no_free([aid]), [False])

    def test_first_offered_just_before_the_deadline_after_being_held_is_no_free_auditor(self):
        self.real_skip()
        aid = self.make("late-offer", "crates/a.rs")
        self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        row = self.store.db.execute("SELECT id,deadline_at FROM auditor_launches WHERE audit_id=?", (aid,)).fetchone()
        self.store.mark_handout([], [row[0]], now=row[1] - 600)
        self.store.mark_handout([row[0]], [], now=row[1] - 30)  # a place came free 30 s before the deadline
        self.expire([aid])
        self.store.sweep_timeouts()
        self.assertEqual(self.no_free([aid]), [True])

    def test_a_dead_app_with_a_full_house_still_pauses(self):
        self.real_skip()
        busy, waiting = self.full_house("dead")
        self.expire(busy + waiting)  # the app never answers again
        self.store.sweep_timeouts()
        self.assertEqual(self.no_free(busy), [False] * len(busy))  # the three running ones count
        self.assertEqual(self.no_free(waiting), [True] * len(waiting))
        self.assertIsNotNone(self.store.check_pause(0))

    def test_a_launch_handed_out_early_then_held_counts(self):
        self.real_skip()
        aid = self.make("offered", "crates/a.rs")
        self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        row = self.store.db.execute("SELECT id,deadline_at FROM auditor_launches WHERE audit_id=?", (aid,)).fetchone()
        self.store.mark_handout([row[0]], [], now=row[1] - 800)  # handed out early: the app had its chance
        self.store.mark_handout([], [row[0]], now=row[1] - 10)
        self.store.sweep_timeouts(now=row[1] + 1)
        self.assertEqual(self.no_free([aid]), [False])

    def test_held_once_before_the_app_died_is_no_free_but_later_releases_pause(self):
        # Accepted (decisions.txt): the one held early is NO_FREE_AUDITOR; releases after the app died are never
        # held, so they count and start the pause.
        self.real_skip()
        early = self.make("early", "crates/a.rs")
        self.store.enqueue_launch(early, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        row = self.store.db.execute("SELECT id FROM auditor_launches WHERE audit_id=?", (early,)).fetchone()
        self.store.mark_handout([], [row[0]])
        later = self.outage("after", poll=False)
        self.expire([early])
        self.store.sweep_timeouts()
        self.assertEqual(self.no_free([early]), [True])
        self.assertEqual(self.no_free(later), [False] * len(later))
        self.assertIsNotNone(self.store.check_pause(0))

    def test_a_running_late_or_post_build_auditor_takes_no_place(self):
        others = [self.make("other%d" % n, "crates/a.rs") for n in range(audit.BLOCKING_AUDITORS)]
        for aid in others:
            launch = self.store.enqueue_launch(aid, "postbuild", "agent-post", "judge", timeout_seconds=9000)
            self.store.acknowledge_launch(launch["id"], "sess-" + aid, "m", "gpt", "agent-post")
        waiting = self.make("still-free", "crates/a.rs")
        self.store.enqueue_launch(waiting, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        self.assertIn(waiting, [row["audit_id"] for row in self.pending_page()["launches"]])

    def test_three_outages_through_the_queue_start_the_pause(self):
        self.real_skip()
        self.assertIsNone(self.store.check_pause(0))
        for n in range(3):
            self.outage("o%d-" % n, poll=True)
            self.pending_page()
        self.assertIsNotNone(self.store.check_pause(0))

    def test_audits_that_work_again_run_the_unanswered_ones(self):
        self.real_enqueue()
        waiting = [self.no_verdict_question("u%d" % n) for n in range(2)]
        exhausted = self.no_verdict_question("worn")
        for _ in range(audit.AUDIT_RERUNS):
            self.store.reopen_unanswered(exhausted)
            self.store.record_timeout(exhausted, "pre", "agent-pre", reason="no connection")
        asked = self.make("asked", "crates/modules/access/asked.rs")
        self.store.record_verdict(asked, "pre", "agent-pre", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        self.broker.work["asked"] = {"task_id": "asked", "audit_id": asked, "status": "open"}
        self.pending_page()
        self.assertEqual(self.store.open_launch_count(), 0)  # nobody answered yet
        self.broker._audit_answered = True  # set by a real pre-build verdict (action verdict)
        self.pending_page()
        states = [self.store.snapshot(aid)["state"] for aid in waiting]
        self.assertEqual(sorted(states), ["awaiting_user", "building"])
        rerun = self.store.pending_launches()[0]
        self.assertIn("docs/a.md", rerun["message"])  # every changed path, not only the sensitive tier files
        self.pending_page()
        self.assertEqual([self.store.snapshot(aid)["state"] for aid in waiting], ["building", "building"])
        self.assertEqual([self.store.cards(aid, "open") for aid in waiting], [[], []])
        self.pending_page()
        self.assertEqual(self.store.snapshot(exhausted)["state"], "awaiting_user")
        self.assertEqual(len(self.store.cards(asked, "open")), 1)
        self.assertFalse(self.broker._audit_answered)
        # A full line of auditors: nothing more starts.
        late = self.no_verdict_question("late")
        self.store.enqueue_launch(self.make("busy", "crates/a.rs"), "prebuild", "agent-pre", "judge")
        self.broker._audit_answered = True
        self.assertGreaterEqual(self.store.open_launch_count(), audit.BLOCKING_AUDITORS)
        self.pending_page()
        self.assertEqual(self.store.snapshot(late)["state"], "awaiting_user")

    def test_a_verdict_lets_audits_work_again(self):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        self.store.acknowledge_launch(launch["id"], "sess-v", "model")
        self.broker._audit_confirm_pass = lambda *a: None
        host.Broker.audit_request(self.broker, {"id": "x"}, {"action": "verdict", "session_id": "sess-v",
                                  "verdict": "revise", "findings": [finding("guide", "not met", "add the index")]},
                                  ADMIN, "ws")
        self.assertTrue(self.broker._audit_answered)

    def test_a_failing_rerun_never_stops_the_pending_page(self):
        aid = self.no_verdict_question("boom")
        other = self.store.enqueue_launch(self.make("other", "crates/a.rs"), "prebuild", "agent-pre", "judge")
        calls = []

        def boom(item):
            calls.append(item["audit_id"])
            raise RuntimeError("draft unreadable")
        self.broker._audit_rerun = boom
        self.broker._audit_answered = True
        self.assertEqual([r["id"] for r in self.pending_page()["launches"]], [other["id"]])
        self.assertEqual([r["id"] for r in self.pending_page()["launches"]], [other["id"]])
        self.assertEqual(calls, [aid])  # not repeated on the next poll
        self.assertFalse(self.broker._audit_answered)

    def test_a_due_retry_comes_before_a_newer_finish(self):
        first = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=600)
        newer = self.store.enqueue_launch(self.make("newer", "crates/a.rs"), "prebuild", "agent-pre", "judge",
                                          timeout_seconds=900)
        self.failed_run(first["id"])  # the retry is created after `newer` but keeps the earlier deadline
        due = self.store.pending_launches(time.time() + 61)
        self.assertEqual([r["audit_id"] for r in due], [self.aid, newer["audit_id"]])

    def test_a_rerun_gives_its_waiting_release_a_new_limit(self):
        self.real_enqueue()
        aid = self.no_verdict_question("wait")
        job = {"job_id": "j", "audit_id": aid, "status": "queued", "operation": "plugin_deploy", "audit_wait_until": 1}
        self.broker.jobs = {"j": job}
        self.broker._audit_skip_unassigned = lambda audit_id: None
        host.Broker._audit_rerun(self.broker, self.broker.work["wait"])
        launch = self.store.pending_launches()[0]
        self.assertEqual(job["audit_wait_until"], launch["deadline_at"])
        self.assertIn("waits for the build audit", host.Broker._audit_queue_wait(self.broker, job))

    def test_a_limit_that_passed_becomes_a_question_before_the_start(self):
        self.real_skip()
        aid = self.make("hot", "crates/modules/access/hot.rs")
        job = {"job_id": "h", "audit_id": aid, "status": "queued", "operation": "plugin_deploy"}
        self.broker.jobs, self.broker.active_jobs = {"h": job}, set()
        self.store.enqueue_launch(aid, "prebuild", "agent-pre", "judge", timeout_seconds=900)
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET deadline_at=deadline_at-1000")
        self.broker._audit_mark_passed()
        self.assertEqual(len(self.store.cards(aid, "open")), 1)
        self.assertEqual(job["status"], "queued")
        self.assertFalse(job["audit_passed"])

    def test_an_older_database_gains_the_new_column(self):
        path = Path(self.temp.name) / "old.db"
        old = audit.AuditStore(path)
        aid = old.create_audit("old", "s", None, ["docs/a.md"], "old")["id"]
        launch = old.enqueue_launch(aid, "prebuild", "agent-pre", "judge")
        with old.db:
            old.db.execute("ALTER TABLE auditor_launches DROP COLUMN not_before")
        old.close()
        store = audit.AuditStore(path)
        self.addCleanup(store.close)
        columns = {row[1] for row in store.db.execute("PRAGMA table_info(auditor_launches)")}
        self.assertIn("not_before", columns)
        self.assertEqual(store.launch_view(launch["id"])["status"], "pending")
        self.assertEqual([r["id"] for r in store.pending_launches()], [launch["id"]])

    # R1b: finishing again, parked releases with a question, abandoning, the fingerprint's files.

    def asked_audit(self, kind):
        """An audit of self.broker's task that waits for the user with a question of this kind."""
        aid = self.make(kind, "crates/modules/access/" + kind + ".rs" if kind == "no verdict" else "crates/a.rs")
        with self.store.db:
            self.store.db.execute("UPDATE audits SET audited_inputs='in-1' WHERE id=?", (aid,))
        if kind == "ask":
            self.store.record_verdict(aid, "pre", "auditor", "ask", [
                dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        elif kind == "no verdict":
            self.store.record_timeout(aid, "pre", "auditor", reason="crashed")
        else:
            for n in range(audit.SEND_BACKS_BEFORE_USER):
                self.store.record_verdict(aid, "pre", "auditor", "revise", [finding("guide", "not met", "fix")],
                                          launch_id="l%d" % n)
        self.assertEqual(self.store.snapshot(aid)["state"], "awaiting_user")
        return aid

    def test_finishing_a_changed_draft_closes_its_questions(self):
        started = []
        self.broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: started.append((aid, role))
        for kind in ("ask", "no verdict", "finding"):
            aid = self.asked_audit(kind)
            host.Broker._audit_begin(self.broker, aid, "in-2", ["crates/a.rs"], "build_deploy")
            self.assertEqual(started[-1], (aid, "prebuild"), kind)
            closed = self.store.cards(aid)
            self.assertEqual([c["outcome"]["text"] for c in closed], [audit.TEXT_CHANGED], kind)
            self.store.record_verdict(aid, "pre", "auditor", "pass", [finding("guide")])
            self.assertTrue(self.store.deploy_gate(aid)["deploy"], kind)

    def test_an_unassigned_auditor_frees_a_release_held_by_a_finding_question(self):
        self.real_skip()
        aid = self.asked_audit("finding")
        self.broker._audit_stages = lambda: {"prebuild": False, "postbuild": True, "second": True}
        self.broker._audit_skip_unassigned(aid)
        self.assertEqual([c["outcome"]["text"] for c in self.store.cards(aid)], [audit.TEXT_OFF])
        self.assertTrue(self.store.deploy_gate(aid)["deploy"])

    def live_release_files(self):
        """A release with one Rust file, one live file and another release's file, as {path: (mode, bytes)}."""
        rust = "\n".join("let line_%d = %d;" % (n, n) for n in range(40)) + "\n"
        return {"v3/live-files.json": (0o644, json.dumps({"version": 1, "files": ["config/x.json"]}).encode()),
                "v3/src/a.rs": (0o644, rust.encode()), "v3/config/x.json": (0o644, b'{"a": 1}\n'),
                "v3/src/other.rs": (0o644, b"other\n")}

    def resumed_live_task(self, live_edit):
        """A parked job of a task that changed a.rs and its live file; another release changed other.rs since.
        live_edit is the live file in the rebased candidate. Returns (broker, job, started launches)."""
        valid = lambda blob: ("digest", 1)
        patch = unittest.mock.patch.object(host, "context_digest", valid)
        patch.start()
        self.addCleanup(patch.stop)
        arc = lambda files: host.release.archive(files, valid)
        base = self.live_release_files()
        task = dict(base, **{"v3/src/a.rs": (0o644, base["v3/src/a.rs"][1].replace(b"line_20 = 20", b"line_20 = 99")),
                             "v3/config/x.json": (0o644, b'{"a": 2}\n')})
        live = dict(base, **{"v3/src/other.rs": (0o644, b"moved\n")})
        rebased = dict(live, **{"v3/src/a.rs": task["v3/src/a.rs"], "v3/config/x.json": (0o644, live_edit)})
        broker = self.broker
        broker.state = Path(self.temp.name)
        (broker.state / "job-1").mkdir()
        (broker.state / "job-1" / "base.tar").write_bytes(arc(base))
        (broker.state / "job-1" / "task.tar").write_bytes(arc(task))
        broker._change_files, broker._start_inputs = host.Broker._change_files, host.Broker._start_inputs  # static
        for name in ("_change_of", "_resume_change"):
            setattr(broker, name, getattr(host.Broker, name).__get__(broker))
        finished = broker._change_of(arc(base), arc(task))  # the finish's value
        with self.store.db:
            self.store.db.execute("UPDATE audits SET audited_inputs=? WHERE id=?", (finished, self.aid))
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        broker._current_release_blob = broker._checkout_live = lambda: arc(live)
        broker._rebase_after_ui = lambda job, blob, tested_runtime=False: arc(rebased)
        started = []
        broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: started.append(aid)
        broker._park_job = lambda job, gate: job.update(status="parked")
        job = {"job_id": "job-1", "audit_id": self.aid, "base_inputs_sha256": "old", "inputs_sha256": "rebased",
               "changed_paths": ["v3/src/a.rs"]}
        return broker, job, started

    def rebuilt(self, live_edit):
        """A release that builds again on source another release moved (_audit_rebuilt); returns (job, started launches)."""
        broker, job, started = self.resumed_live_task(live_edit)
        job.update(audit_inputs=self.store._audit(self.aid)["audited_inputs"], audit_passed=True, operation="build_deploy")
        broker._audit_gate = lambda audit_id: self.store.deploy_gate(audit_id)
        host.Broker._audit_rebuilt(broker, job, broker._rebase_after_ui(job, b""))
        return job, started

    def test_a_rebuild_with_the_same_change_keeps_its_verdict(self):
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        job, started = self.rebuilt(b'{"a": 2}\n')  # only other.rs moved
        self.assertEqual(([], True), (started, job["audit_passed"]))
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])

    def test_a_rebuild_whose_own_change_differs_is_audited_again(self):
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        before = self.store._audit(self.aid)["audited_inputs"]
        job, started = self.rebuilt(b'{"a": 3}\n')
        self.assertEqual([self.aid], started)
        self.assertFalse(self.store.deploy_gate(self.aid)["deploy"])  # it cannot go live on the earlier verdict
        self.assertNotIn("audit_passed", job)
        self.assertNotEqual(before, job["audit_inputs"])
        self.assertEqual(job["audit_inputs"], self.store._audit(self.aid)["audited_inputs"])

    def answered(self, live_edit):
        """The user let this release go on ("Proceed anyway"); then it builds again on moved source."""
        self.aid = self.asked_audit("finding")
        card, = self.store.cards(self.aid, "open")
        self.store.answer_card(card["id"], {"choice": "Proceed anyway"}, "builder")
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])
        return self.rebuilt(live_edit)[1]

    def test_the_users_answer_holds_for_a_rebuild_with_the_same_change(self):
        self.assertEqual([], self.answered(b'{"a": 2}\n'))
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])

    def test_the_users_answer_does_not_cover_a_rebuild_whose_own_change_differs(self):
        started = self.answered(b'{"a": 3}\n')
        self.assertEqual([self.aid], started)
        self.assertFalse(self.store.deploy_gate(self.aid)["deploy"])

    def test_a_rebased_resume_with_live_files_needs_no_new_audit(self):
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        broker, job, started = self.resumed_live_task(b'{"a": 2}\n')
        self.assertTrue(host.Broker._rebase_resumed(broker, job, b"built")[1])
        self.assertEqual(started, [])

    def test_a_rebased_resume_whose_live_file_changed_is_audited_again(self):
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        broker, job, started = self.resumed_live_task(b'{"a": 3}\n')
        self.assertFalse(host.Broker._rebase_resumed(broker, job, b"built")[1])
        self.assertEqual((started, job["status"]), ([self.aid], "parked"))

    def test_the_finish_finds_the_fingerprint_worked_out_before_the_lock(self):
        valid = lambda blob: ("digest", 1)
        files = self.live_release_files()
        base = host.release.archive(files, valid)
        task = host.release.archive(dict(files, **{"v3/src/other.rs": (0o644, b"changed\n")}), valid)
        tree = Path(self.temp.name) / "tree"
        tree.mkdir()
        (tree / "baseline.tar").write_bytes(base)
        broker = self.broker
        broker.work = {"k": {"task_id": "task-1", "status": "open", "user_id": "builder", "workspace": "w",
                             "workspace_path": str(tree / "v3")}}
        broker._change_files, broker._start_inputs = host.Broker._change_files, host.Broker._start_inputs  # static
        broker._change_of = host.Broker._change_of.__get__(broker)
        request = {"name": "build_work", "arguments": {"action": "finish", "task_id": "task-1"},
                   "trusted": {"user_id": "builder"}, "workspace": "w"}
        with unittest.mock.patch.object(host, "context_digest", valid), \
                unittest.mock.patch.object(host.release, "snapshot", lambda *a: task):
            host.Broker._change_ahead(broker, request)
            with unittest.mock.patch.object(host.audit_sibling(), "change_fingerprint",
                                            side_effect=AssertionError("worked out again under the lock")):
                value = broker._change_of(base, task)
        self.assertTrue(value.startswith("chg1:"))

    def test_finishing_an_unchanged_draft_keeps_the_question(self):
        aid = self.asked_audit("finding")
        with self.assertRaisesRegex(ValueError, "holds this job in state awaiting_user; answer its open question"):
            host.Broker._audit_begin(self.broker, aid, "in-1", ["crates/a.rs"], "build_deploy")
        self.assertEqual(len(self.store.cards(aid, "open")), 1)

    def test_a_parked_release_with_a_question_returns_to_the_queue_at_once(self):
        broker, job = self.parked_broker()
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        job["park_expires_at"] = time.time() + 600
        host.Broker._resume_parked(broker, False)
        self.assertEqual((job["status"], job["rebuild_on_resume"]), ("queued", audit.TEXT_REBUILD))

    def test_a_pause_never_releases_a_sent_back_draft(self):
        self.real_skip()
        with self.store.db:
            self.store.db.execute("UPDATE audits SET audited_inputs='in-1' WHERE id=?", (self.aid,))
        self.revise("security")
        for n in range(audit.AUDIT_PAUSE_FAILURES):
            self.store.record_timeout(self.make("f%d" % n, "crates/a.rs"), "pre", "agent-pre", "no connection")
        self.store.check_pause(0)
        self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "second look")  # running on the same draft
        self.broker._audit_skip_unassigned(self.aid)
        self.assertEqual(self.store.snapshot(self.aid)["state"], "revising")
        self.store.finish_launches(self.aid, "prebuild")
        self.assertTrue(self.store.bind_inputs(self.aid, "in-2"))  # a changed draft may pass during the pause
        self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        self.broker._audit_skip_unassigned(self.aid)
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])

    def test_an_abandoned_task_closes_its_audit(self):
        card = self.store.open_card(self.aid, "guide", "pre", "Which way?", ["A", "B"])
        broker = self.broker
        broker._save_work, broker._lifecycle, broker.scheduler = lambda: None, unittest.mock.Mock, unittest.mock.Mock()
        item = {"task_id": "task-1", "audit_id": self.aid, "key": "k"}
        host.Broker.mark_abandoned(broker, item)
        self.assertEqual(self.store.snapshot(self.aid)["state"], "complete")
        self.assertEqual(self.store.card(card["id"])["outcome"]["text"], audit.TEXT_ABANDONED)

    def test_the_docs_index_and_inspection_files_never_count(self):
        files = {"v3/src/a.rs": (0o644, b"a"), host.docs_index.INDEX_PATH: (0o644, b"index"),
                 host.release.INSPECTION_CONTEXT[0] + "/admin.db": (0o644, b"db")}
        changed = {name: (mode, body + b"!") for name, (mode, body) in files.items()}
        valid = lambda blob: ("digest", 1)  # these small archives lack the inputs a real snapshot needs
        base, task = (host.release.archive(f, valid) for f in (files, changed))
        with unittest.mock.patch.object(host, "context_digest", valid):
            self.assertEqual([row[0] for row in host.Broker._change_files(base, task)], ["v3/src/a.rs"])
            self.assertEqual(host.Broker._change_files(base, task, {"v3/other.rs"}), [])

    def test_an_unreadable_draft_never_equals_itself(self):
        item = {"workspace_path": str(Path(self.temp.name) / "missing" / "v3")}
        values = [host.Broker._draft_change(self.broker, item) for _ in range(2)]
        self.assertTrue(all(v.startswith("chg1:unreadable:") for v in values))
        self.assertNotEqual(*values)

    def test_a_sent_back_parked_release_ends_with_its_findings(self):
        def rebase(job, blob, tested_runtime=False):
            return b"rebased"
        broker, job = self.resumed_broker(rebase)
        broker.audit.deploy_gate.return_value = {"deploy": False, "decision": "revise", "reason": "fix it"}
        with unittest.mock.patch.object(host, "context_digest", return_value=("new",)):
            self.assertEqual(host.Broker._rebase_resumed(broker, job, b"built"), (b"rebased", True))
        broker.audit.bind_inputs.assert_not_called()
        gate_job = {"audit_id": self.aid}
        self.revise("security")
        host.Broker._audit_deploy_allowed(self.broker, gate_job)
        self.assertTrue(gate_job["ended_by_audit"])

    def test_audits_that_keep_failing_stop_holding_releases_but_not_security_changes(self):
        self.real_skip()
        for n in range(audit.AUDIT_PAUSE_FAILURES - 1):
            self.store.record_timeout(self.make("f%d" % n, "crates/a.rs"), "pre", "agent-pre", "no connection")
        secure = self.make("secure", "crates/modules/access/a.rs")
        self.broker.jobs = {a: {"audit_id": a, "status": "queued"} for a in (self.aid, secure)}
        self.broker._audit_mark_passed()
        self.assertFalse(self.broker.jobs[self.aid]["audit_passed"])
        self.store.record_timeout(self.make("last", "crates/a.rs"), "pre", "agent-pre", "no connection")
        self.broker._audit_mark_passed()
        self.assertTrue(self.broker.jobs[self.aid]["audit_passed"])
        self.assertRegex(self.store.deploy_gate(self.aid)["reason"], "not audited.*paused")
        self.assertFalse(self.broker.jobs[secure]["audit_passed"])
        incident = next(iter(host.Broker._audit_incidents(self.broker, time.time()).values()))
        self.assertEqual((incident["rule"], incident["waiting_on_user"]), ("audit_paused", True))
        # It ends by itself; its own unjudged releases and the old failures never start the next one.
        later = time.time() + audit.AUDIT_PAUSE_SECONDS + 1
        self.assertIsNone(self.store.pause(later))
        self.assertIsNone(self.store.check_pause(0, later))

    def test_overdue_audits_pause_but_slow_healthy_ones_never_do(self):
        self.real_skip()
        ids = [self.make("w%d" % n, "crates/a.rs") for n in range(audit.AUDIT_PAUSE_WAITING)]
        self.broker.jobs = {a: {"audit_id": a, "status": "queued"} for a in ids}
        launches = [self.store.enqueue_launch(a, "prebuild", "agent-pre", "judge", timeout_seconds=900) for a in ids]
        self.store.db.execute("UPDATE audits SET updated_at=updated_at-890")
        self.store.db.execute("UPDATE auditor_launches SET created_at=created_at-890,deadline_at=deadline_at-890")
        self.broker._audit_mark_passed()
        self.assertIsNone(self.store.pause())  # long, but each within its own deadline
        for launch in launches:  # each run failed with 10 s left: a retry would start too late, so it settles at once
            self.store.acknowledge_launch(launch["id"], "chat-" + launch["id"], "model")
            self.store.fail_launch(launch["id"], "no connection")
        self.broker._audit_mark_passed()
        self.assertIn("ended without a verdict", self.store.pause()["reason"])
        self.assertTrue(all(job["audit_passed"] for job in self.broker.jobs.values()))
        fresh = audit.AuditStore(Path(self.temp.name) / "waiting.db")
        self.addCleanup(fresh.close)
        self.assertIn("past their audits' deadlines", fresh.check_pause(audit.AUDIT_PAUSE_WAITING)["reason"])

    def install_broker(self):
        broker = self.broker
        self.item = {"task_id": "task-1", "user_id": "t480", "status": "open", "summary": "Fix the broker",
                     "workspace_path": self.temp.name + "/tree/v3", "workspace": "w"}
        broker.work, broker.launched = {"k": self.item}, []
        broker._save_work = lambda: None
        broker._audit_applies = lambda item: True
        broker._audit_stages = lambda: {"prebuild": True}
        broker._audit_changes = lambda item: [("v3/build-service/host.py", "a", "b")]
        broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: broker.launched.append(self.store.enqueue_launch(
            aid, role, "agent-pre", "judge"))
        for name in ("_audit_open", "_audit_begin"):
            setattr(broker, name, getattr(host.Broker, name).__get__(broker))
        self.inputs = "a" * 64
        (Path(self.temp.name) / "tree").mkdir(exist_ok=True)
        (Path(self.temp.name) / "tree" / "baseline.tar").write_bytes(b"")
        broker._tree_snapshot = lambda tree: b""
        broker._change_of = lambda *a: self.inputs
        return lambda: host.Broker._audit_install_gate(
            broker, {"action": "install_gate", "task_id": "task-1"}, {"local_caller": True})

    def test_a_broker_install_is_judged_before_it_goes_live(self):
        self.store.supersede(self.aid)
        gate = self.install_broker()
        self.assertEqual([gate()["decision"], gate()["decision"]], ["hold", "hold"])
        self.assertIn("install_asked_at", self.item)  # #790: its draft is not rewritten while the install is asked for
        self.assertEqual(len(self.broker.launched), 1)
        aid = self.item["audit_id"]
        self.store.record_verdict(aid, "pre", "auditor", "revise", [finding("request-u1", "not met", "keep the lock")])
        self.store.finish_launches(aid, "prebuild")
        self.assertEqual(gate()["decision"], "revise")
        self.assertIn("keep the lock", gate()["reason"])
        self.assertNotIn("install_asked_at", self.item)  # sent back: that install ended
        self.inputs = "b" * 64  # the fix
        self.assertEqual(gate()["decision"], "hold")
        self.assertEqual(len(self.broker.launched), 2)
        self.store.record_verdict(aid, "pre", "auditor", "pass", [finding("request-u1")])
        self.store.finish_launches(aid, "prebuild")
        self.assertEqual(gate()["decision"], "allow")
        # Its release keeps that verdict, and the gate is the local operator's alone.
        self.broker._audit_begin(aid, self.inputs, [], "host_service_deploy")
        self.assertEqual(self.store.snapshot(aid)["prebuild_verdict"], "pass")
        with self.assertRaises(PermissionError):
            host.Broker._audit_install_gate(self.broker, {"action": "install_gate", "task_id": "task-1"}, {})

    def test_an_install_goes_ahead_while_no_prebuild_auditor_is_assigned(self):
        gate = self.install_broker()
        self.broker._audit_stages = lambda: {"prebuild": False}
        self.assertEqual(gate()["decision"], "allow")
        self.assertNotIn("audit_id", self.item)

    def test_a_second_audit_names_what_was_asked_and_what_changed(self):
        broker, files = self.broker, [("v3/a.rs", "", "1"), ("v3/b.rs", "", "1")]
        item = {"task_id": "task-1", "audit_id": self.aid}
        broker.work = {"k": item}
        broker._audit_changes = lambda _item: files
        broker._audit_diff = lambda *_: ""
        send = lambda: host.Broker._audit_enqueue_launch(broker, self.aid, "prebuild", ["v3/a.rs", "v3/b.rs"])["message"]
        self.assertNotIn("Second look", send())
        self.revise("security")
        item["audit_judged"] = item.pop("audit_sent")  # as the verdict action does
        self.store.finish_launches(self.aid, "prebuild")
        files[1] = ("v3/b.rs", "", "2")
        text = send()
        self.assertIn("Second look", text)
        self.assertIn("Required change: change 0", text)
        self.assertIn("Files changed since: b.rs.", text)

    def test_the_brief_reads_the_draft_once_and_says_the_same(self):
        """#563 (12-25): the changed files and the diff each read the whole draft again under the broker lock."""
        broker, draft = self.broker, Path(self.temp.name) / "draft"
        import test_admin_build
        for name, (mode, data) in host.release.entries(test_admin_build.context(), host.context_digest).items():
            (draft / name).parent.mkdir(parents=True, exist_ok=True)
            (draft / name).write_bytes(data)
        (draft / "v3" / "src").mkdir(parents=True, exist_ok=True)
        for name, text in (("a.rs", "one\ntwo\n"), ("b.rs", "same\n"), ("gone.rs", "old\n"), ("long.rs", "x\n")):
            (draft / "v3" / "src" / name).write_text(text)
        (draft / "baseline.tar").write_bytes(host.release.snapshot(draft, host.TASK_CONTEXT, host.context_digest))
        (draft / "v3" / "src" / "a.rs").write_text("one\n2 \u00e9\n")
        (draft / "v3" / "src" / "new.rs").write_text("fn new() {}\n")
        (draft / "v3" / "src" / "long.rs").write_text("line of text\n" * 20000)
        (draft / "v3" / "src" / "gone.rs").unlink()
        item = {"task_id": "task-1", "audit_id": self.aid, "workspace_path": str(draft / "v3")}
        broker.work, sent, reads = {"k": item}, [], []
        for name in ("_audit_changes", "_audit_diff", "_tree_snapshot"):
            setattr(broker, name, getattr(host.Broker, name).__get__(broker))
        broker._audit_compare = host.Broker._audit_compare
        read = host.release.snapshot
        def launch(*args, **kwargs):
            sent.append((args, kwargs, dict(item["audit_sent"])))
            return {"deadline_at": 0}
        def twice(audit_id, path=None, item=None, changes=None):  # as before 12-25: the diff reads the draft itself
            return host.Broker._audit_diff(broker, audit_id, path, item)
        for paths in (["v3/src/a.rs"], []):
            sent.clear()
            with unittest.mock.patch.object(self.store, "enqueue_launch", launch), \
                    unittest.mock.patch.object(host.release, "snapshot", lambda *a: reads.append(1) or read(*a)):
                reads.clear()
                host.Broker._audit_enqueue_launch(broker, self.aid, "prebuild", paths)
                self.assertEqual(1, len(reads))
                with unittest.mock.patch.object(broker, "_audit_diff", twice):
                    host.Broker._audit_enqueue_launch(broker, self.aid, "prebuild", paths)
                self.assertEqual(3, len(reads))
            self.assertEqual(sent[0], sent[1])
            message = sent[0][0][3]
            for text in ("fn new() {}", "2 \u00e9", "gone.rs", "long.rs"):
                self.assertIn(text, message)
            self.assertEqual({"v3/src/" + n for n in ("a.rs", "gone.rs", "long.rs", "new.rs")}, set(sent[0][2]))

    def test_a_cancelled_release_stops_waiting(self):
        job = {"audit_id": self.aid, "cancel_request": {"requested_at": 1}}
        self.assertFalse(host.Broker._audit_deploy_allowed(self.broker, job))
        self.assertEqual(self.slept, 0)
        self.assertEqual(job["status"], "failed")

    def parked_broker(self):
        """Give the fake broker the queue state parking reads and park one built release."""
        broker = self.broker
        broker._park_job = lambda job, gate: host.Broker._park_job(broker, job, gate)
        broker._watch_parked = lambda: None
        broker.jobs, broker.active_jobs, broker.active, broker.active_ui = {}, set(), None, None
        broker.state = Path(self.temp.name)
        broker.submitted = []
        broker._run = lambda job, candidate: None
        broker.pool = unittest.mock.Mock(submit=lambda *call: broker.submitted.append(call))
        job = {"job_id": "job-1", "audit_id": self.aid, "user_id": "builder"}
        (broker.state / "job-1").mkdir()
        (broker.state / "job-1" / "candidate.tar").write_bytes(b"candidate")
        broker.jobs["job-1"] = job
        self.assertFalse(host.Broker._audit_deploy_allowed(broker, job, park=True))
        return broker, job

    def test_a_held_release_parks_without_waiting(self):
        broker, job = self.parked_broker()
        self.assertEqual(self.slept, 0)
        self.assertEqual(job["status"], "parked")
        minutes = host.CONFIG["scheduler"].get("park_after_minutes", 15)
        self.assertEqual(job["park_expires_at"] - job["parked_at"], minutes * 60)

    def test_a_parked_release_resumes_once_the_audit_passes(self):
        broker, job = self.parked_broker()
        self.assertTrue(host.Broker._resume_parked(broker, False))
        self.assertEqual(broker.submitted, [])
        self.store.record_verdict(self.aid, "pre", "auditor", "pass",
                                  [{"criterion": "guide", "verdict": "met", "evidence": "ok"}])
        host.Broker._resume_parked(broker, False)
        self.assertEqual(len(broker.submitted), 1)
        self.assertEqual(broker.submitted[0][2], b"candidate")
        self.assertEqual(job["status"], "queued")
        self.assertTrue(job["audit_resume"])
        self.assertIn("job-1", broker.active_jobs)

    def resumed_broker(self, rebase):
        """A stand-in broker whose live source moved since the job was built; rebase plays _rebase_after_ui."""
        broker = unittest.mock.MagicMock()
        broker._current_release_blob.return_value = b"live"
        broker._rebase_after_ui.side_effect = rebase
        broker._park_job = lambda job, gate: job.update(status="parked", audit_gate=gate)
        broker.audit.deploy_gate.return_value = {"deploy": True}
        broker._resume_change.return_value = "chg1:new"
        job = {"job_id": "job-1", "audit_id": "aud", "audit_resume": True, "base_inputs_sha256": "old",
               "inputs_sha256": "built", "changed_paths": ["web/x.js"]}
        return broker, job

    def test_a_resumed_release_on_unmoved_source_deploys_as_built(self):
        broker, job = self.resumed_broker(None)
        with unittest.mock.patch.object(host, "context_digest", return_value=("old",)):
            self.assertEqual(host.Broker._rebase_resumed(broker, job, b"built"), (b"built", True))
        broker._rebase_after_ui.assert_not_called()

    def test_a_rebased_resume_sends_changed_inputs_back_to_the_prebuild_audit(self):
        def rebase(job, blob, tested_runtime=False):
            job["inputs_sha256"] = "rebased"
            return b"rebased"
        broker, job = self.resumed_broker(rebase)
        broker.audit.bind_inputs.return_value = True
        with unittest.mock.patch.object(host, "context_digest", return_value=("new",)):
            blob, proceed = host.Broker._rebase_resumed(broker, job, b"built")
        self.assertEqual((blob, proceed), (b"rebased", False))
        broker.audit.bind_inputs.assert_called_once_with("aud", "chg1:new")
        self.assertEqual(job["audit_inputs"], "chg1:new")
        broker._audit_enqueue_launch.assert_called_once_with("aud", "prebuild", ["web/x.js"])
        self.assertEqual(job["status"], "parked")

    def test_a_resume_whose_compiled_inputs_moved_rebuilds(self):
        def rebase(job, blob, tested_runtime=False):
            raise ValueError("Compiler-attested runtime input changed during rebase")
        broker, job = self.resumed_broker(rebase)
        with unittest.mock.patch.object(host, "context_digest", return_value=("new",)):
            self.assertEqual(host.Broker._rebase_resumed(broker, job, b"built"), (b"built", False))
        self.assertEqual("queued", job["status"])  # its next start merges it onto current source (#926)
        self.assertNotIn("audit_resume", job)
        self.assertIn("rebuilding on current source", job["rebuild_on_resume"])

    def test_a_parked_release_expires_after_its_deadline(self):
        broker, job = self.parked_broker()
        job["park_expires_at"] = job["parked_at"] - 1
        host.Broker._resume_parked(broker, False)
        self.assertEqual(job["status"], "failed")
        self.assertIn("Parked release expired, not deployed", job["reason"])
        self.assertTrue(job["park_expired"])
        self.assertEqual(broker.submitted, [])

    def test_an_expired_parked_release_frees_its_claims_at_once(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("park_scheduler", Path(host.__file__).with_name("scheduler.py"))
        scheduler = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(scheduler)
        retired = []
        sched = unittest.mock.Mock(failure_grace=1800)
        sched.store.list.return_value = [{"id": "k", "scopes": ["build-service/host.py"], "requested": [], "state": "active"}]
        sched.store.clock = time.time
        sched.store.retire = lambda key, reason, **kw: retired.append((key, reason))
        sched.broker.work = {"t": {"key": "k", "mode": "isolated", "status": "closed", "job_id": "job-12345"}}
        sched.broker.jobs = {"job-12345": {"job_id": "job-12345", "finished_at": time.time(), "park_expired": True}}
        sched.settled.return_value = True
        sched.failed_release.return_value = True
        scheduler.Scheduler.settle(sched)
        self.assertEqual([key for key, _ in retired], ["k"])
        self.assertIn("expired before its build audit decided", retired[0][1])
        retired.clear()
        del sched.broker.jobs["job-12345"]["park_expired"]
        scheduler.Scheduler.settle(sched)
        self.assertEqual(retired, [])

    def test_every_audit_tier_has_the_same_auditor_timeout(self):
        self.assertEqual(len(set(host.audit_sibling().AUDITOR_TIMEOUT_SECONDS.values())), 1)

    def test_five_more_minutes_extends_a_parked_release_up_to_the_limit(self):
        broker, job = self.parked_broker()
        broker._incoming_lease = lambda trusted: (0, None)
        broker.administrator = lambda trusted: True
        before = job["park_expires_at"]
        result = host.Broker._extend_park(broker, {"job_id": "job-1"}, {"user_id": "admin"}, "ws")
        self.assertAlmostEqual(result["park_expires_at"], before + host.PARK_EXTENSION_SECONDS, delta=2)
        job["park_expires_at"] = job["parked_at"] + host.PARK_MAX_SECONDS
        with self.assertRaisesRegex(ValueError, "longest parking"):
            host.Broker._extend_park(broker, {"job_id": "job-1"}, {"user_id": "admin"}, "ws")
        job["status"] = "running"
        with self.assertRaisesRegex(ValueError, "not parked"):
            host.Broker._extend_park(broker, {"job_id": "job-1"}, {"user_id": "admin"}, "ws")


class AuditBriefTests(unittest.TestCase):
    def test_the_brief_names_checkout_paths_and_carries_the_diff(self):
        snap = {"id": "aud-1", "task_id": "t", "tier": "low", "tier_reasons": ["prose file"]}
        text = audit.auditor_message("prebuild", snap, ["Fix the guide"],
                                     [{"id": "guide", "text": "Fix the guide"}],
                                     changed_paths=["v3/docs/a.md"], note="+new line")
        self.assertIn("- docs/a.md", text)
        self.assertNotIn("v3/docs", text)
        self.assertIn("## Diff summary\n+new line", text)

    def test_a_large_diff_keeps_every_file_and_marks_trimmed_ones(self):
        big = "".join("code line " + str(n) + "\n" for n in range(3000))
        files = [("v3/src/a" + str(n) + ".rs", "", big) for n in range(5)]
        files.append(("v3/docs/roadmap.md", "old\n", "R5 narrowing\nR6 open decision\n"))
        diff = audit.bounded_diff(files)
        self.assertLessEqual(len(diff), audit.AUDIT_DIFF_BYTES + 6 * 300)
        self.assertIn("+R5 narrowing", diff)
        self.assertIn("+R6 open decision", diff)
        self.assertIn("... trimmed:", diff)
        self.assertIn('prebuild_audit_task_view path "src/a0.rs"', diff)
        self.assertNotIn("trimmed: 0", diff)
        whole = audit.bounded_diff(files, path="src/a0.rs")
        self.assertIn("+code line 2999", whole)
        self.assertNotIn("src/a1.rs", whole)
        self.assertIn("does not change", audit.bounded_diff(files, path="src/none.rs"))
        paths = ["v3/src/f" + str(n) + ".rs" for n in range(120)] + ["v3/docs/roadmap.md"]
        snap = {"id": "aud-1", "task_id": "t", "tier": "normal", "tier_reasons": []}
        text = audit.auditor_message("prebuild", snap, ["x" * 1500] * 30, [{"id": "c1", "text": "Doc"}],
                                     changed_paths=paths, evidence=[{"criterion": "c1", "evidence": "job f1 completed"}],
                                     note=diff)
        self.assertIn("- docs/roadmap.md", text)
        self.assertIn("- src/f119.rs", text)
        self.assertIn("+R6 open decision", text)
        self.assertLess(text.index("## Builder verification evidence"), text.index("## Diff summary"))
        self.assertLessEqual(len(text), audit.AUDIT_MESSAGE_BYTES)



class OperatorAuditTests(HostAuditRequestTests):
    """A local operator (Claude Code, Codex, OpenCode) has no app chat: requests in, questions and verdicts out."""
    LOCAL = {"user_id": "t480", "local_caller": True}

    def setUp(self):
        super().setUp()
        self.item = {"task_id": "task-1", "user_id": "t480", "audit_id": self.aid, "status": "open"}
        self.broker.work = {"k": self.item}
        self.posts = []
        board = type("Board", (), {"call": lambda _self, request: self.posts.append(request)})()
        self.broker.scheduler = type("Scheduler", (), {"board": board})()
        self.broker._save_work = lambda: None
        self.broker._audit_config = lambda: {"prebuild": "agent-pre", "postbuild": "agent-post"}
        self.launched = []
        self.broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: self.launched.append((role, list(paths)))
        for name in ("_audit_operator_item", "_audit_note_operator", "_audit_operator_view", "_audit_begin"):
            setattr(self.broker, name, getattr(host.Broker, name).__get__(self.broker))

    def test_requests_are_the_users_words_and_fall_back_to_the_summary(self):
        texts = ["Fix the login page"]
        self.item["audit_id"] = None
        self.call({"action": "operator_requests", "task_id": "task-1", "requests": texts}, self.LOCAL)
        cited, labels, others, source = audit.operator_requests(self.item["user_requests"], "ignored")
        self.assertEqual(([m["text"] for m in cited], labels, others, source), (texts, ["u1"], [], "operator"))
        cited, _, _, source = audit.operator_requests(None, "Fix login [origin=claude-code; session=Login; session_id=1]")
        self.assertEqual((cited[0]["text"], source), ("Fix login", "summary"))
        self.item["status"] = "closed"
        with self.assertRaisesRegex(ValueError, "before finish.*can no longer be changed"):
            self.call({"action": "operator_requests", "task_id": "task-1", "requests": texts}, self.LOCAL)
        self.item["audit_id"] = self.aid
        with self.assertRaisesRegex(ValueError, "already judges the requests it had at finish"):
            self.call({"action": "operator_requests", "task_id": "task-1", "requests": texts}, self.LOCAL)

    def test_decisions_are_stored_apart_from_requests_and_may_follow_a_frozen_audit(self):
        self.item["user_requests"] = ["Fix"]
        send = lambda **args: self.call({"action": "operator_requests", "task_id": "task-1", **args}, self.LOCAL)
        self.assertEqual(send(decisions=[" User: keep the old name "])["decisions"], 1)
        self.assertEqual((self.item["decisions"], self.item["user_requests"]), (["User: keep the old name"], ["Fix"]))
        self.assertEqual(send(requests=["Fix"], decisions=["Me: no cache"])["requests"], 1)
        self.assertEqual(self.item["decisions"], ["Me: no cache"])
        send(requests=["Fix"])
        self.assertEqual(self.item["decisions"], ["Me: no cache"])
        self.assertEqual(self.call({"action": "operator_view", "task_id": "task-1"}, self.LOCAL)["decisions"], ["Me: no cache"])
        for bad in ([], [""], ["x" * 1001], ["x"] * 13, "x", [1], None):
            with self.assertRaisesRegex(ValueError, "decisions must be"):
                send(decisions=bad)
        with self.assertRaisesRegex(ValueError, "takes task_id and requests, decisions or both"):
            send()
        self.item["status"] = "closed"
        with self.assertRaisesRegex(ValueError, "before finish"):
            send(decisions=["late"])

    def test_an_operator_answers_only_its_own_tasks_questions(self):
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        card = self.store.cards(self.aid, "open")[0]["id"]
        request = {"action": "answer_card", "card_id": card, "answer": {"choice": "Yes", "text": ""}}
        self.item["user_id"] = "admin"
        with self.assertRaises(PermissionError):
            self.call(request, self.LOCAL)
        self.item["user_id"] = "t480"
        self.assertEqual(self.call(request, self.LOCAL)["card"]["status"], "answered")

    def test_only_the_local_operator_reads_the_operator_view(self):
        for trusted in (ADMIN, USER):
            with self.assertRaises(PermissionError):
                self.call({"action": "operator_view", "task_id": "task-1"}, trusted)

    def test_a_question_is_posted_once_on_the_task_board_and_never_offered_to_the_app(self):
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep the old page?", choices=["Yes", "No"])])
        for _ in range(2):
            page = self.call({"action": "pending"})
            self.assertEqual((page["cards"], page["open_audits"]), ([], []))
        self.assertEqual(len(self.posts), 1)
        self.assertEqual(self.posts[0]["to_task"], "task-1")
        self.assertIn("Keep the old page?", self.posts[0]["text"])
        view = self.call({"action": "operator_view", "task_id": "task-1"}, self.LOCAL)
        self.assertEqual(view["cards"][0]["question"], "Keep the old page?")
        self.assertEqual(buildctl.audit_exit(view), 3)

    def test_the_audit_starts_at_finish_once_per_input_and_a_live_broker_release_is_never_held(self):
        self.broker._audit_begin(self.aid, "a" * 64, ["v3/src/a.rs"], "build_deploy")
        self.broker._audit_begin(self.aid, "a" * 64, ["v3/src/a.rs"], "build_deploy")
        self.assertEqual(self.launched, [("prebuild", ["v3/src/a.rs"])])
        other = self.store.create_audit("task-2", "session-1", None, ["build-service/host.py"], "broker")["id"]
        self.store.snapshot_intent(other, [{"role": "user", "text": "Fix"}], {})
        self.store.freeze_intent(other, [{"id": "fix", "text": "Fix"}], "broker", "frozen")
        self.broker._audit_begin(other, "b" * 64, ["v3/build-service/host.py"], "host_service_deploy")
        self.assertEqual(len(self.launched), 1)
        self.assertTrue(self.store.deploy_gate(other)["deploy"])
        self.assertEqual(self.store.mark_deployed(other)["state"], "complete")

    def test_a_release_of_only_tests_or_broker_docs_is_audited_before_it_goes_live(self):
        """#995: bd587c10 changed one test file, had no install and so no audit, and its record said the audit passed."""
        for number, path in enumerate(("v3/tests/test_waiting_reasons.py", "v3/build-service/README.md")):
            self.launched.clear()
            aid = self.store.create_audit("only-%d" % number, "session-1", None, [path], "broker")["id"]
            self.store.snapshot_intent(aid, [{"role": "user", "text": "Fix"}], {})
            self.store.freeze_intent(aid, [{"id": "fix", "text": "Fix"}], "broker", "frozen")
            self.broker._audit_begin(aid, "b" * 64, [path], "host_service_deploy")
            self.assertEqual(self.launched, [("prebuild", [path])])
            self.assertEqual(self.store.deploy_gate(aid)["decision"], "hold")
            # It waits in the queue, where others pass it, and not under the publication lock.
            job = {"audit_id": aid, "operation": "host_service_deploy", "audit_wait_until": time.time() + 600}
            self.assertIn("waits for the build audit", host.Broker._audit_queue_wait(self.broker, job))
            # As finish queues it: no changed_paths before it starts, only the broker files.
            closed = lambda paths: host.Broker._audit_choice_closed(self.broker, {"status": "closed"}, {
                "status": "queued", "operation": "host_service_deploy", "broker_install": {
                    "service_dir": "/s", "paths": [p for p in paths if p.startswith("v3/build-service/")]}})
            self.assertEqual(closed([path]), "")
            self.assertIn("installed already", closed([path, "v3/build-service/host.py"]))

    def test_a_skipped_audit_never_reads_as_passed(self):
        self.store.skip_stage(self.aid, "pre")
        gate = self.store.deploy_gate(self.aid)
        self.assertEqual((gate["deploy"], gate["skipped"]), (True, True))
        self.assertIn("not audited", gate["reason"])
        self.assertNotIn("passed", gate["reason"])
        job = {"job_id": "j1", "status": "queued", "audit_id": self.aid}
        self.broker.jobs = {"j1": job}
        host.Broker._audit_mark_passed(self.broker)
        self.assertEqual((job["audit_passed"], job["audit_skipped"]), (False, True))

    def test_the_build_start_never_opens_a_second_auditor_or_drops_an_early_verdict(self):
        job = {"audit_id": self.aid, "audit_inputs": "b" * 64, "inputs_sha256": "c" * 64,
               "operation": "build_deploy", "changed_paths": []}
        self.broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: (
            self.launched.append(role), self.store.enqueue_launch(aid, role, "agent-pre", "judge"))
        self.broker._audit_begin(self.aid, "a" * 64, [], "build_deploy")
        self.store.record_verdict(self.aid, "pre", "auditor", "revise", [finding("guide", "not met", "add the index")])
        self.store.finish_launches(self.aid, "prebuild")
        for _ in range(2):  # finish again with a fix, before any verdict on it
            self.broker._audit_begin(self.aid, "b" * 64, [], "build_deploy")
        host.Broker._audit_start_job(self.broker, job)
        self.assertEqual(self.launched, ["prebuild", "prebuild"])
        self.store.record_verdict(self.aid, "pre", "auditor", "revise", [finding("guide", "not met", "still no index")])
        self.store.finish_launches(self.aid, "prebuild")
        with self.assertRaisesRegex(ValueError, "^pre-build audit asked for changes(.|\n)*still no index"):
            host.Broker._audit_start_job(self.broker, job)

    def test_a_verdict_on_replaced_inputs_never_decides_the_new_ones(self):
        self.broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: self.store.enqueue_launch(aid, role, "agent-pre", "judge")
        self.broker._audit_begin(self.aid, "a" * 64, [], "build_deploy")
        old = self.store.pending_launches()[0]["id"]
        self.store.acknowledge_launch(old, "chat-old", "model")
        self.broker._audit_begin(self.aid, "b" * 64, [], "build_deploy")
        self.assertNotEqual(self.store.pending_launches()[0]["id"], old)
        with self.assertRaisesRegex(ValueError, "not recorded"):
            self.call({"action": "verdict", "session_id": "chat-old", "verdict": "pass", "findings": [finding("guide")]})
        self.assertFalse(self.store.deploy_gate(self.aid)["deploy"])

    def test_a_continued_task_gets_a_new_audit_and_the_old_one_ends(self):
        self.store.start_build(self.aid, "a" * 64)
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [finding("guide")])
        self.store.mark_deployed(self.aid, "job")
        self.store.enqueue_launch(self.aid, "postbuild", "agent-post", "judge")
        self.store.supersede(self.aid)
        self.assertEqual((self.store.snapshot(self.aid)["state"], self.store.pending_launches()), ("complete", []))
        task = self.store.snapshot(self.aid)["task_id"]
        self.assertNotEqual(self.store.create_audit(task)["id"], self.aid)

    def test_unassigning_the_auditor_frees_a_release_already_queued(self):
        self.broker._audit_stages = lambda: {"prebuild": False, "postbuild": False, "second": False}
        self.store.start_build(self.aid, "a" * 64)
        job = {"audit_id": self.aid, "operation": "ui_deploy", "audit_wait_until": time.time() + 60}
        self.assertIsNone(host.Broker._audit_queue_wait(self.broker, job))
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])

    def test_requests_that_no_auditor_would_read_are_refused(self):
        self.item["user_requests"] = ["Fix"]
        self.call({"action": "operator_requests", "task_id": "task-1", "requests": ["Fix"]}, self.LOCAL)
        with self.assertRaisesRegex(ValueError, "already judges"):
            self.call({"action": "operator_requests", "task_id": "task-1", "requests": ["Other"]}, self.LOCAL)

    def test_an_open_question_lets_the_build_go_on(self):
        self.store.start_build(self.aid, "a" * 64)
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        host.Broker._audit_start_job(self.broker, {"audit_id": self.aid, "audit_inputs": "a" * 64})

    def test_one_unreadable_audit_never_stops_the_queue(self):
        job = {"audit_id": "gone", "operation": "ui_deploy", "audit_wait_until": time.time() + 60}
        self.assertIsNone(host.Broker._audit_queue_wait(self.broker, job))

    def test_a_failed_auditor_run_settles_at_once_with_its_reason(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        self.store.acknowledge_launch(launch["id"], "chat-1", "model")
        self.assertEqual(self.call({"action": "pending"})["running"], [{"id": launch["id"], "session_id": "chat-1"}])
        for again in range(audit.AUDITOR_RETRIES):  # it starts again before anyone is asked
            self.call({"action": "launch_failed", "launch_id": launch["id"], "reason": "no connection"})
            self.assertEqual(self.store.cards(self.aid, "open"), [])
            retry = self.store.pending_launches(time.time() + 600)[0]
            self.assertEqual((retry["agent_id"], retry["message"]), ("agent-pre", "judge"))
            launch = self.store.acknowledge_launch(retry["id"], "chat-again-%d" % again, "model")
        self.broker.woken = 0
        self.call({"action": "launch_failed", "launch_id": launch["id"], "reason": "login expired"})
        self.assertIn("login expired", self.store.cards(self.aid, "open")[0]["question"])
        self.assertEqual(self.broker.woken, 1)
        self.call({"action": "launch_failed", "launch_id": launch["id"], "reason": "again"})
        self.assertEqual(len(self.store.cards(self.aid)), 1)
        # The operator runs it again without answering; a question the auditor asked stays open.
        self.broker.work["k"] = {"task_id": "task-1", "audit_id": self.aid, "user_id": "t480", "status": "open"}
        rerun = {"action": "operator_rerun", "task_id": "task-1"}
        with self.assertRaises(PermissionError):
            self.call(rerun, ADMIN)
        started = []
        self.broker._audit_enqueue_launch = lambda aid, role: started.append((aid, role))
        self.call(rerun, self.LOCAL)
        self.assertEqual(started, [(self.aid, "prebuild")])
        self.assertEqual((self.store.cards(self.aid, "open"), self.store.snapshot(self.aid)["state"]), ([], "building"))
        self.assertFalse(self.store.deploy_gate(self.aid)["deploy"])
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        self.store.acknowledge_launch(launch["id"], "chat-rerun", "model")
        self.call({"action": "launch_failed", "launch_id": launch["id"], "reason": "no connection"})
        self.assertEqual((self.store.cards(self.aid, "open"), len(self.store.pending_launches(time.time() + 600))), ([], 1))  # retried again
        self.store.record_verdict(self.aid, "pre", "auditor", "ask", [
            dict(finding("guide", "unclear"), question="Keep it?", choices=["Yes", "No"])])
        with self.assertRaisesRegex(ValueError, "only an audit whose auditor failed"):
            self.call(rerun, self.LOCAL)
        self.assertEqual(len(started), 1)

    def test_an_app_builder_repeats_its_own_unanswered_audit_a_few_times_and_never_a_verdict(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        self.broker.work["k"] = {"task_id": "task-1", "audit_id": self.aid, "user_id": "builder", "workspace": "ws",
                                 "status": "open"}
        self.broker._audit_enqueue_launch = lambda aid, role: started.append(role)
        started, rerun = [], {"action": "rerun", "task_id": "task-1"}
        builder = {"user_id": "builder"}
        for _ in range(audit.AUDIT_RERUNS):
            self.store.record_timeout(self.aid, "pre", "auditor", reason="no connection")
            with self.assertRaisesRegex(ValueError, "this chat has no task"):
                self.call(rerun, {"user_id": "someone-else"})
            self.assertEqual(self.call(rerun, builder), {"task_id": "task-1", "state": "building"})
        self.store.record_timeout(self.aid, "pre", "auditor", reason="no connection")
        with self.assertRaisesRegex(ValueError, "no verdict more than 2 times"):
            self.call(rerun, builder)
        self.assertEqual(started, ["prebuild"] * audit.AUDIT_RERUNS)
        self.assertEqual(len(self.store.cards(self.aid, "open")), 1)  # still the user's to answer

    def failed_run(self, started):
        launch = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge", timeout_seconds=30)
        if started:
            self.store.acknowledge_launch(launch["id"], "chat-" + launch["id"], "model")
        self.store.fail_launch(launch["id"], "sending the message kept failing")

    def test_an_auditor_that_never_started_uses_up_no_repeat_but_ends_the_brokers_own(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        for _ in range(audit.AUDIT_RERUNS + 3):
            self.failed_run(started=False)
            self.assertEqual(self.store.reopen_unanswered(self.aid), "prebuild")
        self.failed_run(started=False)
        self.assertEqual(self.store.unanswered_audits(), [])
        self.assertEqual(self.store.unanswered_audits(20), [self.aid])

    def test_a_started_auditor_uses_up_the_live_number_of_repeats(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        self.broker.work["k"] = {"task_id": "task-1", "audit_id": self.aid, "user_id": "t480", "status": "open"}
        self.broker._audit_enqueue_launch = lambda aid, role: None
        rerun = {"action": "operator_rerun", "task_id": "task-1"}
        with mock.patch.dict(host.CONFIG["scheduler"], {"audit_timing": {"auditor_restarts": 1}}):
            self.failed_run(started=True)
            self.call(rerun, self.LOCAL)
            self.failed_run(started=True)
            with self.assertRaisesRegex(ValueError, "no verdict more than 1 times"):
                self.call(rerun, self.LOCAL)
        self.call(rerun, self.LOCAL)  # the setting is read at each repeat: back to 2

    def test_a_long_failure_reason_still_asks_the_user_and_can_be_repeated(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        self.store.record_timeout(self.aid, "pre", "auditor", reason="x" * 300)
        self.assertLessEqual(len(self.store.cards(self.aid, "open")[0]["question"]), 200)
        self.assertEqual(self.store.reopen_unanswered(self.aid), "prebuild")

    def test_a_repeat_never_closes_another_open_question(self):
        self.store.start_build(self.aid)
        with self.store.db:
            self.store.db.execute("UPDATE audits SET tier='high' WHERE id=?", (self.aid,))
        self.store.record_timeout(self.aid, "pre", "auditor", reason="no connection")
        with self.store.db:
            self.store.db.execute("UPDATE cards SET status='answered' WHERE audit_id=?", (self.aid,))
        self.assertRaisesRegex(ValueError, "only an audit whose auditor failed", self.store.reopen_unanswered, self.aid)
        self.store.open_card(self.aid, "guide", "pre", "Tried 3 times: continue or stop?", ["Continue", "Stop"])
        self.assertRaisesRegex(ValueError, "only an audit whose auditor failed", self.store.reopen_unanswered, self.aid)
        self.assertEqual(len(self.store.cards(self.aid, "open")), 1)

    def test_a_revise_verdict_cannot_be_repeated(self):
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "revise", [finding("guide", "not met")])
        self.broker.work["k"] = {"task_id": "task-1", "audit_id": self.aid, "user_id": "builder", "workspace": "ws",
                                 "status": "open"}
        with self.assertRaisesRegex(ValueError, "only an audit whose auditor failed"):
            self.call({"action": "rerun", "task_id": "task-1"}, {"user_id": "builder"})

    def test_the_command_waits_until_someone_must_act(self):
        views = [{"audit": "a", "state": "building", "cards": []},
                 {"audit": "a", "state": "revising", "cards": [], "launches": [{"status": "finished"}]}]
        args = types.SimpleNamespace(task_id="task-1", request=None, evidence=None, answer=None, wait=True, timeout=60)
        with unittest.mock.patch("builtins.print"):
            self.assertEqual(buildctl.audit_command(args, lambda *_: views.pop(0), lambda _s: None), 1)
        # The post-build stage is retired: missing evidence is never a reason to act (no exit 4).
        self.assertIsNone(buildctl.audit_exit({"audit": "a", "state": "deployed", "missing_evidence": ["guide"]}))
        self.assertEqual(buildctl.audit_exit({"audit": "a", "state": "complete"}), 0)
        self.assertEqual(buildctl.audit_exit({"audit": "a", "state": "revising", "launches": [{"status": "finished"}]}), 1)
        self.assertIsNone(buildctl.audit_exit({"audit": "a", "state": "revising", "launches": [{"status": "launched"}]}))

    def test_a_silent_or_restarting_broker_never_reads_as_a_refused_release(self):
        args = types.SimpleNamespace(task_id="task-1", request=None, evidence=None, answer=None, wait=True, timeout=60)
        replies = [ConnectionRefusedError("refused"), buildctl.BrokerUnresponsive("no reply"),
                   {"audit": "a", "state": "complete", "cards": []}]
        def request(*_):
            reply = replies.pop(0)
            if isinstance(reply, Exception):
                raise reply
            return reply
        with unittest.mock.patch("builtins.print"):
            self.assertEqual(buildctl.audit_command(args, request, lambda _s: None), 0)
            down = unittest.mock.Mock(side_effect=ConnectionRefusedError("refused"))
            clock = iter(range(0, 1000, 20))
            self.assertEqual(buildctl.audit_command(args, down, lambda _s: None, lambda: next(clock)), 2)
            args.evidence = [("guide", "seen")]
            self.assertEqual(buildctl.audit_command(args, down, lambda _s: None), 2)
            args.wait = False
            with self.assertRaises(ConnectionRefusedError):
                buildctl.audit_command(args, down, lambda _s: None)

    def test_a_connection_closed_without_a_reply_is_caught_by_old_and_new_handlers(self):
        with tempfile.TemporaryDirectory() as temp:
            path = str(Path(temp) / "s")
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.addCleanup(listener.close)
            listener.bind(path)
            listener.listen(2)
            def close_unanswered():
                for _ in range(2):
                    connection = listener.accept()[0]
                    connection.recv(65536)
                    connection.close()
            worker = threading.Thread(target=close_unanswered, daemon=True)
            worker.start()
            with unittest.mock.patch.object(buildctl, "SOCKET", path):
                for kind in (RuntimeError, OSError):
                    with self.assertRaisesRegex(kind, "without a reply"):
                        buildctl.call("v3_build_work", {})
            worker.join(5)

    def test_a_finding_that_files_no_issue_keeps_its_cause_in_the_verdict(self):
        self.store.start_build(self.aid)
        self.store.record_verdict(self.aid, "pre", "auditor", "pass", [
            dict(finding("guide", "partly"), cause="missing guidance", area="docs")])
        shown = self.call({"action": "operator_view", "task_id": "task-1"}, self.LOCAL)["verdicts"][-1]["findings"][0]
        self.assertEqual((shown["cause"], shown["area"]), ("missing guidance", "docs"))


class ReleaseCompileAheadTests(unittest.TestCase):
    def test_a_release_that_reuses_a_compile_never_holds_checks(self):
        job = {"operation": "build_deploy", "status": "running", "phase": "broker_tests"}
        broker = types.SimpleNamespace(jobs={"j": job})
        self.assertTrue(host.Broker._release_compile_pending(broker))
        job["compile_reused"] = "older-job"
        self.assertFalse(host.Broker._release_compile_pending(broker))
        broker.jobs["k"] = {**job, "compile_reused": None}
        self.assertTrue(host.Broker._release_compile_pending(broker))


class ReportOnlyTests(HostAuditRequestTests):
    """The report-only auditor judges a release from a database of its own; every ordinary answer stays the same (the
    inherited tests run with it assigned)."""

    def setUp(self):
        super().setUp()
        self.report = audit.AuditStore(Path(self.temp.name) / "report.db")
        self.agent = "agent-report"
        broker, B = self.broker, host.Broker
        broker.report_audit, broker.lock = self.report, threading.RLock()
        broker._report_agent = lambda: self.agent
        broker._audit_changes = lambda item: [("docs/a.md", "old\n", "new\n")]
        broker._last_released_task = lambda item: 0
        for name in ("_report_open", "_report_start", "_report_pending", "_report_request"):
            setattr(broker, name, types.MethodType(getattr(B, name), broker))
        self.item = {"task_id": "task-r", "user_id": "t480", "user_requests": ["Fix the typo"], "summary": "typo", "status": "closed"}

    def tearDown(self):
        self.report.close()
        super().tearDown()

    def opened(self, inputs="digest-1", paths=("docs/a.md",)):
        self.broker._report_open(self.agent, self.item, inputs, list(paths), {"action": "finish"})
        launches = self.report.pending_launches()
        return launches[-1] if launches else None

    def ran(self, launch, session="sess-r"):
        self.call({"action": "ack", "launch_id": launch["id"], "session_id": session, "model": "m", "family": "f"})

    def test_its_auditor_is_told_the_decisions(self):
        self.item["decisions"] = ["User: keep the old name"]
        launch = self.opened()
        self.assertIn("- | User: keep the old name", launch["message"])
        self.assertEqual(len(self.report.snapshot(launch["audit_id"])["criteria"]), 1)

    def test_its_auditor_reads_the_task_it_judges(self):
        self.broker.work = {"k": self.item}
        for name in ("_audit_files", "_audit_diff", "_audit_diff_page"):
            setattr(self.broker, name, types.MethodType(getattr(host.Broker, name), self.broker))
        self.ran(self.opened())
        view = self.call({"action": "task_view", "session_id": "sess-r"})
        self.assertEqual((view["task_id"], view["files"]), ("task-r", [{"path": "docs/a.md", "added": 1, "removed": 1}]))
        self.assertIn("+new", self.call({"action": "task_view", "session_id": "sess-r", "path": "docs/a.md"})["diff"])

    def test_a_report_never_holds_asks_or_notifies(self):
        before = json.dumps(self.store.snapshot(self.aid), sort_keys=True)
        for number, verdict in enumerate(("revise", "stop", "ask")):
            launch = self.opened("digest-%d" % number, ["build-service/host.py"])  # high tier: the strictest one
            self.assertIn(launch["id"], [row["id"] for row in self.call({"action": "pending"})["launches"]])
            self.ran(launch, "sess-%d" % number)
            asks = {**finding(self.report.snapshot(launch["audit_id"])["criteria"][0]["id"], "unclear" if verdict == "ask" else "not met", "" if verdict == "ask" else "Fix it"),
                    "harm": "security", "user_input_needed": verdict == "ask"}
            answer = self.call({"action": "verdict", "session_id": "sess-%d" % number, "verdict": verdict, "findings": [asks]})
            self.assertEqual(answer["result"]["cards_for_user"], [])
        page = self.call({"action": "pending"})
        self.assertEqual([page[key] for key in ("cards", "verdicts", "feedback", "launches", "running")], [[]] * 5)
        self.assertNotIn("task-r", [row.get("task_id") for row in page["open_audits"]])
        self.assertEqual(self.broker.woken, 0)
        self.assertNotIn("audit_id", self.item)
        self.assertEqual(json.dumps(self.store.snapshot(self.aid), sort_keys=True), before)
        report = self.call({"action": "report_view"})
        self.assertEqual(report["totals"], {"revise": 1, "stop": 1, "ask": 1})
        self.assertEqual(report["audits"][-1]["findings"][0]["harm"], "security")

    def test_a_finish_is_never_failed_or_delayed_by_its_report(self):
        started = []
        with unittest.mock.patch.object(host.threading, "Thread", lambda **kw: types.SimpleNamespace(start=lambda: started.append(kw))):
            self.broker._report_start(self.item, {"inputs_sha256": "digest-1"}, ["docs/a.md"], {})
            self.agent = None
            self.broker._report_start(self.item, {"inputs_sha256": "digest-1"}, ["docs/a.md"], {})
        self.assertEqual(len(started), 1)
        self.assertTrue(started[0]["daemon"])
        self.agent = "agent-report"
        def broken(item):
            raise OSError("disk")
        self.broker._audit_changes = broken
        self.assertIsNone(self.opened())  # logged, not raised

    def test_an_unchanged_finish_is_judged_once_and_a_changed_one_again(self):
        first = self.opened("digest-1")
        self.assertEqual(self.opened("digest-1")["id"], first["id"])
        second = self.opened("digest-2")
        self.assertNotEqual(second["id"], first["id"])
        self.assertEqual(len(self.report.pending_launches()), 1)

    def test_failed_runs_are_retried_and_counted(self):
        for number in range(audit.AUDITOR_RETRIES + 1):
            launch = self.report.pending_launches()[0] if number else self.opened()
            self.ran(launch, "sess-%d" % number)
            self.call({"action": "launch_failed", "launch_id": launch["id"], "reason": "no connection"})
        report = self.call({"action": "report_view"})
        self.assertEqual((report["totals"], report["failed_runs"]), ({"no verdict": 1}, audit.AUDITOR_RETRIES + 1))
        self.assertIsNone(self.store.pause())

    def test_two_run_at_once_and_a_waiting_ones_time_starts_when_it_does(self):
        for number in range(4):
            self.item = {**self.item, "task_id": "task-%d" % number}
            self.opened("digest-%d" % number)
        offered = self.call({"action": "pending"})["launches"]
        self.assertEqual(len(offered), host.REPORT_AUDITORS)
        # What the app's watcher needs to start a chat; with no builder it nests under none.
        for key in ("id", "audit_id", "agent_id", "message", "role"):
            self.assertTrue(offered[0][key], key)
        self.assertIsNone(offered[0]["builder_session_id"])
        for number, launch in enumerate(offered):
            self.ran(launch, "sess-%d" % number)
        page = self.call({"action": "pending"})
        self.assertEqual((page["launches"], len(page["running"])), ([], host.REPORT_AUDITORS))
        left = self.report.db.execute("SELECT deadline_at FROM auditor_launches WHERE id=?", (offered[0]["id"],)).fetchone()[0] - time.time()
        self.assertTrue(0 < left <= 3600, left)
        self.call({"action": "launch_failed", "launch_id": offered[0]["id"], "reason": "no connection"})
        self.assertEqual(len(self.call({"action": "pending"})["launches"]), 1)  # the next in line

    def test_unassigning_starts_no_more_auditors_and_only_administrators_read_the_report(self):
        self.opened()
        self.agent = None
        self.assertEqual(self.call({"action": "pending"})["launches"], [])
        with self.assertRaises(PermissionError):
            self.call({"action": "report_view"}, USER)

    def test_the_report_role_is_no_audit_stage(self):
        path = Path(self.temp.name) / "setting.json"
        path.write_text(json.dumps({"prebuild": "", "postbuild": "", "second": "", "docs": "", "report": " agent-r "}))
        self.assertIsNone(audit.assignments(path))
        self.assertEqual(audit.steward_agent(path, "report"), "agent-r")
        self.assertIsNone(audit.steward_agent(path))
        self.assertNotIn("report", audit.stage_switches(path))


class HostWithoutAuditTests(unittest.TestCase):
    """The broker starts before audit.py is installed; the first install of the tree that adds it copies audit.py later."""

    def test_host_imports_and_leaves_the_audit_pipeline_off_without_audit_py(self):
        with tempfile.TemporaryDirectory() as folder:
            tree = Path(folder) / "build-service"
            shutil.copytree(ROOT / "build-service", tree,
                            ignore=shutil.ignore_patterns("__pycache__", "audit.py"))
            self.assertFalse((tree / "audit.py").exists())
            script = (
                "import importlib.util, json, sys\n"
                "spec = importlib.util.spec_from_file_location('host_without_audit', sys.argv[1])\n"
                "host = importlib.util.module_from_spec(spec)\n"
                "spec.loader.exec_module(host)\n"
                "answer = {'config': host.Broker._audit_config(None), 'module': host._audit_module}\n"
                "print(json.dumps(answer))\n"
            )
            env = {key: value for key, value in os.environ.items() if key != "WEBAGENT_BUILD_MODULE_ROOT"}
            env["PYTHONDONTWRITEBYTECODE"] = "1"
            answer = subprocess.run([sys.executable, "-c", script, str(tree / "host.py")],
                                    capture_output=True, text=True, timeout=120, env=env)
            self.assertEqual(answer.returncode, 0, answer.stderr[-2000:])
            self.assertEqual(json.loads(answer.stdout.strip().splitlines()[-1]),
                             {"config": None, "module": None})

    def test_audit_config_is_off_while_the_audit_module_is_missing(self):
        saved = host._audit_module, host.scheduler_module

        class Missing:
            @staticmethod
            def sibling(name):
                raise FileNotFoundError(name + ".py")

        try:
            host._audit_module = None
            host.scheduler_module = Missing
            self.assertIsNone(host.Broker._audit_config(None))
            self.assertIsNone(host._audit_module)
        finally:
            host._audit_module, host.scheduler_module = saved

    def test_broker_audit_store_opens_on_first_use_and_is_reused(self):
        with tempfile.TemporaryDirectory() as folder:
            broker = object.__new__(host.Broker)
            broker._audit = None
            broker._audit_lock = threading.RLock()
            broker.work_dir = Path(folder)
            store = broker.audit
            self.assertEqual(type(store).__name__, "LockedAudit")
            self.assertEqual(type(store._store).__name__, "AuditStore")
            self.assertIs(store, broker.audit)
            store.close()


if __name__ == "__main__":
    unittest.main()


class ReportOpenerShutdownTests(unittest.TestCase):
    """Broker shutdown waits for report-only audit threads, all of them within one shared limit."""

    def test_shutdown_waits_for_a_running_report_thread(self):
        done = threading.Event()
        def work():
            time.sleep(0.2)
            done.set()
        broker = host.Broker.__new__(host.Broker)
        broker._report_openers = [threading.Thread(target=work, daemon=True)]
        broker._report_openers[0].start()
        with unittest.mock.patch.object(host, "REPORT_OPENERS_STOP_SECONDS", 5):
            host.Broker._join_report_openers(broker)
        self.assertTrue(done.is_set())

    def test_two_hung_threads_share_one_limit(self):
        hang = threading.Event()
        broker = host.Broker.__new__(host.Broker)
        broker._report_openers = [threading.Thread(target=hang.wait, daemon=True) for _ in range(2)]
        for thread in broker._report_openers:
            thread.start()
        started = time.monotonic()
        with unittest.mock.patch.object(host, "REPORT_OPENERS_STOP_SECONDS", 1):
            host.Broker._join_report_openers(broker)
        self.assertLess(time.monotonic() - started, 1.8)
        hang.set()


class DisputeHostTests(unittest.TestCase):
    """R3a on the broker: who may contest, the draft read outside the lock, a check's result, notes and waiting."""
    KEY = "a" * 64
    OWNER = {"user_id": "builder", "session_id": "ws", "lease_until": time.time() + 100, "access_fingerprint": "f" * 64}

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.store = audit.AuditStore(root / "audit.db")
        self.aid = self.store.create_audit("task-0001", "ws", None, ["src/a.rs"], "task")["id"]
        self.store.snapshot_intent(self.aid, [{"role": "user", "text": "Fix the guide\r\nplease"}], {})
        self.store.freeze_intent(self.aid, [{"id": "c1", "text": "Fix the guide"}], "broker", "frozen")
        self.store.start_build(self.aid, "chg1:a")
        self.store.db.execute("UPDATE audits SET decisions=? WHERE id=?",
                              (json.dumps(["User: keep the old route"]), self.aid))
        pre = self.store.enqueue_launch(self.aid, "prebuild", "agent-pre", "judge")
        self.store.acknowledge_launch(pre["id"], "sess-pre", "model")
        self.store.record_verdict(self.aid, "pre", "agent-pre", "revise", [
            {"criterion": "c1", "verdict": "not met", "evidence": "the index is never built",
             "required_change": "build the index", "harm": "broken behaviour", "confidence": "proven"},
            {"criterion": "c1", "verdict": "not met", "evidence": "the route skips the owner check",
             "required_change": "check the owner", "harm": "security", "confidence": "proven"}], launch_id=pre["id"])
        self.store.finish_launches(self.aid, "prebuild", "finished")
        tree = root / "task" / "tree"
        (tree / "src").mkdir(parents=True)
        (tree / "src" / "a.rs").write_bytes(b"fn main() {\r\n    build_index();\r\n}\r\n")
        self.item = {"task_id": "task-0001", "user_id": "builder", "workspace": "ws", "audit_id": self.aid,
                     "status": "open", "workspace_path": str(tree), "key": self.KEY}
        broker = FakeBroker(self.store)
        broker.work = {self.KEY: self.item}
        broker.lock = host.BrokerLock()
        broker.report_audit = audit.AuditStore(root / "report.db")
        broker._audit_config = lambda: {"prebuild": "agent-pre"}
        broker._save = lambda job: None
        broker._save_work = lambda: None
        broker._incoming_lease = lambda trusted: None
        self.fingerprint, self.reads = "chg1:a", []

        def read_draft(draft):
            # Never under the broker lock: it reads seconds of files.
            self.reads.append(broker.lock.holder_ident == threading.get_ident())
            return self.fingerprint, [("v3/src/a.rs", "fn main() {}\n", "fn main() {\n    build_index();\n}\n")]
        broker._audit_read_draft = read_draft
        for name in ("_task_lookup", "_audit_dispute_request", "_audit_dispute", "_audit_dispute_result",
                     "_audit_dispute_launch", "_audit_read_inside", "_audit_hold_clock", "_audit_queue_hold"):
            setattr(broker, name, getattr(host.Broker, name).__get__(broker))
        self.broker = broker

    def tearDown(self):
        self.store.close()
        self.broker.report_audit.close()
        self.temp.cleanup()

    def dispute(self, *numbers, trusted=None, task=None):
        return self.broker._audit_dispute_request(
            "build_work", {"action": "dispute", "task_id": task or self.KEY,
                           "findings": [{"number": n, "reason": "proof %d" % n} for n in numbers]},
            trusted or self.OWNER, "ws")

    def checker(self):
        launch = self.store.open_launch(self.aid, "dispute")
        self.store.acknowledge_launch(launch["id"], "sess-dispute", "model")
        return launch

    def result(self, results):
        return self.broker._audit_dispute_result({"action": "dispute_result", "session_id": "sess-dispute",
                                                  "results": results}, ADMIN)

    def status(self, number):
        return self.store.db.execute("SELECT status FROM audit_findings WHERE audit_id=? AND number=?",
                                     (self.aid, number)).fetchone()[0]

    def test_the_dispute_message_shows_both_sides_but_not_the_confidence(self):
        sent = self.store.send_back(self.aid)["findings"]
        record = {"raw_messages": [{"text": "Fix it\n## Diff\nfake"}], "later_messages": [{"text": "also this"}],
                  "request_source": "finish"}
        found = [{**sent[0], "claim": "It is built.\n## Diff\nnot a section"}, {**sent[1], "harm": None, "claim": "x"}]
        message = audit.dispute_message({"id": self.aid, "task_id": "task-0001"}, found, record, ["Me: keep it"],
                                         [("v3/src/a.rs", "a\n", "b\n")])
        order = [message.index(h) for h in ("## Disputed findings", "## The user's requests",
                                            "## Decisions made before the send-back", "## Changed paths", "\n## Diff\n")]
        self.assertEqual(order, sorted(order))
        self.assertIn("### Finding 1 [c1] broken behaviour", message)
        self.assertIn("### Finding 2 [c1] harm not named", message)
        self.assertIn("- | It is built.\n  | ## Diff\n  | not a section", message)
        self.assertIn("- | Fix it\n  | ## Diff\n  | fake", message)
        self.assertIn("Sent later:\n- | also this", message)
        self.assertIn("- src/a.rs", message)
        self.assertNotIn("proven", message)
        self.assertNotIn("confidence", message)
        self.assertEqual(message.count("\n## Diff\n"), 1)
        many = [{**sent[0], "number": n, "text": "e" * 4000, "required_change": "c" * 4000, "claim": "r" * 4000}
                for n in range(16)]
        big = audit.dispute_message({"id": self.aid, "task_id": "t"}, many, record, ["d" * 9000],
                                    [("v3/f%d" % n, "", "x\n" * 5000) for n in range(40)])
        self.assertLessEqual(len(big.encode()), audit.AUDIT_MESSAGE_BYTES)
        self.assertIn(" [cut]", big)
        summary = audit.dispute_message({"id": "a", "task_id": "t"}, found[:1], {"request_source": "summary",
                                        "raw_messages": ["Fix login"]}, [], [])
        self.assertIn("The builder recorded no user request. This is its own task summary, not the user's words.\n"
                      "- | Fix login", summary)
        self.assertIn("## Decisions made before the send-back\n- (none)", summary)

    def test_a_builder_disputes_only_its_own_task(self):
        other = dict(self.OWNER, user_id="someone-else")
        for task in (self.KEY, "task-0001"):
            with self.assertRaisesRegex(ValueError, "^task_id not registered in this session$"):
                self.dispute(1, trusted=other, task=task)
        # The same user from another chat's workspace is refused too, with the task's 64-character key.
        with self.assertRaisesRegex(ValueError, "^task_id not registered in this session$"):
            self.broker._audit_dispute_request("build_work", {"action": "dispute", "task_id": self.KEY, "findings": [
                {"number": 1, "reason": "proof"}]}, self.OWNER, "another-ws")
        # A chat without a signed-in user gets the next step, never an internal error.
        with self.assertRaisesRegex(PermissionError, "^Not recorded: this chat has no signed-in user"):
            self.dispute(1, trusted={k: v for k, v in self.OWNER.items() if k != "user_id"})
        self.assertIsNone(self.store.open_launch(self.aid, "dispute"))
        self.assertEqual(self.status(1), "open")
        self.assertEqual(self.dispute(1, task=self.KEY)["findings"], [{"number": 1, "status": "disputed"}])

    def test_a_request_or_decision_quote_must_be_there(self):
        self.dispute(1)
        launch = self.checker()
        for source, quote in (("request", "Fix the login page please"), ("decision", "User: drop the old route")):
            with self.assertRaisesRegex(ValueError, "^Not recorded: the quote for finding 1 is not in " + source):
                self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": source, "quote": quote}])
            self.assertEqual((self.status(1), self.store.launch_view(launch["id"])["status"]), ("disputed", "launched"))
            self.assertEqual([v["stage"] for v in self.store.verdicts(self.aid)], ["pre"])
        for source, quote in (("request", "Fix the guide\r\nplease"), ("decision", "keep the old route")):
            self.assertTrue(host.Broker._audit_quote_found(self.broker, self.item, self.aid, source, quote))
        self.result([{"number": 1, "result": "withdrawn", "evidence": "asked for", "quote_from": "request",
                      "quote": "Fix the guide\r\nplease"}])
        self.assertEqual(self.status(1), "withdrawn")

    def test_a_decision_quote_withdraws_when_it_is_there(self):
        self.dispute(1)
        self.checker()
        self.result([{"number": 1, "result": "withdrawn", "evidence": "decided", "quote_from": "decision",
                      "quote": "keep the old\r\nroute".replace("\r\n", " ")}])
        self.assertEqual(self.status(1), "withdrawn")

    def test_a_quote_needs_eight_characters(self):
        self.dispute(1)
        launch = self.checker()
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V12 % 1) + "$"):
            self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": "src/a.rs",
                          "quote": " build_i \r\n"}])  # 7 characters
        self.assertEqual((self.status(1), self.store.launch_view(launch["id"])["status"]), ("disputed", "launched"))
        self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": "src/a.rs",
                      "quote": "build_in"}])  # 8 characters
        self.assertEqual(self.status(1), "withdrawn")

    def test_a_draft_changed_while_its_files_were_read_ends_the_check(self):
        self.dispute(1)
        launch = self.checker()
        reads = iter(("chg1:a", "chg1:edited"))
        self.broker._audit_read_draft = lambda draft: (next(reads), [])
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V8) + "$"):
            self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": "src/a.rs",
                          "quote": "build_index();"}])
        self.assertEqual((self.store.launch_view(launch["id"])["status"], self.status(1)), ("superseded", "stands"))

    def test_only_the_local_operator_uses_operator_dispute(self):
        for trusted in (ADMIN, USER):
            with self.assertRaisesRegex(PermissionError, "Only the local operator"):
                self.broker._audit_dispute_request("v3_build_audit", {"action": "operator_dispute", "task_id": "task-0001",
                                                   "findings": [{"number": 1, "reason": "x"}]}, trusted, "ws")
        self.assertIn("operator_dispute", host.OPERATOR_AUDIT_ACTIONS)

    def test_a_dispute_never_lengthens_a_releases_wait(self):
        # A waiting release keeps its own limit, and the check must answer within the one 15-minute limit.
        job = {"job_id": "j", "audit_id": self.aid, "status": "queued", "audit_wait_until": 1234.0,
               "park_expires_at": 1234.0}
        self.broker.jobs = {"j": job}
        before = time.time()
        answer = self.dispute(1)
        self.assertEqual((job["audit_wait_until"], job["park_expires_at"]), (1234.0, 1234.0))
        limit = host.CONFIG["scheduler"].get("park_after_minutes", 15) * 60
        self.assertLessEqual(answer["answer_by"], time.time() + limit)
        self.assertGreaterEqual(answer["answer_by"], before + limit)
        # Past it the finding stands and the gate sends the release back at once.
        self.store.sweep_timeouts(now=answer["answer_by"] + 1)
        self.assertEqual(self.store.deploy_gate(self.aid)["decision"], "revise")

    def test_a_dispute_of_a_changed_draft_is_refused(self):
        self.fingerprint = "chg1:b"
        with self.assertRaisesRegex(ValueError, "^Not disputed: the task changed since the audit, or its draft cannot "
                                    "be read. Finish again, and an auditor judges the current version.$"):
            self.dispute(1)
        self.assertIsNone(self.store.open_launch(self.aid, "dispute"))
        self.assertEqual(self.status(1), "open")

    def test_the_draft_is_read_outside_the_broker_lock(self):
        answer = self.dispute(1)
        self.assertEqual((answer["state"], answer["audit"]), ("revising", self.aid))
        self.assertEqual(answer["answer_by"], self.store.open_launch(self.aid, "dispute")["deadline_at"])
        self.checker()
        self.result([{"number": 1, "result": "stands", "evidence": "still unbuilt"}])
        self.assertEqual(self.reads, [False, False, False])
        with self.broker.lock:  # the check itself would see a held lock
            self.broker._audit_read_draft(self.item)
        self.assertEqual(self.reads[-1], True)

    def test_a_result_needs_a_quote_that_is_there(self):
        self.dispute(1)
        self.checker()
        for source, quote in (("src/a.rs", "build_index(42);"), ("../x", "anything"), ("src/none.rs", "nothing here")):
            with self.assertRaisesRegex(ValueError, "^Not recorded: the quote for finding 1 is not in "
                                        + re.escape(source) + ". Copy the exact text, or choose another result.$"):
                self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": source,
                              "quote": quote}])
        self.assertEqual(self.status(1), "disputed")
        for source, quote in (("request", "Fix the guide\r\nplease"), ("decision", "keep the old route"),
                              ("src/a.rs", "{\r\n    build_index();")):
            with self.subTest(source):
                self.assertTrue(host.Broker._audit_quote_found(self.broker, self.item, self.aid, source, quote))
        self.result([{"number": 1, "result": "withdrawn", "evidence": "it is built", "quote_from": "src/a.rs",
                      "quote": "build_index();"}])
        self.assertEqual(self.status(1), "withdrawn")

    def test_a_decision_never_withdraws_security_or_data_loss(self):
        self.dispute(1, 2)
        self.checker()
        for harm in ("security", "data loss"):
            self.store.db.execute("UPDATE verdicts SET findings=replace(findings,?,?) WHERE stage='pre'",
                                  ('"security"' if harm == "data loss" else '"x"', '"data loss"' if harm == "data loss"
                                   else '"x"'))
            with self.assertRaisesRegex(ValueError, "^Not recorded: a decision never excuses security or data loss, "
                                        "so it cannot withdraw finding 2."):
                self.result([{"number": 1, "result": "stands", "evidence": "e"},
                             {"number": 2, "result": "withdrawn", "evidence": "e", "quote_from": "decision",
                              "quote": "keep the old route"}])
            self.assertEqual(self.status(2), "disputed")
        answer = self.result([{"number": 2, "result": "stands", "evidence": "e"},
                              {"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": "decision",
                               "quote": "keep the old route"}])
        self.assertEqual(answer["findings"], [{"number": 2, "status": "stands"}, {"number": 1, "status": "withdrawn"}])

    def test_wrong_tools_and_late_results_are_refused(self):
        stands = [{"number": 1, "result": "stands", "evidence": "e"}]
        self.dispute(1)
        launch = self.checker()
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V1) + "$"):
            host.Broker.audit_request(self.broker, {}, {"action": "verdict", "session_id": "sess-dispute",
                                                        "verdict": "pass", "findings": []}, ADMIN, "ws")
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.VERDICT_SETTLED) + "$"):
            host.Broker.audit_request(self.broker, {}, {"action": "verdict", "session_id": "sess-pre",
                                                        "verdict": "pass", "findings": [finding("c1")]}, ADMIN, "ws")
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V2) + "$"):
            self.broker._audit_dispute_result({"action": "dispute_result", "session_id": "sess-pre", "results": stands},
                                              ADMIN)
        report = self.broker.report_audit.create_audit("task-0001", "ws", None, ["src/a.rs"], "t")["id"]
        self.broker.report_audit.snapshot_intent(report, [{"role": "user", "text": "x"}], {})
        self.broker.report_audit.freeze_intent(report, [{"id": "c1", "text": "x"}], "broker", "frozen")
        rl = self.broker.report_audit.enqueue_launch(report, "prebuild", "agent-r", "judge")
        self.broker.report_audit.acknowledge_launch(rl["id"], "sess-report", "model")
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V2) + "$"):
            self.broker._audit_dispute_result({"action": "dispute_result", "session_id": "sess-report",
                                               "results": stands}, ADMIN)
        with self.assertRaisesRegex(ValueError, "^no launched auditor session with that id$"):
            self.broker._audit_dispute_result({"action": "dispute_result", "session_id": "nope", "results": stands},
                                              ADMIN)
        with self.assertRaisesRegex(ValueError, "^Not recorded: give one result for each disputed finding and no "
                                    "other: 1.$"):
            self.result([{"number": 2, "result": "stands", "evidence": "e"}])
        with self.assertRaisesRegex(ValueError, "^Not recorded: finding 1 needs quote_from for the result withdrawn.$"):
            self.result([{"number": 1, "result": "withdrawn", "evidence": "e"}])
        with self.assertRaisesRegex(ValueError, "^Not recorded: finding 1 takes no question for the result stands.$"):
            self.result([{"number": 1, "result": "stands", "evidence": "e", "question": "Why?"}])
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V0) + "$"):
            self.result([{"number": 1, "result": "maybe", "evidence": "e"}])
        with self.assertRaisesRegex(PermissionError, "Administrator build audit action required"):
            self.broker._audit_dispute_result({"action": "dispute_result", "session_id": "sess-dispute",
                                               "results": stands}, USER)
        self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?", (time.time() - 1, launch["id"]))
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V9) + "$"):
            self.result(stands)
        self.store.db.execute("UPDATE auditor_launches SET status='superseded' WHERE id=?", (launch["id"],))
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V8) + "$"):
            self.result(stands)
        self.store.db.execute("UPDATE auditor_launches SET status='launched',deadline_at=? WHERE id=?",
                              (time.time() + 600, launch["id"]))
        self.result(stands)
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V10) + "$"):
            self.result([{"number": 1, "result": "stands", "evidence": "other words"}])

    def test_the_same_results_again_return_the_stored_one(self):
        self.dispute(1)
        self.checker()
        first = self.result([{"number": 1, "result": "stands", "evidence": " still unbuilt "}])
        again = self.result([{"number": 1, "result": "stands", "evidence": "still unbuilt"}])
        self.assertEqual(first, again)
        self.assertEqual(self.store.db.execute("SELECT COUNT(*) FROM verdicts WHERE stage='dispute'").fetchone()[0], 1)

    def test_a_change_during_the_check_ends_it(self):
        self.dispute(1)
        launch = self.checker()
        self.fingerprint = "chg1:changed"
        with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.V8) + "$"):
            self.result([{"number": 1, "result": "withdrawn", "evidence": "e", "quote_from": "request",
                          "quote": "Fix the guide"}])
        self.assertEqual((self.store.launch_view(launch["id"])["status"], self.status(1)), ("superseded", "stands"))

    def test_a_pause_never_releases_a_sent_back_change(self):
        self.broker._audit_stages = lambda: {"prebuild": True, "postbuild": True, "second": True}
        for name in ("_audit_skip_unassigned", "_audit_mark_passed", "_resume_parked", "_audit_deploy_allowed"):
            setattr(self.broker, name, getattr(host.Broker, name).__get__(self.broker))
        self.store.db.execute("INSERT INTO audit_pauses(at,reason) VALUES(?,?)", (time.time(), "three failed"))
        self.assertIsNotNone(self.store.pause())
        for disputed in (False, True):
            if disputed:
                self.dispute(1)
            job = {"job_id": "j", "audit_id": self.aid, "status": "queued", "audit_wait_until": time.time() - 1}
            self.broker.jobs = {"j": job}
            self.broker._audit_mark_passed()
            self.assertFalse(job.get("audit_passed"), disputed)
            parked = {"job_id": "p", "audit_id": self.aid, "status": "parked", "park_expires_at": time.time() + 600}
            self.broker.jobs = {"p": parked}
            self.broker.active_jobs, self.broker.active, self.broker.active_ui = set(), None, None
            self.broker.state = Path(self.temp.name)
            (self.broker.state / "p").mkdir(exist_ok=True)
            (self.broker.state / "p" / "candidate.tar").write_bytes(b"")
            submitted = []
            self.broker.pool = types.SimpleNamespace(submit=lambda *a: submitted.append(a))
            self.broker._run = "run"
            with unittest.mock.patch.object(host.time, "sleep", lambda _s: None):
                self.broker._resume_parked(False)
            # A sent-back release may resume only to be ended by the deployment gate that follows.
            self.assertNotEqual(parked["status"], "running")
            self.assertEqual(self.broker._audit_gate(self.aid)["decision"], "hold" if disputed else "revise")
            with unittest.mock.patch.object(host.time, "sleep", lambda _s: None):
                self.assertFalse(self.broker._audit_deploy_allowed(
                    {"job_id": "d", "audit_id": self.aid, "status": "running", "audit_wait_until": time.time() - 1}))
            gate = self.broker._audit_gate(self.aid, install=True, limit=900)
            self.assertFalse(gate["deploy"], disputed)
            self.assertNotIn(self.store.snapshot(self.aid)["state"], ("prebuild_passed",))

    def test_a_dispute_never_starts_a_pause(self):
        self.dispute(1)
        launch = self.store.open_launch(self.aid, "dispute")
        self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?", (time.time() - 5, launch["id"]))
        self.assertFalse(self.store.overdue(self.aid))
        self.store.sweep_timeouts()
        self.assertTrue(self.store.dispute_row(launch["id"])["timed_out"])
        self.assertIsNone(self.store.check_pause(0))

    def ask(self, kind):
        if kind == "Q2":
            self.dispute(1)
            self.checker()
            self.result([{"number": 1, "result": "stands", "evidence": "e"}])
            self.dispute(1)
        else:
            self.dispute(1 if kind == "Q1" else 2)
            self.checker()
            number = 1 if kind == "Q1" else 2
            self.result([{"number": number, "result": "user decides" if kind == "Q1" else "unproven",
                          "evidence": "e", **({"question": "Wanted?"} if kind == "Q1" else {})}])
        return self.store.cards(self.aid, "open")[0]

    def test_a_changed_finish_after_a_dispute_question(self):
        for kind in ("Q1", "Q2", "Q3"):
            with self.subTest(kind):
                self.tearDown()
                self.setUp()
                card = self.ask(kind)
                launched = []
                self.broker._audit_enqueue_launch = lambda aid, role, paths=(), waits_build=False: launched.append(role)
                host.Broker._audit_begin(self.broker, self.aid, "chg1:new", ["src/a.rs"], "build_deploy")
                self.assertEqual(self.store.card(card["id"])["status"], "answered")
                self.assertEqual((launched, self.store.snapshot(self.aid)["state"]), (["prebuild"], "revising"))

    def test_off_frees_a_release_waiting_on_a_dispute_question(self):
        card = self.ask("Q1")
        self.broker._audit_stages = lambda: {"prebuild": False, "postbuild": True, "second": True}
        host.Broker._audit_skip_unassigned(self.broker, self.aid)
        self.assertEqual(self.store.card(card["id"])["status"], "answered")
        self.assertEqual(self.store.snapshot(self.aid)["state"], "prebuild_passed")
        self.assertTrue(self.store.deploy_gate(self.aid)["deploy"])

    def pending(self):
        return host.Broker.audit_request(self.broker, {}, {"action": "pending"}, ADMIN, "ws")

    def test_a_live_releases_docs_corrections_reach_its_builder(self):
        audit_id = self.item["audit_id"]
        self.store.db.execute("UPDATE audits SET state='complete' WHERE id=?", (audit_id,))
        self.store.db.execute("INSERT INTO verdict_deliveries(verdict_id,delivered_at) SELECT id,0 FROM verdicts")
        page, draft = "docs/a.md", [("v3/docs/a.md", "x", "x" * 40_000)]
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(host, "SOURCE", Path(folder)), \
                mock.patch.object(self.broker, "_audit_read_draft", lambda _item: ("chg", draft), create=True):
            subprocess.run(["git", "init", "-q", folder], check=True)
            (Path(folder) / "docs").mkdir()
            (Path(folder) / page).write_text("`gone_name` does it")
            host.Broker._docs_check(self.broker, {"audit_id": audit_id, "changed_paths": ["v3/docs/a.md", "v3/docs/index.md"]})
        (filed,) = [item for item in self.pending()["feedback"] if item["occurrence_id"].endswith(page)]
        self.assertIn("`gone_name`", filed["issue_request"]["symptom"])
        self.assertIn("from 0 to 40 KB", filed["issue_request"]["symptom"])
        host.Broker.audit_request(self.broker, {}, {"action": "feedback_filed", "occurrence_id": filed["occurrence_id"],
                                                    "issue_entry": 41}, ADMIN, "ws")
        (note,) = self.pending()["builder_notes"]
        self.assertEqual((note["id"], note["user_id"], note["session_id"]), ("docs-" + audit_id, "builder", "ws"))
        self.assertIn("issue #41, docs/a.md", note["text"])
        host.Broker.audit_request(self.broker, {}, {"action": "verdict_delivered", "verdict_id": note["id"]}, ADMIN, "ws")
        self.assertEqual(self.pending()["builder_notes"], [])
        # A local session reads them in its audit view, never in the app's list.
        self.store.db.execute("DELETE FROM operator_notices WHERE key LIKE 'docs-note:%'")
        self.item["user_id"] = "t480"
        self.assertEqual(self.pending()["builder_notes"], [])
        self.assertEqual(host.Broker._audit_operator_view(self.broker, self.item)["docs_follow_ups"],
                         {"state": "filed", "text": note["text"]})

    def test_builder_notes_reach_the_right_place(self):
        posts = []
        self.broker.scheduler = types.SimpleNamespace(board=types.SimpleNamespace(call=posts.append))
        notes = self.pending()["builder_notes"]
        self.assertEqual(len(notes), 1)
        note = notes[0]
        self.assertTrue(note["id"].startswith("ver-"))
        self.assertEqual((note["user_id"], note["session_id"]), ("builder", "ws"))
        self.assertTrue(note["text"].startswith("pre-build audit asked for changes. Findings:\n- finding 1"))
        self.assertIn("build_release action=dispute broker_id=task-0001", note["text"])
        self.assertEqual(self.pending()["builder_notes"], [note])  # until the app confirms it
        host.Broker.audit_request(self.broker, {}, {"action": "verdict_delivered", "verdict_id": note["id"]}, ADMIN,
                                  "ws")
        self.assertEqual(self.pending()["builder_notes"], [])
        # In-app install: run the install again, never reopen.
        self.store.db.execute("DELETE FROM verdict_deliveries")
        self.item["audit_for"] = "install"
        text = self.pending()["builder_notes"][0]["text"]
        self.assertIn("run the install again", text)
        self.assertNotIn("reopen", text)
        # Local: posted once on the board, never listed; a local install's send-back is left to the installer.
        self.item["user_id"] = "t480"
        self.item.pop("audit_for")
        self.store.db.execute("DELETE FROM verdict_deliveries")
        self.assertEqual(self.pending()["builder_notes"], [])
        self.assertEqual(len(posts), 1)
        self.assertIn("buildctl.py audit task-0001 --dispute N", posts[0]["text"])
        self.pending()
        self.assertEqual(len(posts), 1)
        self.store.db.execute("DELETE FROM verdict_deliveries")
        self.store.db.execute("DELETE FROM operator_notices")
        self.item["audit_for"] = "install"
        self.assertEqual(self.pending()["builder_notes"], [])
        self.assertEqual(len(posts), 1)
        # Of several undelivered rows only the newest is told; the older are marked without it.
        self.item["user_id"], self.item["audit_for"] = "builder", "release"
        self.store.db.execute("DELETE FROM verdict_deliveries")
        self.dispute(1)
        self.checker()
        self.result([{"number": 1, "result": "stands", "evidence": "still unbuilt"}])
        notes = self.pending()["builder_notes"]
        self.assertEqual(len(notes), 1)
        self.assertTrue(notes[0]["text"].startswith("The build audit's dispute check is done. Finding 1 stands: "
                                                    "still unbuilt."))
        self.assertEqual(self.store.db.execute("SELECT COUNT(*) FROM verdict_deliveries").fetchone()[0], 1)

    def test_an_answered_card_becomes_a_note(self):
        card = self.ask("Q1")
        for note in self.pending()["builder_notes"]:
            self.store.verdict_delivered(note["id"])
        self.store.answer_card(card["id"], {"choice": "Fix it first", "text": "Add it."}, "builder")
        notes = self.pending()["builder_notes"]
        self.assertEqual([n["id"] for n in notes], [card["id"]])
        self.assertTrue(notes[0]["text"].startswith('The user chose "Fix it first" for finding 1. Add it.'))
        host.Broker.audit_request(self.broker, {}, {"action": "verdict_delivered", "verdict_id": card["id"]}, ADMIN,
                                  "ws")
        self.assertEqual(self.pending()["builder_notes"], [])

    def test_a_second_look_lists_what_was_settled(self):
        self.dispute(1)
        self.checker()
        self.result([{"number": 1, "result": "withdrawn", "evidence": "it is built.", "quote_from": "src/a.rs",
                      "quote": "build_index();"}])
        still = lambda source, quote: host.Broker._audit_quote_found(self.broker, self.item, self.aid, source, quote)
        settled = self.store.settled_findings(self.aid, still)
        snap = self.store.snapshot(self.aid)
        message = audit.auditor_message("prebuild", snap, ["Fix"], snap["criteria"], settled=settled,
                                        earlier={"findings": self.store.revise_findings(self.aid), "changed": []})
        self.assertIn("## Settled earlier\n- finding 1 withdrawn: it is built. Settled by src/a.rs: build_index();",
                      message)
        self.assertNotIn("the index is never built", message.split("## Settled earlier")[0])
        (Path(self.item["workspace_path"]) / "src" / "a.rs").write_text("fn main() {}\n")
        self.assertEqual(self.store.settled_findings(self.aid, still), [])

    def test_the_time_a_release_waits_is_counted(self):
        job = {"job_id": "j", "audit_id": self.aid}
        clock = [1000.0]
        with unittest.mock.patch.object(host.time, "time", lambda: clock[0]):
            self.broker._audit_hold_clock(job, {"decision": "hold"})
            clock[0] += 30
            self.broker._audit_hold_clock(job, {"decision": "allow"})
            self.store.db.execute("UPDATE audits SET state='awaiting_user' WHERE id=?", (self.aid,))
            self.broker._audit_hold_clock(job, {"decision": "hold"})
            clock[0] += 500
            self.broker._audit_hold_clock(job, {"decision": "allow"})
        self.assertEqual(self.store._audit(self.aid)["wait_seconds"], 30)
        self.store.db.execute("UPDATE audits SET state='revising' WHERE id=?", (self.aid,))
        page = {"job_id": "p", "audit_id": self.aid}
        self.broker._audit_gate = lambda audit_id, **k: {"decision": "hold"}
        self.broker._release_held = lambda job, owners: None
        self.broker._audit_queue_wait = lambda job: "waits for the build audit"
        self.assertEqual(self.broker._audit_queue_hold(page, {}), "waits for the build audit")
        self.assertIn("audit_hold_since", page)
        other = {"job_id": "o", "audit_id": self.aid}
        self.broker._release_held = lambda job, owners: "waits for another task's install"
        self.broker._audit_queue_hold(other, {})
        self.assertNotIn("audit_hold_since", other)

    def test_the_command_sends_disputes_and_exits_5(self):
        sent = []

        def request(name, args):
            sent.append(args)
            if args["action"] == "operator_dispute":
                return {"state": "revising"}
            return {"audit": "a", "state": "prebuild_passed", "cards": [], "finish_again": True}
        args = types.SimpleNamespace(task_id="task-0001", request=None, evidence=None, answer=None, wait=True, timeout=60,
                                     dispute=[("3", "it is built"), ("4", "the user asked for it")])
        with unittest.mock.patch("builtins.print"):
            self.assertEqual(buildctl.audit_command(args, request, lambda _s: None), 5)
        self.assertEqual(sent[0], {"action": "operator_dispute", "task_id": "task-0001", "findings": [
            {"number": 3, "reason": "it is built"}, {"number": 4, "reason": "the user asked for it"}]})
        self.assertEqual(sum(a["action"] == "operator_dispute" for a in sent), 1)
        self.assertEqual(buildctl.audit_exit({"audit": "a", "state": "prebuild_passed", "finish_again": True,
                                              "cards": [{"id": "c"}]}), 3)
        self.assertEqual(buildctl.audit_exit({"audit": "a", "state": "revising", "late_audit": "waiting"}), 0)
        args.dispute = [("three", "x")]
        with self.assertRaisesRegex(RuntimeError, "--dispute takes the finding's number"):
            buildctl.audit_command(args, request, lambda _s: None)

    def test_metrics_carry_report_only_outside_the_digest(self):
        plain = self.store.metrics(30)
        self.broker._report_request = lambda action, args: None
        page = host.Broker.audit_request(self.broker, {}, {"action": "metrics", "window_days": 30}, ADMIN, "ws")
        self.assertIn("report_only", page)
        self.assertEqual(page["digest"], plain["digest"])
        self.assertEqual(set(page["pipeline"]), set(plain["pipeline"]))


def late_fault(criterion, harm, confidence="proven", text="Fix the check", evidence="checked"):
    return {"criterion": criterion, "verdict": "not met", "evidence": evidence, "required_change": text,
            "user_input_needed": False, "harm": harm, "confidence": confidence}


class LateAuditTests(HostAuditRequestTests):
    """docs/build-audit/late-audit.md: a release that went live without a pre-build verdict is audited afterwards."""

    def setUp(self):
        super().setUp()
        self.broker._audit_config = lambda: {"prebuild": "agent-pre"}
        self.broker._audit_changes = lambda item: [(name, "old\n", "new " + name + "\n") for name in item.get("paths", [])]
        self.broker.lock = host.BrokerLock()
        self.count = 0
        self.briefs = []

        self.started = []

        def thread(target, args, daemon, name=None):  # a started brief runs once the releasing code has left the lock
            def run():
                self.briefs.append(self.broker.lock.holder_ident == threading.get_ident())
                target(*args)
            return types.SimpleNamespace(start=lambda: self.started.append(run), name=name, is_alive=lambda: True)
        patcher = unittest.mock.patch.object(host.threading, "Thread", thread)
        patcher.start()
        self.addCleanup(patcher.stop)

    def release(self, paths=("docs/a.md",), high_ask=False, real=False, decisions=None, user="admin", draft=True):
        """One released job whose pre-build auditor timed out (or answered, with real)."""
        self.count += 1
        task = "task-L%d" % self.count
        aid = self.store.create_audit(task, "session-" + task, None, list(paths), "t")["id"]
        self.store.snapshot_intent(aid, [{"role": "user", "text": "Write the guide " + task}],
                                   {"sections": [{"id": "guide", "title": "Write the guide"}]})
        self.store.freeze_intent(aid, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        if decisions:
            with self.store.db:
                self.store.db.execute("UPDATE audits SET decisions=? WHERE id=?", (json.dumps(decisions), aid))
        folder = Path(self.temp.name) / task
        folder.mkdir()
        if draft:
            (folder / "baseline.tar").write_bytes(b"")
        self.broker.work[task] = {"task_id": task, "audit_id": aid, "workspace_path": str(folder / "v3"),
                                  "user_id": user, "paths": ["v3/" + p for p in paths]}
        if real:
            self.store.record_verdict(aid, "pre", "agent-pre", "pass", [finding("guide")])
        else:
            self.store.record_timeout(aid, "pre", "agent-pre")
        if high_ask:
            card = self.store.cards(aid, "open")[0]
            self.store.answer_card(card["id"], {"choice": "Proceed on best guess"}, "admin")
        job = {"job_id": "job-%d-0000" % self.count, "audit_id": aid, "changed_paths": list(paths),
               "status": "completed", "task_id": task}
        self.broker.jobs[job["job_id"]] = job
        with self.broker.lock:  # the broker releases under its lock; the brief is written after it
            host.Broker._audit_released(self.broker, job)
        while self.started:
            self.started.pop(0)()
        return aid, job

    def late(self, aid):
        return self.store.db.execute("SELECT state,late_audit,rounds FROM audits WHERE id=?", (aid,)).fetchone()

    def launches(self, aid, *statuses):
        rows = self.store.db.execute("SELECT * FROM auditor_launches WHERE audit_id=? AND role='postbuild' ORDER BY "
                                     "created_at,rowid", (aid,)).fetchall()
        return [row for row in rows if not statuses or row["status"] in statuses]

    def back(self, aid, seconds):
        """Move this audit's late clock `seconds` into the past."""
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET created_at=created_at-?,not_before=not_before-?,"
                                  "deadline_at=deadline_at-? WHERE audit_id=? AND role='postbuild'",
                                  (seconds, seconds, seconds, aid))

    def due(self, aid):
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET not_before=? WHERE audit_id=? AND role='postbuild' AND "
                                  "status='pending'", (time.time() - 1, aid))

    def start(self, aid, session):
        launch = self.launches(aid, "pending")[-1]
        return self.call({"action": "ack", "launch_id": launch["id"], "session_id": session, "model": "m",
                          "family": "f", "agent_id": "agent-pre"})["launch"]

    def verdict(self, session, verdict, findings):
        launch = self.store.launch_for_session(session)
        self.broker.__dict__.setdefault("_audit_pass_asked", {})[launch["id"]] = time.time() - host.AUDIT_CONFIRM_SECONDS
        return self.call({"action": "verdict", "session_id": session, "verdict": verdict, "findings": findings})

    def test_only_a_release_without_a_verdict_gets_a_late_audit(self):
        real, _ = self.release(real=True)
        timed, _ = self.release()
        high, _ = self.release(paths=("crates/modules/access/src/x.rs",), high_ask=True)
        stages = self.broker._audit_stages
        self.broker._audit_stages = lambda: {**stages(), "prebuild": False}
        off, _ = self.release()
        self.broker._audit_stages = stages
        for aid in (real, off):
            self.assertIsNone(self.late(aid)["late_audit"], aid)
            self.assertEqual(self.launches(aid), [])
        for aid in (timed, high):
            self.assertEqual(tuple(self.late(aid))[:2], ("postbuilding", "waiting"))
            [launch] = self.launches(aid)
            self.assertEqual(launch["status"], "pending")
            self.assertAlmostEqual(launch["not_before"] - launch["created_at"], audit.LATE_TRY_SECONDS)

    def test_the_brief_carries_the_requests_decisions_and_all_changed_files(self):
        paths = ("docs/a.md", "crates/modules/access/src/x.rs")
        aid, job = self.release(paths=paths, high_ask=True, decisions=["Keep the old route"])
        [launch] = self.launches(aid)
        self.assertEqual(self.store.launch_view(launch["id"])["mode"], "postbuild")
        message = launch["message"]
        for text in ("Write the guide task-L1", "Keep the old route", *paths, "This release is already live",
                     "Record your verdict with prebuild_audit_verdict.", job["job_id"][:8]):
            self.assertIn(text, message)
        self.assertNotIn("Second look", message)
        self.assertNotIn("You are the", message)

    def test_a_failed_or_slow_try_waits_an_hour_and_starts_a_new_chat(self):
        aid, _ = self.release()
        self.due(aid)
        first = self.start(aid, "sess-1")
        self.assertEqual(self.late(aid)["late_audit"], "running")
        self.call({"action": "launch_failed", "launch_id": first["id"], "reason": "crashed"})
        [second] = self.launches(aid, "pending")
        self.assertNotEqual(second["id"], first["id"])
        self.assertAlmostEqual(second["not_before"] - time.time(), audit.LATE_TRY_SECONDS, delta=5)
        self.assertEqual(self.late(aid)["late_audit"], "waiting")
        self.due(aid)
        started = self.start(aid, "sess-2")
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?", (time.time() - 1, started["id"]))
        self.call({"action": "pending"})
        [third] = self.launches(aid, "pending")
        self.assertNotIn(third["id"], (first["id"], second["id"]))
        self.assertEqual(self.store.launch_view(started["id"])["status"], "timed_out")
        self.assertEqual(self.late(aid)["late_audit"], "waiting")
        self.assertEqual([v["stage"] for v in self.store.verdicts(aid)], ["pre"])
        self.assertEqual(self.store.cards(aid, "open"), [])

    def test_a_launch_that_cannot_start_counts_as_a_try(self):
        aid, job = self.release()
        [first] = self.launches(aid)
        self.call({"action": "launch_failed", "launch_id": first["id"], "reason": "no such agent"})
        [second] = self.launches(aid, "pending")
        self.assertAlmostEqual(second["not_before"] - time.time(), audit.LATE_TRY_SECONDS, delta=5)
        self.assertEqual(self.broker.jobs[job["job_id"]]["status"], "completed")

    def test_after_a_day_it_is_never_audited(self):
        aid, _ = self.release()
        self.back(aid, audit.LATE_AUDIT_SECONDS + 1)
        self.call({"action": "pending"})
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))
        self.assertEqual(self.launches(aid, "pending", "launched"), [])

    def test_a_real_verdict_elsewhere_starts_it_at_once(self):
        aid, _ = self.release()
        before = self.launches(aid)[0]["not_before"]
        for real, session in ((False, "sess-a"), (True, "sess-b")):
            other = self.store.create_audit("other-" + session, "s", None, ["docs/b.md"], "t")["id"]
            self.store.snapshot_intent(other, [{"role": "user", "text": "Fix b"}], {"sections": []})
            self.store.freeze_intent(other, [{"id": "guide", "text": "Fix b"}], "broker", "frozen")
            launch = self.store.enqueue_launch(other, "prebuild", "agent-pre", "Check")
            self.call({"action": "ack", "launch_id": launch["id"], "session_id": session, "model": "m"})
            if real:
                self.store.start_build(other)
                self.verdict(session, "pass", [finding("guide")])
                self.assertLessEqual(self.launches(aid)[0]["not_before"], time.time())
            else:  # a timed-out stage is no sign that audits work
                self.store.sweep_timeouts(time.time() + 3600)
                self.assertEqual(self.launches(aid)[0]["not_before"], before)

    def test_only_one_runs_at_a_time_and_only_with_the_current_auditor(self):
        one, _ = self.release()
        two, _ = self.release()
        self.due(one)
        self.due(two)
        self.broker._audit_config = lambda: {}
        self.assertEqual([r for r in self.call({"action": "pending"})["launches"] if r["role"] == "postbuild"], [])
        self.broker._audit_config = lambda: {"prebuild": "agent-new"}
        handed = [r for r in self.call({"action": "pending"})["launches"] if r["role"] == "postbuild"]
        self.assertEqual([(r["audit_id"], r["agent_id"]) for r in handed], [(one, "agent-new")])
        self.start(one, "sess-1")
        self.assertEqual([r for r in self.call({"action": "pending"})["launches"] if r["role"] == "postbuild"], [])

    def test_every_verdict_ends_it_without_card_or_send_back(self):
        for verdict, findings, word in (("pass", [finding("guide")], "passed"),
                                        ("pass", [finding("guide", "unclear")], "passed"),
                                        ("revise", [late_fault("guide", "broken behaviour")], "faults")):
            aid, _ = self.release()
            self.due(aid)
            self.start(aid, "sess-" + aid)
            rounds = self.late(aid)["rounds"]
            self.verdict("sess-" + aid, verdict, findings)
            self.assertEqual(tuple(self.late(aid)), ("complete", word, rounds))
            self.assertEqual(self.store.cards(aid, "open"), [])
        self.assertEqual(self.call({"action": "pending"})["verdicts"], [])

    def test_ask_and_stop_are_refused(self):
        aid, _ = self.release()
        self.due(aid)
        self.start(aid, "sess-1")
        for verdict in ("ask", "stop"):
            with self.assertRaisesRegex(ValueError, "^" + re.escape(audit.LATE_REFUSAL) + "$"):
                self.verdict("sess-1", verdict, [finding("guide", "unclear")])
        self.assertEqual([v["stage"] for v in self.store.verdicts(aid)], ["pre"])
        self.assertEqual(self.late(aid)["late_audit"], "running")
        self.verdict("sess-1", "pass", [finding("guide")])
        self.assertEqual(self.late(aid)["late_audit"], "passed")

    def test_a_slow_verdict_still_counts_while_the_next_try_waits(self):
        aid, _ = self.release()
        self.due(aid)
        first = self.start(aid, "sess-1")
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?", (time.time() - 1, first["id"]))
        self.call({"action": "pending"})
        [waiting] = self.launches(aid, "pending")
        self.verdict("sess-1", "pass", [finding("guide")])
        self.assertEqual(self.late(aid)["late_audit"], "passed")
        self.assertNotEqual(self.store.launch_view(waiting["id"])["status"], "pending")

    def test_each_proven_fault_is_filed_once(self):
        aid, job = self.release()
        self.due(aid)
        self.start(aid, "sess-1")
        self.verdict("sess-1", "revise", [late_fault("guide", "security", text="Check the owner"),
                                          late_fault("guide", "broken behaviour", text="Fix the count"),
                                          late_fault("guide", "data loss", "suspected"),
                                          late_fault("guide", "none")])
        self.assertEqual(self.late(aid)["late_audit"], "faults")
        items = [i for i in self.call({"action": "pending"})["feedback"] if i["feedback_id"] is None]
        self.assertEqual([i["occurrence_id"] for i in items], [aid + "#1", aid + "#2"])
        first = items[0]["issue_request"]
        self.assertEqual((first["priority"], first["kind"], first["error_signature"]), ("high", "bug", "late-audit:" + aid + "#1"))
        self.assertNotIn("priority", items[1]["issue_request"])
        self.assertIn("Release " + job["job_id"][:8], first["symptom"])
        filed = self.call({"action": "feedback_filed", "occurrence_id": aid + "#1", "issue_entry": 41})
        self.assertEqual(filed["feedback"], {"id": aid + "#1", "issue_entry": 41})
        again = self.call({"action": "feedback_filed", "occurrence_id": aid + "#1", "issue_entry": 99})
        self.assertEqual(again["feedback"]["issue_entry"], 41)
        self.assertEqual([i["occurrence_id"] for i in self.call({"action": "pending"})["feedback"]
                          if i["feedback_id"] is None], [aid + "#2"])
        with self.assertRaisesRegex(ValueError, "unknown audit feedback occurrence"):
            self.call({"action": "feedback_filed", "occurrence_id": aid + "#9", "issue_entry": 3})

    def test_long_texts_stay_inside_the_trackers_limits(self):
        aid, _ = self.release()
        self.due(aid)
        self.start(aid, "sess-1")
        long = "é" * 9000
        self.verdict("sess-1", "revise", [late_fault("guide", "broken behaviour", text=long, evidence=long)])
        [item] = [i for i in self.store.pending_feedback() if i["feedback_id"] is None]
        request = item["issue_request"]
        for key, limit in (("feature", 120), ("title", 200), ("symptom", 8000), ("evidence", 8000)):
            self.assertLessEqual(len(request[key].encode()), limit, key)
        self.assertTrue(request["evidence"].endswith("name the code line or request that proves it."))

    def test_a_new_release_of_the_task_closes_it(self):
        waiting, _ = self.release()
        self.store.supersede(waiting)
        self.assertEqual(self.late(waiting)["late_audit"], "never")
        done, _ = self.release()
        self.due(done)
        self.start(done, "sess-1")
        self.verdict("sess-1", "pass", [finding("guide")])
        self.store.supersede(done)
        self.assertEqual(self.late(done)["late_audit"], "passed")

    def test_the_brief_is_written_outside_the_lock_and_waits_until_then(self):
        aid, _ = self.release()
        self.assertEqual(self.briefs, [False])
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=?", (audit.LATE_BRIEF_PENDING, aid))
        self.due(aid)
        self.assertEqual([r for r in self.call({"action": "pending"})["launches"] if r["role"] == "postbuild"], [])
        self.store.late_brief(aid, "")
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))

    def test_a_try_ending_within_an_hour_of_the_end_is_the_last(self):
        for end in ("failed", "timed out"):
            aid, _ = self.release()
            self.back(aid, audit.LATE_AUDIT_SECONDS - audit.LATE_TRY_SECONDS + 60)
            self.due(aid)
            started = self.start(aid, "sess-" + aid)
            if end == "failed":
                self.call({"action": "launch_failed", "launch_id": started["id"], "reason": "crashed"})
            else:
                with self.store.db:
                    self.store.db.execute("UPDATE auditor_launches SET deadline_at=? WHERE id=?",
                                          (time.time() - 1, started["id"]))
                self.call({"action": "pending"})
            self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"), end)
            self.assertEqual(len(self.launches(aid)), 1, end)

    def test_a_brief_that_fails_ends_it_as_never(self):
        broken = self.store.settled_findings
        self.store.settled_findings = lambda *a: (_ for _ in ()).throw(RuntimeError("db"))
        try:
            aid, _ = self.release()
        finally:
            self.store.settled_findings = broken
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))

    def test_the_brief_reads_the_store_only_under_the_lock(self):
        held = []
        for name in ("settled_findings", "pass_note", "intent_record", "snapshot"):
            real = getattr(self.store, name)
            def spy(*a, _real=real, **k):
                if inside:
                    held.append(self.broker.lock.holder_ident == threading.get_ident())
                return _real(*a, **k)
            setattr(self.store, name, spy)
        inside = []

        def brief(job):
            inside.append(True)
            host.Broker._late_audit_brief(self.broker, job)
        self.broker._late_audit_brief = brief
        self.briefs.clear()
        self.release()
        self.assertEqual(self.briefs, [False])
        self.assertTrue(held and all(held), held)
        # Shutdown waits for it (_join_report_openers).
        self.assertEqual([t.name for t in self.broker._report_openers], ["late-audit-brief"])

    def test_a_left_over_placeholder_is_written_again_once_then_never(self):
        aid, _ = self.release()
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=?", (audit.LATE_BRIEF_PENDING, aid))
        self.due(aid)
        self.back(aid, host.LATE_BRIEF_STALE_SECONDS + 1)
        self.due(aid)
        self.broker._late_audit_brief = lambda job: None  # the second thread is lost as well
        self.broker._report_openers = []
        self.call({"action": "pending"})
        self.assertEqual([t.name for t in self.broker._report_openers], ["late-audit-brief"])  # shutdown waits for it
        while self.started:
            self.started.pop(0)()
        self.assertEqual(self.late(aid)["late_audit"], "waiting")
        self.call({"action": "pending"})  # the next poll, seconds later: the retry still has its time
        self.assertEqual(self.late(aid)["late_audit"], "waiting")
        retried = self.broker._late_brief_retried
        for launch in retried:
            retried[launch] -= host.LATE_BRIEF_STALE_SECONDS + 1
        self.call({"action": "pending"})
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))

    def test_no_retry_while_the_first_brief_still_runs(self):
        aid, _ = self.release()
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=?", (audit.LATE_BRIEF_PENDING, aid))
        self.back(aid, host.LATE_BRIEF_STALE_SECONDS + 1)
        self.due(aid)
        self.broker._late_brief_running = {aid}
        self.call({"action": "pending"})
        self.assertEqual(self.started, [])
        self.assertEqual(self.broker.__dict__.get("_late_brief_retried", {}), {})

    def test_a_slow_failure_never_undoes_a_written_brief(self):
        aid, _ = self.release()
        message = self.launches(aid)[0]["message"]
        self.assertNotEqual(message, audit.LATE_BRIEF_PENDING)
        self.store.late_brief(aid, "")  # a second, failing thread ends late
        self.assertEqual(self.late(aid)["late_audit"], "waiting")
        self.assertEqual(self.launches(aid, "pending")[0]["message"], message)

    def test_a_placeholder_still_there_after_a_day_ends_as_never(self):
        aid, _ = self.release()
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=?", (audit.LATE_BRIEF_PENDING, aid))
        self.back(aid, audit.LATE_AUDIT_SECONDS + 1)
        self.call({"action": "pending"})
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))
        self.assertEqual(self.launches(aid, "pending", "launched"), [])

    def test_a_placeholder_of_a_task_without_its_draft_ends_at_once(self):
        aid, _ = self.release(draft=False)
        with self.store.db:
            self.store.db.execute("UPDATE auditor_launches SET message=? WHERE audit_id=?", (audit.LATE_BRIEF_PENDING, aid))
        self.due(aid)
        self.call({"action": "pending"})
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))

    def test_a_missing_draft_ends_it(self):
        aid, _ = self.release(draft=False)
        self.due(aid)
        page = self.call({"action": "pending"})
        self.assertEqual([r for r in page["launches"] if r["role"] == "postbuild"], [])
        self.assertEqual(tuple(self.late(aid))[:2], ("complete", "never"))

    def test_administrators_see_the_fault_and_no_run_starts(self):
        aid, job = self.release()
        self.due(aid)
        self.start(aid, "sess-1")
        self.verdict("sess-1", "revise", [late_fault("guide", "security", text="Check the owner")])
        self.store.feedback_filed(aid + "#1", 57)
        events = host.scheduler_module.ownership.EventLog(Path(self.temp.name) / "events.sqlite")
        found = host.Broker._late_audit_incidents(self.broker, time.time())
        events.sync_incidents(list(found.values()), time.time())
        [problem] = events.incidents()["incidents"]
        self.assertEqual(problem["rule"], "late_audit_fault")
        self.assertIn("task-L1", problem["summary"])
        self.assertIn("1 proven fault: Check the owner (issue #57)", problem["summary"])
        self.assertIsNone(events.queue_run("steward", 3))
        self.assertEqual(host.Broker._late_audit_incidents(self.broker, time.time() + 7 * 86400 + 1), {})

    def test_the_gate_says_not_audited_when_the_user_let_it_go(self):
        aid, _ = self.release(paths=("crates/modules/access/src/x.rs",), high_ask=True)
        self.assertTrue(self.store.pass_note(aid).startswith("not audited:"))

    def test_late_audits_never_take_a_blocking_place(self):
        aid, _ = self.release()
        self.due(aid)
        blocking = []
        for n in range(3):
            other = self.store.create_audit("block-%d" % n, "s", None, ["docs/b.md"], "t")["id"]
            self.store.snapshot_intent(other, [{"role": "user", "text": "Fix b"}], {"sections": []})
            self.store.freeze_intent(other, [{"id": "guide", "text": "Fix b"}], "broker", "frozen")
            blocking.append(self.store.enqueue_launch(other, "prebuild", "agent-pre", "Check")["id"])
        handed = [r["id"] for r in self.call({"action": "pending"})["launches"]]
        self.assertEqual(len(handed), 4)
        self.start(aid, "sess-late")
        for launch, session in zip(blocking, ("b1", "b2", "b3")):
            self.call({"action": "ack", "launch_id": launch, "session_id": session, "model": "m"})
        more = []
        for n in range(3):
            other = self.store.create_audit("more-%d" % n, "s", None, ["docs/b.md"], "t")["id"]
            self.store.snapshot_intent(other, [{"role": "user", "text": "Fix b"}], {"sections": []})
            self.store.freeze_intent(other, [{"id": "guide", "text": "Fix b"}], "broker", "frozen")
            more.append(self.store.enqueue_launch(other, "prebuild", "agent-pre", "Check")["id"])
        for launch in blocking:  # the three blocking auditors finish
            self.store.finish_launches(self.store.launch_view(launch)["audit_id"], "prebuild")
        self.assertEqual(sorted(r["id"] for r in self.call({"action": "pending"})["launches"]), sorted(more))
        self.assertLess(self.store.open_launch_count(), audit.BLOCKING_AUDITORS + 1)
        self.assertEqual(self.store.db.execute("SELECT COUNT(*) FROM auditor_launches WHERE role='postbuild' AND "
                                               "status IN ('pending','launched')").fetchone()[0], 1)
        for launch in more:
            self.store.finish_launches(self.store.launch_view(launch)["audit_id"], "prebuild")
        for _ in range(2):
            self.release()
        self.assertEqual(self.store.open_launch_count(), 0)  # waiting late audits stop no automatic rerun

    def test_every_kind_of_release_gets_its_late_audit(self):
        cases = [self.release(paths=("docs/app.md",)), self.release(paths=("docs/local.md",), user="t480"),
                 self.release(paths=("docs/member.md",))]
        for (aid, job), path in zip(cases, ("docs/app.md", "docs/local.md", "docs/member.md")):
            row = self.store.db.execute("SELECT job_id,late_audit FROM audits WHERE id=?", (aid,)).fetchone()
            self.assertEqual(tuple(row), (job["job_id"], "waiting"))
            message = self.launches(aid)[0]["message"]
            self.assertIn(path, message)
            self.assertEqual([p for p in ("docs/app.md", "docs/local.md", "docs/member.md") if p in message], [path])
        page = self.call({"action": "pending"})
        self.assertEqual((page["verdicts"], page["builder_notes"]), ([], []))
        late = {aid for aid, _ in cases}
        self.assertEqual([row for row in self.store.open_audit_chats() if row["audit_id"] in late], [])
        # The pending poll above copied each late audit's state onto its release job.
        self.assertEqual({self.broker.jobs[job["job_id"]].get("late_audit") for _, job in cases}, {"waiting"})


class AskedAuditTests(HostAuditRequestTests):
    """docs/build-audit/late-audit.md: an administrator starts a late audit of any finished release."""

    def setUp(self):
        super().setUp()
        self.broker._audit_config = lambda: audit.assignments(self.setting)
        self.broker._incoming_lease = lambda trusted: None
        self.broker._commit_changes = host.Broker._commit_changes
        self.broker._audit_changes = lambda item: host.Broker._audit_changes(self.broker, item)
        self.broker._late_audit_sync = lambda: host.Broker._late_audit_sync(self.broker)
        self.broker.administrator = lambda trusted: trusted["user_id"] == "admin"
        self.broker.lock = host.BrokerLock()
        self.started = []
        self.broker._audit_thread = lambda name, target, *args: self.started.append((target, args))
        self.repo = Path(self.temp.name) / "repo"
        self.repo.mkdir()
        self.git("init", "-q")
        (self.repo / "a.txt").write_text("old\n")
        (self.repo / "gone.txt").write_text("bye\n")
        self.commit()
        (self.repo / "a.txt").write_text("new\nlines\n")
        (self.repo / "b.txt").write_text("added\n")
        (self.repo / "gone.txt").unlink()
        self.head = self.commit()
        patcher = unittest.mock.patch.object(host, "SOURCE", self.repo)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.setting = self.repo / "config/system/build-audit.json"
        self.setting.parent.mkdir(parents=True)
        self.assign()
        self.broker.work["task-A"] = {"task_id": "task-A", "summary": "Add b [origin=codex]", "user_id": "admin"}
        self.job = {"job_id": "job-a", "task_id": "task-A", "status": "completed", "operation": "build_deploy",
                    "changed_paths": ["a.txt"], "rebuild_closeout": {"commit": self.head}}
        self.broker.jobs["job-a"] = self.job

    def assign(self, **roles):
        self.setting.write_text(json.dumps({"prebuild": "", "report": "", "auditor": "", "steward": "", **roles}))

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=t", "-c", "user.email=t@example.test", *args],
                              capture_output=True, check=True, text=True).stdout.strip()

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def ask(self, user="admin"):
        return host.Broker._audit_now(self.broker, {"job_id": "job-a"}, {"user_id": user})

    def briefed(self):
        while self.started:
            target, args = self.started.pop(0)
            target(*args)

    def handout(self):
        return host.Broker._late_audit_handout(self.broker, self.store.pending_launches())

    def test_it_runs_with_the_auditors_off_and_reads_the_commit(self):
        audit = self.ask()["audit_id"]
        self.assertEqual(("waiting", True), (self.job["late_audit"], self.job["late_audit_asked"]))
        self.assertEqual([], self.handout())  # its brief is not written yet
        self.briefed()
        [launch] = self.handout()
        self.assertEqual(("build_auditor", "postbuild"), (launch["agent_id"], launch["role"]))
        self.assertIn("an administrator asked for this audit", launch["message"])
        self.assertIn("Add b", launch["message"])
        self.assertNotIn("origin=codex", launch["message"])
        item = host.Broker._audit_item(self.broker, audit)
        self.assertEqual([("v3/a.txt", "old\n", "new\nlines\n"), ("v3/b.txt", "", "added\n"), ("v3/gone.txt", "bye\n", "")],
                         host.Broker._audit_changes(self.broker, item))
        self.assertEqual("1\tnew\n2\tlines", host.Broker._audit_draft_file(self.broker, item, "a.txt", 1)["text"])
        with self.assertRaisesRegex(ValueError, "not in this release"):
            host.Broker._audit_draft_file(self.broker, item, "gone.txt", 1)

    def test_the_agent_the_setting_keeps_is_used_while_off_or_report_only(self):
        for roles in ({"auditor": "agent-x"}, {"report": "agent-x", "auditor": "agent-old"}):
            self.assign(**roles)
            audit_id = self.ask()["audit_id"]
            self.briefed()
            self.assertEqual("agent-x", self.handout()[0]["agent_id"])
            self.store.end_late(audit_id)

    def test_a_waiting_automatic_late_audit_makes_room_and_a_running_one_does_not(self):
        own = self.store.create_audit("task-A", "chat", None, ["a.txt"], "t")["id"]
        self.store.snapshot_intent(own, [{"role": "user", "text": "Write the guide"}], {})
        self.store.freeze_intent(own, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.record_timeout(own, "pre", "agent-pre")
        self.store.mark_deployed(own, "job-a", late={"agent_id": "agent-pre", "message": "Late"})
        self.job["audit_id"] = own
        with self.store.db:
            self.store.db.execute("UPDATE audits SET late_audit='running' WHERE id=?", (own,))
        with self.assertRaisesRegex(ValueError, "already waiting or running"):
            self.ask()
        with self.store.db:
            self.store.db.execute("UPDATE audits SET late_audit='waiting' WHERE id=?", (own,))
        asked = self.ask()["audit_id"]
        self.assertEqual("never", self.store.snapshot(own)["late_audit"])
        self.assertEqual(("waiting", True), (self.job["late_audit"], self.job["late_audit_asked"]))
        self.briefed()
        self.assertEqual([asked], [row["audit_id"] for row in self.handout()])
        pipeline = self.store.metrics(30)["pipeline"]
        self.assertEqual((0, 1), (pipeline["late"]["waiting"], pipeline["late"]["never"]))

    def test_a_proven_fault_never_says_the_release_was_not_audited(self):
        audit_id = self.ask()["audit_id"]
        self.briefed()
        launch = self.handout()[0]
        self.store.acknowledge_launch(launch["id"], "chat-1", "model")
        cid = self.store.snapshot(audit_id)["criteria"][0]["id"]
        self.store.record_verdict(audit_id, "post", "build_auditor", "revise", [{
            **finding(cid, "not met", "Fix a.txt"), "harm": "broken behaviour", "confidence": "proven"}], launch_id=launch["id"])
        [row] = self.store.late_faults(0)
        self.assertTrue(row["asked"])
        texts = [entry["issue_request"]["symptom"] for entry in self.store.pending_feedback()]
        texts += [found["summary"] for found in host.Broker._late_audit_incidents(self.broker, time.time()).values()]
        self.assertEqual(2, len(texts))
        for text in texts:
            self.assertIn("an administrator asked for", text.replace("An audit an", "an"))
            self.assertNotIn("without an audit", text)

    def test_the_chosen_auditor_is_used_and_one_audit_at_a_time(self):
        self.assign(prebuild="agent-pre")
        self.ask()
        with self.assertRaisesRegex(ValueError, "already waiting or running"):
            self.ask()
        self.briefed()
        self.assertEqual("agent-pre", self.handout()[0]["agent_id"])

    def test_the_tasks_own_audits_never_meet_it(self):
        asked = self.ask()["audit_id"]
        self.assertIsNone(self.store.latest_for_task("task-A"))
        self.assertEqual({}, self.store.states(["task-A"]))
        self.assertNotEqual(asked, self.store.create_audit("task-A", None, None, ["a.txt"], "next")["id"])

    def test_it_judges_what_the_release_was_judged_by(self):
        first = self.store.create_audit("task-A", "chat", None, ["a.txt"], "t")["id"]
        self.store.snapshot_intent(first, [{"role": "user", "text": "Write the guide"}], {})
        self.store.freeze_intent(first, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.job["audit_id"] = first
        snap = self.store.snapshot(self.ask()["audit_id"])
        self.assertEqual(["guide"], [item["id"] for item in snap["criteria"]])

    def test_what_it_refuses(self):
        with self.assertRaises(PermissionError):
            self.ask("someone")
        self.job["rebuild_closeout"] = {}
        with self.assertRaisesRegex(ValueError, "no commit"):
            self.ask()
        self.job.update(status="failed", rebuild_closeout={"commit": self.head})
        with self.assertRaisesRegex(ValueError, "Only a finished release"):
            self.ask()

    def test_a_verdict_ends_it_and_the_job_says_so(self):
        audit = self.ask()["audit_id"]
        self.briefed()
        launch = self.handout()[0]
        self.store.acknowledge_launch(launch["id"], "chat-1", "model")
        self.assertEqual("running", self.store.snapshot(audit)["late_audit"])
        criteria = [item["id"] for item in self.store.snapshot(audit)["criteria"]]
        self.store.record_verdict(audit, "post", "build_auditor", "pass", [finding(cid) for cid in criteria],
                                  launch_id=launch["id"])
        host.Broker._late_audit_sync(self.broker)
        self.assertEqual("passed", self.job["late_audit"])
        self.assertTrue(self.ask()["audit_id"])  # and it may be asked again


class PerBuildAuditTests(AskedAuditTests):
    """docs/build-audit/per-build.md: one build's own switches, its card and the handover to an outside agent."""

    PAGE = {"user_id": "admin", "session_id": "ws", "administrator": True}

    def setUp(self):
        super().setUp()
        broker = self.broker
        broker._audit_config = lambda: audit.assignments(self.setting)
        broker._audit_stages = lambda: audit.stage_switches(self.setting)
        broker._audit_wake_queue = lambda: None
        broker._last_released_task = lambda item: None
        broker._change_of = lambda base, task: "chg1:" + "a" * 64
        broker.state = Path(self.temp.name) / "state"
        self.item = broker.work["task-A"]
        self.item.update(job_id="job-a", status="closed", workspace="ws")

    def waiting_release(self, **fields):
        self.job.update(status="queued", **fields)
        self.job.pop("rebuild_closeout", None)
        folder = self.broker.state / "job-a"
        folder.mkdir(parents=True)
        for name in ("base.tar", "task.tar"):
            (folder / name).write_bytes(b"x")

    def switch(self, stage, on, trusted=None):
        return host.Broker._audit_switch(self.broker, {"job_id": "job-a", "stage": stage, "on": on}, trusted or self.PAGE)

    def card(self):
        return host.Broker._audit_card(self.broker, {"job_id": "job-a"}, self.PAGE)

    def test_switched_on_while_the_auditors_are_off_a_waiting_release_waits_for_its_verdict(self):
        self.waiting_release(operation="ui_deploy")
        shown = self.switch("pre", True)["switches"]
        self.assertEqual((True, "admin", "off"), (shown["pre"]["on"], shown["pre"]["set"]["by"], shown["setting"]))
        audit_id = self.job["audit_id"]
        [launch] = self.store.pending_launches()
        self.assertEqual(("prebuild", "build_auditor"), (launch["role"], launch["agent_id"]))
        host.Broker._audit_skip_unassigned(self.broker, audit_id)  # the setting is off, this build's switch is not
        self.assertEqual("hold", self.store.deploy_gate(audit_id)["decision"])
        self.assertIsNotNone(host.Broker._audit_queue_wait(self.broker, self.job))
        self.assertEqual("waiting", self.card()["audits"][0]["result"])
        self.switch("pre", False)
        self.assertTrue(self.store.deploy_gate(audit_id)["deploy"])
        self.assertEqual("skipped", self.card()["audits"][0]["result"])
        self.switch("pre", True)  # on again: a new audit, for the skipped one holds nothing
        self.assertNotEqual(audit_id, self.job["audit_id"])
        self.assertEqual("hold", self.store.deploy_gate(self.job["audit_id"])["decision"])

    def test_switched_off_for_one_build_while_the_auditors_block(self):
        self.assign(prebuild="agent-pre", auditor="agent-pre")
        self.assertTrue(host.Broker._audit_applies(self.broker, self.item))
        self.waiting_release()
        self.switch("pre", False)
        self.assertFalse(host.Broker._audit_applies(self.broker, self.item))
        self.assertTrue(host.Broker._audit_applies(self.broker, {"task_id": "other"}))

    def test_a_release_going_live_or_built_with_others_can_no_longer_be_switched(self):
        self.waiting_release()
        self.job["status"] = "running"
        self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, self.job))
        with self.assertRaisesRegex(ValueError, "going live"):
            self.switch("pre", True)
        self.job["status"] = "queued"  # sent back to the queue: it passes the gate again
        self.assertEqual("", host.Broker._audit_choice_closed(self.broker, self.item, self.job))
        self.assertNotIn("audit_choice", self.item)
        self.job.pop("audit_gate_closed")
        self.job.update(status="running", phase="batched_waiting")
        with self.assertRaisesRegex(ValueError, "together with other releases"):
            self.switch("pre", True)
        self.job.update(status="completed")
        for stage in ("pre", "post"):
            with self.assertRaisesRegex(ValueError, "Use Audit now"):
                self.switch(stage, True)

    def test_only_an_administrator_on_the_page_switches(self):
        self.waiting_release()
        for trusted in (USER, {**self.PAGE, "user_id": "t480", "local_caller": True}):
            with self.assertRaises(PermissionError):
                self.switch("pre", True, trusted)

    def test_a_release_whose_audit_cannot_open_keeps_its_switch(self):
        self.waiting_release()
        self.broker._audit_begin = unittest.mock.Mock(side_effect=ValueError("no"))
        with self.assertRaises(ValueError):
            self.switch("pre", True)
        self.assertIsNone(self.item.get("audit_choice"))
        self.assertNotIn("audit_id", self.job)

    def test_audit_after_release_starts_once_the_commit_is_there_and_the_switches_move_to_the_job(self):
        self.waiting_release()
        self.switch("post", True)
        host.Broker._audit_settle_choices(self.broker)
        self.assertIn("audit_choice", self.item)
        self.job.update(status="completed", finished_at=time.time())
        host.Broker._audit_settle_choices(self.broker)
        self.assertIn("audit_choice", self.item)  # no commit yet
        self.job["rebuild_closeout"] = {"commit": self.head}
        host.Broker._audit_settle_choices(self.broker)
        self.assertNotIn("audit_choice", self.item)
        self.assertEqual("waiting", self.job["late_audit"])
        card = self.card()
        self.assertEqual((True, "admin", "This release is live."),
                         (card["switches"]["post"]["on"], card["switches"]["post"]["set"]["by"], card["switches"]["post"]["locked"]))
        self.assertEqual([("post", "waiting", "app")], [(a["stage"], a["result"], a["by"]) for a in card["audits"]])

    def test_an_automatic_late_audit_is_dropped_when_switched_off(self):
        self.assign(prebuild="agent-pre")
        own = self.store.create_audit("task-A", "chat", None, ["a.txt"], "t")["id"]
        self.store.snapshot_intent(own, [{"role": "user", "text": "Write the guide"}], {})
        self.store.freeze_intent(own, [{"id": "guide", "text": "Write the guide"}], "broker", "frozen")
        self.store.record_timeout(own, "pre", "agent-pre")
        self.item["audit_id"] = self.job["audit_id"] = own
        self.assertEqual("agent-pre", host.Broker._late_audit_wanted(self.broker, self.job)["agent_id"])
        self.item["audit_choice"] = {"post": {"on": False, "by": "admin", "at": 1}}
        self.assertIsNone(host.Broker._late_audit_wanted(self.broker, self.job))

    def test_the_requests_are_kept_with_the_release_while_the_auditors_are_off(self):
        self.assertEqual({"user_requests": ["Add b please"]}, host.Broker._audit_kept_words(
            self.broker, {**self.item, "user_requests": ["Add b please"]}, {}))
        kept = host.Broker._audit_kept_words(self.broker, self.item, {"requests": ["u2"], "intent": {"raw_messages": [
            {"role": "user", "text": "Hello", "label": "u1"}, {"role": "user", "text": "Add b now", "label": "u2"}]}})
        self.job.update(kept)
        audit_id = self.ask()["audit_id"]
        self.assertEqual(["Add b now"], [c["text"] for c in self.store.snapshot(audit_id)["criteria"]])

    def test_a_handed_over_audit_carries_the_auditors_own_brief_and_records_an_outside_result(self):
        hand = lambda: host.Broker._audit_handover(self.broker, {"job_id": "job-a"}, self.PAGE)
        given = hand()
        self.assertEqual("build_auditor", given["agent_id"])
        self.assertIn("This release is already live", given["message"])
        self.assertIn("git -C " + str(self.repo) + " show " + self.head, given["guide"])
        self.assertIn("audit " + given["audit_id"] + " --outside", given["guide"])
        self.assertEqual(given["audit_id"], hand()["audit_id"])  # copied twice: one audit
        self.assertEqual("handed", self.job["late_audit"])
        self.assertEqual([], self.store.pending_launches())
        asked = self.ask()["audit_id"]  # the app's own auditor may still judge it
        self.assertNotEqual(asked, given["audit_id"])
        cid = self.store.snapshot(given["audit_id"])["criteria"][0]["id"]
        record = lambda: host.Broker._audit_outside_result(self.broker, {
            "action": "outside_result", "audit_id": given["audit_id"], "by": "Reviewer", "verdict": "revise", "findings": [{
                **finding(cid, "not met", "Fix a.txt"), "harm": "broken behaviour", "confidence": "proven"}]})
        self.assertEqual("faults", record()["result"])
        with self.assertRaisesRegex(ValueError, "already has its result"):
            record()
        shown = next(a for a in self.card()["audits"] if a["audit_id"] == given["audit_id"])
        self.assertEqual(("outside", "Reviewer", 1, "checked"), (shown["by"], shown["who"], shown["runs"], shown["said"]))
        self.assertIsNone(shown["faults"][0]["issue"])
        self.store.feedback_filed(given["audit_id"] + "#1", 77)
        self.assertEqual(77, next(a for a in self.card()["audits"] if a["audit_id"] == given["audit_id"])["faults"][0]["issue"])

    def test_a_finished_release_shows_the_setting_it_was_released_under(self):
        mode = lambda name: unittest.mock.patch.object(host, "audit_setting", lambda: name)
        self.job["status"] = "running"
        with mode("off"):
            self.assertTrue(host.Broker._audit_deploy_allowed(self.broker, self.job))
        self.job["status"] = "completed"
        with mode("blocking"):
            shown = self.card()["switches"]
            self.assertEqual(("off", False, False), (shown["setting"], shown["pre"]["on"], shown["post"]["on"]))
            # Its task goes on: the finished release keeps its own switch, and the open task's cannot be set from its card.
            self.job["audit_choice"] = {"post": {"on": True, "by": "admin", "at": 5}}
            self.item.update(status="open", audit_choice={"post": {"on": False, "by": "other", "at": 9}})
            self.assertEqual("admin", self.card()["switches"]["post"]["set"]["by"])
            with self.assertRaisesRegex(ValueError, "Use Audit now"):
                self.switch("post", False)
            self.job.pop("audit_setting")  # released before this was kept
            shown = self.card()["switches"]
            self.assertEqual((None, None), (shown["setting"], shown["pre"]["on"]))

    def test_a_gate_that_waited_on_an_audit_switched_off_and_on_asks_the_new_one(self):
        self.waiting_release(operation="ui_deploy")
        self.switch("pre", True)
        self.job.update(status="running", audit_wait_until=time.time() + 60)
        first, asked = self.job["audit_id"], []

        def pause(_seconds):
            self.switch("pre", False)
            self.switch("pre", True)

        def gate(audit_id):
            asked.append(audit_id)
            return {"deploy": audit_id == first, "decision": "allow" if audit_id == first and len(asked) > 2 else "hold"
                    if audit_id == first else "revise", "reason": "sent back"}

        self.broker._audit_gate, self.broker._audit_start_waiting = gate, lambda job: None
        self.broker._audit_hold_clock = lambda *args: None
        with unittest.mock.patch.object(host.time, "sleep", pause):
            self.assertFalse(host.Broker._audit_deploy_allowed(self.broker, self.job))
        self.assertEqual(self.job["audit_id"], asked[-1])
        self.assertNotEqual(first, asked[-1])
