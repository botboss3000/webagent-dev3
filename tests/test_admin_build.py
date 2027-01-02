import copy
import hashlib
import sqlite3
import asyncio
import os
import socket
import subprocess
import importlib.util
import io
import re
import json
from pathlib import Path
import tarfile
import tempfile
import threading
import time
import unittest
from types import SimpleNamespace
import uuid
from unittest.mock import ANY, Mock, patch

PATH = Path(__file__).resolve().parents[1] / "build-service/host.py"
spec = importlib.util.spec_from_file_location("admin_build", PATH)
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)
# A request on a draft edited just now waits this long before the broker lock (2 s live, #563), and most tests edit and
# then act at once. Tests that prove the wait set their own (test_tree_read_ahead, test_rebase_ahead).
host.TREE_SETTLE_SECONDS = 0.05
# Fixtures read the dashboard right after changing jobs; the read cache would hide that.
host.READ_CACHE_SECONDS = 0
host.Broker.prepare_starts = False  # these suites expect a start within the call; test_prepared_start covers the default


def context(version="one", extra=None):
    files = {"v3/Dockerfile": "FROM test " + version,
             "v3/Cargo.toml": "fixture", "v3/Cargo.lock": "locked"}
    files.update(extra or {})
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w") as archive:
        for name, body in files.items():
            info = tarfile.TarInfo(name)
            data = body.encode()
            info.size, info.mode = len(data), 0o644
            archive.addfile(info, io.BytesIO(data))
    return stream.getvalue()


class FakeRunner:
    def release_healthy(self):
        """Fixture deployments are healthy; the closeout's own checks are covered in test_scheduler_broker."""
        return True
    def compiler_runtime(self,*args,**kwargs):
        return {"image":"sha256:"+"7"*64}
    def engine_execution_modes(self,expected_revision=None,boot_wait=0):
        """Legacy publication fixtures model live execution in both consumers."""
        return {"api":"live","loop":"live"}
    def engine_hot_swappable(self):
        return True
    def build_engine_artifacts(self,job_id,source_root=None):
        """Legacy publication fixtures have no engine component descriptor."""
        return []
    def __init__(self):
        self.blob = context()
        self.source_config=host.CONFIG
        self.secrets = ["NEVER-EXPOSE-THIS"]
        self.calls = []
        self.containers = {name: {"Id": name+"-initial", "Image": "sha256:" + "1" * 64,
                           "State": {"Status": "running", "Health": {"Status": "healthy"}},
                           "Config": {"Env": ["TOKEN=NEVER-EXPOSE-THIS"]}, "HostConfig": {"Memory": 5}}
                           for name in host.TARGETS}
        self.change_during_build = False
        self.low_space = False
        self.block = None
        self.fail_create = False
        self.require_both_started = False
        self.export_entered = None
        self.export_release = None
        self.stop_entered = None
        self.stop_release = None
        self.hot_assets = False
        self.asset_id = None
        self.staged_assets = set()
        self.fail_verify_ui = False

    def check_space(self, minimum):
        self.calls.append(("space", minimum))
        if self.low_space:
            raise ValueError("development build needs more disk space")
        return minimum

    def prepare_build_space(self):
        self.calls.append(("prepare_space", host.MIN_SEQUENCE_FREE))
        return self.check_space(host.MIN_SEQUENCE_FREE)

    def snapshot(self, inspection=False):
        return getattr(self, "inspection_blob", self.blob) if inspection else self.blob

    def live_identities(self):
        return tuple(self.containers[name]["Id"] for name in host.TARGETS[:2])

    def inspect(self, name):
        self.calls.append(("inspect", name))
        return copy.deepcopy(self.containers[name])

    def build(self, blob, job, role):
        self.calls.append(("build", role, host.context_digest(blob)[0]))
        if self.block:
            self.block.wait(5)
        if self.change_during_build:
            self.blob = context("changed")
        return "sha256:" + ("a" if role == "api" else "b") * 64, "TOKEN=NEVER-EXPOSE-THIS\nAuthorization: Bearer hidden\n"

    # Simulate candidate-image admission before any consumer replacement effects.
    def preflight_deploy_images(self,images,job_id):
        self.calls.append(("image_preflight",dict(images)))
        if getattr(self,"missing_deploy_role",None):
            raise RuntimeError("Prepared deployment image unavailable")
        return dict(images)

    def export(self, images, destination):
        self.calls.append(("export", images))
        if self.export_entered:
            self.export_entered.set()
            self.export_release.wait(5)
        destination.write_bytes(b"rollback image fixture")

    def stop(self, name, seconds=30):
        self.calls.append(("stop", name))
        self.containers[name]["State"]["Status"] = "exited"
        if self.stop_entered:
            self.stop_entered.set()
            self.stop_release.wait(5)

    def rename(self, name, target):
        self.calls.append(("rename", name, target))
        self.containers[target] = self.containers.pop(name)

    def create(self, name, image, previous, release_root=None, as_name=None):
        self.calls.append(("create", name, image, release_root))
        if self.fail_create:
            raise RuntimeError("TOKEN=NEVER-EXPOSE-THIS create failure")
        self.containers[as_name or name] = copy.deepcopy(previous)
        self.containers[as_name or name]["Image"] = image
        self.containers[as_name or name]["State"]["Status"] = "created"
        if name == host.TARGETS[0] and release_root is not None:
            self.hot_assets = True

    def start(self, name):
        self.calls.append(("start", name))
        self.containers[name]["State"]["Status"] = "running"

    def healthy(self, name, expected):
        self.calls.append(("healthy", name))
        if self.require_both_started:
            started = {call[1] for call in self.calls if call[0] == "start"}
            if not set(host.TARGETS) <= started:
                return False
        return self.containers[name]["Image"] == expected and self.containers[name]["State"]["Status"] == "running"

    def promote_checkout(self, before, after, changed, base=None, skipped=None):
        self.calls.append(("promote", tuple(changed)))
        if skipped is None:
            self.blob = after
            return
        # Synchronize copies only the named files, like the real checkout promotion.
        files = host.release.entries(self.blob, host.context_digest)
        files.update({name: value for name, value in host.release.entries(after, host.context_digest).items() if name in changed})
        self.blob = host.release.archive(files, host.context_digest)

    def commit_release(self, paths, message):
        self.calls.append(("commit_release", tuple(paths), message))
        return "c" * 40

    def checkout_matches(self, blob, changed):
        return host.release.entries(self.blob, host.context_digest) == host.release.entries(blob, host.context_digest)

    def stage_assets(self, blob, job_id):
        self.calls.append(("stage_assets", job_id))
        self.staged_assets.add(job_id)

    def validate_ui(self, job_id, changed, *, baseline=False):
        self.calls.append(("validate_ui", tuple(changed)))

    def current_asset_id(self):
        return self.asset_id

    def activate_assets(self, job_id):
        if job_id not in self.staged_assets:
            raise ValueError("unstaged asset fixture")
        self.calls.append(("activate_assets", job_id))
        self.asset_id = job_id

    def ui_hot_swappable(self):
        return self.hot_assets

    def verify_ui(self, changed=()):
        self.calls.append(("verify_ui", tuple(changed)))
        if self.fail_verify_ui:
            raise RuntimeError("UI response mismatch")


class BuildTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.state = Path(self.temp.name) / "jobs"
        self.runner = FakeRunner()
        # These tests cover builds, not the build audit: keep the live auditor assignments out of every broker they start.
        import unittest.mock
        audit_off = unittest.mock.patch.object(host.Broker, "_audit_config", lambda self: None)
        audit_off.start()
        self.addCleanup(audit_off.stop)
        self.broker = host.Broker(self.state, self.runner)
        self.workspace = str(uuid.uuid4())
        self.trusted = {"user_id": "fixture-user", "session_id": self.workspace, "lease_until": time.time() + 30, "access_fingerprint": "f" * 64}

    def tearDown(self):
        self.broker.shutdown()
        self.temp.cleanup()

    def call(self, name, args=None, trusted=None, workspace=None):
        return self.broker.handle({"id": "fixture", "name": name, "arguments": args or {}, "timeout_seconds": 60,
                                  "trusted": trusted or self.trusted, "workspace": workspace or self.workspace})

    def build(self, request_id="build-fixture"):
        digest = host.context_digest(self.runner.snapshot())[0]
        return self.call("v3_build_image", {"request_id": request_id, "expected_inputs_sha256": digest})


    def queue_fixture(self, edits, base=None, user="fixture-user", workspace=None):
        job_id = str(uuid.uuid4())
        folder = self.state / job_id
        folder.mkdir()
        baseline = base or context(extra={"v3/README.md": "baseline"})
        after = context(extra=edits)
        (folder / "base.tar").write_bytes(baseline)
        (folder / "task.tar").write_bytes(after)
        job = {"job_id": job_id, "status": "queued", "phase": "waiting",
               "operation": "build_deploy", "isolated": True,
               "created_at": len(self.broker.jobs), "user_id": user,
               "workspace": workspace or self.workspace, "access_fingerprint": "f" * 64}
        self.broker.jobs[job_id] = job
        return job

    def test_queue_preflight_conflicts_identical_edits_and_no_effects(self):
        first = self.queue_fixture({"v3/README.md": "first"})
        second = self.queue_fixture({"v3/README.md": "second"})
        before = copy.deepcopy(self.broker.jobs)
        report = self.broker._view(first)["queue_preflight"]
        self.assertEqual(report["status"], "conflicts")
        self.assertEqual(report["peers"][0]["paths"], ["v3/README.md"])
        self.assertFalse(report["peers"][0]["shared_build_eligible"])
        self.assertEqual(self.broker.jobs, before)
        self.assertEqual(self.runner.calls, [])
        (self.state / second["job_id"] / "task.tar").write_bytes(context(extra={"v3/README.md": "first"}))
        peer = self.broker._queue_preflight(first)["peers"][0]
        self.assertTrue(peer["compatible"])
        self.assertTrue(peer["shared_build_eligible"])

    def test_queue_preflight_disjoint_sequential_and_delete_conflicts(self):
        first = self.queue_fixture({"v3/README.md": "baseline", "v3/src/a.rs": "one"})
        other = self.queue_fixture({"v3/README.md": "baseline", "v3/src/b.rs": "two"})
        self.assertEqual(self.broker._queue_preflight(first)["peers"][0]["overlap_count"], 0)
        self.broker.jobs.clear()
        first = self.queue_fixture({"v3/README.md": "first"})
        sequential = self.queue_fixture({"v3/README.md": "next"},
                                       base=context(extra={"v3/README.md": "first"}))
        self.assertTrue(self.broker._queue_preflight(first)["peers"][0]["compatible"])
        (self.state / first["job_id"] / "task.tar").write_bytes(context())
        self.assertFalse(self.broker._queue_preflight(first)["peers"][0]["compatible"])

    def test_queue_preflight_authority_and_started_build_reasons(self):
        first = self.queue_fixture({"v3/README.md": "first"})
        other = self.queue_fixture({"v3/README.md": "baseline", "v3/src/private.rs": "other"},
                                   user="other-user", workspace=str(uuid.uuid4()))
        self.assertEqual(self.broker._queue_preflight(first)["peer_count"], 0)
        peer = self.broker._queue_preflight(first, administrator=True)["peers"][0]
        self.assertEqual(peer["reason"], "Different caller or authorization")
        other["user_id"], other["workspace"] = first["user_id"], first["workspace"]
        other["status"] = "running"
        self.assertEqual(self.broker._queue_preflight(first)["peers"][0]["reason"], "Build already started")
        other["status"], other["operation"] = "queued", "ui_deploy"
        self.assertEqual(self.broker._queue_preflight(first)["peers"][0]["reason"], "Fast releases run separately")

    def test_queue_preflight_bounded_and_unavailable(self):
        first = self.queue_fixture({"v3/README.md": "first"})
        for number in range(24):
            self.queue_fixture({"v3/README.md": "edit-" + str(number)})
        report = self.broker._queue_preflight(first)
        self.assertTrue(report["truncated"])
        self.assertLessEqual(len(host.canonical(report)), 1536)
        (self.state / first["job_id"] / "base.tar").write_bytes(b"invalid archive")
        self.assertEqual(self.broker._queue_preflight(first)["status"], "unavailable")

    def test_a_long_summary_is_shortened_at_a_word_and_keeps_who_made_it(self):
        maker = "[origin=claude-code; session=" + "Long session name " * 4 + "; session_id=" + "a" * 36 + "]"
        sentence = "Rename the delivery page and " + "correct every link to it " * 10
        sentence += "for issue #12 "  # in the part that is cut off: the task still works on it
        begin = {"action": "begin", "task_id": "long-summary", "summary": sentence + maker, "mode": "isolated"}
        reply = self.call("v3_build_work", begin)
        kept = next(item["summary"] for item in self.broker.work.values() if item["task_id"] == "long-summary")
        words, said = kept.split("… ")
        self.assertEqual(maker, said)
        self.assertLessEqual(len(words) + 1, 200)
        self.assertTrue(sentence.startswith(words + " "), words)  # cut between two words
        self.assertIn(kept, reply["summary_shortened"])
        self.assertEqual([12], next(host.task_issues(i) for i in self.broker.work.values() if i["task_id"] == "long-summary"))
        self.assertEqual("open", self.call("v3_build_work", begin)["status"])  # the same begin again is no change
        fit = "x" * 200 + " " + maker
        self.assertEqual((fit, False), host.fit_summary(fit))
        self.assertEqual(200, len(host.fit_summary("y" * 900)[0]))
        self.assertEqual(("one two", False), host.fit_summary("one\ntwo"))
        named = "[origin=claude-code; session=Fix [urgent] menu; session_id=abc]"  # a chat name with brackets is kept whole
        self.assertTrue(host.fit_summary("word " * 50 + named)[0].endswith("… " + named))
        for bad in ("", "  ", None, 7):
            with self.assertRaisesRegex(ValueError, "requires summary"):
                host.fit_summary(bad)

    def plan_fixture(self):
        task = self.call("v3_build_work", {"action":"begin", "task_id":"plan-task", "summary":"plan", "mode":"isolated"})
        Path(task["workspace_path"], "README.md").write_text("planned edit")
        digest = self.call("v3_build_work", {"action":"status", "task_id":"plan-task"})["own"][0]["workspace_inputs_sha256"]
        return digest

    def test_preflight_warns_when_a_task_mixes_broker_code_and_app_files(self):
        """12-23: a broker install from a mixed task held every release and check until its full app build was done."""
        self.runner.blob = context(extra={"v3/README.md":"released", "v3/build-service/host.py":"x = 1\n", "v3/src/main.rs":"fn main() {}\n",
                                          "v3/web/app.js":"export const x = 1;\n"})
        task = self.call("v3_build_work", {"action":"begin", "task_id":"mixed-task", "summary":"mixed", "mode":"isolated"})
        Path(task["workspace_path"], "build-service/host.py").write_text("x = 2\n")
        Path(task["workspace_path"], "src/main.rs").write_text("fn main() { }\n")
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"mixed-task"})["release_plan"]
        self.assertIn("changes both the broker and the app", plan["warning"])
        self.assertIn("Release the broker part in its own task first", plan["warning"])
        Path(task["workspace_path"], "src/main.rs").write_text("fn main() {}\n")
        self.assertNotIn("warning", self.call("v3_build_work", {"action":"preflight", "task_id":"mixed-task"})["release_plan"])
        # Docs and test helpers beside broker code are an ordinary broker task.
        Path(task["workspace_path"], "docs").mkdir(exist_ok=True)
        Path(task["workspace_path"], "docs/x.md").write_text("note\n")
        Path(task["workspace_path"], "tests").mkdir(exist_ok=True)
        Path(task["workspace_path"], "tests/support.py").write_text("HELPER = 1\n")
        self.assertNotIn("warning", self.call("v3_build_work", {"action":"preflight", "task_id":"mixed-task"})["release_plan"])
        # Quick asset work (a hot web file) beside broker code needs no app build: no warning.
        Path(task["workspace_path"], "web/app.js").write_text("export const x = 2;\n")
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"mixed-task"})["release_plan"]
        self.assertNotIn("warning", plan)

    def test_begin_returns_the_digest_status_reports(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        begin = {"action":"begin", "task_id":"plan-task", "summary":"plan", "mode":"isolated"}
        first = self.call("v3_build_work", begin)
        status = lambda: self.call("v3_build_work", {"action":"status", "task_id":"plan-task"})["own"][0]["workspace_inputs_sha256"]
        self.assertEqual(first["workspace_inputs_sha256"], status())
        Path(first["workspace_path"], "README.md").write_text("planned edit")
        self.assertEqual(self.call("v3_build_work", begin)["workspace_inputs_sha256"], status())

    def test_finish_if_checked_requires_and_records_a_full_green_check(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        with self.assertRaisesRegex(ValueError,"finish --if-checked refused: this task has no check job"):
            self.call("v3_build_work", {"action":"finish", "task_id":"plan-task",
                "expected_inputs_sha256":digest, "if_checked":True})
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        self.broker.jobs["check-ok"] = {"job_id":"check-ok", "operation":"check", "task_id":"plan-task", "check_task":"test",
            "status":"completed", "created_at":time.time()-10, "inputs_sha256":digest, "rust_tests":{"status":"passed"}}
        item["last_check_job_id"] = "check-ok"
        receipt = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task",
            "expected_inputs_sha256":digest, "if_checked":True})
        self.assertEqual(self.broker.jobs[receipt["job_id"]]["check_evidence"]["job_id"], "check-ok")
    def test_finish_uses_the_strongest_valid_check_not_only_the_last(self):
        """12-22: a small check after a full one threw the full one's result away."""
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        base = {"operation":"check", "task_id":"plan-task", "status":"completed", "inputs_sha256":digest, "ownership_id":item["key"]}
        self.broker.jobs["full"] = {**base, "job_id":"full", "check_task":"test", "created_at":time.time()-20, "rust_tests":{"status":"passed"}}
        self.broker.jobs["small"] = {**base, "job_id":"small", "check_task":"python_test", "created_at":time.time()-5}
        self.broker.jobs["other-inputs"] = {**base, "job_id":"other-inputs", "check_task":"test", "inputs_sha256":"0"*64,
                                            "created_at":time.time()-1, "rust_tests":{"status":"passed"}}
        item["last_check_job_id"] = "small"
        receipt = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, "if_checked":True})
        self.assertEqual(self.broker.jobs[receipt["job_id"]]["check_evidence"]["job_id"], "full")
    def test_finish_still_refuses_with_the_latest_checks_reason_when_none_qualifies(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        self.broker.jobs["failed-test"] = {"job_id":"failed-test", "operation":"check", "task_id":"plan-task", "check_task":"test",
            "status":"completed", "created_at":time.time(), "inputs_sha256":digest, "ownership_id":item["key"], "rust_tests":{"status":"failed"}}
        item["last_check_job_id"] = "failed-test"
        with self.assertRaisesRegex(ValueError, "failed-t \\(test\\) failed on these inputs"):
            self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, "if_checked":True})
    def test_a_passed_ui_test_is_no_merge_evidence_when_rust_files_change(self):
        self.runner.blob = context(extra={"v3/README.md":"released", "v3/src/lib.rs":"fn a() {}"})
        task = self.call("v3_build_work", {"action":"begin", "task_id":"plan-task", "summary":"plan", "mode":"isolated"})
        Path(task["workspace_path"], "src/lib.rs").write_text("fn b() {}")
        digest = self.call("v3_build_work", {"action":"status", "task_id":"plan-task"})["own"][0]["workspace_inputs_sha256"]
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        self.broker.jobs["pages"] = {"job_id":"pages", "operation":"check", "task_id":"plan-task", "check_task":"ui_test", "status":"completed",
            "created_at":time.time(), "inputs_sha256":digest, "ownership_id":item["key"], "ui_test_result":{"status":"passed"}}
        item["last_check_job_id"] = "pages"
        receipt = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest})
        job = self.broker.jobs[receipt["job_id"]]
        self.assertNotIn("check_evidence", job)
        self.assertIn("does not cover the Rust files", job["evidence_choice"]["reason"])
    def test_an_older_pass_never_outweighs_a_newer_failure_on_the_same_inputs(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        base = {"operation":"check", "task_id":"plan-task", "status":"completed", "inputs_sha256":digest, "ownership_id":item["key"]}
        self.broker.jobs["pages-ok"] = {**base, "job_id":"pages-ok", "check_task":"ui_test", "created_at":time.time()-20,
                                        "ui_test_result":{"status":"passed"}}
        self.broker.jobs["tests-red"] = {**base, "job_id":"tests-red", "check_task":"test", "created_at":time.time()-5,
                                         "rust_tests":{"status":"failed"}}
        item["last_check_job_id"] = "tests-red"
        with self.assertRaisesRegex(ValueError, "tests-re .*failed on these inputs"):
            self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, "if_checked":True})
    def test_with_rust_changed_a_compile_check_wins_over_a_skipped_ui_test(self):
        self.runner.blob = context(extra={"v3/README.md":"released", "v3/src/lib.rs":"fn a() {}"})
        task = self.call("v3_build_work", {"action":"begin", "task_id":"plan-task", "summary":"plan", "mode":"isolated"})
        Path(task["workspace_path"], "src/lib.rs").write_text("fn b() {}")
        digest = self.call("v3_build_work", {"action":"status", "task_id":"plan-task"})["own"][0]["workspace_inputs_sha256"]
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        base = {"operation":"check", "task_id":"plan-task", "status":"completed", "inputs_sha256":digest, "ownership_id":item["key"]}
        self.broker.jobs["pages"] = {**base, "job_id":"pages", "check_task":"ui_test", "created_at":time.time(), "ui_test_result":{"status":"passed"}}
        self.broker.jobs["compiled"] = {**base, "job_id":"compiled", "check_task":"check", "created_at":time.time()-30,
                                        "feature_profile":"default", "tests_compiled":True}
        item["last_check_job_id"] = "pages"
        receipt = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, "if_checked":True})
        self.assertEqual(self.broker.jobs[receipt["job_id"]]["check_evidence"]["job_id"], "compiled")
    def failed_after_pass(self, reason):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
        base = {"operation":"check", "task_id":"plan-task", "inputs_sha256":digest, "ownership_id":item["key"]}
        self.broker.jobs["full-ok"] = {**base, "job_id":"full-ok", "check_task":"test", "status":"completed",
                                       "created_at":time.time()-20, "rust_tests":{"status":"passed"}}
        self.broker.jobs["later"] = {**base, "job_id":"later", "check_task":"combined", "status":"failed", "reason":reason,
                                     "created_at":time.time()-5}
        item["last_check_job_id"] = "later"
        return lambda: self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, "if_checked":True})
    def test_a_newer_failed_check_job_refuses_an_older_pass(self):
        finish = self.failed_after_pass("error[E0308]: mismatched types in compile:core")
        with self.assertRaisesRegex(ValueError, "later .*failed on these inputs"):
            finish()
    def test_a_combined_check_shaped_like_7e14908f_refuses_an_older_pass(self):
        """account-locks-r1's 7e14908f: both compiles passed, three filtered test parts failed, status failed."""
        finish = self.failed_after_pass("compile:core: passed in 212.5 s\nPart test:gate: passed in 26 s")
        later = self.broker.jobs["later"]
        later["check_parts_result"] = [{"part":"compile:default","status":"passed","tests_compiled":True},
            {"part":"compile:core","status":"passed"},{"part":"test:gate","status":"passed"},
            {"part":"test:actions_ledger","status":"failed"},{"part":"test:runtime","status":"failed"},{"part":"test:chat","status":"failed"}]
        with self.assertRaisesRegex(ValueError, "later .*failed on these inputs"):
            finish()
        later["status"] = "completed"  # by its parts alone, too
        with self.assertRaisesRegex(ValueError, "later .*failed on these inputs"):
            finish()
    def test_a_newer_check_that_stopped_before_any_work_is_skipped(self):
        finish = self.failed_after_pass("Cleanup busy: the check workspace is still being removed")
        self.assertEqual(self.broker.jobs[finish()["job_id"]]["check_evidence"]["job_id"], "full-ok")
    def test_a_failed_check_with_an_unclear_reason_counts_as_failed(self):
        finish = self.failed_after_pass("")
        with self.assertRaisesRegex(ValueError, "failed on these inputs"):
            finish()
    def test_merge_parts_note_names_the_missing_parts(self):
        self.assertIn("compile:core", host.merge_parts_note(["compile:default", "test:x"]))
        self.assertIn("compile:default", host.merge_parts_note(["compile:core"]))
        self.assertIsNone(host.merge_parts_note(["compile:live", "compile:core"]))
        self.assertIsNone(host.merge_parts_note(None))
    def test_preflight_reports_the_release_plan_finish_uses(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"plan-task"})["release_plan"]
        self.assertEqual(plan["inputs_sha256"], digest)
        self.assertEqual(plan["changed_paths"], ["v3/README.md"])
        job = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest,
            "expected_paths":["README.md"], "expected_operation":plan["operation"]})
        self.assertEqual(self.broker.jobs[job["job_id"]]["operation"], plan["operation"])

    def test_preflight_and_finish_record_each_step_under_the_lock(self):
        """12-23: per-step times of preflight and finish in performance.json, before moving work out of the lock."""
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        host._PERF["steps"].clear()
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"plan-task"})["release_plan"]
        self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest,
            "expected_paths":["README.md"], "expected_operation":plan["operation"]})
        steps = [s["step"] for s in host._PERF["steps"]]
        for part in ("snapshot", "live_blob", "candidates", "docs_index", "sync_report", "release_plan", "authorship",
                     "own_drift", "base_behind"):
            self.assertIn("preflight." + part, steps)
        for part in ("snapshot", "evidence", "early_candidate", "early_plan", "candidate_sync", "plan", "records"):
            self.assertIn("finish." + part, steps)
        self.assertIsNone(getattr(host._PERF_LOCAL, "active", None))  # the span ends with its request

    def test_preflight_reuses_the_plan_computed_before_the_lock_and_an_apply_computes_it_again(self):
        """12-23: the release plan is computed before the broker lock and reused under it; changed task bytes miss."""
        self.runner.blob = context(extra={"v3/README.md":"released"})
        self.plan_fixture()
        self.broker.plan_results._items.clear()
        held = []
        real = self.broker._release_plan
        def counted(*args):
            held.append(self.broker.lock.holder_ident is not None)
            return real(*args)
        with patch.object(self.broker, "_release_plan", side_effect=counted):
            first = self.call("v3_build_work", {"action":"preflight", "task_id":"plan-task"})["release_plan"]
            self.assertEqual(held, [False])  # computed once, before the lock; the locked part reused it
            item = next(i for i in self.broker.work.values() if i["task_id"] == "plan-task")
            (self.broker.work_dir / "trees" / item["key"] / "v3/README.md").write_text("edited again")
            second = self.call("v3_build_work", {"action":"preflight", "task_id":"plan-task"})["release_plan"]
            self.assertEqual(held, [False, False])  # new bytes: computed again (before the lock)
            with patch.object(self.broker, "_start_next"):
                self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":second["inputs_sha256"]})
            self.assertEqual(held, [False, False])  # both of finish's plans came from the preflight
        self.assertNotEqual(first["inputs_sha256"], second["inputs_sha256"])

    def test_preflight_reads_the_checkout_once_before_the_lock_and_finish_never_uses_that_read(self):
        """12-24: preflight's drift reports are advice and share one early read. A checkout that changed since must still
        be seen by finish, which decides what is released."""
        _, digest = self.drift_fixture()
        read, held = self.runner.snapshot, []
        def counted(*args, **kwargs):
            held.append(self.broker.lock.held_here())
            return read(*args, **kwargs)
        with patch.object(self.runner, "snapshot", counted):
            before = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})
            self.assertEqual([False], held)
            self.assertIsNone(host._PREFLIGHT_LOCAL.checkout)
            # The checkout moves during a preflight, after its read: that preflight reports the old state ...
            files = host.release.entries(self.runner.blob, host.context_digest)
            files["v3/README.md"] = (files["v3/README.md"][0], b"edited in the checkout meanwhile")
            real = self.broker._handle
            def moved(request):
                self.runner.blob = host.release.archive(files, host.context_digest)
                return real(request)
            with patch.object(self.broker, "_handle", moved):
                stale = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})
            self.assertEqual(before["synchronization"]["digest"], stale["synchronization"]["digest"])
            # ... and finish, told to go on with that report, reads the files as they are now and stops.
            held.clear()
            result = self.call("v3_build_work", dict(action="finish", task_id="sync-task", expected_inputs_sha256=digest,
                                                     expected_sync_digest=stale["synchronization"]["digest"], sync_decision="proceed"))
            self.assertIn(True, held)
        self.assertEqual("needs_decision", result["status"])
        self.assertNotEqual(stale["synchronization"]["digest"], result["synchronization"]["digest"])
        slots = [host._PREFLIGHT_SLOTS.acquire(blocking=False) for _ in range(2)]
        for taken in slots:
            if taken:host._PREFLIGHT_SLOTS.release()
        self.assertEqual([True] * 2, slots)  # every slot was given back

    def test_preflight_compares_with_the_checkout_before_the_lock(self):
        """#563 (12-25): 7 of 17 preflights seen holding the lock over 2 s were comparing. Other bytes compare again."""
        self.drift_fixture()
        files = host.release.entries(self.runner.blob, host.context_digest)
        files["v3/README.md"] = (files["v3/README.md"][0], b"edited in the checkout")
        self.runner.blob = host.release.archive(files, host.context_digest)
        real, held = host.release.checkout_drift, []
        def counted(*args):
            held.append(self.broker.lock.held_here())
            return real(*args)
        ask = lambda **more: self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task", **more})
        ask()  # its build lessons show once, so the answers compared below carry none
        with patch.object(host.release, "checkout_drift", counted):
            early = ask()
            self.assertEqual([False, False], held)
            self.assertIsNone(host._PREFLIGHT_LOCAL.sync)
            with patch.object(self.broker, "_preflight_sync", return_value={}):
                self.assertEqual(early, ask())  # worked out under the lock: the same answer
            self.assertEqual([True, True], held[2:])
            held.clear()
            with patch.object(self.broker, "_sync_key", side_effect=lambda *a: (len(held), time.time_ns())):
                self.assertEqual(early, ask())  # other bytes than before the lock
            self.assertIn(True, held)
            held.clear()
            self.assertEqual(ask(offset=1)["synchronization"]["digest"], early["synchronization"]["digest"])
            self.assertEqual([False, False], held)
        self.assertTrue(early["synchronization"]["total"] and early["checkout_drift"]["total"])

    def test_a_release_that_finishes_after_the_early_read_causes_no_false_drift(self):
        self.drift_fixture()
        read = self.runner.snapshot
        held = []
        def counted(*args, **kwargs):
            held.append(self.broker.lock.held_here())
            return read(*args, **kwargs)
        ids = iter(["before"])
        with patch.object(self.runner, "snapshot", counted), \
                patch.object(self.broker, "_release_id", lambda: next(ids, "after")):
            self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})
        self.assertEqual(False, held[0])
        self.assertEqual(2, held.count(True))  # both reports read the checkout again, under the lock

    def test_another_owners_task_is_not_read_ahead(self):
        self.drift_fixture()
        request = {"name":"v3_build_work", "arguments":{"action":"preflight", "task_id":"sync-task"},
                   "trusted":{"user_id":"someone-else"}, "workspace":"elsewhere"}
        with patch.object(self.runner, "snapshot", side_effect=AssertionError("read")):
            self.assertFalse(self.broker._preflight_checkout(request))

    def test_finish_refuses_a_mismatched_plan_before_any_job(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        jobs = set(self.broker.jobs)
        for extra, message in (({"expected_paths":["README.md","docs/other.md"]}, "differ from expected_paths"),
                               ({"expected_operation":"host_service_deploy"}, "differs from expected_operation"),
                               ({"expected_paths":[]}, "Bounded expected_paths")):
            with self.assertRaisesRegex(ValueError, message):
                self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", "expected_inputs_sha256":digest, **extra})
        self.assertEqual(set(self.broker.jobs), jobs)
        self.assertEqual("open", self.call("v3_build_work", {"action":"status", "task_id":"plan-task"})["own"][0]["status"])

    def test_finish_names_only_the_missing_or_invalid_field(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        self.plan_fixture()
        for args, message in (({}, "^finish requires expected_inputs_sha256$"),
                              ({"expected_inputs_sha256":None}, "^finish requires expected_inputs_sha256$"),
                              ({"expected_inputs_sha256":"abc"}, "64 lowercase hex"),
                              ({"expected_inputs_sha256":"a"*64, "limit":5}, "argument: limit")):
            with self.assertRaisesRegex(ValueError, message):
                self.call("v3_build_work", {"action":"finish", "task_id":"plan-task", **args})

    def test_finish_accepts_the_server_supplied_intent_for_the_audit(self):
        self.runner.blob = context(extra={"v3/README.md":"released"})
        digest = self.plan_fixture()
        job = self.call("v3_build_work", {"action":"finish", "task_id":"plan-task",
            "expected_inputs_sha256":digest,
            "intent":{"raw_messages":[{"role":"user","text":"Fix the typo"}], "task_list":{"steps":[]}}})
        self.assertTrue(job.get("job_id"))

    def broker_fixture(self, files):
        self.runner.blob = context(extra={"v3/README.md":"released", "v3/build-service/README.md":"broker"})
        task = self.call("v3_build_work", {"action":"begin", "task_id":"broker-task", "summary":"broker", "mode":"isolated"})
        for name, text in files.items():
            Path(task["workspace_path"], name).parent.mkdir(parents=True, exist_ok=True)
            Path(task["workspace_path"], name).write_text(text)
        return self.call("v3_build_work", {"action":"status", "task_id":"broker-task"})["own"][0]["workspace_inputs_sha256"]

    def test_status_reads_another_sessions_task_read_only(self):
        # 12-19 #308: status task_id=<other> returned own: [] with no word on the blocking task.
        other_ws = str(uuid.uuid4())
        theirs = {**self.trusted, "session_id": other_ws}
        self.call("v3_build_work", {"action":"begin", "task_id":"their-task", "summary":"theirs", "mode":"isolated"},
                  trusted=theirs, workspace=other_ws)
        reply = self.call("v3_build_work", {"action":"status", "task_id":"their-task"})
        self.assertEqual(reply["own"], [])
        self.assertEqual((reply["other"][0]["task_id"], reply["other"][0]["status"], reply["other"][0]["read_only"]),
                         ("their-task", "open", True))
        self.assertNotIn("workspace_path", reply["other"][0])

    def test_a_finished_release_notes_the_tasks_it_blocked(self):
        # 12-19 #308/#292: nobody told a blocked task when the holder's release committed or the queue was cleared.
        self.call("v3_build_work", {"action":"begin", "task_id":"waiter-task", "summary":"waits", "mode":"isolated"})
        posted = []
        self.broker.scheduler.board = SimpleNamespace(call=lambda request: posted.append(request) or {})
        self.broker.events = SimpleNamespace(read=lambda **kw: {"events": [
            {"task": "waiter-task", "detail": {"holder_task": "holder-task"}}]})
        self.broker._notify_unblocked({"task_id": "holder-task", "job_id": "a" * 36, "status": "completed"}, False)
        self.assertEqual([r["to_task"] for r in posted], ["waiter-task"])
        self.assertIn("committed", posted[0]["text"])

    def test_fast_releases_start_during_an_install_drain_only_while_a_long_job_runs(self):
        # 12-19: a 2-minute plugin_deploy waited 15 minutes behind a drain that itself waited on a Rust build.
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": "installer"}))
        self.assertFalse(self.broker._drain_fast_lane_open())
        self.broker.jobs["long"] = {"job_id": "long", "status": "running", "operation": "build_deploy"}
        self.assertTrue(self.broker._drain_fast_lane_open())
        self.broker.jobs["long"]["operation"] = "plugin_deploy"
        self.assertFalse(self.broker._drain_fast_lane_open())
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.broker.jobs["long"]["operation"] = "build_deploy"
        self.assertFalse(self.broker._drain_fast_lane_open())
        self.broker.jobs.pop("long")

    def test_every_broker_file_the_app_build_reads_is_an_app_input(self):
        """12-23: a broker file an app build or deploy reads must be in BROKER_APP_INPUTS, or its change would publish
        host-only without the app build (in_host_scope)."""
        root = Path(__file__).resolve().parents[1]
        sources = [root / "Dockerfile", root / "deploy.sh", root / "build.rs"]
        found = set()
        for path in sources:
            if path.is_file():
                found |= set(re.findall(r"build-service/([A-Za-z0-9_.-]+\.(?:py|sh|json|Dockerfile))", path.read_text()))
        # Files deploy.py itself opens beside it are read by every app deploy too.
        deploy = root / "build-service/deploy.py"
        found |= set(re.findall(r'with_name\("([A-Za-z0-9_.-]+)"\)', deploy.read_text()))
        # Folder-wide copies of build-service carry every broker file. Only these two folder copies are known and allowed:
        # Dockerfile:22 (tested_builder, build-time tests) and Dockerfile:147 (api image, shadowed at runtime by the
        # installed service_dir bind mount in the workspace executor). Any other folder-wide copy fails here.
        known = {"COPY v3/build-service ./build-service", "COPY v3/build-service /opt/v3/build-service"}
        wide = [line.strip() for path in sources if path.is_file() for line in path.read_text().splitlines()
                if re.search(r"(?:^|[\s/])build-service/?(?:\s|$)", line) and line.strip().upper().startswith(("COPY", "ADD"))]
        self.assertEqual(sorted(set(wide) - known), [])
        self.assertEqual(sorted(known - set(wide)), [])  # each known copy is still there, so its reason still holds
        # A copy of the whole v3 folder carries build-service too. The one known, Dockerfile:163, is the workspace source
        # template (seed snapshots of the source, not a running broker), so it is allowed here by name; any other fails.
        whole = {"COPY --exclude=docs v3 /opt/v3/source-template"}
        copies = [line.strip() for path in sources if path.is_file() for line in path.read_text().splitlines()
                  if re.match(r"(?:COPY|ADD)\b.*\sv3/?\s", line.strip(), re.I)]
        self.assertEqual(sorted(set(copies) - whole), [])
        self.assertEqual(sorted(whole - set(copies)), [])
        self.assertIn("deploy.py", found)  # deploy.sh's own call: the scan sees real readers
        self.assertIn("config.py", found)
        self.assertEqual(sorted(found - host.BROKER_APP_INPUTS), [])

    def test_an_installed_unlisted_broker_module_releases_host_only(self):
        """12-23 blocker 17: audit.py was missing from the scope list, so its installed change rebuilt the app. A top-level
        broker file counts as broker-only when the installed broker carries exactly its bytes and no app release reads it."""
        admin = {**self.trusted, "administrator": True}
        blob = context(extra={"v3/build-service/newmod.py":"x = 1\n", "v3/build-service/host.py":"h\n",
                              "v3/build-service/deploy.py":"d\n"})
        changed = ["v3/build-service/newmod.py"]
        real_fstat = host.os.fstat
        def as_root(fd):
            info = real_fstat(fd)
            return host.os.stat_result((info.st_mode & ~0o022, info.st_ino, info.st_dev, 1, 0, 0, info.st_size, 0, 0, 0))
        with tempfile.TemporaryDirectory() as installed, patch.dict(host.CONFIG, {"service_dir": installed}), \
                patch.object(host.os, "fstat", as_root):
            Path(installed, "host.py").write_text("h\n")
            self.assertFalse(self.broker.in_host_scope("v3/build-service/newmod.py"))  # not installed: full build
            Path(installed, "newmod.py").write_text("x = 1\n")
            self.assertTrue(self.broker.in_host_scope("v3/build-service/newmod.py"))
            self.assertTrue(self.broker.host_source_only(changed, blob, admin))
            # Other bytes than the installed ones: not host-only.
            Path(installed, "newmod.py").write_text("x = 0\n")
            self.assertFalse(self.broker.host_source_only(changed, blob, admin))
            # A broker file an app release reads stays an app input even when installed.
            Path(installed, "deploy.py").write_text("d\n")
            self.assertFalse(self.broker.in_host_scope("v3/build-service/deploy.py"))
            self.assertFalse(self.broker.host_source_only(["v3/build-service/deploy.py"], blob, admin))
            # The mixed-task warning: silent for an installed module beside docs, true beside an app build.
            Path(installed, "newmod.py").write_text("x = 1\n")
            self.runner.blob = context(extra={"v3/build-service/newmod.py":"x = 0\n", "v3/build-service/host.py":"h\n",
                                              "v3/src/main.rs":"fn main() {}\n"})
            task = self.call("v3_build_work", {"action":"begin", "task_id":"newmod-task", "summary":"newmod", "mode":"isolated"})
            Path(task["workspace_path"], "build-service/newmod.py").write_text("x = 1\n")
            Path(task["workspace_path"], "docs").mkdir(exist_ok=True)
            Path(task["workspace_path"], "docs/x.md").write_text("note\n")
            plan = self.call("v3_build_work", {"action":"preflight", "task_id":"newmod-task"}, trusted=admin)["release_plan"]
            self.assertNotIn("warning", plan)
            self.assertEqual(plan["operation"], "host_service_deploy")
            Path(task["workspace_path"], "src/main.rs").write_text("fn main() { }\n")
            plan = self.call("v3_build_work", {"action":"preflight", "task_id":"newmod-task"}, trusted=admin)["release_plan"]
            self.assertIn("changes both the broker and the app", plan["warning"])

    def installed_app_input(self, task_id, task_files, installed_files, base=None, administrator=True):
        """Preflight and finish (as an administrator) a task changing task_files (paths under the task tree) while the
        protected installed broker holds installed_files. Returns (plan, finish job or the refusal text). The job stays
        queued: a release running in the background would promote its files into the next case's source (incident 392)."""
        self.broker.active = "held"
        admin = {**self.trusted, "administrator": administrator}
        self.runner.blob = context(extra={"v3/build-service/production.py":"p = 0\n", "v3/build-service/deploy.py":"d = 0\n",
                                          "v3/build-service/host.py":"h = 0\n", **(base or {})})
        real_fstat = host.os.fstat
        def as_root(fd):
            info = real_fstat(fd)
            return host.os.stat_result((info.st_mode & ~0o022, info.st_ino, info.st_dev, 1, 0, 0, info.st_size, 0, 0, 0))
        with tempfile.TemporaryDirectory() as installed, patch.dict(host.CONFIG, {"service_dir": installed}), \
                patch.object(host.os, "fstat", as_root):
            for name, text in installed_files.items():
                Path(installed, name).write_text(text)
            task = self.call("v3_build_work", {"action":"begin", "task_id":task_id, "summary":task_id, "mode":"isolated"})
            for name, text in task_files.items():
                path = Path(task["workspace_path"], name)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.unlink() if text is None else path.write_text(text)
            digest = self.call("v3_build_work", {"action":"status", "task_id":task_id})["own"][0]["workspace_inputs_sha256"]
            plan = self.call("v3_build_work", {"action":"preflight", "task_id":task_id}, trusted=admin)["release_plan"]
            try:
                job = self.call("v3_build_work", {"action":"finish", "task_id":task_id, "expected_inputs_sha256":digest}, trusted=admin)
            except ValueError as error:
                return plan, str(error)
            return plan, self.broker.jobs[job["job_id"]]

    def test_an_installed_app_input_releases_as_build_deploy_and_a_different_one_is_refused(self):
        """12-24 decision kept (12-25 audit): production.py and deploy.py are never host-lane, even installed, and each
        releases by install then finish as build_deploy; finish no longer refuses them forever once installed."""
        for name in ("production.py", "deploy.py"):
            with self.subTest(name=name, installed="same"):
                self.assertFalse(self.broker.in_host_scope("v3/build-service/" + name))
                plan, job = self.installed_app_input(name[:-3] + "-same", {"build-service/" + name: "x = 1\n"},
                                                     {"host.py": "h = 0\n", name: "x = 1\n"})
                self.assertEqual((plan["operation"], plan["refusal"], plan["broker_install_required"]), ("build_deploy", None, False))
                self.assertIsInstance(job, dict)
                self.assertEqual((job.get("operation"), job.get("broker_install", {}).get("required", False)), ("build_deploy", False))
            with self.subTest(name=name, installed="other"):
                plan, refused = self.installed_app_input(name[:-3] + "-other", {"build-service/" + name: "x = 1\n"},
                                                         {"host.py": "h = 0\n", name: "x = 2\n"})
                self.assertTrue(plan["broker_install_required"])
                self.assertIn("Broker code is not installed", refused)
                self.assertIn("build-service/%s differs" % name, refused)
                self.assertEqual(refused, plan["refusal"])

    def test_a_deleted_broker_module_releases_once_the_installed_broker_has_dropped_it(self):
        """#727: after the install the module is missing from the broker and from the task alike, which read as "differs",
        so finish asked for an install that had already happened. Before the install it is still refused, beside app
        files too."""
        base = {"v3/build-service/oldmod.py": "old = 1\n"}
        gone = {"build-service/oldmod.py": None, "build-service/host.py": "h = 1\n"}
        for label, files, lane in (("alone", gone, "host_service_deploy"),
                                   ("beside", {**gone, "src/main.rs": "fn main() { let _removed = 1; }\n"}, "build_deploy")):
            with self.subTest(label, installed="dropped"):
                plan, job = self.installed_app_input("dropped-" + label, files, {"host.py": "h = 1\n"}, base=base)
                self.assertEqual((plan["operation"], plan["refusal"], plan["broker_install_required"]), (lane, None, False))
                self.assertIsInstance(job, dict)
            with self.subTest(label, installed="still there"):
                plan, refused = self.installed_app_input("kept-" + label, files, {"host.py": "h = 1\n", "oldmod.py": "old = 1\n"}, base=base)
                self.assertIsInstance(refused, str)
                self.assertIn("oldmod.py", refused)
                self.assertTrue(plan["broker_install_required"])

    def test_an_installed_app_input_case_never_changes_the_next_cases_source(self):
        """12-27 incident 392: the first case's release ran in the background and could promote its files into the
        fixture's source after the next case had reset it, so that case's edit was no change at all."""
        submitted, real = [], self.broker.pool.submit
        def submit(*args, **kwargs):
            submitted.append(real(*args, **kwargs))
            return submitted[-1]
        with patch.object(self.broker.pool, "submit", submit):
            _, job = self.installed_app_input("production-alone", {"build-service/production.py": "x = 1\n"},
                                              {"host.py": "h = 0\n", "production.py": "x = 1\n"})
        for future in submitted:
            future.result(30)
        source = host.release.entries(self.runner.blob, host.context_digest)
        self.assertEqual(source["v3/build-service/production.py"][1], b"p = 0\n")
        self.assertEqual(job["status"], "queued")

    def test_a_differing_app_input_beside_installed_host_lane_files_is_refused(self):
        """12-25 audit: host.py matches the installed broker (host_split), production.py does not: refused, naming it."""
        plan, refused = self.installed_app_input("mixed-production", {"build-service/host.py": "h = 1\n",
                                                                      "build-service/production.py": "p = 1\n"},
                                                 {"host.py": "h = 1\n", "production.py": "p = 2\n"})
        self.assertIsInstance(refused, str)
        self.assertIn("Broker code is not installed: this release would commit build-service/production.py", refused)
        self.assertIn("build-service/production.py differs", refused)
        # With production.py installed too, the task releases (host.py in the host lane, production.py beside it).
        plan, job = self.installed_app_input("mixed-production-2", {"build-service/host.py": "h = 1\n",
                                                                    "build-service/production.py": "p = 1\n"},
                                             {"host.py": "h = 1\n", "production.py": "p = 1\n"})
        self.assertIsNone(plan["refusal"])
        self.assertIsInstance(job, dict)

    def test_hand_installed_broker_files_match_the_installers_not_installed_list(self):
        import test_admin_build_install
        listed = {n for n in test_admin_build_install.InstalledModulesListTests.NOT_INSTALLED if n.endswith(".py")}
        self.assertEqual(set(host.HAND_INSTALLED), listed)

    def test_a_hand_installed_file_beside_the_readme_keeps_the_full_build(self):
        """12-25 audit: local_models_relay.py is never copied by the installer, so asking for an install looped forever."""
        for files in ({"build-service/local_models_relay.py": "relay = 1\n", "build-service/README.md": "broker docs\n"},
                      {"build-service/sidekick_bootstrap.py": "boot = 1\n"}):
            with self.subTest(files=sorted(files)):
                plan, job = self.installed_app_input("hand-installed-" + "ab"[len(files) - 1], files, {"host.py": "h = 0\n"},
                                                     base={"v3/build-service/local_models_relay.py": "relay = 0\n",
                                                           "v3/build-service/sidekick_bootstrap.py": "boot = 0\n"})
                self.assertEqual((plan["operation"], plan["refusal"], plan["broker_install_required"]), ("build_deploy", None, False))
                self.assertIsInstance(job, dict)

    def test_a_hand_installed_file_keeps_the_full_build_for_a_non_administrator_too(self):
        plan, job = self.installed_app_input("hand-installed-user", {"build-service/local_models_relay.py": "relay = 1\n"},
                                             {"host.py": "h = 0\n"}, base={"v3/build-service/local_models_relay.py": "relay = 0\n"},
                                             administrator=False)
        self.assertEqual((plan["operation"], plan["refusal"], plan["broker_install_required"]), ("build_deploy", None, False))
        self.assertIsInstance(job, dict)

    def test_build_service_has_no_subfolder_with_code_host_py_loads(self):
        """The plan leaves subfolder files out of the install refusal because the installer copies only top-level files;
        that is safe only while no broker code lives in a subfolder."""
        folder = Path(host.__file__).resolve().parent
        code = sorted(str(p.relative_to(folder)) for p in folder.rglob("*") if p.is_file() and p.parent != folder
                      and "__pycache__" not in p.parts and (p.suffix == ".py" or p.name in (
                          "scheduler-defaults.json", "ui-test.Dockerfile", "compiler.Dockerfile")))
        self.assertEqual(code, [])

    def test_a_new_module_never_installed_is_still_refused(self):
        for files in ({"build-service/newmod.py": "x = 1\n"}, {"build-service/newmod.py": "x = 1\n", "build-service/README.md": "docs\n"}):
            with self.subTest(files=sorted(files)):
                plan, refused = self.installed_app_input("new-module-" + str(len(files)), files, {"host.py": "h = 0\n"})
                self.assertIsInstance(refused, str)
                self.assertIn("build-service/newmod.py differs; if it is new, list it in install.py INSTALLED_MODULES, "
                              "or in host.py HAND_INSTALLED and the tests' NOT_INSTALLED", refused)

    def test_uninstalled_broker_only_change_is_refused_before_any_job(self):
        digest = self.broker_fixture({"build-service/README.md":"broker edit"})
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"broker-task"})["release_plan"]
        self.assertEqual(plan["operation"], "build_deploy");self.assertTrue(plan["broker_install_required"])
        self.assertIn("Broker-only change is not installed", plan["refusal"])
        jobs = set(self.broker.jobs)
        with self.assertRaisesRegex(ValueError, "Broker-only change is not installed"):
            self.call("v3_build_work", {"action":"finish", "task_id":"broker-task", "expected_inputs_sha256":digest})
        self.assertEqual(set(self.broker.jobs), jobs)
        self.assertEqual("open", self.call("v3_build_work", {"action":"status", "task_id":"broker-task"})["own"][0]["status"])

    def test_uninstalled_broker_code_names_the_file_the_running_broker_lacks(self):
        # 12-19 #230: a re-merge after broker_install changed the tree, and the refusal never said why.
        self.broker_fixture({"build-service/scheduler.py":"edited after install"})
        with tempfile.TemporaryDirectory() as installed:
            Path(installed, "scheduler.py").write_text("installed earlier")
            with patch.dict(host.CONFIG, {"service_dir": installed}):
                plan = self.call("v3_build_work", {"action":"preflight", "task_id":"broker-task"})["release_plan"]
        self.assertIn("running broker's scheduler.py differs", plan["refusal"])

    def test_mixed_broker_change_builds_and_records_pending_install(self):
        digest = self.broker_fixture({"build-service/README.md":"broker edit", "README.md":"app edit"})
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"broker-task"})["release_plan"]
        self.assertIsNone(plan["refusal"]);self.assertTrue(plan["broker_install_required"])
        job = self.call("v3_build_work", {"action":"finish", "task_id":"broker-task", "expected_inputs_sha256":digest})
        self.assertEqual(self.broker.jobs[job["job_id"]]["broker_install"]["required"], True)
        self.assertEqual(self.broker.jobs[job["job_id"]]["broker_install"]["paths"], ["v3/build-service/README.md"])

    def test_mixed_release_with_uninstalled_broker_code_is_refused(self):
        """12-18: a mixed release committed build-service/host.py and the running broker never got it."""
        digest = self.broker_fixture({"build-service/scheduler.py":"# edit\n", "README.md":"app edit"})
        plan = self.call("v3_build_work", {"action":"preflight", "task_id":"broker-task"})["release_plan"]
        self.assertIn("Broker code is not installed", plan["refusal"]);self.assertIn("build-service/scheduler.py", plan["refusal"])
        jobs = set(self.broker.jobs)
        with self.assertRaisesRegex(ValueError, "Broker code is not installed"):
            self.call("v3_build_work", {"action":"finish", "task_id":"broker-task", "expected_inputs_sha256":digest})
        self.assertEqual(set(self.broker.jobs), jobs)

    def test_installed_broker_files_leave_the_lane_to_the_rest(self):
        digest = self.broker_fixture({"build-service/README.md":"broker edit", "ui/app.css":"body{}"})
        installed_only = lambda changed, *_: all(p.startswith("v3/build-service/") for p in changed)
        with patch.object(self.broker, "host_source_only", side_effect=installed_only) as installed:
            plan = self.call("v3_build_work", {"action":"preflight", "task_id":"broker-task"})["release_plan"]
        installed.assert_any_call(["v3/build-service/README.md"], ANY, ANY)
        self.assertEqual(plan["operation"], "ui_deploy");self.assertFalse(plan["broker_install_required"])
        self.assertEqual(plan["changed_paths"], ["v3/build-service/README.md", "v3/ui/app.css"])

    def test_administrator_finish_publishes_the_installed_host_tree(self):
        self.runner.blob = context(extra={"v3/README.md": "released"})
        digest = self.plan_fixture()
        # The task belongs to the caller who began it, so the administrator flag is added to that caller.
        admin = {**self.trusted, "administrator": True}
        with patch.object(self.broker, "host_source_only", return_value=True):
            finished = self.call("v3_build_work", {"action": "finish", "task_id": "plan-task",
                "expected_inputs_sha256": digest}, trusted=admin)
        job = self.broker.jobs[finished["job_id"]]
        self.assertEqual((job["operation"], job["administrator"]), ("host_service_deploy", True))
        self.runner.hot_assets = True
        with patch.object(self.broker, "host_source_only", return_value=True) as installed, \
                patch.object(self.broker, "_run_ui_hot") as publish:
            self.broker._run(job, self.runner.blob)
        self.assertIs(host.Broker.administrator(installed.call_args.args[2]), True)
        # The queued finish may already have run the job once, so the direct run adds a second publish.
        publish.assert_called()

    def drift_fixture(self):
        self.runner.blob = context(extra={"v3/README.md":"released",
                                          "v3/src/release.rs":"must survive"})
        base = self.runner.blob
        seed = self.call("v3_build_work", {"action":"begin", "task_id":"sync-seed", "summary":"seed", "mode":"isolated"})
        Path(seed["workspace_path"],"README.md").write_text("released seed")
        seed_digest=self.call("v3_build_work",dict(action="status",task_id="sync-seed"))["own"][0]["workspace_inputs_sha256"]
        seed_job = self.call("v3_build_work", {"action":"finish", "task_id":"sync-seed",
            "expected_inputs_sha256":seed_digest})
        self.assertEqual("completed", self.wait(seed_job)["status"])
        base = self.runner.blob
        task = self.call("v3_build_work", {"action":"begin", "task_id":"sync-task", "summary":"edit", "mode":"isolated"})
        Path(task["workspace_path"], "README.md").write_text("new task")
        digest = self.call("v3_build_work", {"action":"status", "task_id":"sync-task"})["own"][0]["workspace_inputs_sha256"]
        self.runner.calls.clear()
        return base, digest

    def promote_fixture(self, extra, name, write, mode="shared"):
        """Publish a task that changes `write` in `extra`, leaving the live release at that state."""
        self.runner.blob = context(extra=extra)
        task = self.call("v3_build_work", {"action":"begin", "task_id":name, "summary":name, "mode":mode})
        root = Path(task["workspace_path"])
        for path, body in write.items():
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(body)
        digest = self.call("v3_build_work", {"action":"status", "task_id":name})["own"][0]["workspace_inputs_sha256"]
        job = self.call("v3_build_work", {"action":"finish", "task_id":name, "expected_inputs_sha256":digest})
        self.assertEqual("completed", self.wait(job)["status"])

    def test_preflight_names_a_promoted_release_that_changes_a_file_the_task_reads(self):
        # B starts from the release before A's publish, then A publishes a change B never edited.
        # Preflight must name A's release/path and keep synchronization "synchronized" (checkout matches release).
        self.promote_fixture({"v3/ui/app.js": "export const showSite = true;\n"}, "base-release-a",
                             {"ui/app.js": "export const showSite = true;\n"}, mode="isolated")
        # B begins on that base; only isolated tasks get their own workspace path.
        task_b = self.call("v3_build_work", {"action":"begin", "task_id":"task-reader-b", "summary":"b", "mode":"isolated"})
        # The report counts a file as read when the task's code edit names it (Markdown only mentions files).
        Path(task_b["workspace_path"], "src").mkdir(exist_ok=True)
        Path(task_b["workspace_path"], "src", "reader_b.rs").write_text("// b edit that relies on app.js\n")
        digest_b = self.call("v3_build_work", {"action":"status", "task_id":"task-reader-b"})["own"][0]["workspace_inputs_sha256"]
        # A publishes a file B reads but did not edit.
        self.promote_fixture({"v3/ui/app.js": "export const showSite = true;\n"}, "task-release-a",
                             {"ui/app.js": "export const showSite = false;\n"}, mode="isolated")
        report = self.call("v3_build_work", {"action":"preflight", "task_id":"task-reader-b"})
        self.assertEqual("synchronized", report["synchronization"]["status"])
        behind = report.get("base_behind")
        self.assertIsInstance(behind, dict)
        self.assertEqual("base_behind_release", behind["status"])
        self.assertTrue(any(row["path"] == "ui/app.js" for row in behind.get("files", [])))
        self.assertTrue(any("task-release-a" == (r.get("task_id")) for r in behind.get("releases", [])))
        self.assertIn("new task", (behind.get("guidance") or "").lower())

    def test_sync_guard_reports_conflicts_without_effects_and_can_cancel(self):
        base, digest = self.drift_fixture()
        self.runner.blob = context(extra={"v3/README.md":"private local work"})
        result = self.call("v3_build_work", {"action":"finish", "task_id":"sync-task", "expected_inputs_sha256":digest})
        self.assertEqual("needs_decision", result["status"])
        # The reply names the call that answers it; decide only answers a paused job.
        self.assertIn("finish again with sync_decision", result["next"])
        with self.assertRaisesRegex(ValueError, "finish again with sync_decision"):
            self.call("v3_build_work", dict(action="decide", task_id="sync-task", sync_decision="proceed",
                                            expected_sync_digest=result["synchronization"]["digest"]))
        report = result["synchronization"]
        self.assertEqual(2, report["total"])
        self.assertEqual(1, report["promotion_conflicts"])
        self.assertEqual(["synchronize","proceed","cancel"], report["choices"])
        self.assertNotIn("private local work", json.dumps(report))
        self.assertFalse(self.runner.calls)
        self.assertEqual("open", self.call("v3_build_work", {"action":"status", "task_id":"sync-task"})["own"][0]["status"])
        choice = dict(action="finish", task_id="sync-task", expected_inputs_sha256=digest,
                      expected_sync_digest=report["digest"], sync_decision="synchronize")
        synced = self.call("v3_build_work", choice)
        # Synchronize copies the deployed file the checkout lacks; the locally edited README is left for a merge.
        self.assertEqual("needs_synchronization", synced["status"])
        self.assertEqual([("promote", ("v3/src/release.rs",))], self.runner.calls)
        self.assertIn("README.md", synced["left_for_merge"])
        self.assertEqual(1, synced["synchronization"]["total"])
        self.runner.calls.clear()
        choice.update(sync_decision="cancel", expected_sync_digest=synced["synchronization"]["digest"])
        self.assertEqual("abandoned", self.call("v3_build_work", choice)["status"])
        self.assertFalse(self.runner.calls)

    def test_drift_in_files_the_release_does_not_change_releases_without_asking(self):
        base, digest = self.drift_fixture()
        # The checkout lacks a deployed file this task never touches.
        self.runner.blob = context(extra={"v3/README.md":"released seed"})
        result = self.call("v3_build_work", {"action":"finish", "task_id":"sync-task", "expected_inputs_sha256":digest})
        self.assertNotIn(result["status"], ("needs_decision", "needs_synchronization"))
        self.assertEqual("completed", self.wait(result)["status"])

    def test_preflight_reports_the_checkout_drift_digest_rebuild_checkout_accepts(self):
        self.drift_fixture()
        self.assertNotIn("checkout_drift", self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"}))
        self.runner.blob = context(extra={"v3/README.md":"local"})
        drift = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})["checkout_drift"]
        self.assertIn("README.md", drift["paths"])
        admin = {"user_id": "admin", "administrator": True, "session_id": host.ADMIN_WORKSPACE,
                 "lease_until": time.time() + 30, "access_fingerprint": "e" * 64}
        with patch.object(self.broker, "rebuild_checkout", return_value={"status": "queued"}) as rebuild:
            self.call("build_work", {"action":"rebuild_checkout", "request_id":"drift-digest", "expected_sync_digest":drift["digest"]},
                      trusted=admin, workspace=host.ADMIN_WORKSPACE)
        rebuild.assert_called_once()

    def test_sync_decision_is_bound_to_checkout_and_task(self):
        base, digest = self.drift_fixture()
        self.runner.blob = context(extra={"v3/README.md":"local"})
        report = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})["synchronization"]
        self.runner.blob = context(extra={"v3/README.md":"changed again"})
        result = self.call("v3_build_work", dict(action="finish", task_id="sync-task",
            expected_inputs_sha256=digest, expected_sync_digest=report["digest"], sync_decision="proceed"))
        self.assertEqual("needs_decision", result["status"])
        self.assertNotEqual(report["digest"], result["synchronization"]["digest"])
        folder = next(i["workspace_path"] for i in self.call("v3_build_work", {"action":"status"})["own"] if i["task_id"]=="sync-task")
        Path(folder,"README.md").write_text("another candidate")
        newer = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})["synchronization"]
        self.assertNotEqual(newer["digest"], result["synchronization"]["digest"])
        self.assertFalse(self.runner.calls)

    def test_sync_proceed_uses_release_and_preserves_other_deployed_files(self):
        base, digest = self.drift_fixture()
        self.runner.blob = context(extra={"v3/README.md":"local"})
        report = self.call("v3_build_work", {"action":"preflight", "task_id":"sync-task"})["synchronization"]
        result = self.call("v3_build_work", dict(action="finish", task_id="sync-task",
            expected_inputs_sha256=digest, expected_sync_digest=report["digest"], sync_decision="proceed"))
        self.assertEqual("completed", self.wait(result)["status"])
        candidate = host.release.entries((self.state/result["job_id"]/"candidate.tar").read_bytes(),host.context_digest)
        self.assertEqual(b"must survive", candidate["v3/src/release.rs"][1])
        self.assertEqual(b"new task", candidate["v3/README.md"][1])

    def test_queued_job_detects_new_drift_and_resumes_same_job(self):
        base, digest = self.drift_fixture()
        self.broker.active = "held"
        result = self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        self.runner.blob = context(extra={"v3/README.md":"local"})
        self.broker.active = None
        self.broker._start_next()
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual("needs_decision",job["status"])
        self.assertFalse(self.runner.calls)
        again = self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        self.assertEqual("needs_decision",again["status"])
        self.assertIn("action=decide",again["next"])
        paused = self.broker._view(job)["paused_decision"]
        self.assertTrue(paused["may_be_stale"])
        self.assertIsInstance(paused["taken_at"],float)
        report = self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))["synchronization"]
        stale = self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="proceed",expected_sync_digest="0"*64))
        self.assertEqual("needs_decision",stale["status"])
        self.runner.blob = base
        report = self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))["synchronization"]
        resumed = self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="proceed",expected_sync_digest=report["digest"]))
        self.assertEqual(result["job_id"],resumed["job_id"])
        self.assertGreaterEqual(job["lease_until"],time.time()+3*3600)
        self.assertEqual("completed",self.wait(result)["status"])

    def test_a_job_moved_onto_a_newer_release_resumes_without_a_conflict(self):
        """#938: decide proceed failed on a file only the other releases had changed."""
        base, digest = self.drift_fixture()
        files = {"v3/README.md":"released seed", "v3/src/release.rs":"must survive"}
        self.broker.active = "held"
        result = self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        folder, job = self.state/result["job_id"], self.broker.jobs[result["job_id"]]
        # As ui_publication leaves it: started on `base`, moved onto `second`, paused after the last attempt.
        second = context(extra={**files, "v3/src/release.rs":"second"})
        (folder/"admitted_base.tar").write_bytes(base)
        (folder/"candidate_base.tar").write_bytes(second)
        (folder/"candidate.tar").write_bytes(context(extra={**files, "v3/src/release.rs":"second", "v3/README.md":"new task"}))
        job.update(status="needs_decision", phase="awaiting_sync_decision")
        third = self.runner.blob = context(extra={**files, "v3/src/release.rs":"third"})
        live = patch.object(self.broker, "_current_release_blob", return_value=third)
        live.start(); self.addCleanup(live.stop)
        report = self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))
        self.assertNotEqual("conflict", report.get("status"))
        self.broker.active = None
        self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="proceed",
            expected_sync_digest=report["synchronization"]["digest"]))
        self.assertEqual("completed", self.wait(result)["status"])
        candidate = host.release.entries((folder/"candidate.tar").read_bytes(),host.context_digest)
        self.assertEqual((b"third", b"new task"), (candidate["v3/src/release.rs"][1], candidate["v3/README.md"][1]))
        # The new start has its own base again; the earlier one's would undo this release at the next resume.
        self.assertFalse((folder/"candidate_base.tar").exists())

    def test_drift_during_build_pauses_before_effects_and_survives_restart(self):
        base, digest = self.drift_fixture()
        self.runner.block = threading.Event()
        result = self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        self.runner.blob = context(extra={"v3/README.md":"new local work"})
        self.runner.block.set()
        deadline=time.time()+3
        while self.broker.jobs[result["job_id"]]["status"] in ("running","queued") and time.time()<deadline:time.sleep(.01)
        job=self.broker.jobs[result["job_id"]]
        self.assertEqual("needs_decision",job["status"])
        self.assertFalse(any(c[0] in ("stop","activate_assets","promote") for c in self.runner.calls))
        self.broker.shutdown()
        self.broker=host.Broker(self.state,self.runner)
        self.assertEqual("needs_decision",self.broker.jobs[result["job_id"]]["status"])
        report=self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))["synchronization"]
        cancelled=self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="cancel",expected_sync_digest=report["digest"]))
        self.assertEqual("cancelled",cancelled["status"])

    def test_sync_report_ignores_acl_masks_but_tracks_executable_status(self):
        base=context()
        entries=host.release.entries(base,host.context_digest)
        acl={name: (0o674,body) for name,(mode,body) in entries.items()}
        acl_blob=host.release.archive(acl,host.context_digest)
        clean=host.release.checkout_drift(base,base,base,(),host.context_digest)
        report=host.release.checkout_drift(base,acl_blob,base,(),host.context_digest)
        self.assertEqual(0,report["total"])
        self.assertEqual(clean["digest"],report["digest"])
        name="v3/Dockerfile"
        acl[name]=(0o774,acl[name][1])
        executable=host.release.archive(acl,host.context_digest)
        self.assertEqual(1,host.release.checkout_drift(base,executable,base,(),host.context_digest)["total"])

    def test_retired_gate_copies_stay_readable_and_leave_new_candidates(self):
        # Startup re-reads stored baselines from before the gate move; they must still load.
        retired={name:"{}" for name in host.release.RETIRED_CONTEXT}
        old=context(extra=retired)
        self.assertLessEqual(set(retired),set(host.Broker.scheduler_entries(old)))
        # A task begun before the move has them in its baseline only, or in both.
        for task in (context(extra={"v3/src/main.rs":"changed"}),
                     context(extra=dict(retired,**{"v3/src/main.rs":"changed"}))):
            blob,changed=host.release.candidate(old,task,old,host.context_digest)
            self.assertEqual(["v3/src/main.rs"],changed)
            self.assertFalse(set(retired)&set(host.release.entries(blob,host.context_digest)))
        # Other runtime data is still refused.
        with self.assertRaisesRegex(ValueError,"escaped build allowlist"):
            host.context_digest(context(extra={"v3/data/config/gates/other.json":"{}"}))

    def test_sync_report_is_bounded_and_content_free(self):
        files={"v3/src/f%d.rs"%i:"sensitive contents" for i in range(90)}
        base=context()
        report=host.release.checkout_drift(base,context(extra=files),base,(),host.context_digest)
        page=host.release.checkout_drift(base,context(extra=files),base,(),host.context_digest,40)
        self.assertEqual(90,report["total"])
        self.assertEqual(40,len(report["files"]))
        self.assertEqual(report["digest"],page["digest"])
        self.assertNotIn("sensitive contents",json.dumps(report))


    def test_paused_batch_keeps_all_task_changes_under_one_decision(self):
        base,digest=self.drift_fixture()
        peer=self.call("v3_build_work",dict(action="begin",task_id="sync-peer",summary="peer",mode="isolated"))
        Path(peer["workspace_path"],"src/peer.rs").write_text("peer survives")
        peer_digest=self.call("v3_build_work",dict(action="status",task_id="sync-peer"))["own"][0]["workspace_inputs_sha256"]
        self.broker.active="held"
        first=self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        second=self.call("v3_build_work",dict(action="finish",task_id="sync-peer",expected_inputs_sha256=peer_digest))
        self.runner.block=threading.Event()
        self.broker.active=None
        self.broker._start_next()
        self.runner.blob=context(extra={"v3/README.md":"other local edit"})
        self.runner.block.set()
        deadline=time.time()+3
        while self.broker.active and time.time()<deadline:time.sleep(.01)
        self.assertEqual("needs_decision",self.broker.jobs[first["job_id"]]["status"])
        redirected=self.call("v3_build_work",dict(action="preflight",task_id="sync-peer"))
        self.assertEqual("sync-task",redirected["decision_task_id"])
        report=self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))["synchronization"]
        chosen=self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="proceed",expected_sync_digest=report["digest"]))
        self.assertEqual(first["job_id"],chosen["job_id"])
        self.assertEqual("completed",self.wait(first)["status"])
        self.assertEqual("completed",self.wait(second)["status"])
        candidate=host.release.entries((self.state/first["job_id"]/"candidate.tar").read_bytes(),host.context_digest)
        self.assertEqual(b"peer survives",candidate["v3/src/peer.rs"][1])
        self.assertEqual(b"new task",candidate["v3/README.md"][1])

    def test_sync_choice_cannot_override_revoked_authority(self):
        base,digest=self.drift_fixture()
        self.broker.active="held"
        result=self.call("v3_build_work",dict(action="finish",task_id="sync-task",expected_inputs_sha256=digest))
        self.runner.blob=context(extra={"v3/README.md":"local"})
        self.broker.active=None;self.broker._start_next()
        job=self.broker.jobs[result["job_id"]];job["revoked"]=True
        report=self.call("v3_build_work",dict(action="preflight",task_id="sync-task"))["synchronization"]
        with self.assertRaisesRegex(PermissionError,"authorization changed"):
            self.call("v3_build_work",dict(action="decide",task_id="sync-task",sync_decision="proceed",expected_sync_digest=report["digest"]))
        self.assertFalse(self.runner.calls)

    def test_proceed_does_not_overwrite_promotion_conflict(self):
        before=context(extra={"v3/README.md":"old"})
        after=context(extra={"v3/README.md":"new"})
        root=Path(self.temp.name)/"checkout";root.mkdir();(root/"README.md").write_text("other writer")
        with self.assertRaisesRegex(ValueError,"checkout changed"):
            host.release.promote_checkout(root,before,after,["v3/README.md"],host.context_digest,standalone=True)
        self.assertEqual("other writer",(root/"README.md").read_text())

    def test_the_dashboard_says_that_a_late_audit_was_asked_for(self):
        """The page read names its job fields twice: one left out there never reaches the card."""
        dashboard = {"user_id": "admin", "administrator": True, "session_id": "00000000-0000-0000-0000-000000000000",
                     "lease_until": time.time() + 30, "access_fingerprint": "a" * 64}
        with self.broker.lock:
            self.broker.jobs["asked"] = {
                "job_id": "asked", "task_id": "asked-task", "operation": "build_deploy", "status": "completed",
                "phase": "completed", "created_at": time.time(), "finished_at": time.time(), "user_id": "admin",
                "workspace": dashboard["session_id"], "inputs_sha256": "a" * 64, "images": {}, "log": "",
                "late_audit": "waiting", "late_audit_asked": True}
            self.broker._dashboard_cache = None
        jobs = self.call("v3_build_dashboard", trusted=dashboard, workspace=dashboard["session_id"])["jobs"]
        row = next(job for job in jobs if job["job_id"] == "asked")
        self.assertEqual(("waiting", True), (row["late_audit"], row["late_audit_asked"]))

    def test_dashboard_is_admin_scoped_and_reports_confirmed_milestones(self):
        job_id = self.build()["job_id"]
        terminal = self.wait({"job_id": job_id})
        self.assertEqual("completed", terminal["status"])
        dashboard = {"user_id": "admin", "administrator": True, "session_id": "00000000-0000-0000-0000-000000000000",
                     "lease_until": time.time() + 30, "access_fingerprint": "a" * 64}
        # The owning task's provenance names the session on each dashboard job.
        self.broker.work["owner-task"] = {"task_id": "owner-task", "job_id": job_id, "status": "open",
                                          "provenance": {"origin": "webagent", "session_name": "Owner chat", "session_id": "sid-owner"}}
        view = self.call("v3_build_dashboard", trusted=dashboard,
                         workspace=dashboard["session_id"])
        self.broker.work.pop("owner-task")
        self.assertEqual(job_id, view["jobs"][0]["job_id"])
        self.assertEqual("Owner chat", view["jobs"][0]["session_name"])
        self.assertEqual("sid-owner", view["jobs"][0]["session_id"])
        # An earlier job of a WebAgent task finds it by task ID; with no recorded session ID its workspace links.
        previous_task = self.broker.jobs[job_id].get("task_id")
        self.broker.jobs[job_id]["task_id"] = "earlier-task"
        self.broker.work["earlier-task"] = {"task_id": "earlier-task", "job_id": "a-later-job", "status": "open",
                                            "workspace": "sid-workspace",
                                            "provenance": {"origin": "webagent", "session_name": "Earlier chat"}}
        self.broker._dashboard_cache = None
        earlier = self.call("v3_build_dashboard", trusted=dashboard, workspace=dashboard["session_id"])
        self.broker.work.pop("earlier-task")
        self.broker.jobs[job_id]["task_id"] = previous_task
        self.broker._dashboard_cache = None
        self.assertEqual("Earlier chat", earlier["jobs"][0]["session_name"])
        self.assertEqual("sid-workspace", earlier["jobs"][0]["session_id"])
        self.assertNotIn("provenance", earlier["jobs"][0])
        # An operator's job carries its task's bracketed provenance, whatever the job's own summary says; an older row keeps it.
        said = "[origin=claude-code; session=Mine; session_id=u-1; chat=session_01Ab]"
        owner = self.broker.jobs[job_id]["user_id"]
        self.broker.jobs[job_id]["user_id"] = "t480"
        self.broker.work["operator-task"] = {"task_id": "operator-task", "job_id": job_id, "status": "open", "summary": "A fix " + said,
                                             "provenance": {"origin": "operator"}}
        self.broker._dashboard_cache = None
        operator = self.call("v3_build_dashboard", trusted=dashboard, workspace=dashboard["session_id"])["jobs"][0]
        self.broker.work.pop("operator-task")
        self.broker.jobs[job_id]["user_id"] = owner
        self.broker._dashboard_cache = None
        self.assertEqual([said, None, "Mine"], [operator["provenance"], operator["session_id"], operator["session_name"]])
        self.assertEqual(said, host.dashboard_index_row(operator)["provenance"])
        self.assertEqual("https://claude.ai/code/session_01Ab", operator["session_details"]["link"])
        self.assertEqual("passed", view["jobs"][0]["rust_tests"]["status"])
        self.broker.jobs[job_id].pop("rust_tests")
        legacy = self.call("v3_build_dashboard", trusted=dashboard,
                           workspace=dashboard["session_id"])
        self.assertEqual("passed", legacy["jobs"][0]["rust_tests"]["status"])
        self.assertIn("detailed test output was not retained", legacy["jobs"][0]["rust_tests"]["summary"])
        # A finished release of a task with no open work shows only while it is among the newest recent releases.
        self.broker._dashboard_cache = None
        with patch.object(host, "DASHBOARD_RECENT_RELEASES", 0):
            bounded = self.call("v3_build_dashboard", trusted=dashboard, workspace=dashboard["session_id"])
        self.assertEqual([], bounded["jobs"])
        self.assertEqual([job_id], [row["job_id"] for row in bounded["older"]])
        self.assertNotIn("log", bounded["older"][0])
        self.assertNotIn("log", view["jobs"][0])  # a finished job carries no log excerpt; its report has it
        self.assertIn("building_api", [item["phase"] for item in view["jobs"][0]["phase_history"]])
        self.assertEqual("healthy", view["containers"]["api"]["health"])
        self.assertNotIn("NEVER-EXPOSE-THIS", json.dumps(view))
        self.assertNotIn("access_fingerprint", view["jobs"][0])
        result = self.call("v3_build_result", {"job_id": job_id}, trusted=dashboard,
                           workspace=dashboard["session_id"])["job"]
        self.assertEqual(job_id, result["job_id"])
        self.assertEqual("passed", result["rust_tests"]["status"])
        self.assertIn("building_api", [item["phase"] for item in result["phase_history"]])
        self.assertNotIn("access_fingerprint", result)
        self.assertNotIn("NEVER-EXPOSE-THIS", json.dumps(result))
        self.assertIsNone(self.call("v3_build_result", {"job_id": str(uuid.uuid4())},
                                    trusted=dashboard, workspace=dashboard["session_id"])["job"])
        with self.assertRaises(PermissionError):
            self.call("v3_build_result", {"job_id": job_id},
                      trusted=self.trusted, workspace=self.workspace)
        with self.assertRaises(PermissionError):
            self.call("v3_build_dashboard", trusted=self.trusted, workspace=self.workspace)
        with self.assertRaises(PermissionError):
            self.call("v3_build_dashboard", {"unexpected": True}, trusted=dashboard,
                      workspace=dashboard["session_id"])

    def test_progress_reports_stage_against_class_history_without_logs(self):
        def receipt(job_id, status, start, steps, phases, finished=None):
            return {"job_id": job_id, "status": status, "operation": "build_deploy", "user_id": self.trusted["user_id"],
                    "workspace": self.workspace, "created_at": start, "started_at": start, "finished_at": finished,
                    "log": "private build output", "phase_timings": [{"phase": p, "seconds": 120} for p, *_ in steps],
                    "execution_history": [{"phase": p, "started_at": start + t, "elapsed_seconds": d} for p, t, d in steps],
                    "phase_history": [{"phase": p, "at": start + t} for p, t in phases]}
        steps = [("dependency", 0, 10), ("compile_test", 10, 290), ("test", 300, 600), ("compile_linked", 900, 400), ("compile_release", 1300, 400)]
        phases = [("building_api", 0), ("building_loop", 1700), ("frontend_tests", 1800)]
        since = host.BUILD_DEPLOY_SINCE
        # Ranges count only build_deploy jobs created since the broker changed their timings.
        old = {"old": receipt("old", "completed", since - 5000, steps, phases, since - 3100)}
        self.assertEqual({s["p50"] for s in host.stage_baselines(old.values())["build_deploy/compile/tests-ran"]["stages"]}, {None})
        for i in range(5):
            self.broker.jobs[f"done-{i}"] = receipt(f"done-{i}", "completed", since + 1000.0 * i, steps, phases, since + 1000.0 * i + 1900)
        now = time.time()
        self.broker.jobs["live"] = dict(receipt("live", "running", now - 400, steps[:2], phases[:1]),
            execution_observation={"phase": "test", "elapsed_seconds": 100})
        value = self.call("v3_build_progress", {"job_id": "live"})
        self.assertEqual((value["class"], value["stage"], value["stage_index"]), ("build_deploy/compile/tests-ran", "run tests", 3))
        self.assertEqual(value["stage_normal"], [600, 600])
        self.assertEqual([d["stage"] for d in value["finished_stages"]], ["dependencies", "compile tests"])
        self.assertTrue(value["remaining_seconds"][0] > 0 and value["verdict"] == "on track")
        self.assertNotIn("private build output", json.dumps(value))
        # A unique leading part of a job ID names the job; an unknown one says so plainly.
        self.broker.jobs["0123abcd-0000-0000-0000-000000000000"] = dict(self.broker.jobs["done-0"], job_id="0123abcd-0000-0000-0000-000000000000")
        self.assertEqual(self.call("v3_worker_job", {"job_id": "0123abcd"})["job_id"], "0123abcd-0000-0000-0000-000000000000")
        with self.assertRaisesRegex(ValueError, "unknown job ID"):
            self.call("v3_worker_job", {"job_id": "fedcba98"})
        done = self.call("v3_build_progress", {"job_id": "done-0"})
        self.assertEqual((done["job_seconds"], done["remaining_seconds"]), (1900, [0, 0]))
        self.assertNotIn("audit_note", done)
        self.broker.jobs["done-1"]["audit_id"] = "aud-1"
        with unittest.mock.patch.object(self.broker.audit, "pass_note", return_value="a follow-up"):
            self.assertEqual(self.call("v3_build_progress", {"job_id": "done-1"})["audit_note"], "a follow-up")
        other = dict(self.trusted, user_id="someone-else")
        with self.assertRaises(ValueError):
            self.call("v3_build_progress", {"job_id": "live"}, trusted=other, workspace=self.workspace)
        # The administrator dashboard reads any job's stages; it is not the job's owner.
        dashboard = dict(self.trusted, user_id="admin", administrator=True, session_id="00000000-0000-0000-0000-000000000000")
        seen = self.call("v3_build_progress", {"job_id": "live"}, trusted=dashboard,
                         workspace="00000000-0000-0000-0000-000000000000")
        self.assertEqual(seen["stage"], "run tests")
        with self.assertRaises(ValueError):
            self.call("v3_build_progress", {"job_id": "live", "extra": 1})

    def test_progress_leaves_shared_resource_waits_out_of_stage_time(self):
        now = 10000.0
        job = {"job_id": "lease", "status": "running", "operation": "host_service_deploy", "started_at": now - 300,
               "phase_history": [{"phase": "frontend_tests", "at": now - 300}],
               "resource_waiting": {"state": "waiting", "resource": "ui-browser", "since": now - 200}}
        value = host.job_progress(job, {}, now)
        stage = value["running_stages"][-1]
        self.assertEqual((stage["seconds"], stage["waited_seconds"]), (100, 200))
        self.assertEqual(value["verdict"], "waiting for ui-browser")
        admitted = {**job, "resource_waiting": None,
                    "last_resource_wait": {"state": "admitted", "since": now - 250, "elapsed_seconds": 150}}
        self.assertEqual(host.job_progress(admitted, {}, now)["running_stages"][-1]["seconds"], 150)

    def test_a_wait_for_the_compile_slot_names_its_holder_and_is_not_a_stall(self):
        """Check 99735dae sat 1311 s in admission behind another job and read as a silent dependency step."""
        now = 10000.0
        job = {"job_id": "slot", "status": "running", "operation": "check", "check_task": "test", "started_at": now - 600,
               "phase_history": [{"phase": "checking_source", "at": now - 600}],
               "resource_waiting": {"state": "waiting", "resource": "engine-check", "reason": "component_busy", "since": now - 500,
                                    "elapsed_seconds": 500, "owners": [{"job_id": "b703ab48-27c8", "task_id": "queue-hold-alert",
                                                                       "phase": "dependency", "state": "running"}]}}
        value = host.job_progress(job, {}, now)
        self.assertEqual(value["verdict"], "waiting for compile slot behind job b703ab48 (queue-hold-alert, dependency), 500 s so far")
        # A place in the line for memory (12-24) names who was ordered earlier.
        job["resource_waiting"].update(resource="host_headroom", reason="waiting_in_line")
        job["resource_waiting"]["owners"][0]["first_because"] = "release"
        self.assertTrue(host.job_progress(job, {}, now)["verdict"].endswith("behind job b703ab48 (queue-hold-alert), a release"))
        job["resource_waiting"]["owners"][0]["first_because"] = "ordered earlier"
        self.assertEqual(host.job_progress(job, {}, now)["verdict"],
                         "waiting for host_headroom, in line behind job b703ab48 (queue-hold-alert), which was ordered earlier")
        self.assertEqual(value["idle_seconds"], 0)

    def test_progress_shows_overlapping_phases_and_files_late_steps_under_their_phase(self):
        now = 10000.0
        job = {"job_id": "overlap", "status": "running", "operation": "build_deploy", "started_at": now - 600,
               "phase_history": [{"phase": "building_api", "at": now - 600}],
               "execution_history": [{"phase": "compile_test", "started_at": now - 590, "elapsed_seconds": 200}],
               "active_phases": [{"id": "a", "phase": "test", "recipe": "engine:rust1.90:test", "started_at": now - 380},
                                 {"id": "b", "phase": "compile_linked", "recipe": "engine:rust1.90:linked-release", "started_at": now - 380}],
               "execution_observation": {"phase": "test", "elapsed_seconds": 380}}
        value = host.job_progress(job, {}, now)
        self.assertEqual([r["stage"] for r in value["running_stages"]], ["run tests", "release build"])
        self.assertEqual((value["stage"], value["stage_seconds"]), ("release build", 380))
        self.assertEqual([d["stage"] for d in value["finished_stages"]], ["compile tests"])
        finished = {"job_id": "plugins", "status": "completed", "operation": "build_deploy", "started_at": 0, "finished_at": 400,
                    "phase_history": [{"phase": "building_api", "at": 0}, {"phase": "preparing_plugins", "at": 100}, {"phase": "frontend_tests", "at": 300}],
                    "execution_history": [{"phase": "dependency", "started_at": 1, "elapsed_seconds": 9},
                                          {"phase": "dependency", "started_at": 150, "elapsed_seconds": 5},
                                          {"phase": "plugin_compile", "started_at": 160, "elapsed_seconds": 20}],
                    "active_phases": [{"id": "stale", "phase": "test", "started_at": 5}]}
        spans = host.stage_spans(finished)
        self.assertEqual(spans["dependencies"], [1, 10])
        self.assertEqual(spans["package release"], [100, 300])
        self.assertNotIn("run tests", spans)
        check = {"job_id": "check", "status": "completed", "operation": "check", "started_at": 0, "finished_at": 100,
                 "phase_history": [{"phase": "checking_source", "at": 0}, {"phase": "finished", "at": 100}],
                 "execution_history": [{"phase": "dependency", "started_at": 1, "elapsed_seconds": 4},
                                       {"phase": "fmt", "started_at": 6, "elapsed_seconds": 2},
                                       {"phase": "compile_test", "started_at": 10, "elapsed_seconds": 50},
                                       {"phase": "test", "started_at": 61, "elapsed_seconds": 30}]}
        container_free = [{"job_id": f"h{i}", "status": "completed", "operation": "host_service_deploy", "started_at": i * 100, "finished_at": i * 100 + 20 + i,
                           "phase_history": [{"phase": "frontend_tests", "at": i * 100}, {"phase": "deploying", "at": i * 100 + 15}]} for i in range(40)]
        baseline = host.stage_baselines(container_free)["host_service_deploy"]
        self.assertEqual((baseline["jobs"], baseline["wall"]["p50"]), (30, 44))  # walls 30-59: the newest 30 only
        self.assertEqual(host.stage_spans(check), {"dependencies": [1, 5], "format check": [6, 8], "compile tests": [10, 60], "run tests": [61, 91]})

    def test_progress_shows_host_packaging_letters_and_early_work(self):
        now = 10000.0
        job = {"job_id": "pkg", "status": "running", "operation": "build_deploy", "started_at": now - 600, "created_at": now - 600,
               "phase_history": [{"phase": "building_api", "at": now - 600}],
               "execution_history": [{"phase": "compile_test", "started_at": now - 590, "elapsed_seconds": 60},
                                     {"phase": "test", "started_at": now - 520, "elapsed_seconds": 150},
                                     {"phase": "compile_release", "started_at": now - 520, "elapsed_seconds": 200}],
               "phase_timings": [{"phase": "compile_test", "seconds": 60}, {"phase": "compile_release", "seconds": 200},
                                 {"phase": "early_rollback_save", "started_at": now - 598, "seconds": 12, "outcome": "completed"},
                                 {"phase": "early_ui_tests", "started_at": now - 598, "seconds": None, "outcome": "running"},
                                 {"phase": "packaging_api", "started_at": now - 315, "seconds": 5, "outcome": "completed"},
                                 {"phase": "image_build_api", "started_at": now - 309, "seconds": None, "outcome": "running"},
                                 {"phase": "image_build_loop", "started_at": now - 309, "seconds": None, "outcome": "running"}]}
        value = host.job_progress(job, {}, now)
        # Image builds have no execution step: their host timings make packaging the running stage.
        self.assertEqual([(r["id"], r["stage"]) for r in value["running_stages"]], [("3", "package release")])
        self.assertEqual([(r["id"], r["stage"]) for r in value["finished_stages"]],
                         [("1", "compile tests"), ("2a", "run tests"), ("2b", "release build")])
        self.assertEqual((value["stage"], value["stage_id"], value["stage_seconds"]), ("package release", "3", 315))
        self.assertEqual([(b["name"], b["status"], b["seconds"]) for b in value["background"]],
                         [("rollback save", "completed", 12), ("early UI tests", "running", 598)])
        done = dict(job, status="completed", finished_at=now,
                    early_work={"ui": host.failure_summary("fixed command failed: PASS boot: keeps animation\n"
                                                           "\u2716 activity groups render\nfailing tests:\n  ui/chat/elements.test.cjs\n")},
                    phase_timings=[{"phase": "early_ui_tests", "started_at": now - 598, "seconds": 3, "outcome": "completed"},
                                   {"phase": "early_rollback_save", "started_at": now - 598, "seconds": 12, "outcome": "completed"},
                                   {"phase": "rollback_export", "seconds": 0.01, "outcome": "completed"}])
        rows = {b["name"]: b for b in host.job_progress(done, {}, now)["background"]}
        self.assertEqual((rows["early UI tests"]["status"], rows["early UI tests"]["result"]), ("failed", "\u2716 activity groups render; ui/chat/elements.test.cjs"))
        self.assertEqual(host.failure_summary("fixed command failed: docker save failed"), "docker save failed")
        # #774: a page test file that dies ends as 'test failed'; its own message stands above its line.
        died = ("fixed command failed: \u2714 /candidate/v3/web/a.browser.test.mjs (9ms)\nnode:internal/run_main:123\n    ^\n\n"
                "AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:\n\n'left' !== 'right'\n\n"
                "    at file:///candidate/v3/web/b.browser.test.mjs:3:14 {\n  code: 'ERR_ASSERTION'\n}\n"
                "\u2716 /candidate/v3/web/b.browser.test.mjs (24ms)\n\u2139 tests 2\n\n\u2716 failing tests:\n\n"
                "test at web/b.browser.test.mjs:1:1\n\u2716 /candidate/v3/web/b.browser.test.mjs (24ms)\n  'test failed'\n")
        message = "AssertionError [ERR_ASSERTION]: Expected values to be strictly equal: 'left' !== 'right'"
        self.assertTrue(host.failure_summary(died).startswith(message + "; \u2716 /candidate/v3/web/b.browser.test.mjs"))
        self.assertNotIn("test failed'", host.failure_summary(died))
        fields = host.failure_fields(RuntimeError(died))
        self.assertEqual((fields["failure_kind"], fields["failure_line"]), ("test", message))
        self.assertIn("web/b.browser.test.mjs", fields["failing_tests"][0])
        self.assertEqual(rows["rollback save"]["result"], "used")
        # A running job compiles as soon as a compile step appears, before job_class's 30 s mark,
        # and stages outside the class plan keep their pipeline place.
        early = {"job_id": "early", "status": "running", "operation": "build_deploy", "started_at": now - 40,
                 "phase_history": [{"phase": "building_api", "at": now - 40}],
                 "execution_history": [{"phase": "dependency", "started_at": now - 39, "elapsed_seconds": 2}],
                 "execution_observation": {"phase": "compile_test", "elapsed_seconds": 10}}
        plan = {"build_deploy/artifacts-reused/tests-ran": {"stages": [{"stage": "run tests", "p50": 60, "p90": 90}], "wall": {}},
                "build_deploy/compile/tests-ran": {"stages": [{"stage": "compile tests", "p50": 60, "p90": 90},
                                                              {"stage": "run tests", "p50": 60, "p90": 90}], "wall": {}}}
        value = host.job_progress(early, plan, now)
        self.assertEqual(value["class"], "build_deploy/compile/tests-ran")
        self.assertEqual([r["stage"] for r in value["finished_stages"] + value["running_stages"] + value["upcoming_stages"]],
                         ["dependencies", "compile tests", "run tests"])
        self.assertEqual([r["id"] for r in value["finished_stages"]], ["1"])
        # Reused artifacts: the test replay runs beside packaging.
        self.assertEqual(host.stage_ids(["run tests", "package release", "UI build and tests"], "build_deploy/artifacts-reused/tests-ran"), ["1a", "1b", "2"])

    def test_pending_journal_scan_sees_new_and_rewritten_records(self):
        scheduler = self.broker.scheduler
        folder = self.broker.work_dir / "scheduler-requests"; folder.mkdir(parents=True, exist_ok=True)
        for i in range(3):
            scheduler.write_record(folder / f"{i:064x}.json", {"state": "done", "task_key": "k", "request_id": f"done-{i}"})
        self.assertIsNone(scheduler.pending("k"))
        path = folder / ("f" * 64 + ".json")
        scheduler.write_record(path, {"state": "pending", "task_key": "k", "request_id": "retry-me"})
        self.assertEqual(scheduler.pending("k"), "retry-me")
        self.assertIsNone(scheduler.pending("k", except_path=path))
        scheduler.write_record(path, {"state": "done", "task_key": "k", "request_id": "retry-me"})
        self.assertIsNone(scheduler.pending("k"))
        path.unlink(); self.assertIsNone(scheduler.pending("k"))

    def test_pending_index_follows_write_record_and_rescans_for_outside_changes(self):
        scheduler = self.broker.scheduler
        index = type(scheduler).pending.__globals__["JOURNAL_INDEX"]
        folder = self.broker.work_dir / "scheduler-requests"; folder.mkdir(parents=True, exist_ok=True)
        self.assertIsNone(scheduler.pending("k2"))  # first call scans and fills the index
        path = folder / ("e" * 64 + ".json")
        scheduler.write_record(path, {"state": "pending", "task_key": "k2", "request_id": "via-write"})
        self.assertEqual(scheduler.pending("k2"), "via-write")  # no rescan needed
        outside = folder / ("d" * 64 + ".json")
        outside.write_text('{"state":"pending","task_key":"k3","request_id":"outside"}')
        self.assertIsNone(scheduler.pending("k3"))  # a filled index answers; no rescan inside a request
        index.scanned = 0.0; self.assertTrue(scheduler.journal_rescan())  # the periodic rescan, on the tick
        self.assertEqual(scheduler.pending("k3"), "outside")
        scheduler.write_record(path, {"state": "done", "task_key": "k2", "request_id": "via-write"})
        self.assertIsNone(scheduler.pending("k2"))

    def test_a_request_written_while_the_off_lock_rescan_reads_is_still_seen(self):
        """12-21 group J: the rescan runs outside the broker lock, so a pending record written after it listed the
        folder (or a record that stops pending meanwhile) must survive its refill."""
        scheduler = self.broker.scheduler
        module = type(scheduler).pending.__globals__
        index = module["JOURNAL_INDEX"]
        folder = self.broker.work_dir / "scheduler-requests"; folder.mkdir(parents=True, exist_ok=True)
        settled = folder / ("b" * 64 + ".json")
        scheduler.write_record(settled, {"state": "pending", "task_key": "k6", "request_id": "settles-mid-scan"})
        real = module["os"].scandir
        def listing_then_writes(path):
            entries = list(real(path))  # the scan has listed the folder ...
            scheduler.write_record(folder / ("a" * 64 + ".json"), {"state": "pending", "task_key": "k5", "request_id": "raced"})
            scheduler.write_record(settled, {"state": "done", "task_key": "k6", "request_id": "settles-mid-scan"})
            return iter(entries)  # ... and these writes land before its refill
        index.scanned = 0.0
        with patch.object(module["os"], "scandir", side_effect=listing_then_writes):
            self.assertTrue(scheduler.journal_rescan())
        with patch.object(type(scheduler), "_pending_scan", side_effect=AssertionError("scan inside a request")):
            self.assertEqual(scheduler.pending("k5"), "raced")
            self.assertIsNone(scheduler.pending("k6"))
        self.assertFalse(index.scanning); self.assertEqual(index.during, [])

    def test_after_a_restart_the_saved_index_answers_without_a_scan_and_a_bad_file_falls_back(self):
        """12-21 group K: the first pending() after a start must not parse the whole journal under the broker lock."""
        scheduler = self.broker.scheduler
        index = type(scheduler).pending.__globals__["JOURNAL_INDEX"]
        folder = self.broker.work_dir / "scheduler-requests"; folder.mkdir(parents=True, exist_ok=True)
        early, late, settles = (folder / (c * 64 + ".json") for c in "123")
        scheduler.write_record(early, {"state": "pending", "task_key": "r1", "request_id": "before-save"})
        scheduler.write_record(settles, {"state": "pending", "task_key": "r3", "request_id": "settles"})
        index.scanned = 0.0; self.assertTrue(scheduler.journal_rescan())  # saves the index
        saved = folder.parent / "scheduler-requests.index.json"; self.assertTrue(saved.is_file())
        def restart():
            index.folder = None; index.pending = {}; index.scanned = 0.0
        restart()  # the broker restarts; records changed since the save are read by mtime
        scheduler.write_record(late, {"state": "pending", "task_key": "r2", "request_id": "after-save"})
        scheduler.write_record(settles, {"state": "done", "task_key": "r3", "request_id": "settles"})
        with patch.object(type(scheduler), "_pending_scan", side_effect=AssertionError("full scan in a request")):
            self.assertEqual((scheduler.pending("r1"), scheduler.pending("r2"), scheduler.pending("r3")), ("before-save", "after-save", None))
        for bad in ("{not json", json.dumps({"folder": "/elsewhere", "since": 0, "pending": {}})):
            restart(); saved.write_text(bad)
            with patch.object(type(scheduler), "_pending_scan", return_value="scanned") as scan:
                self.assertEqual(scheduler.pending("r1"), "scanned"); scan.assert_called_once()

    def test_two_schedulers_share_the_pending_index_without_a_rescan(self):
        import copy
        first = self.broker.scheduler; second = copy.copy(first)
        self.assertIsNot(first, second)
        index = type(first).pending.__globals__["JOURNAL_INDEX"]
        folder = self.broker.work_dir / "scheduler-requests"; folder.mkdir(parents=True, exist_ok=True)
        self.assertIsNone(second.pending("k4"))  # one scan fills the shared index
        scanned = index.scanned
        second.write_record(folder / ("c" * 64 + ".json"), {"state": "pending", "task_key": "k4", "request_id": "shared"})
        self.assertEqual(first.pending("k4"), "shared")
        self.assertEqual(index.scanned, scanned)  # answered from the index, no rescan

    def wait(self, job):
        for _ in range(100):
            value = self.call("v3_worker_job", {"job_id": job["job_id"]})
            if value["status"] not in ("queued", "running"):
                # _run finally releases the busy marker after durable result.
                while self.broker.active:
                    time.sleep(.001)
                return value
            time.sleep(.01)
        self.fail("job did not finish")

    def deploy(self, source_job, request_id="deploy-fixture"):
        return self.call("v3_worker_submit", {"operation": "deploy", "job_id": source_job["job_id"],
                "request_id": request_id, "expected_inputs_sha256": source_job["inputs_sha256"]})

    def test_checked_patch_changes_nested_task_workspace(self):
        root = self.state / "nested-repo"
        root.mkdir()
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        source = root / "v3/build-jobs/coordination/trees/task/v3"
        source.mkdir(parents=True)
        target = source / "README.md"
        target.write_text("before\n")
        patch_text = ("diff --git a/README.md b/README.md\n"
                      "--- a/README.md\n+++ b/README.md\n"
                      "@@ -1 +1 @@\n-before\n+after\n")
        with patch.object(host, "SOURCE", root):
            paths, corrected = host.inspect_source_patch_corrected(source, patch_text + "+ignored trailing line\n")
            self.assertEqual(["README.md"], paths)
            self.assertIn("@@ -1,1 +1,2 @@", corrected)
            self.assertIn("+ignored trailing line\n", corrected)
            self.assertEqual("before\n", target.read_text())
            self.assertEqual(["README.md"], host.inspect_source_patch(source, patch_text))
            host.source_git(source, ["apply", "--whitespace=error", "-"], patch_text.encode())
        self.assertEqual("after\n", target.read_text())
        with patch.object(host, "SOURCE", root), self.assertRaisesRegex(ValueError, "README.md:1"):
            host.source_git(source, ["apply", "--check", "-"], patch_text.encode())

    def test_checked_patch_explains_apply_patch_format_error(self):
        root = self.state / "format-repo"
        root.mkdir()
        source = root / "v3"
        source.mkdir()
        with patch.object(host, "SOURCE", root):
            with self.assertRaisesRegex(ValueError, "apply_patch markers are unsupported"):
                host.inspect_source_patch(source, "*** Begin Patch\n*** Add File: ui/page.json\n+{}\n*** End Patch\n")
            with self.assertRaisesRegex(ValueError, "must start with diff --git"):
                host.inspect_source_patch(source, "--- /dev/null\n+++ b/ui/page.json\n")

    def test_checked_patch_accepts_exact_middle_line_without_context(self):
        root = self.state / "zero-context-repo"
        root.mkdir()
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        source = root / "v3/build-jobs/coordination/trees/task/v3"
        target = source / "ui/app.js"
        target.parent.mkdir(parents=True)
        target.write_text("before\nconst note=text=>1;\nafter\n")
        patch_text = ("diff --git a/ui/app.js b/ui/app.js\n"
                      "--- a/ui/app.js\n+++ b/ui/app.js\n"
                      "@@ -2,1 +2,1 @@\n-const note=text=>1;\n+const note=text=>2;\n")
        stale_text = patch_text.replace("const note=text=>1;", "const note=text=>0;")
        with patch.object(host, "SOURCE", root):
            with self.assertRaisesRegex(ValueError, "patch does not apply"):
                host.inspect_source_patch(source, stale_text)
            self.assertEqual(["ui/app.js"], host.inspect_source_patch(source, patch_text))
            host.source_git(source, ["apply", "--unidiff-zero", "--whitespace=error", "-"],
                            patch_text.encode())
        self.assertEqual("before\nconst note=text=>2;\nafter\n", target.read_text())

    def test_a_patch_may_change_500_files_and_a_larger_one_is_refused_with_its_count(self):
        root = self.state / "many-repo"
        root.mkdir()
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        # A real tree key and long paths: the path list git returns is what a patch this wide fills.
        source = root / "v3/build-jobs/coordination/trees" / ("a" * 64) / "v3"
        source.mkdir(parents=True)
        def many(count):
            names = [f"crates/modules/{'n' * 40}/src/{'m' * 20}_{i}.rs" for i in range(count)]
            return "".join(f"diff --git a/{name} b/{name}\nnew file mode 100644\n--- /dev/null\n"
                           f"+++ b/{name}\n@@ -0,0 +1 @@\n+x\n" for name in names)
        with patch.object(host, "SOURCE", root):
            self.assertEqual(500, len(host.inspect_source_patch(source, many(500))))
            with self.assertRaisesRegex(ValueError, "changes 501 files, the limit is 500"):
                host.inspect_source_patch(source, many(501))
        self.assertIn(f"\nMAX_PATCH_FILES = {host.release.MAX_PATCH_FILES} ",
                      Path(host.__file__).with_name("workspace_support.py").read_text())

    def test_checked_patch_accepts_binary_ui_assets_only(self):
        root = self.state / "binary-repo"
        root.mkdir()
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        source = root / "v3/build-jobs/coordination/trees/task/v3"
        source.mkdir(parents=True)
        scratch = self.state / "binary-scratch"
        scratch.mkdir()
        subprocess.run(["git", "init", "-q", str(scratch)], check=True)
        data = b"\x89PNG\r\n\x1a\n\0" + bytes(range(256)) * 4

        def binary_patch(name):
            target = scratch / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            subprocess.run(["git", "-C", str(scratch), "add", name], check=True)
            text = subprocess.run(["git", "-C", str(scratch), "diff", "--cached", "--binary", "--", name],
                                  check=True, capture_output=True, text=True).stdout
            subprocess.run(["git", "-C", str(scratch), "rm", "-q", "--cached", name], check=True)
            return text

        asset = binary_patch("ui/og-card.png")
        self.assertIn("GIT binary patch", asset)
        with patch.object(host, "SOURCE", root):
            self.assertEqual(["ui/og-card.png"], host.inspect_source_patch(source, asset))
            host.source_git(source, ["apply", "--unidiff-zero", "--whitespace=error", "-"], asset.encode())
            self.assertEqual(data, (source / "ui/og-card.png").read_bytes())
            self.assertEqual(["brand/icon.png"], host.inspect_source_patch(source, binary_patch("brand/icon.png")))
            for name in ("src/og-card.png", "ui/og-card.bin", "brand/icon.bin"):
                with self.assertRaisesRegex(ValueError, "limited to ui/, web/ and brand/ image and font assets"):
                    host.inspect_source_patch(source, binary_patch(name))
            # Deleting a binary file adds no bytes, so it is allowed outside ui/.
            (source / "src").mkdir()
            (source / "src/old.woff2").write_bytes(data)
            (scratch / "src").mkdir(exist_ok=True)
            (scratch / "src/old.woff2").write_bytes(data)
            gone = subprocess.run(["git", "-C", str(scratch), "diff", "--no-index", "--binary", "--",
                                   "src/old.woff2", "/dev/null"], capture_output=True, text=True).stdout
            self.assertIn("deleted file mode", gone)
            self.assertEqual(["src/old.woff2"], host.inspect_source_patch(source, gone))
            # A retired top-level input may be deleted, though new edits to it are denied.
            (source / "ui-baseline.json").write_text("{}\n")
            (scratch / "ui-baseline.json").write_text("{}\n")
            retired = subprocess.run(["git", "-C", str(scratch), "diff", "--no-index", "--",
                                      "ui-baseline.json", "/dev/null"], capture_output=True, text=True).stdout
            self.assertEqual(["ui-baseline.json"], host.inspect_source_patch(source, retired))
            with self.assertRaisesRegex(ValueError, "path denied"):
                host.inspect_source_patch(source, retired.replace("deleted file mode 100644\n", "")
                                          .replace("+++ /dev/null", "+++ b/ui-baseline.json")
                                          .replace("-{}", "-{}\n+[]").replace("@@ -1 +0,0 @@", "@@ -1 +1,2 @@"))
            with self.assertRaisesRegex(ValueError, "binary or move patch denied"):
                host.inspect_source_patch(source, "diff --git a/ui/x.png b/ui/x.png\n"
                                          "new file mode 100644\nBinary files /dev/null and b/ui/x.png differ\n")

    def test_loop_live_plugin_mount_preserves_runtime_and_readonly_source(self):
        previous = {"ReadonlyRootfs": True, "Memory": 768 * 1024 * 1024,
                    "Mounts": [{"Type": "bind", "Source": "/state", "Target": "/state"},
                               {"Type": "bind", "Source": "/frozen", "Target": "/live-v3",
                                "ReadOnly": True}]}
        original = copy.deepcopy(previous)
        mounted = host.loop_plugin_mounts(previous)
        self.assertEqual(original, previous)
        self.assertTrue(mounted["ReadonlyRootfs"])
        self.assertEqual(previous["Memory"], mounted["Memory"])
        self.assertEqual(previous["Mounts"], mounted["Mounts"][:-1])
        self.assertEqual({"Type": "bind", "Source": str(host.SOURCE / "plugins"),
                          "Target": "/code/plugins", "ReadOnly": True},
                         mounted["Mounts"][-1])
        self.assertFalse(any(m["Target"] == "/code" for m in mounted["Mounts"]))

    def test_container_capacity_defaults_weights_and_loop_scaling(self):
        api = host.capacity_limits("api")
        self.assertEqual((400, None, host.CONFIG["api_pids_limit"]), (api["cpu_weight"], api["cpu_cap"], api["pids_limit"]))
        self.assertEqual(100, host.capacity_limits("loop")["cpu_weight"])
        self.assertEqual(1024, host.capacity_limits("browser")["pids_limit"])
        # Four loops: at least 512 tasks each; no cap stays none, a cap grows to loops + 1.
        four = host.capacity_limits("loop", 4)
        self.assertEqual((None, max(2048, host.CONFIG["api_pids_limit"])), (four["cpu_cap"], four["pids_limit"]))
        capped = {**host.CONFIG["scheduler"], "container_capacity": {"loop": {"cpu_cap": 2}}}
        with patch.dict(host.CONFIG, {"scheduler": capped}):
            self.assertEqual(5, host.capacity_limits("loop", 4)["cpu_cap"])
            self.assertEqual(2, host.capacity_limits("loop", 1)["cpu_cap"])
            self.assertEqual(400, host.capacity_limits("api")["cpu_weight"])
        self.assertIsNone(host.capacity_role("webagent-other"))
        self.assertEqual("browser", host.capacity_role("/" + host.BROWSER))

    def test_container_capacity_settings_are_validated(self):
        config = host._config_module
        def check(value):
            return config.container_capacity({"container_capacity": value})
        merged = check({"api": {"cpu_weight": 800}})
        self.assertEqual((800, 2147483648), (merged["api"]["cpu_weight"], merged["api"]["memory_bytes"]))
        self.assertEqual(("idle", 1), (merged["builds"]["cpu_weight"], merged["builds"]["io_weight"]))
        self.assertIsNone(check({"builds": {"io_weight": None}})["builds"]["io_weight"])
        self.assertEqual(20, check({"builds": {"cpu_weight": 20}})["builds"]["cpu_weight"])
        self.assertEqual(1.5, check({"browser": {"cpu_cap": 1.5}})["browser"]["cpu_cap"])
        for bad in ({"api": {"cpu_weight": 0}}, {"api": {"cpu_weight": 10001}}, {"api": {"cpu_weight": True}},
                    {"loop": {"cpu_cap": 0.5}}, {"loop": {"cpu_cap": (os.cpu_count() or 1) + 1}},
                    {"api": {"memory_bytes": 256 * 1024**2}}, {"api": {"memory_bytes": 2**60}},
                    {"loop": {"pids_limit": 100}}, {"api": {"swap": 1}}, {"gate": {}},
                    {"builds": {"cpu_weight": 0}}, {"builds": {"cap": 1}}, {"builds": {"cpu_weight": "IDLE"}},
                    {"builds": {"cpu_weight": None}}, {"builds": {"io_weight": 0}}, {"builds": {"io_weight": "1"}}, {"api": 400}, []):
            with self.assertRaises(ValueError, msg=repr(bad)):
                check(bad)
        # A reviewed default above a small host's memory shrinks to it instead of refusing.
        with patch.object(config, "host_memory_bytes", return_value=4 * 1024**3):
            self.assertEqual(4 * 1024**3, check({})["loop"]["memory_bytes"])
            with self.assertRaises(ValueError):
                check({"loop": {"memory_bytes": 8 * 1024**3}})
        # runc 1.3+ conversion as measured on the server: 1024, 4096, 3000 shares -> 100, 303, 236.
        self.assertEqual([100, 303, 236], [config.runc_cpu_weight(v) for v in (1024, 4096, 3000)])
        for weight in (1, 20, 100, 400, 10000):
            self.assertEqual(weight, config.runc_cpu_weight(config.cpu_shares(weight)))

    def test_every_broker_container_gets_core_limit_zero(self):
        self.assertEqual(["docker", "run", "--ulimit", "core=0", "--rm", "img"], host.no_core_dumps(["docker", "run", "--rm", "img"]))
        self.assertEqual(["docker", "create", "--ulimit", "core=0", "--ulimit", "nofile=1:2", "img"], host.no_core_dumps(["docker", "create", "--ulimit", "nofile=1:2", "img"]))
        self.assertEqual(["docker", "run", "--ulimit", "core=0", "img", "core=1"], host.no_core_dumps(["docker", "run", "img", "core=1"]))
        for argv in (["docker", "run", "--ulimit", "core=0", "img"], ["docker", "start", "x"], ["git", "run", "x"]):
            self.assertEqual(argv, host.no_core_dumps(argv))

    def test_container_capacity_host_and_live_update(self):
        limits = {"cpu_weight": 400, "cpu_cap": None, "memory_bytes": 2 * 1024**3, "pids_limit": 1024}
        previous = {"NanoCpus": 4 * 10**9, "CpuShares": 0, "Memory": 2 * 1024**3, "MemorySwap": 3 * 1024**3,
                    "PidsLimit": 1024, "ReadonlyRootfs": True, "CapDrop": ["ALL"]}
        created = host.capacity_host(previous, limits)
        self.assertEqual((0, host._config_module.cpu_shares(400), 3 * 1024**3), (created["NanoCpus"], created["CpuShares"], created["MemorySwap"]))
        self.assertEqual((True, ["ALL"]), (created["ReadonlyRootfs"], created["CapDrop"]))
        self.assertEqual([{"Name": "core", "Soft": 0, "Hard": 0}], created["Ulimits"])
        kept = host.capacity_host({**previous, "Ulimits": [{"Name": "nofile", "Soft": 1, "Hard": 2}, {"Name": "core", "Soft": -1, "Hard": -1}]}, limits)
        self.assertEqual([{"Name": "nofile", "Soft": 1, "Hard": 2}, {"Name": "core", "Soft": 0, "Hard": 0}], kept["Ulimits"])
        self.assertEqual(4 * 10**9, previous["NanoCpus"])
        # Swap allowance kept when memory changes; none stays none.
        bigger = host.capacity_host(previous, {**limits, "memory_bytes": 4 * 1024**3})
        self.assertEqual(5 * 1024**3, bigger["MemorySwap"])
        self.assertEqual(4 * 1024**3, host.capacity_host({"Memory": 1, "MemorySwap": 1}, {**limits, "memory_bytes": 4 * 1024**3})["MemorySwap"])
        self.assertEqual(([], False), host.capacity_update(created, limits))
        args, pending = host.capacity_update(previous, limits)
        self.assertFalse(pending)
        self.assertEqual(["--cpu-shares", str(created["CpuShares"]), "--cpu-quota", "-1"], args)
        removed = {**created, "NanoCpus": 4 * 10**9, "CpuQuota": -1}
        self.assertEqual(([], False), host.capacity_update(removed, limits))
        # Docker cannot make a live re-cap after a removal survive a restart: it waits for a deploy.
        self.assertEqual(([], True), host.capacity_update(removed, {**limits, "cpu_cap": 3}))
        self.assertEqual((["--cpus", "3"], False), host.capacity_update(created, {**limits, "cpu_cap": 3}))
        self.assertEqual(["--memory", str(4 * 1024**3), "--memory-swap", str(5 * 1024**3), "--pids-limit", "2048"],
                         host.capacity_update(created, {**limits, "memory_bytes": 4 * 1024**3, "pids_limit": 2048})[0])

    def test_app_container_start_applies_capacity_first(self):
        runner = host.Runner()
        value = {"Id": "a" * 64, "Name": "/" + host.TARGETS[1], "HostConfig": {"NanoCpus": 4 * 10**9, "Memory": 1}}
        runner.command = unittest.mock.Mock(return_value="")
        with patch.object(runner, "inspect_recovery", return_value=value):
            runner.start(host.TARGETS[1])
        update, start = runner.command.call_args_list
        self.assertEqual(["docker", "update"], update.args[0][:2])
        self.assertIn("--cpu-quota", update.args[0])
        self.assertEqual(["docker", "start", host.TARGETS[1]], start.args[0])
        # Restoration starts by ID; the role still comes from the container's own name.
        runner.command = unittest.mock.Mock(side_effect=[json.dumps([value]), "", ""])
        runner.start("a" * 64)
        self.assertEqual(["docker", "update"], runner.command.call_args_list[1].args[0][:2])
        # Other containers and retained-image reconfiguration are left alone.
        runner.command = unittest.mock.Mock(side_effect=[json.dumps([{**value, "Name": "/other"}]), ""])
        runner.start("b" * 64)
        self.assertEqual(2, runner.command.call_count)
        runner.command = unittest.mock.Mock(return_value="")
        runner.capacity_on_start = False
        runner.start(host.TARGETS[0])
        self.assertEqual([(["docker", "start", host.TARGETS[0]],)], [c.args for c in runner.command.call_args_list])
        # An update failure never blocks the start.
        runner = host.Runner()
        runner.command = unittest.mock.Mock(return_value="")
        with patch.object(runner, "inspect_recovery", side_effect=RuntimeError("docker unavailable")):
            runner.start(host.TARGETS[0])
        self.assertEqual(["docker", "start", host.TARGETS[0]], runner.command.call_args.args[0])

    def test_configured_loops_reads_the_app_setting(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(host, "SOURCE", Path(folder)):
            self.assertEqual(1, host.configured_loops())
            config = Path(folder) / "config/engine"
            config.mkdir(parents=True)
            (config / "loop-runtime.json").write_text('{"scheduler":{"loops":3}}')
            self.assertEqual(3, host.configured_loops())
            (config / "loop-runtime.json").write_text('{"scheduler":{"loops":99}}')
            self.assertEqual(1, host.configured_loops())

    def test_loop_live_plugin_mount_replaces_both_inherited_forms(self):
        previous = {"Mounts": [{"Type": "bind", "Source": "/wrong",
                               "Target": "/code/plugins", "ReadOnly": False}],
                    "Binds": ["/wrong:/code/plugins:rw", "/state:/state:rw"]}
        first = host.loop_plugin_mounts(previous)
        second = host.loop_plugin_mounts(first)
        self.assertEqual(first, second)
        self.assertEqual(["/state:/state:rw"], second["Binds"])
        self.assertEqual(1, len(second["Mounts"]))
        self.assertTrue(second["Mounts"][0]["ReadOnly"])

    def test_loop_release_mounts_include_read_only_active_guidance(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "release"
            (root / "v3/abilities").mkdir(parents=True)
            assets = Path(folder) / "assets"
            assets.mkdir()
            old = {"Mounts": [{"Type": "bind", "Source": "/old/abilities",
                              "Target": "/opt/v3/abilities", "ReadOnly": True},
                             {"Type": "bind", "Source": "/state",
                              "Target": "/state", "ReadOnly": False}]}
            mounted = host.release.release_mounts(old, root, assets)["Mounts"]
            active = [m for m in mounted if m["Target"] == "/opt/v3/assets"]
            self.assertEqual(len(active), 1)
            self.assertEqual(active[0]["Source"], str(assets))
            self.assertTrue(active[0]["ReadOnly"])
            again = host.release.release_mounts({"Mounts": mounted}, root, assets)["Mounts"]
            self.assertEqual(again, mounted)
            self.assertFalse(next(m for m in mounted if m["Target"] == "/state")["ReadOnly"])

    def test_release_mounts_pin_source_and_keep_state_writable(self):
        root = self.state / "release-fixture"
        for name in ("v3/ui", "v3/config", "v3/abilities",
                     "ui/shared/css", "ui/main-panel/agents", "ui/vendor/fonts",
                     "ui/vendor/lucide"):
            (root / name).mkdir(parents=True)
        (root / "ui/favicon.svg").write_text("svg")
        api = {"Mounts": [
            {"Type": "bind", "Source": "/old", "Target": "/live-v3"},
            {"Type": "bind", "Source": "/checkout", "Target": "/code"},
            {"Type": "bind", "Source": "/old/ui", "Target": "/opt/v3/ui"},
            {"Type": "bind", "Source": "/state", "Target": "/state"}]}
        mounted = host.release.release_mounts(api, root)["Mounts"]
        by_target = {item["Target"]: item for item in mounted}
        # The retired promotion mount is dropped from the next container.
        self.assertNotIn("/live-v3", by_target)
        # The API reads the release ability snapshot the loop runs.
        self.assertEqual(str(root / "v3/abilities"),
                         by_target["/opt/v3/abilities"]["Source"])
        self.assertTrue(by_target["/opt/v3/abilities"]["ReadOnly"])
        self.assertEqual("/checkout", by_target["/code"]["Source"])
        self.assertEqual("/state", by_target["/state"]["Source"])
        loop = {"Mounts": [{"Type": "bind", "Source": "/old/abilities",
                            "Target": "/opt/v3/abilities"}]}
        target = host.release.release_mounts(loop, root)["Mounts"][0]
        self.assertEqual(str(root / "v3/abilities"), target["Source"])

    def test_release_mounts_follow_the_release_ability_layout(self):
        """A moved tree mounts /opt/v3/abilities; rolling back to an older tree restores the old target."""
        with tempfile.TemporaryDirectory() as folder:
            moved, older = Path(folder) / "moved", Path(folder) / "older"
            (moved / "v3/abilities").mkdir(parents=True)
            (older / "v3/abilities").mkdir(parents=True)
            loop = {"Mounts": [{"Type": "bind", "Source": "/old/abilities",
                                "Target": "/opt/v3/abilities", "ReadOnly": True}]}
            mounted = host.release.release_mounts(loop, moved)["Mounts"]
            self.assertEqual([("/opt/v3/abilities", str(moved / "v3/abilities"))],
                             [(m["Target"], m["Source"]) for m in mounted])
            back = host.release.release_mounts({"Mounts": mounted}, older)["Mounts"]
            self.assertEqual([("/opt/v3/abilities", str(older / "v3/abilities"))],
                             [(m["Target"], m["Source"]) for m in back])

    def test_staging_failure_blocks_full_and_ui_effects(self):
        for ui_only in (False, True):
            with self.subTest(ui_only=ui_only):
                self.runner.hot_assets=ui_only
                self.runner.blob=context(extra={"v3/web/index.html":"<main>baseline</main>"})
                task_id="staging-gate-"+str(ui_only)
                task=self.call("v3_build_work",dict(action="begin",task_id=task_id,summary="gate",mode="isolated"))
                path=Path(task["workspace_path"])/("web/index.html" if ui_only else "README.md")
                path.write_text("<main>edited</main>" if ui_only else "runtime edit")
                digest=self.call("v3_build_work",dict(action="status",task_id=task_id))["own"][0]["workspace_inputs_sha256"]
                self.runner.calls.clear()
                with patch.object(self.runner,"stage_assets",side_effect=ValueError("incomplete source receipt")):
                    job=self.call("v3_build_work",dict(action="finish",task_id=task_id,expected_inputs_sha256=digest))
                    result=self.wait(job)
                self.assertEqual("failed",result["status"])
                self.assertIn("incomplete source receipt",result["reason"])
                self.assertFalse(any(c[0] in ("stop","activate_assets","promote") for c in self.runner.calls))

    def test_stable_asset_mount_and_atomic_pointer(self):
        root = self.state / "asset-fixture"
        blob = context(extra={"v3/web/index.html": "<main>ready</main>",
                              "v3/ui/app.js": "export {}",
                              "ui/shared/css/app1.css": "body {}"})
        first = str(uuid.uuid4())
        second = str(uuid.uuid4())
        release = host.release
        release.stage_assets(root, first, blob, host.context_digest)
        release.write_source_receipt(root/"releases"/first,first,host.context_digest(blob)[0])
        self.assertIsNone(release.current_asset_id(root))
        self.assertIsNone(release.activate_assets(root, first))
        self.assertEqual(first, release.current_asset_id(root))
        release.stage_assets(root, second, blob, host.context_digest)
        release.write_source_receipt(root/"releases"/second,second,host.context_digest(blob)[0])
        self.assertEqual(first, release.activate_assets(root, second))
        self.assertEqual(second, release.current_asset_id(root))
        release.stage_assets(root, second, blob, host.context_digest)
        (root / "releases" / second / "v3/ui/app.js").write_text("changed")
        with self.assertRaisesRegex(ValueError, "frozen UI asset"):
            release.stage_assets(root, second, blob, host.context_digest)

        snapshot = self.state / "release-fixture"
        (snapshot / "v3/abilities").mkdir(parents=True)
        api = {"Mounts": [
            {"Type": "bind", "Source": "/old", "Target": "/live-v3"},
            {"Type": "bind", "Source": "/checkout", "Target": "/code"},
            {"Type": "bind", "Source": "/old/ui", "Target": "/opt/v3/ui"},
            {"Type": "bind", "Source": "/state", "Target": "/state"}]}
        mounted = release.release_mounts(api, snapshot, root)["Mounts"]
        targets = {item["Target"]: item for item in mounted}
        self.assertNotIn("/opt/v3/ui", targets)
        self.assertEqual(str(root), targets["/opt/v3/assets"]["Source"])
        self.assertTrue(targets["/opt/v3/assets"]["ReadOnly"])
        self.assertEqual("/state", targets["/state"]["Target"])

    def test_checkout_promotion_checks_conflicts_and_is_idempotent(self):
        root = self.state / "checkout"
        path = root / "v3/README.md"
        path.parent.mkdir(parents=True)
        path.write_text("before")
        before = context(extra={"v3/README.md": "before"})
        after = context(extra={"v3/README.md": "after"})
        promote = host.release.promote_checkout
        self.assertEqual(1, promote(root, before, after, ["v3/README.md"], host.context_digest))
        self.assertEqual("after", path.read_text())
        self.assertEqual(0, promote(root, before, after, ["v3/README.md"], host.context_digest))
        path.write_text("unrelated edit")
        with self.assertRaisesRegex(ValueError, "checkout changed during release"):
            promote(root, before, after, ["v3/README.md"], host.context_digest)
        self.assertEqual("unrelated edit", path.read_text())

    def test_checkout_promotion_can_copy_clean_files_and_name_conflicts(self):
        """One file edited in the checkout no longer stops the other files of an adopted release."""
        root = self.state / "checkout"
        clean, edited = root / "v3/docs/spec.md", root / "v3/README.md"
        clean.parent.mkdir(parents=True)
        clean.write_text("before")
        edited.write_text("other session")
        before = context(extra={"v3/docs/spec.md": "before", "v3/README.md": "before"})
        after = context(extra={"v3/docs/spec.md": "after", "v3/README.md": "after"})
        changed = ["v3/README.md", "v3/docs/spec.md"]
        with self.assertRaisesRegex(ValueError, "checkout changed during release: v3/README.md"):
            host.release.promote_checkout(root, before, after, changed, host.context_digest)
        self.assertEqual("before", clean.read_text())
        skipped = []
        self.assertEqual(1, host.release.promote_checkout(root, before, after, changed, host.context_digest, skipped=skipped))
        self.assertEqual(["v3/README.md"], skipped)
        self.assertEqual("after", clean.read_text())
        self.assertEqual("other session", edited.read_text())

    def test_standalone_checkout_promotion_preserves_conflicts(self):
        root = self.state / "standalone"
        root.mkdir()
        path = root / "README.md"
        path.write_text("before")
        before = context(extra={"v3/README.md": "before"})
        after = context(extra={"v3/README.md": "after"})
        release = host.release
        self.assertEqual(1, release.promote_checkout(root, before, after,
            ["v3/README.md"], host.context_digest, standalone=True))
        self.assertEqual("after", path.read_text())
        self.assertTrue(release.checkout_matches(root, after,
            ["v3/README.md"], host.context_digest, standalone=True))
        path.write_text("another writer")
        with self.assertRaisesRegex(ValueError, "checkout changed"):
            release.promote_checkout(root, before, after,
                ["v3/README.md"], host.context_digest, standalone=True)
        self.assertEqual("another writer", path.read_text())

    def test_checkout_promotion_writes_readable_modes_and_folders(self):
        root = self.state / "modes"
        root.mkdir()
        before = context()
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w") as archive:
            for name, mode in (("v3/new/deep/tool.sh", 0o700), ("v3/new/deep/data.json", 0o600)):
                info = tarfile.TarInfo(name)
                info.size, info.mode = 2, mode
                archive.addfile(info, io.BytesIO(b"{}"))
        after = stream.getvalue()
        changed = ["v3/new/deep/tool.sh", "v3/new/deep/data.json"]
        previous = os.umask(0o077)
        try:
            self.assertEqual(2, host.release.promote_checkout(
                root, before, after, changed, lambda _: None, standalone=True))
        finally:
            os.umask(previous)
        # Group-writable for webagent-source; folders keep the group through setgid.
        self.assertEqual(0o775, (root / "new/deep/tool.sh").stat().st_mode & 0o777)
        self.assertEqual(0o664, (root / "new/deep/data.json").stat().st_mode & 0o777)
        for folder in (root / "new", root / "new/deep"):
            self.assertEqual(0o2775, folder.stat().st_mode & 0o7777)
        self.assertTrue(host.release.checkout_matches(
            root, after, changed, lambda _: None, standalone=True))
        self.assertEqual(0, host.release.promote_checkout(
            root, before, after, changed, lambda _: None, standalone=True))

    def test_prepared_new_files_apply_exact_reviewed_patch(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "prepare-task",
            "summary": "Prepare", "mode": "isolated"})
        source = Path(task["workspace_path"])
        files = [
            {"path": "ui/main-panel/session-metrics/page.json",
             "content": '{"id":"session-metrics"}\n'},
            {"path": "ui/main-panel/session-metrics/page.css",
             "content": ".table { overflow: auto; }\n.more { color: red; }\n"},
        ]
        prepared = self.call("v3_source_prepare", {"task_id": "prepare-task",
            "files": files, "expected_inputs_sha256": task["workspace_inputs_sha256"]})
        self.assertIn("@@ -0,0 +1,2 @@", prepared["patch"])
        self.assertEqual(64, len(prepared["patch_sha256"]))
        self.assertFalse((source / files[0]["path"]).exists())
        both = {"task_id": "prepare-task", "request_id": "bad-both",
                "prepared_id": prepared["prepared_id"], "patch": prepared["patch"],
                "expected_inputs_sha256": task["workspace_inputs_sha256"]}
        for tool in ("v3_source_apply", "v3_source_apply_prepared"):
            with self.assertRaisesRegex(ValueError, "arguments do not match tool"):
                self.call(tool, both)
        self.assertFalse((source / files[0]["path"]).exists())
        result = self.call("v3_source_apply_prepared", {"task_id": "prepare-task",
            "request_id": "prepared-apply-1", "prepared_id": prepared["prepared_id"],
            "expected_inputs_sha256": task["workspace_inputs_sha256"]})
        self.assertEqual("success", result["status"])
        self.assertEqual(files[0]["content"], (source / files[0]["path"]).read_text())
        self.assertEqual(files[1]["content"], (source / files[1]["path"]).read_text())
        self.assertEqual(result, self.call("v3_source_receipt", {"task_id": "prepare-task",
            "request_id": "prepared-apply-1"}))
        self.assertEqual(result, self.call("v3_source_apply_prepared", {"task_id": "prepare-task",
            "request_id": "prepared-apply-1", "prepared_id": prepared["prepared_id"],
            "expected_inputs_sha256": task["workspace_inputs_sha256"]}))
        with self.assertRaisesRegex(ValueError, "stale source inputs"):
            self.call("v3_source_apply_prepared", {"task_id": "prepare-task",
                "request_id": "prepared-apply-2", "prepared_id": prepared["prepared_id"],
                "expected_inputs_sha256": task["workspace_inputs_sha256"]})

    def test_prepare_rejects_unsafe_or_existing_source(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "prepare-deny",
            "summary": "Prepare", "mode": "isolated"})
        digest = task["workspace_inputs_sha256"]
        for name, content in [("../data/secret", "x\n"), ("data/secret", "x\n"),
                              ("ui/page.json", "missing newline")]:
            with self.assertRaises(ValueError):
                self.call("v3_source_prepare", {"task_id": "prepare-deny",
                    "files": [{"path": name, "content": content}],
                    "expected_inputs_sha256": digest})
        with self.assertRaisesRegex(ValueError, "not a regular source file|patch does not apply|new files"):
            self.call("v3_source_prepare", {"task_id": "prepare-deny",
                "files": [{"path": "Cargo.toml", "content": "replacement\n"}],
                "expected_inputs_sha256": digest})

    def test_hunk_errors_name_file_and_actual_count(self):
        bad = ("diff --git a/ui/main-panel/session-metrics/page.html "
               "b/ui/main-panel/session-metrics/page.html\n"
               "new file mode 100644\n--- /dev/null\n"
               "+++ b/ui/main-panel/session-metrics/page.html\n"
               "@@ -0,0 +1,38 @@\n+one\n+two\n")
        corrected = host.validate_source_hunks(bad)
        self.assertIn("@@ -0,0 +1,2 @@", corrected)
        self.assertTrue(corrected.endswith("+one\n+two\n"))

    def test_isolated_source_list_and_read_errors(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "list-task",
            "summary": "List", "mode": "isolated"})
        source = Path(task["workspace_path"])
        page = source / "ui/main-panel/builds/page.json"
        page.parent.mkdir(parents=True)
        page.write_text("{}\n")
        root = self.call("v3_source_list", {"task_id": "list-task", "limit": 2})
        self.assertIn("ui", [entry["path"] for entry in root["entries"]] +
                      [entry["path"] for entry in self.call("v3_source_list",
                        {"task_id": "list-task", "offset": 2})["entries"]])
        listed = self.call("v3_source_list", {"task_id": "list-task",
            "path": "ui/main-panel/builds"})
        self.assertEqual([{"name": "page.json", "path": "ui/main-panel/builds/page.json",
                           "kind": "file"}], listed["entries"])
        self.assertEqual(self.call("v3_source_read", {"task_id": "list-task",
            "path": "ui/main-panel/builds/page.json"})["workspace_inputs_sha256"],
            listed["workspace_inputs_sha256"])
        with self.assertRaisesRegex(ValueError, "use v3_source_list"):
            self.call("v3_source_read", {"task_id": "list-task", "path": "ui/main-panel"})
        with self.assertRaisesRegex(ValueError, "does not exist"):
            self.call("v3_source_read", {"task_id": "list-task", "path": "ui/main-panel/index.html"})
        for path in ("../ui", "data", "ui/../Cargo.toml"):
            with self.assertRaisesRegex(ValueError, "denied"):
                self.call("v3_source_list", {"task_id": "list-task", "path": path})
        with self.assertRaisesRegex(ValueError, "open isolated task"):
            self.call("v3_source_list", {"task_id": "another-task", "path": "ui"})
        with self.assertRaisesRegex(ValueError, "not a directory"):
            self.call("v3_source_list", {"task_id": "list-task", "path": "ui/main-panel/builds/page.json"})

    def test_admin_inspection_text_export_attestation_and_release_exclusion(self):
        files = host.release.entries(self.runner.blob, host.context_digest)
        for directory, filename in (("data/user_data/admin", "admin.db"), ("data/agent_data/shared_default", "shared_default.db")):
            db_path = Path(self.temp.name) / filename
            with sqlite3.connect(db_path) as db:
                db.execute("CREATE TABLE docs (key TEXT, value BLOB)")
                envelope = json.dumps({"format":"v3-admin-plaintext-v1", "value":{"fixture":"usable plaintext"}}).encode()
                db.execute("INSERT INTO docs VALUES (?,?)", ("config:fixture", envelope))
                db.execute("INSERT INTO docs VALUES (?,?)", ("sealed", b"ciphertext\x00fixture"))
            files["v3/" + directory + "/" + filename] = (0o440, db_path.read_bytes())
        self.runner.inspection_blob = host.release.archive(files, host.context_digest)
        admin = {**self.trusted, "user_id": "admin", "administrator": True}
        begun = self.call("v3_build_work", {"action":"begin", "task_id":"inspect-task", "summary":"Inspect", "mode":"isolated"}, trusted=admin)
        source = Path(begun["workspace_path"])
        for directory, filename in (("data/user_data/admin", "admin.db"), ("data/agent_data/shared_default", "shared_default.db")):
            listed = self.call("v3_source_list", {"task_id":"inspect-task", "path":directory}, trusted=admin)
            self.assertEqual(filename, listed["entries"][0]["name"])
            first = self.call("v3_source_read", {"task_id":"inspect-task", "path":directory+"/"+filename, "limit":2}, trusted=admin)
            self.assertEqual("sqlite-text-export", first["format"])
            self.assertTrue(first["has_more"])
            rest = self.call("v3_source_read", {"task_id":"inspect-task", "path":directory+"/"+filename, "offset":first["next_offset"]}, trusted=admin)
            self.assertIn("usable plaintext", "\n".join(rest["lines"]))
            self.assertIn("base64", "\n".join(rest["lines"]))
            patch_text = f"diff --git a/{directory}/note.txt b/{directory}/note.txt\nnew file mode 100644\n--- /dev/null\n+++ b/{directory}/note.txt\n@@ -0,0 +1 @@\n+write denied\n"
            with self.assertRaisesRegex(ValueError, "path denied"):
                self.call("v3_source_apply", {"task_id":"inspect-task", "request_id":"deny-"+filename.replace(".", "_"), "expected_inputs_sha256":begun["workspace_inputs_sha256"], "patch":patch_text}, trusted=admin)
            for tool,args in (("v3_source_prepare", {"files":[{"path":directory+"/note.txt", "content":"write denied\n"}]}),):
                with self.assertRaisesRegex(ValueError, "path denied"):
                    self.call(tool, {"task_id":"inspect-task", "expected_inputs_sha256":begun["workspace_inputs_sha256"], **args}, trusted=admin)
        for denied in ("data", "data/user_data", "data/user_data/other", "data/agent_data", "data/agent_data/shared_default_other", "data/encryption.key", "data/runtime.sqlite"):
            for tool in ("v3_source_list", "v3_source_read"):
                with self.assertRaisesRegex(ValueError, "path denied"):
                    self.call(tool, {"task_id":"inspect-task", "path":denied}, trusted=admin)
        (source / "src").mkdir(exist_ok=True)
        (source / "src/binary.rs").write_bytes(b"binary\0guard")
        with self.assertRaisesRegex(ValueError, r"src/binary\.rs is binary \(contains NUL bytes\)"):
            self.call("v3_source_read", {"task_id":"inspect-task", "path":"src/binary.rs"}, trusted=admin)
        baseline = (source.parent / "baseline.tar").read_bytes()
        task_blob = host.release.snapshot(source.parent, host.TASK_CONTEXT, host.context_digest)
        digest_before = host.context_digest(task_blob)[0]
        candidate, changed = host.release.candidate(baseline, task_blob, baseline, host.context_digest)
        self.assertFalse(any(host.release.inspection_path(p) for p in host.release.entries(candidate, host.context_digest)))
        target = source / "data/user_data/admin/admin.db"
        target.chmod(0o600)
        with sqlite3.connect(target) as db: db.execute("INSERT INTO docs VALUES ('new',NULL)")
        modified = host.release.snapshot(source.parent, host.TASK_CONTEXT, host.context_digest)
        self.assertNotEqual(digest_before, host.context_digest(modified)[0])
        with self.assertRaisesRegex(ValueError, "inspection snapshot changed"):
            host.release.candidate(baseline, modified, baseline, host.context_digest)

    def test_nonadmin_task_never_requests_private_inspection_snapshot(self):
        seen = []
        def snapshot(inspection=False):
            seen.append(inspection)
            return context()
        self.runner.snapshot = snapshot
        self.call("v3_build_work", {"action":"begin", "task_id":"private-denied", "summary":"User source", "mode":"isolated"})
        self.assertNotIn(True, seen)
        with self.assertRaisesRegex(ValueError, "does not exist"):
            self.call("v3_source_list", {"task_id":"private-denied", "path":"data/user_data/admin"})

    def test_isolated_source_read_is_task_scoped_and_bounded(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "read-task",
            "summary": "Read", "mode": "isolated"})
        value = self.call("v3_source_read", {"task_id": "read-task",
            "path": "Cargo.toml", "offset": 1, "limit": 20})
        self.assertEqual(["fixture"], value["lines"])
        self.assertEqual(task["workspace_inputs_sha256"], value["workspace_inputs_sha256"])
        with self.assertRaises(ValueError):
            self.call("v3_source_read", {"task_id": "read-task", "path": "data/config/gates/closing_status_v1.json"})
        with self.assertRaises(ValueError):
            self.call("v3_source_read", {"task_id": "read-task", "path": "../Cargo.toml"})
        with self.assertRaises(ValueError):
            self.call("v3_source_read", {"task_id": "read-task", "path": "Cargo.toml", "limit": 1000})

    def test_task_search_and_batched_reads_keep_caller_scope(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "search-task",
            "summary": "Search", "mode": "isolated"})
        source = Path(task["workspace_path"])
        (source / "src").mkdir(exist_ok=True)
        (source / "src" / "sample.rs").write_text("needle first\nother\nneedle second\n")
        found = self.call("v3_source_search", {"task_id": "search-task", "query": "needle"})
        self.assertEqual([1, 3], [entry["line"] for entry in found["matches"]])
        (source / "crates" / "demo").mkdir(parents=True, exist_ok=True)
        (source / "crates" / "demo" / "lib.rs").write_text("needle in crate\n")
        everywhere = self.call("v3_source_search", {"task_id": "search-task", "query": "needle"})
        self.assertIn("crates/demo/lib.rs", [entry["path"] for entry in everywhere["matches"]])
        scoped = self.call("v3_source_search", {"task_id": "search-task", "query": "needle",
            "path": "crates/demo"})
        self.assertEqual(["crates/demo/lib.rs"], [entry["path"] for entry in scoped["matches"]])
        single = self.call("v3_source_search", {"task_id": "search-task", "query": "needle",
            "path": "src/sample.rs"})
        self.assertEqual([1, 3], [entry["line"] for entry in single["matches"]])
        # A path leaving the source tree is still refused before anything is read (#449 names it).
        with self.assertRaisesRegex(ValueError, "path must be a relative path"):
            self.call("v3_source_search", {"task_id": "search-task", "query": "needle", "path": "../x"})
        pattern = self.call("v3_source_search", {"task_id": "search-task", "query": r"needle (first|second)",
            "path": "src/sample.rs", "regex": True})
        self.assertEqual([1, 3], [entry["line"] for entry in pattern["matches"]])
        with self.assertRaisesRegex(ValueError, "invalid regex"):
            self.call("v3_source_search", {"task_id": "search-task", "query": "(", "regex": True})
        batch = self.call("v3_source_read_batch", {"task_id": "search-task",
            "requests": [{"path": "src/sample.rs", "offset": 1, "limit": 1},
                         {"path": "src/sample.rs", "offset": 3, "limit": 1}]})
        self.assertEqual(["needle first", "needle second"],
                         [entry["lines"][0] for entry in batch["results"]])
        with self.assertRaisesRegex(ValueError, "task"):
            self.call("v3_source_search", {"task_id": "other-task", "query": "needle"})
        with self.assertRaisesRegex(ValueError, "source read"):
            self.call("v3_source_read_batch", {"task_id": "search-task",
                "requests": [{"path": "../secret"}]})

    def test_check_refusals_name_the_argument_at_fault(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "check-args-task",
            "summary": "Check arguments", "mode": "isolated"})
        with self.assertRaisesRegex(ValueError, "^expected_inputs_sha256 missing: send the workspace_inputs_sha256"):
            self.call("build_work", {"action": "check", "task_id": "check-args-task", "check": "test"})
        with self.assertRaisesRegex(ValueError, "^expected_inputs_sha256 is not a 64-character"):
            self.call("build_work", {"action": "check", "task_id": "check-args-task", "expected_inputs_sha256": "abc"})
        with self.assertRaisesRegex(ValueError, "^Unknown check kind"):
            self.call("build_work", {"action": "check", "task_id": "check-args-task", "check": "lint",
                "expected_inputs_sha256": task["workspace_inputs_sha256"]})
        with self.assertRaisesRegex(ValueError, "^timeout_seconds must be"):
            self.call("build_work", {"action": "check", "task_id": "check-args-task", "timeout_seconds": 0,
                "expected_inputs_sha256": task["workspace_inputs_sha256"]})
        with self.assertRaisesRegex(ValueError, "^Unsupported check arguments: expected_epoch, expected_revision$"):
            self.call("build_work", {"action": "check", "task_id": "check-args-task", "expected_revision": 1,
                "expected_epoch": 1, "expected_inputs_sha256": task["workspace_inputs_sha256"]})

    def test_review_of_many_files_fits_the_tool_budget(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "review-budget-task",
            "summary": "Review budget", "mode": "isolated"})
        folder = Path(task["workspace_path"], "web", "budget")
        folder.mkdir(parents=True, exist_ok=True)
        for n in range(40):
            (folder / ("budget-%02d-with-a-longer-file-name.md" % n)).write_text('a "quoted" line\n' * 120)
        review = self.call("build_work", {"action": "review", "task_id": "review-budget-task"})
        self.assertEqual(40, len(review["files"]))
        self.assertTrue(review["diff_truncated"])
        # The broker_context wrapper and transport add a few hundred bytes to the 8192-byte budget.
        self.assertLess(len(json.dumps(review).encode()), 7600)

    def test_task_cargo_check_verifies_source_digest(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "cargo-task",
            "summary": "Check", "mode": "isolated"})
        digest = task["workspace_inputs_sha256"]
        with patch.object(self.runner, "cargo_task", return_value="check passed", create=True) as command:
            result = self.call("v3_cargo_task", {"task_id": "cargo-task", "task": "check",
                "expected_inputs_sha256": digest, "timeout_seconds": 30})
        self.assertEqual("completed", result["status"])
        self.assertEqual(digest, result["inputs_sha256"])
        self.assertIn("check passed", result["log_excerpt"])
        self.assertEqual(30, command.call_args.args[-1])
        with self.assertRaisesRegex(ValueError, "(?i)stale"):
            self.call("v3_cargo_task", {"task_id": "cargo-task", "task": "check",
                "expected_inputs_sha256": "0" * 64})
        with self.assertRaisesRegex(ValueError, "(?i)open isolated"):
            self.call("v3_cargo_task", {"task_id": "other-task", "task": "check",
                "expected_inputs_sha256": digest})
        def change_during_check(*unused):
            Path(task["workspace_path"], "Cargo.toml").write_text("changed")
            return "check passed"
        with patch.object(self.runner, "cargo_task", side_effect=change_during_check, create=True):
            stale = self.call("v3_cargo_task", {"task_id": "cargo-task", "task": "check",
                "expected_inputs_sha256": digest})
        self.assertEqual("stale", stale["status"])

    def test_dependency_miss_names_the_changed_lines_and_the_full_next_step(self):
        miss = host.executor_module.DEPENDENCY_MISS + ": " + "9" * 64 + "; run build_work action=check check=dependencies"
        self.runner.blob = context(extra={"v3/crates/a/Cargo.toml": "[dependencies]\nhmac = \"0.12\"\n"})
        task = self.call("v3_build_work", {"action": "begin", "task_id": "dependency-task",
            "summary": "Check", "mode": "isolated"})
        Path(task["workspace_path"], "crates/a/Cargo.toml").write_text("[dependencies]\nring.workspace = true\n")
        digest = host.context_digest(host.release.snapshot(Path(task["workspace_path"]).parent,
            host.TASK_CONTEXT, host.context_digest))[0]
        with patch.object(self.runner, "cargo_task", side_effect=ValueError(miss), create=True):
            result = self.call("v3_cargo_task", {"task_id": "dependency-task", "task": "check",
                "expected_inputs_sha256": digest})
        self.assertEqual("failed", result["status"])
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual("dependency", job["failure_kind"])
        self.assertEqual("Offline dependency cache miss " + "9" * 12 + ": nothing was compiled or tested. Next: ask the "
            "operator to run build_work action=check check=dependencies on this task (in-app agents cannot run it), "
            "or undo the dependency change; then rerun your check. Changed by this task: crates/a/Cargo.toml: "
            "-hmac = \"0.12\", +ring.workspace = true", job["reason"])

    def test_dependency_changes_name_locked_crates_and_stay_bounded(self):
        lock = '[[package]]\nname = "a"\nversion = "1.0.0"\ndependencies = [%s]\n'
        added = '[[package]]\nname = "ring"\nversion = "0.17.0"\n'
        self.assertEqual("Cargo.lock: +ring@0.17.0, a depends +ring -hmac", host.dependency_changes(
            {"v3/Cargo.lock": lock % '"hmac"'}, {"v3/Cargo.lock": lock % '"ring"' + added}))
        self.assertEqual("", host.dependency_changes({"v3/Cargo.lock": "x"}, {"v3/Cargo.lock": "x"}))
        reason = host.dependency_miss_reason("miss", "x" * 5000)
        self.assertEqual(600, len(reason))
        self.assertIn("check=dependencies", reason[:300])
        self.assertIn("changes no Cargo.toml", host.dependency_miss_reason("miss", ""))

    def test_status_of_a_pending_job_tells_an_in_app_agent_not_to_poll(self):
        pending = {"job_id": "j", "status": "running"}
        with patch.object(self.broker, "handle", wraps=self.broker.handle) as handled:
            handled.side_effect = lambda request: dict(pending)
            request = {"name": "build_work", "trusted": self.trusted, "workspace": self.workspace}
            read = {"action": "status", "job_id": "j"}
            self.assertIn("Do not poll status again", self.broker.unified_build(request, read)["next"])
            local = {**request, "trusted": {**self.trusted, "local_caller": True}}
            self.assertNotIn("next", self.broker.unified_build(local, read))
            pending["status"] = "completed"
            self.assertNotIn("next", self.broker.unified_build(request, read))

    def test_reconcile_with_a_phase_id_reaches_the_resource_scheduler(self):
        request = {"name": "build_work", "trusted": self.trusted, "workspace": self.workspace}
        phase = {"action": "reconcile", "job_id": "j", "phase_id": "a" * 64,
                 "request_id": "phase-reconcile-1", "expected_revision": 0}
        with patch.object(self.broker.scheduler, "handle", return_value={"state": "failed"}) as scheduled, \
                patch.object(self.broker, "_session_reconcile") as release:
            self.assertEqual({"state": "failed"}, self.broker.unified_build(request, phase))
            scheduled.assert_called_once()
            release.assert_not_called()
            self.broker.unified_build(request, {"action": "reconcile", "job_id": "j", "reconcile": "adopt"})
            release.assert_called_once()

    def test_isolated_tasks_release_in_order_while_other_work_remains_open(self):
        first = self.call("v3_build_work", {"action": "begin", "task_id": "isolated-one",
            "summary": "First", "mode": "isolated"})
        second = self.call("v3_build_work", {"action": "begin", "task_id": "isolated-two",
            "summary": "Second", "mode": "isolated"})
        Path(first["workspace_path"], "src").mkdir()
        Path(first["workspace_path"], "src/first.rs").write_text("first")
        Path(second["workspace_path"], "src").mkdir()
        Path(second["workspace_path"], "src/second.rs").write_text("second")
        status = self.call("v3_build_work", {"action": "status"})["own"]
        selected = self.call("v3_build_work", {"action": "status", "task_id": "isolated-one"})["own"]
        self.assertEqual(["isolated-one"], [item["task_id"] for item in selected])
        with self.assertRaisesRegex(ValueError, "bounded task_id"):
            self.call("v3_build_work", {"action": "status", "task_id": "../wrong"})
        digests = {item["task_id"]: item["workspace_inputs_sha256"] for item in status}
        one = self.call("v3_build_work", {"action": "finish", "task_id": "isolated-one",
            "expected_inputs_sha256": digests["isolated-one"]})
        self.assertIsNotNone(one["job_id"])
        self.assertEqual(1, one["open_count"])
        self.assertEqual("completed", self.wait(one)["status"])
        two = self.call("v3_build_work", {"action": "finish", "task_id": "isolated-two",
            "expected_inputs_sha256": digests["isolated-two"]})
        self.assertEqual("completed", self.wait(two)["status"])
        final = host.release.entries(
            (self.state / two["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertIn("v3/src/first.rs", final)
        self.assertIn("v3/src/second.rs", final)
        self.assertEqual(4, len([call for call in self.runner.calls if call[0] == "build"]))
        self.assertEqual(2, len([call for call in self.runner.calls if call[0] == "promote"]))
        self.assertEqual(two["job_id"], self.call("v3_build_work", {
            "action": "finish", "task_id": "isolated-two",
            "expected_inputs_sha256": digests["isolated-two"]})["job_id"])

    def test_isolated_finish_queues_during_another_build(self):
        first = self.call("v3_build_work", {"action": "begin", "task_id": "queued-one",
            "summary": "First", "mode": "isolated"})
        second = self.call("v3_build_work", {"action": "begin", "task_id": "queued-two",
            "summary": "Second", "mode": "isolated"})
        for item, filename in ((first, "one.rs"), (second, "two.rs")):
            folder = Path(item["workspace_path"], "src")
            folder.mkdir()
            (folder / filename).write_text(filename)
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        self.runner.block = threading.Event()
        one = self.call("v3_build_work", {"action": "finish", "task_id": "queued-one",
            "expected_inputs_sha256": digests["queued-one"]})
        two = self.call("v3_build_work", {"action": "finish", "task_id": "queued-two",
            "expected_inputs_sha256": digests["queued-two"]})
        self.assertEqual("queued", self.call("v3_worker_job", {
            "job_id": two["job_id"]})["status"])
        self.runner.block.set()
        self.assertEqual("completed", self.wait(one)["status"])
        self.assertEqual("completed", self.wait(two)["status"])
        self.assertEqual(4, len([call for call in self.runner.calls if call[0] == "build"]))

    def test_ui_only_release_reuses_images_and_skips_rust_build(self):
        task = self.call("v3_build_work", {"action": "begin", "task_id": "ui-only-task",
            "summary": "UI asset", "mode": "isolated"})
        asset = Path(task["workspace_path"], "ui/fast-lane.css")
        asset.parent.mkdir(exist_ok=True)
        asset.write_text("body { color: red; }")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "ui-only-task"})["own"][0]["workspace_inputs_sha256"]
        receipt = self.call("v3_build_work", {"action": "finish", "task_id": "ui-only-task",
            "expected_inputs_sha256": digest})
        job = self.wait(receipt)
        self.assertEqual("ui_deploy", job["operation"])
        self.assertEqual("completed", job["status"])
        self.assertEqual([], [call for call in self.runner.calls if call[0] == "build"])
        self.assertEqual({"api": "sha256:" + "1" * 64, "loop": "sha256:" + "1" * 64}, job["images"])
        self.assertEqual("not_required", self.broker.jobs[receipt["job_id"]]["rust_tests"]["status"])
        released = host.release.entries(
            (self.state / receipt["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertEqual(b"body { color: red; }", released["v3/ui/fast-lane.css"][1])

    def test_ui_release_switches_assets_without_replacing_containers(self):
        first = self.call("v3_build_work", {"action": "begin", "task_id": "runtime-first",
            "summary": "Runtime migration", "mode": "isolated"})
        source = Path(first["workspace_path"], "src/feature.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("feature")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "runtime-first"})["own"][0]["workspace_inputs_sha256"]
        full = self.call("v3_build_work", {"action": "finish", "task_id": "runtime-first",
            "expected_inputs_sha256": digest})
        self.assertEqual("completed", self.wait(full)["status"])
        self.assertTrue(self.runner.hot_assets)
        self.assertEqual(full["job_id"], self.runner.asset_id)
        prior_lifecycle = len([call for call in self.runner.calls if call[0] in ("stop", "create")])

        ui = self.call("v3_build_work", {"action": "begin", "task_id": "asset-second",
            "summary": "UI fast lane", "mode": "isolated"})
        asset = Path(ui["workspace_path"], "ui/hot.css")
        asset.parent.mkdir(exist_ok=True)
        asset.write_text("body {}")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "asset-second"})["own"][0]["workspace_inputs_sha256"]
        receipt = self.call("v3_build_work", {"action": "finish", "task_id": "asset-second",
            "expected_inputs_sha256": digest})
        result = self.wait(receipt)
        self.assertEqual("completed", result["status"])
        self.assertEqual("ui_deploy", result["operation"])
        self.assertEqual(receipt["job_id"], self.runner.asset_id)
        self.assertEqual(prior_lifecycle, len([call for call in self.runner.calls
                                               if call[0] in ("stop", "create")]))
        self.assertEqual(2, len([call for call in self.runner.calls if call[0] == "build"]))
        self.assertIn(("verify_ui", ("v3/ui/hot.css",)), self.runner.calls)

    def test_hot_ui_verification_failure_is_uncertain_and_blocks_queue(self):
        self.runner.hot_assets = True
        task = self.call("v3_build_work", {"action": "begin", "task_id": "failed-hot-ui",
            "summary": "UI verification", "mode": "isolated"})
        asset = Path(task["workspace_path"], "ui/fail.css")
        asset.parent.mkdir(exist_ok=True)
        asset.write_text("body {}")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "failed-hot-ui"})["own"][0]["workspace_inputs_sha256"]
        self.runner.fail_verify_ui = True
        receipt = self.call("v3_build_work", {"action": "finish", "task_id": "failed-hot-ui",
            "expected_inputs_sha256": digest})
        result = self.wait(receipt)
        self.assertEqual("uncertain", result["status"])
        self.assertEqual(receipt["job_id"], self.runner.asset_id)
        self.broker.shutdown()
        self.runner.fail_verify_ui = False
        self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("uncertain", self.broker.jobs[receipt["job_id"]]["status"])
        next_task = self.call("v3_build_work", {"action": "begin", "task_id": "after-uncertain",
            "summary": "Later runtime", "mode": "isolated"})
        source = Path(next_task["workspace_path"], "src/later.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("later")
        later_digest = self.call("v3_build_work", {"action": "status", "task_id": "after-uncertain"})["own"][0]["workspace_inputs_sha256"]
        later = self.call("v3_build_work", {"action": "finish", "task_id": "after-uncertain",
            "expected_inputs_sha256": later_digest})
        self.assertEqual("queued", self.call("v3_worker_job", {"job_id": later["job_id"]})["status"])

    def test_ui_switches_during_build_and_runtime_rebases_before_deploy(self):
        bootstrap = self.call("v3_build_work", {"action": "begin", "task_id": "bootstrap-ui",
            "summary": "Migrate asset mount", "mode": "isolated"})
        first_file = Path(bootstrap["workspace_path"], "src/bootstrap.rs")
        first_file.parent.mkdir(exist_ok=True)
        first_file.write_text("bootstrap")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "bootstrap-ui"})["own"][0]["workspace_inputs_sha256"]
        first = self.call("v3_build_work", {"action": "finish", "task_id": "bootstrap-ui",
            "expected_inputs_sha256": digest})
        self.assertEqual("completed", self.wait(first)["status"])

        runtime = self.call("v3_build_work", {"action": "begin", "task_id": "running-runtime",
            "summary": "Runtime work", "mode": "isolated"})
        ui = self.call("v3_build_work", {"action": "begin", "task_id": "parallel-ui",
            "summary": "UI work", "mode": "isolated"})
        runtime_file = Path(runtime["workspace_path"], "src/runtime.rs")
        runtime_file.parent.mkdir(exist_ok=True)
        runtime_file.write_text("runtime")
        ui_file = Path(ui["workspace_path"], "ui/parallel.css")
        ui_file.parent.mkdir(exist_ok=True)
        ui_file.write_text("body {}")
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        self.runner.block = threading.Event()
        full = self.call("v3_build_work", {"action": "finish", "task_id": "running-runtime",
            "expected_inputs_sha256": digests["running-runtime"]})
        for _ in range(100):
            if self.broker.jobs[full["job_id"]]["phase"] == "building_api":
                break
            time.sleep(.01)
        self.assertEqual("building_api", self.broker.jobs[full["job_id"]]["phase"])
        fast = self.call("v3_build_work", {"action": "finish", "task_id": "parallel-ui",
            "expected_inputs_sha256": digests["parallel-ui"]})
        self.assertEqual("running", self.broker.jobs[full["job_id"]]["status"])
        self.assertTrue(self.broker.jobs[fast["job_id"]].get("parallel_ui"))
        for _ in range(100):
            if self.call("v3_worker_job", {"job_id": fast["job_id"]})["status"] == "completed":
                break
            time.sleep(.01)
        self.assertEqual("completed", self.call("v3_worker_job", {"job_id": fast["job_id"]})["status"])
        self.assertEqual("running", self.call("v3_worker_job", {"job_id": full["job_id"]})["status"])
        self.assertEqual(fast["job_id"], self.runner.asset_id)
        self.runner.block.set()
        final = self.wait(full)
        self.assertEqual("completed", final["status"])
        self.assertIn("built_inputs_sha256", self.broker.jobs[full["job_id"]])
        combined = host.release.entries(
            (self.state / full["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertIn("v3/ui/parallel.css", combined)
        self.assertIn("v3/src/runtime.rs", combined)

    def test_full_release_freezes_assets_once_after_concurrent_rebase(self):
        """Concurrent asset publication must survive one final immutable freeze."""
        self.runner.blob=context(extra={"v3/web/index.html":"<html>fixture</html>"})
        bootstrap = self.call("v3_build_work", {"action": "begin", "task_id": "bootstrap-ui",
            "summary": "Migrate asset mount", "mode": "isolated"})
        first_file = Path(bootstrap["workspace_path"], "src/bootstrap.rs")
        first_file.parent.mkdir(exist_ok=True)
        first_file.write_text("bootstrap")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "bootstrap-ui"})["own"][0]["workspace_inputs_sha256"]
        first = self.call("v3_build_work", {"action": "finish", "task_id": "bootstrap-ui",
            "expected_inputs_sha256": digest})
        self.assertEqual("completed", self.wait(first)["status"])

        runtime = self.call("v3_build_work", {"action": "begin", "task_id": "running-runtime",
            "summary": "Runtime work", "mode": "isolated"})
        ui = self.call("v3_build_work", {"action": "begin", "task_id": "parallel-ui",
            "summary": "UI work", "mode": "isolated"})
        runtime_file = Path(runtime["workspace_path"], "src/runtime.rs")
        runtime_file.parent.mkdir(exist_ok=True)
        runtime_file.write_text("runtime")
        ui_file = Path(ui["workspace_path"], "ui/parallel.css")
        ui_file.parent.mkdir(exist_ok=True)
        ui_file.write_text("body {}")
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        self.runner.block = threading.Event()
        full = self.call("v3_build_work", {"action": "finish", "task_id": "running-runtime",
            "expected_inputs_sha256": digests["running-runtime"]})
        for _ in range(100):
            if self.broker.jobs[full["job_id"]]["phase"] == "building_api":
                break
            time.sleep(.01)
        self.assertEqual("building_api", self.broker.jobs[full["job_id"]]["phase"])
        fast = self.call("v3_build_work", {"action": "finish", "task_id": "parallel-ui",
            "expected_inputs_sha256": digests["parallel-ui"]})
        self.assertEqual("running", self.broker.jobs[full["job_id"]]["status"])
        self.assertTrue(self.broker.jobs[fast["job_id"]].get("parallel_ui"))
        for _ in range(100):
            if self.call("v3_worker_job", {"job_id": fast["job_id"]})["status"] == "completed":
                break
            time.sleep(.01)
        self.assertEqual("completed", self.call("v3_worker_job", {"job_id": fast["job_id"]})["status"])
        self.assertEqual("running", self.call("v3_worker_job", {"job_id": full["job_id"]})["status"])
        self.assertEqual(fast["job_id"], self.runner.asset_id)
        prepared=[];frozen=[];original_stage=self.runner.stage_assets
        compiler_source=Path(self.broker.jobs[full["job_id"]]["release_root"])
        def prepare(job_id,source_root=None):
            prepared.append((job_id,source_root));return []
        def freeze(blob,job_id):
            host.release.stage_assets(Path(self.temp.name)/"immutable-assets",job_id,blob,host.context_digest)
            frozen.append((job_id,host.context_digest(blob)[0]));return original_stage(blob,job_id)
        self.runner.build_engine_artifacts=prepare;self.runner.build_ability_artifacts=prepare
        # This legacy runner models prior admission; ownership fences have separate enforced fixtures.
        self.broker.scheduler.assert_job=lambda job:None
        self.runner.stage_assets=freeze;self.broker.scheduler.mode="enforce"
        self.runner.block.set()
        final = self.wait(full)
        self.assertEqual("completed", final["status"])
        self.assertIn("built_inputs_sha256", self.broker.jobs[full["job_id"]])
        combined = host.release.entries(
            (self.state / full["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertIn("v3/ui/parallel.css", combined)
        self.assertIn("v3/src/runtime.rs", combined)

        self.assertEqual([(full["job_id"],compiler_source)]*2,prepared)
        self.assertEqual([(full["job_id"],self.broker.jobs[full["job_id"]]["inputs_sha256"])],frozen)

    def test_ui_release_passes_queued_build_and_later_build_inherits_assets(self):
        tasks = []
        for name in ("first", "second", "ui-third"):
            tasks.append(self.call("v3_build_work", {"action": "begin", "task_id": name + "-task",
                "summary": name, "mode": "isolated"}))
        for task, path in zip(tasks, ("src/first.rs", "src/second.rs", "ui/fast-lane.css")):
            asset = Path(task["workspace_path"], path)
            asset.parent.mkdir(exist_ok=True)
            asset.write_text(path)
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        self.runner.block = threading.Event()
        receipts = [self.call("v3_build_work", {"action": "finish", "task_id": name + "-task",
            "expected_inputs_sha256": digests[name + "-task"]})
            for name in ("first", "second", "ui-third")]
        self.runner.block.set()
        for receipt in receipts:
            self.assertEqual("completed", self.wait(receipt)["status"])
        promotions = [call[1] for call in self.runner.calls if call[0] == "promote"]
        self.assertEqual([("v3/src/first.rs",), ("v3/ui/fast-lane.css",),
                          ("v3/src/second.rs",)], promotions)
        released = host.release.entries(
            (self.state / receipts[1]["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertIn("v3/ui/fast-lane.css", released)
        self.assertEqual(4, len([call for call in self.runner.calls if call[0] == "build"]))

    def test_compatible_queued_tasks_share_one_tested_image_build(self):
        tasks = []
        for name in ("running-one", "queued-two", "queued-three"):
            tasks.append(self.call("v3_build_work", {"action": "begin", "task_id": name,
                "summary": name, "mode": "isolated"}))
        for task, name in zip(tasks, ("running.rs", "second.rs", "third.rs")):
            path = Path(task["workspace_path"], "src", name)
            path.parent.mkdir(exist_ok=True)
            path.write_text(name)
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        self.runner.block = threading.Event()
        receipts = [self.call("v3_build_work", {"action": "finish", "task_id": name,
            "expected_inputs_sha256": digests[name]})
            for name in ("running-one", "queued-two", "queued-three")]
        self.runner.block.set()
        results = [self.wait(receipt) for receipt in receipts]
        self.assertEqual(["completed"] * 3, [item["status"] for item in results])
        self.assertEqual(receipts[1]["job_id"], results[2]["batch_parent"])
        self.assertEqual([receipts[2]["job_id"]], results[1]["batch_members"])
        self.assertEqual(results[1]["inputs_sha256"], results[2]["inputs_sha256"])
        self.assertEqual(4, len([call for call in self.runner.calls if call[0] == "build"]))
        self.assertEqual(2, len([call for call in self.runner.calls if call[0] == "promote"]))
        released = host.release.entries(
            (self.state / receipts[1]["job_id"] / "candidate.tar").read_bytes(), host.context_digest)
        self.assertIn("v3/src/second.rs", released)
        self.assertIn("v3/src/third.rs", released)

    def test_admission_conflict_is_recorded_truthfully(self):
        job = self.queue_fixture({"v3/README.md": "task"})
        job["lease_until"] = time.time() + 3600
        self.runner.blob = context(extra={"v3/README.md": "live-other"})
        self.broker._start_next()
        job = self.broker.jobs[job["job_id"]]
        self.assertEqual("failed", job["status"])
        self.assertEqual("admission_failed", job["phase"])
        # No stale "synchronized" report survives a merge that never happened.
        report = job["promotion_conflict"]
        self.assertEqual(report, job["synchronization"])
        self.assertEqual("conflict", report["status"])
        self.assertFalse(report["promoted"])
        self.assertEqual(["README.md"], [row["path"] for row in report["conflicts"]])
        self.assertEqual({"path", "kind", "base_sha256", "task_sha256", "live_sha256", "base_lines"},
                         set(report["conflicts"][0]))
        self.assertEqual("reopen", report["unblock"])
        self.assertTrue(report["can"]["reopen"] and report["can"]["abandon"])
        self.assertTrue(report["digest"])
        self.assertFalse(any(call[0] in ("build", "stop") for call in self.runner.calls))

    def test_isolated_conflict_is_reported_and_claims_free_in_one_call(self):
        first = self.call("v3_build_work", {"action": "begin", "task_id": "conflict-one",
            "summary": "First", "mode": "isolated"})
        second = self.call("v3_build_work", {"action": "begin", "task_id": "conflict-two",
            "summary": "Second", "mode": "isolated"})
        for item, value in ((first, "one"), (second, "two")):
            Path(item["workspace_path"], "Cargo.toml").write_text(value)
        digests = {item["task_id"]: item["workspace_inputs_sha256"]
                   for item in self.call("v3_build_work", {"action": "status"})["own"]}
        one = self.call("v3_build_work", {"action": "finish", "task_id": "conflict-one",
            "expected_inputs_sha256": digests["conflict-one"]})
        self.assertEqual("completed", self.wait(one)["status"])
        builds = len([call for call in self.runner.calls if call[0] == "build"])
        two = self.call("v3_build_work", {"action": "finish", "task_id": "conflict-two",
            "expected_inputs_sha256": digests["conflict-two"]})
        # A doomed release is not sealed: the conflict is the decision object, and the
        # task stays open with its draft and claims for a reopen or a one-call abandon.
        self.assertEqual("conflict", two["status"])
        self.assertFalse(two["promoted"])
        self.assertNotIn("job_id", two)
        report = two["synchronization"]
        self.assertEqual("conflict", report["status"])
        self.assertEqual(["Cargo.toml"], [row["path"] for row in report["conflicts"]])
        self.assertEqual("modified", report["conflicts"][0]["kind"])
        self.assertRegex(report["conflicts"][0]["live_sha256"], "^[0-9a-f]{64}$")
        self.assertTrue(report["digest"])
        # The task is still open, so it rebases its draft; reopen (closed tasks only) is not offered.
        self.assertEqual("rebase", report["unblock"])
        self.assertTrue(report["can"]["abandon"] and report["can"]["rebase"])
        self.assertFalse(report["can"]["reopen"] or report["can"]["synchronize"] or report["can"]["proceed"])
        self.assertEqual({"path", "kind", "base_sha256", "task_sha256", "live_sha256", "base_lines"},
                         set(report["conflicts"][0]))
        self.assertEqual(builds, len([call for call in self.runner.calls if call[0] == "build"]))
        status = self.call("v3_build_work", {"action": "status", "task_id": "conflict-two"})["own"][0]
        self.assertEqual("open", status["status"])
        self.assertFalse(status["promoted"])
        self.assertEqual("conflict", status["synchronization"]["status"])
        abandoned = self.call("v3_build_work", {"action": "abandon", "task_id": "conflict-two"})
        self.assertEqual("abandoned", abandoned["status"])
        self.assertEqual(0, self.call("v3_build_work", {"action": "status"})["open_count"])

    def test_coordinated_work_batches_one_build_and_deployment(self):
        first = self.call("v3_build_work", {"action": "begin", "task_id": "first-task", "summary": "First change"})
        second = self.call("v3_build_work", {"action": "begin", "task_id": "second-task", "summary": "Second change"})
        self.assertEqual(2, second["open_count"])
        with self.assertRaisesRegex(ValueError, "work remains open"):
            self.build()
        digest = host.context_digest(self.runner.snapshot())[0]
        closed = self.call("v3_build_work", {"action": "finish", "task_id": "first-task",
                                              "expected_inputs_sha256": digest})
        self.assertIsNone(closed["job_id"])
        closed = self.call("v3_build_work", {"action": "finish", "task_id": "second-task",
                                              "expected_inputs_sha256": digest})
        self.assertEqual("completed", self.wait({"job_id": closed["job_id"]})["status"])
        duplicate = self.call("v3_build_work", {"action": "finish", "task_id": "second-task",
                                                 "expected_inputs_sha256": digest})
        self.assertEqual(closed["job_id"], duplicate["job_id"])
        first_duplicate = self.call("v3_build_work", {"action": "finish", "task_id": "first-task",
                                                       "expected_inputs_sha256": digest})
        self.assertEqual(closed["job_id"], first_duplicate["job_id"])
        self.assertEqual(2, len([c for c in self.runner.calls if c[0] == "build"]))
        self.assertEqual(2, len([c for c in self.runner.calls if c[0] == "stop"]))
        self.assertEqual(2, len([c for c in self.runner.calls if c[0] == "healthy"]))
        self.assertEqual(0, self.call("v3_build_work", {"action": "status"})["open_count"])

    def test_coordinated_work_rejects_stale_inputs_without_replacement(self):
        self.call("v3_build_work", {"action": "begin", "task_id": "stale-task", "summary": "Change"})
        old = host.context_digest(self.runner.snapshot())[0]
        self.runner.blob = context("changed")
        with self.assertRaisesRegex(ValueError, "stale work inputs"):
            self.call("v3_build_work", {"action": "finish", "task_id": "stale-task",
                                         "expected_inputs_sha256": old})
        self.assertEqual(1, self.call("v3_build_work", {"action": "status"})["open_count"])
        self.assertFalse(any(c[0] == "stop" for c in self.runner.calls))

    def test_coordinated_build_changed_inputs_never_stops_live_containers(self):
        self.call("v3_build_work", {"action": "begin", "task_id": "moving-task", "summary": "Moving"})
        self.runner.change_during_build = True
        digest = host.context_digest(self.runner.snapshot())[0]
        job = self.call("v3_build_work", {"action": "finish", "task_id": "moving-task",
                                           "expected_inputs_sha256": digest})
        result = self.wait({"job_id": job["job_id"]})
        self.assertEqual("failed", result["status"])
        self.assertFalse(any(c[0] == "stop" for c in self.runner.calls))

    def test_coordinated_work_survives_broker_restart(self):
        self.call("v3_build_work", {"action": "begin", "task_id": "saved-task", "summary": "Saved"})
        self.broker.shutdown()
        self.broker = host.Broker(self.state, self.runner)
        self.assertEqual(1, self.call("v3_build_work", {"action": "status"})["open_count"])
        with self.assertRaisesRegex(ValueError, "work remains open"):
            self.build()

    def test_low_disk_fails_before_build_or_container_replacement(self):
        self.runner.low_space = True
        result = self.wait(self.build())
        self.assertEqual("failed", result["status"])
        self.assertFalse(any(call[0] == "build" for call in self.runner.calls))
        self.assertFalse(any(call[0] == "stop" for call in self.runner.calls))
        self.assertIn(("space", host.MIN_SEQUENCE_FREE), self.runner.calls)

    def test_frozen_build_idempotence_and_secret_scrub(self):
        value = self.wait(self.build())
        self.assertEqual("completed", value["status"])
        self.assertEqual({"api", "loop"}, set(value["images"]))
        self.assertNotIn("NEVER-EXPOSE-THIS", json.dumps(value))
        duplicate = self.build()
        self.assertEqual(value["job_id"], duplicate["job_id"])
        self.assertEqual(2, len([c for c in self.runner.calls if c[0] == "build"]))
        with self.assertRaisesRegex(ValueError, "changed body"):
            self.call("v3_build_image", {"request_id": "build-fixture", "expected_inputs_sha256": "0" * 64})

    def test_changed_inputs_mark_stale_and_block_deploy(self):
        self.runner.change_during_build = True
        value = self.wait(self.build())
        self.assertEqual("stale", value["status"])
        with self.assertRaisesRegex(ValueError, "stale build inputs"):
            self.deploy(value)
        self.assertFalse(any(c[0] == "stop" for c in self.runner.calls))

    def test_reads_stay_within_budget_on_a_large_job_store(self):
        # 1000 receipts with a shared 256 KiB log: a read that views or scrubs every job blows the budget.
        log = "compiler output line\n" * 12000
        for index in range(1000):
            job_id = str(uuid.uuid4())
            self.broker.jobs[job_id] = {"job_id": job_id, "operation": "build_deploy", "status": "failed", "phase": "finished",
                                        "created_at": index, "finished_at": index + 1, "user_id": "fixture-user",
                                        "workspace": self.workspace, "log": log, "reason": "fixture"}
        newest = job_id
        budget = 1.0
        for name, args in (("v3_build_status", {}), ("v3_build_progress", {"job_id": newest}),
                           ("v3_worker_job", {"job_id": newest}), ("v3_build_leftovers", {})):
            started = time.monotonic()
            self.call(name, args)
            self.assertLess(time.monotonic() - started, budget, name)

    def test_lock_logs_long_holds_and_waits_with_their_holder(self):
        lock = host.BrokerLock()
        entered = threading.Event()
        def hold():
            with lock:
                entered.set()
                time.sleep(.2)
        with patch.object(host, "SLOW_LOCK_SECONDS", .05), patch.object(host, "broker_log") as log:
            holder = threading.Thread(target=host.call_labelled, args=("v3_build_status", hold))
            holder.start(); entered.wait(1)
            host.call_labelled("job-runner", lambda: lock.acquire() and lock.release())
            holder.join()
        lines = [c.args[0] for c in log.call_args_list]
        self.assertTrue(any("job-runner waited" in l and "last held by v3_build_status" in l for l in lines), lines)
        self.assertTrue(any("held" in l and "by v3_build_status" in l for l in lines), lines)
        self.assertGreaterEqual(host._PERF["locks"]["v3_build_status"]["max"], .2)

    def test_slow_hold_watchdog_logs_the_holder_stack_once_per_hold_and_counts_waiters(self):
        """12-21 group G: a hold past scheduler.slow_hold_seconds is named while it runs (holder's stack, waiters),
        once per hold and at most once per min_gap, so a burst of long holds cannot flood broker-error.log."""
        lock = host.BrokerLock()
        entered, finish = threading.Event(), threading.Event()
        def slow_holder_body():
            with lock:
                entered.set(); finish.wait(5)
        holder = threading.Thread(target=host.call_labelled, args=("v3_build_work.finish", slow_holder_body))
        waiter = threading.Thread(target=lambda: lock.acquire() and lock.release())
        with patch.object(host, "broker_log") as log:
            holder.start(); entered.wait(1); waiter.start()
            for _ in range(100):
                if lock.waiting:break
                time.sleep(.01)
            since = lock.held_since
            self.assertIsNone(lock.watch_once(2, now=since + 1))  # under the threshold
            text = lock.watch_once(2, now=since + 3)
            self.assertIn("held 3.0s so far by v3_build_work.finish (1 waiting)", text)
            self.assertIn("slow_holder_body", text)  # the holder's own frame, read while it holds
            self.assertIsNone(lock.watch_once(2, now=since + 60))  # once per hold
            finish.set(); holder.join(); waiter.join()
            self.assertIsNone(lock.holder_ident); self.assertEqual(lock.waiting, 0)
            with lock:
                again = lock.held_since
                self.assertIsNone(lock.watch_once(2, now=again + 3, min_gap=30))  # a new hold inside the gap
            with lock:
                self.assertIsNotNone(lock.watch_once(2, now=lock.held_since + 3, min_gap=0))
        self.assertEqual(len(log.call_args_list), 2)
        self.assertIsNone(lock.watch_once(2))  # not held

    def test_watchdog_settings_default_to_2_s_and_a_10_s_report_gap_and_are_validated(self):
        """12-21 group J: the report gap is scheduler.slow_hold_report_gap_seconds (was a fixed 30 s)."""
        config = host._config_module
        defaults = config.scheduler_defaults()
        self.assertEqual((defaults["slow_hold_seconds"], defaults["slow_hold_report_gap_seconds"]), (2, 10))
        for key, value in (("slow_hold_report_gap_seconds", 0), ("slow_hold_report_gap_seconds", 301), ("slow_hold_report_gap_seconds", 1.5),
                           ("slow_hold_seconds", 0)):
            with self.assertRaisesRegex(ValueError, key, msg=key):
                config.validate({**config.defaults(), "scheduler": {**defaults, key: value}})
        source = Path(host.__file__).read_text()
        # Read at each look, so a live change counts (README "Live settings").
        self.assertIn('broker.lock.watch_once(policy.get("slow_hold_seconds", 2), min_gap=policy.get("slow_hold_report_gap_seconds", 10))', source)

    def test_idle_counts_between_commands_and_stall_watch_logs_once(self):
        now = 10_000.0
        job = {"job_id": "j" * 8, "status": "running", "phase": "building_api",
               "execution_observation": {"state": "terminal", "heartbeat_at": now - 1000},
               "phase_history": [{"at": now - 2000, "phase": "building_api"}]}
        self.assertEqual(1000, host.idle_seconds(job, now))
        self.assertEqual(0, host.idle_seconds({**job, "resource_waiting": {"state": "waiting", "since": now - 5}}, now))
        # The publication lock is waited for without a limit, so a wait longer than the stall limit is reported (#1059).
        wait = {"state": "waiting", "resource": "deploy_lock", "since": now - 600}
        self.assertEqual(0, host.idle_seconds({**job, "publication_wait": wait}, now))
        self.assertEqual(1200, host.idle_seconds({**job, "publication_wait": {**wait, "since": now - 1200}}, now))
        self.assertEqual(0, host.idle_seconds({**job, "publication_wait": {**wait, "resource": "tested_candidate", "since": now - 1200}}, now))
        self.assertEqual(0, host.idle_seconds({**job, "phase_timings": [{"phase": "packaging_api", "started_at": now - 50}]}, now))
        self.broker.jobs[job["job_id"]] = job
        with patch.object(host, "broker_log") as log:
            self.assertEqual([job["job_id"]], self.broker.stall_watch(now))
            self.assertEqual([], self.broker.stall_watch(now + 60))
        self.assertIn("issued no command", log.call_args.args[0])

    def test_context_digest_parses_the_same_bytes_once(self):
        blob = context(extra={"v3/README.md": "memo"})
        with patch.object(host, "_context_digest", wraps=host._context_digest) as parse:
            first, second = host.context_digest(blob), host.context_digest(bytes(blob))
        self.assertEqual(first, second)
        self.assertEqual(1, parse.call_count)
        with self.assertRaises(ValueError):
            host.context_digest(context(extra={"v3/../escape": "x"}))

    def test_candidate_parses_each_input_once_across_calls(self):
        unique = str(uuid.uuid4())  # bytes no earlier test cached
        base, task = context(extra={"v3/README.md": "base " + unique}), context(extra={"v3/README.md": "task " + unique})
        with patch.object(host.release, "candidate_entries", wraps=host.release.candidate_entries) as parse:
            first = host.release.candidate(base, task, base, host.context_digest)
            second = host.release.candidate(base, task, base, host.context_digest)
        self.assertEqual(first, second)
        self.assertEqual(2, parse.call_count)  # base (also live) and task, once each

    def test_extract_fsyncs_every_file_and_directory_before_returning(self):
        blob = context(extra={"v3/src/a/b/one.rs": "1", "v3/src/a/two.rs": "2"})
        synced = []
        real = os.fsync
        def fsync(fd):
            synced.append(os.readlink(f"/proc/self/fd/{fd}")); real(fd)
        root = Path(self.temp.name) / "extracted"
        with patch.object(host.release.os, "fsync", side_effect=fsync):
            host.release.extract(root, blob, host.context_digest)
        expected = {str(p) for p in root.rglob("*")} | {str(root)}
        self.assertEqual(expected, set(synced))
        self.assertEqual(len(expected), len(synced))  # once each
        self.assertEqual(str(root), synced[-1])  # the root last, after everything under it

    def test_status_views_only_the_three_newest_owned_jobs(self):
        # Regression: status once viewed (scrubbed) every owned job before keeping three, holding the lock ~30s.
        for index in range(40):
            job_id = str(uuid.uuid4())
            self.broker.jobs[job_id] = {"job_id": job_id, "status": "failed", "created_at": index,
                                        "user_id": "fixture-user", "workspace": self.workspace}
        viewed = []
        def view(job, **_):
            viewed.append(job["created_at"])
            return {"job_id": job["job_id"]}
        with patch.object(self.broker, "_view", side_effect=view):
            result = self.call("v3_build_status")
        self.assertEqual([39, 38, 37], viewed)
        self.assertEqual(3, len(result["jobs"]))

    def test_busy_and_scope_rejections(self):
        self.runner.block = threading.Event()
        submitted = self.build()
        with self.assertRaisesRegex(ValueError, "busy"):
            self.build("second-build")
        other = str(uuid.uuid4())
        with self.assertRaisesRegex(ValueError, "not available"):
            self.call("v3_worker_job", {"job_id": submitted["job_id"]}, {"user_id": "other", "session_id": other}, other)
        with self.assertRaises(ValueError):
            self.call("v3_build_status", {"source": "/home/ar/webagent"})
        with self.assertRaisesRegex(ValueError, "unsupported"):
            self.call("v3_worker_submit", {"operation": "shell", "command": "docker rm production"})
        self.runner.block.set()
        self.wait(submitted)

    # Require unavailable candidate images to fail preflight while preserving both original consumers.
    def assert_missing_candidate_preserves_consumers(self,role):
        built=self.wait(self.build())
        before=copy.deepcopy(self.runner.containers)
        self.runner.missing_deploy_role=role
        self.runner.calls.clear()
        result=self.wait(self.deploy(built))
        self.assertEqual(result["status"],"failed")
        self.assertEqual(result["phase"],"checking_candidate_images")
        self.assertEqual(self.runner.containers,before)
        self.assertFalse(any(call[0]in {"stop","rename","create","start","activate_assets","promote"}for call in self.runner.calls))
        self.assertTrue(any(call[0]=="image_preflight"for call in self.runner.calls))

    # Cover API-image absence at the preflight boundary without stopping either consumer.
    def test_missing_candidate_api_image_keeps_both_original_consumers_running(self):
        self.assert_missing_candidate_preserves_consumers("api")

    # Cover loop-image absence at the preflight boundary without stopping either consumer.
    def test_missing_candidate_loop_image_keeps_both_original_consumers_running(self):
        self.assert_missing_candidate_preserves_consumers("loop")

    def test_deploy_preserves_rollback_and_private_configuration(self):
        built = self.wait(self.build())
        deployed = self.wait(self.deploy(built))
        self.assertEqual("completed", deployed["status"])
        archive = self.state / deployed["job_id"] / "rollback-images.tar"
        self.assertTrue(archive.exists())
        for rollback in deployed["rollback"].values():
            self.assertEqual("exited", self.runner.containers[rollback]["State"]["Status"])
        self.assertNotIn("NEVER-EXPOSE-THIS", json.dumps(deployed))
        private = self.state / deployed["job_id"] / "container-config.json"
        self.assertEqual(0o600, private.stat().st_mode & 0o777)
        self.assertIn("NEVER-EXPOSE-THIS", private.read_text())
        self.assertFalse(any("webagent-dev-v2" in str(c) for c in self.runner.calls))

    def test_deploy_starts_both_before_health_checks_requiring_loop_heartbeat(self):
        built = self.wait(self.build())
        self.runner.require_both_started = True
        deployed = self.wait(self.deploy(built))
        self.assertEqual("completed", deployed["status"])
        starts = [i for i, call in enumerate(self.runner.calls) if call[0] == "start"]
        checks = [i for i, call in enumerate(self.runner.calls) if call[0] == "healthy"]
        self.assertEqual(2, len(starts))
        self.assertEqual(2, len(checks))
        self.assertLess(max(starts), min(checks))
        self.assertEqual(set(host.TARGETS), {self.runner.calls[i][1] for i in checks})

    def test_superseded_uncertain_release_does_not_hold_queue(self):
        old = {"job_id": str(uuid.uuid4()), "status": "uncertain",
               "operation": "build_deploy", "isolated": True,
               "effects_started": True, "created_at": 1, "finished_at": 2}
        self.broker.jobs[old["job_id"]] = old
        self.assertTrue(self.broker._has_unresolved_release())
        interrupted = {"job_id": str(uuid.uuid4()), "status": "interrupted",
                       "operation": "build_deploy", "created_at": 3}
        self.broker.jobs[interrupted["job_id"]] = interrupted
        self.assertTrue(self.broker._has_unresolved_release())
        completed = {"job_id": str(uuid.uuid4()), "status": "completed",
                     "operation": "build_deploy", "isolated": True,
                     "effects_started": True, "created_at": 4, "finished_at": 5}
        self.broker.jobs[completed["job_id"]] = completed
        self.assertFalse(self.broker._has_unresolved_release())


    def test_uncertain_external_effect_is_not_replayed_on_restart(self):
        built = self.wait(self.build())
        original_start = self.runner.start
        def lost_start(name):
            original_start(name)
            raise RuntimeError("lost start response")
        self.runner.start = lost_start
        deployed = self.wait(self.deploy(built))
        self.assertEqual("uncertain", deployed["status"])
        mutations = len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")])
        self.broker.shutdown()
        self.broker = host.Broker(self.state, self.runner)
        self.assertEqual("uncertain", self.call("v3_worker_job", {"job_id": deployed["job_id"]})["status"])
        duplicate = self.deploy(built)
        self.assertEqual(deployed["job_id"], duplicate["job_id"])
        self.assertEqual(mutations, len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")]))

    def test_operator_adopts_only_matching_healthy_uncertain_release(self):
        item = self.call("v3_build_work", {"action": "begin", "task_id": "adopt-release",
            "summary": "Adopt release", "mode": "isolated"})
        source = Path(item["workspace_path"], "src", "adopt.rs")
        source.parent.mkdir()
        source.write_text("adopt")
        digest = self.call("v3_build_work", {"action": "status",
            "task_id": "adopt-release"})["own"][0]["workspace_inputs_sha256"]
        def conflict(*_args, **_kwargs):
            raise ValueError("checkout changed during release")
        self.runner.promote_checkout = conflict
        receipt = self.call("v3_build_work", {"action": "finish",
            "task_id": "adopt-release", "expected_inputs_sha256": digest})
        result = self.wait(receipt)
        self.assertEqual("uncertain", result["status"])
        with self.assertRaises(PermissionError):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]})
        local = {"user_id": "codex-local", "session_id": host.LOCAL_WORKSPACE,
                 "local_caller": True, "lease_until": time.time() + 30,
                 "access_fingerprint": "a" * 64}
        self.runner.containers[host.TARGETS[0]]["Image"] = "sha256:" + "0" * 64
        with self.assertRaisesRegex(ValueError, "does not match healthy runtime"):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                      trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.runner.containers[host.TARGETS[0]]["Image"] = result["images"]["api"]
        accepted = self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                             trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertTrue(accepted["operator_adopted"])
        self.assertEqual("uncertain", self.broker.jobs[receipt["job_id"]]["status"])
        self.assertFalse(self.broker._has_unresolved_release())
        dashboard = {"user_id": "admin", "administrator": True, "session_id": "00000000-0000-0000-0000-000000000000",
                     "lease_until": time.time() + 30, "access_fingerprint": "a" * 64}
        recent = self.call("v3_build_dashboard", trusted=dashboard, workspace=dashboard["session_id"])
        self.assertNotIn(receipt["job_id"], [job["job_id"] for job in recent["jobs"]])
        retained = self.call("v3_build_result", {"job_id": receipt["job_id"]},
                             trusted=dashboard, workspace=dashboard["session_id"])["job"]
        self.assertEqual("uncertain", retained["status"])
        self.broker.shutdown()
        self.broker = host.Broker(self.state, self.runner)
        self.assertFalse(self.broker._has_unresolved_release())
        self.assertEqual(result["inputs_sha256"],
                         host.context_digest(self.broker._current_release_blob())[0])


    def admin(self):
        return {"user_id": "admin", "administrator": True, "session_id": host.ADMIN_WORKSPACE, "lease_until": time.time() + 30, "access_fingerprint": "e" * 64}

    def rebuild(self, mode, request_id, trusted=None):
        trusted = trusted or self.admin()
        return self.call("v3_build_rebuild_checkout", {"mode": mode, "request_id": request_id}, trusted=trusted, workspace=trusted["session_id"])

    def deployed_baseline(self):
        """Ship one ordinary isolated release so the checkout can drift from a deployed release."""
        item = self.call("v3_build_work", {"action": "begin", "task_id": "baseline-release", "summary": "Baseline", "mode": "isolated"})
        Path(item["workspace_path"], "src").mkdir(exist_ok=True);Path(item["workspace_path"], "src", "base.rs").write_text("base")
        digest = self.call("v3_build_work", {"action": "status", "task_id": "baseline-release"})["own"][0]["workspace_inputs_sha256"]
        self.assertEqual(self.wait(self.call("v3_build_work", {"action": "finish", "task_id": "baseline-release", "expected_inputs_sha256": digest}))["status"], "completed")

    def drift(self, **files):
        entries = host.release.entries(self.broker._current_release_blob(), host.context_digest)
        entries.update({name: (0o644, body.encode()) for name, body in files.items()})
        self.runner.blob = host.release.archive(entries, host.context_digest)

    def settle(self, job_id):
        for _ in range(500):
            job = self.broker.jobs[job_id]
            if job["status"] not in ("queued", "running") and not self.broker.active and job.get("rebuild_closeout"):
                return job
            time.sleep(.01)
        return self.broker.jobs[job_id]

    def test_rebuild_requires_an_administrator_and_valid_arguments(self):
        with self.assertRaises(PermissionError):
            self.rebuild("dev", "request-one", trusted=self.trusted)
        for args in ({"mode": "fast", "request_id": "request-one"}, {"mode": "dev", "request_id": "x"}, {"mode": "dev"}):
            with self.assertRaises(ValueError):
                self.call("v3_build_rebuild_checkout", args, trusted=self.admin(), workspace=host.ADMIN_WORKSPACE)

    def test_rebuild_without_drift_reports_no_changes(self):
        self.assertEqual(self.rebuild("dev", "request-nodrift")["status"], "no_changes")

    def test_a_rebuild_stopped_before_finish_resumes_over_its_read_only_writes(self):
        self.deployed_baseline()
        entries = host.release.entries(self.broker._current_release_blob(), host.context_digest)
        entries.update({"v3/src/locked.rs": (0o444, b"fn locked() {}"), "v3/src/open.rs": (0o644, b"fn open() {}")})
        self.runner.blob = host.release.archive(entries, host.context_digest)
        handle = self.broker.handle
        def stop_at_finish(request):
            if request.get("name") == "v3_build_work" and request["arguments"].get("action") == "finish":
                raise RuntimeError("press stopped")
            return handle(request)
        with patch.object(self.broker, "handle", side_effect=stop_at_finish):
            with self.assertRaisesRegex(RuntimeError, "press stopped"):
                self.rebuild("dev", "request-resume")
        task = next(i for i in self.broker.work.values() if i["task_id"].startswith("rebuild-"))
        self.assertEqual("request-resume", task["rebuild"]["request_id"])
        resumed = self.rebuild("dev", "request-resume")
        self.assertEqual((resumed["status"], resumed["changed_paths"]), ("closed", ["v3/src/locked.rs", "v3/src/open.rs"]))
        tree = Path(task["workspace_path"]).parent
        self.assertEqual(b"fn locked() {}", (tree / "v3/src/locked.rs").read_bytes())

    def test_rebuild_releases_checkout_drift_commits_and_closes(self):
        self.deployed_baseline();self.drift(**{"v3/src/rebuilt.rs": "fn rebuilt() {}"})
        first = self.rebuild("dev", "request-drift")
        self.assertEqual((first["status"], first["changed_paths"]), ("closed", ["v3/src/rebuilt.rs"]))
        job = self.settle(first["job_id"])
        self.assertEqual((job["status"], job["release_mode"], job["operation"]), ("completed", "dev", "build_deploy"))
        # Commit verification against real git is covered in test_scheduler_broker; the fake checkout has none.
        self.assertIn("status", job["rebuild_closeout"])
        # The in-app baseline release closed itself first, under its own task summary.
        commits = [c for c in self.runner.calls if c[0] == "commit_release"]
        self.assertEqual([c[1] for c in commits], [("src/base.rs",), ("src/rebuilt.rs",)])
        self.assertTrue(commits[0][2].startswith("Baseline (broker job "));self.assertIn(job["job_id"], commits[1][2])
        again = self.rebuild("dev", "request-drift")
        self.assertEqual(again["job_id"], first["job_id"])
        self.assertEqual(len([c for c in self.runner.calls if c[0] == "commit_release"]), 2)

    def test_rebuild_outlasting_the_callers_short_lease_still_finishes(self):
        self.deployed_baseline();self.drift(**{"v3/src/rebuilt.rs": "fn rebuilt() {}"})
        snapshot = self.runner.snapshot
        def slow(inspection=False):
            time.sleep(.3)
            return snapshot(inspection)
        self.runner.snapshot = slow
        brief = dict(self.admin(), lease_until=time.time() + .2)
        result = self.rebuild("dev", "request-slow", trusted=brief)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(self.settle(result["job_id"])["status"], "completed")
        with self.assertRaisesRegex(ValueError, "lease"):
            self.rebuild("dev", "request-expired", trusted=dict(self.admin(), lease_until=time.time() - 1))

    def test_retry_resumes_a_press_that_stopped_before_finish(self):
        self.deployed_baseline();self.drift(**{"v3/src/rebuilt.rs": "fn rebuilt() {}"})
        task_id = "rebuild-" + hashlib.sha256(b"request-stopped").hexdigest()[:24]
        self.call("v3_build_work", {"action": "begin", "task_id": task_id, "summary": "Stopped rebuild", "mode": "isolated"},
                  trusted=self.admin(), workspace=host.ADMIN_WORKSPACE)
        result = self.rebuild("dev", "request-stopped")
        self.assertEqual((result["task_id"], result["status"]), (task_id, "closed"))
        self.assertEqual(self.settle(result["job_id"])["status"], "completed")
        self.assertEqual(self.rebuild("dev", "request-stopped")["job_id"], result["job_id"])

    def test_retry_of_a_stopped_press_without_drift_abandons_it(self):
        task_id = "rebuild-" + hashlib.sha256(b"request-idle").hexdigest()[:24]
        self.call("v3_build_work", {"action": "begin", "task_id": task_id, "summary": "Stopped rebuild", "mode": "isolated"},
                  trusted=self.admin(), workspace=host.ADMIN_WORKSPACE)
        self.assertEqual(self.rebuild("dev", "request-idle")["status"], "no_changes")
        key = hashlib.sha256(host.canonical(["admin", host.ADMIN_WORKSPACE, task_id])).hexdigest()
        self.assertEqual(self.broker.work[key]["status"], "abandoned")

    def test_only_one_rebuild_runs_at_a_time(self):
        self.deployed_baseline();self.drift(**{"v3/src/rebuilt.rs": "fn rebuilt() {}"})
        gate = threading.Event();self.runner.block = gate
        try:
            self.rebuild("dev", "request-first")
            with self.assertRaisesRegex(ValueError, "already queued or running"):
                self.rebuild("dev", "request-second")
        finally:
            gate.set();self.runner.block = None

    def test_stable_rebuild_needs_the_declared_feature_and_forces_a_full_build(self):
        with self.assertRaisesRegex(ValueError, "stable-abilities"):
            self.rebuild("stable", "request-stable-missing")
        self.deployed_baseline();self.drift(**{"v3/Cargo.toml": "[package]\nname = \"webagent-v3\"\n[features]\nstable-abilities = []\n"})
        with self.assertRaisesRegex(ValueError, "profile.stable"):
            self.rebuild("stable", "request-stable-profile")
        self.drift(**{"v3/Cargo.toml": "[package]\nname = \"webagent-v3\"\n[features]\nstable-abilities = []\n[profile.stable]\ninherits = \"release\"\nlto = \"thin\"\n"})
        result = self.rebuild("stable", "request-stable")
        job = self.settle(result["job_id"])
        self.assertEqual((job["release_mode"], job["operation"]), ("stable", "build_deploy"))
        self.assertEqual(host.executor_module.Executor.live_recipe(True)[-1].split("--features ")[-1], "webagent-v3/live-context,webagent-v3/stable-abilities")
        self.assertNotIn("stable-abilities", host.executor_module.Executor.live_recipe()[-1])
        # Only stable selects the LTO profile; dev keeps its exact release recipe.
        self.assertIn("cargo build --workspace --profile stable ", host.executor_module.Executor.live_recipe(True)[-1])
        self.assertNotIn("--profile", host.executor_module.Executor.live_recipe()[-1])
        self.assertIn("/output/target/stable/webagent-v3 ", host.executor_module.Executor.smoke_recipe("live", profile="stable")[-1])

    def test_operator_continues_build_release_stopped_at_ui_check(self):
        self.runner.hot_assets = True
        local = {"user_id": "codex-local", "session_id": host.LOCAL_WORKSPACE, "local_caller": True,
                 "lease_until": time.time() + 60, "access_fingerprint": "a" * 64}
        def work(args):
            return self.call("v3_build_work", args, trusted=local, workspace=host.LOCAL_WORKSPACE)
        work({"action": "begin", "task_id": "seo-ui-check", "summary": "SEO shell", "mode": "isolated"})
        status = work({"action": "status", "task_id": "seo-ui-check"})["own"][0]
        source = Path(status["workspace_path"], "src", "seo.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("seo")
        digest = work({"action": "status", "task_id": "seo-ui-check"})["own"][0]["workspace_inputs_sha256"]
        self.runner.fail_verify_ui = True
        receipt = work({"action": "finish", "task_id": "seo-ui-check", "expected_inputs_sha256": digest})
        for _ in range(500):
            job = self.broker.jobs[receipt["job_id"]]
            if job["status"] not in ("queued", "running") and not self.broker.active:
                break
            time.sleep(.01)
        self.assertEqual((job["status"], job["phase"], job["operation"]), ("uncertain", "checking_ui", "build_deploy"))
        mutations = len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")])
        other = dict(local, user_id="someone-else")
        with self.assertRaises(PermissionError):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]}, trusted=other, workspace=host.LOCAL_WORKSPACE)
        with self.assertRaisesRegex(RuntimeError, "UI response mismatch"):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]}, trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertEqual("uncertain", job["status"])
        self.runner.fail_verify_ui = False
        accepted = self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]}, trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertEqual((accepted["status"], accepted["effects_replayed"]), ("completed", False))
        self.assertEqual(job["phase"], "finished")
        self.assertEqual(mutations, len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")]))
        self.assertFalse(self.broker._has_unresolved_release())
        self.assertEqual(job["inputs_sha256"], host.context_digest(self.broker._current_release_blob())[0])

    def test_adopt_waits_only_for_another_release_not_a_running_check(self):
        """12-18: a plain clippy check (998ac2ac) refused adopting a release already serving."""
        self.broker.jobs["chk"] = {"job_id": "chk", "operation": "workspace_check", "status": "running"}
        self.broker.active = "chk"
        self.assertFalse(self.broker._release_in_flight())
        self.broker.jobs["rel"] = {"job_id": "rel", "operation": "build_deploy", "status": "running"}
        self.broker.active_ui = "rel"
        self.assertTrue(self.broker._release_in_flight())
        self.broker.active = self.broker.active_ui = None
        del self.broker.jobs["chk"], self.broker.jobs["rel"]

    def test_operator_adopt_retries_checkout_promotion_from_admitted_base(self):
        """Adopt retries only the checked promotion; a resolved conflict completes the release."""
        self.call("v3_build_work", {"action": "begin", "task_id": "adopt-promotion",
            "summary": "Adopt promotion", "mode": "isolated"})
        status = self.call("v3_build_work", {"action": "status", "task_id": "adopt-promotion"})["own"][0]
        source = Path(status["workspace_path"], "src", "adopt_promotion.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("promote")
        digest = self.call("v3_build_work", {"action": "status",
            "task_id": "adopt-promotion"})["own"][0]["workspace_inputs_sha256"]
        original, bases = self.runner.promote_checkout, []
        def conflicts_once(before, after, changed, base=None):
            bases.append(before)
            if len(bases) == 1:
                raise ValueError("checkout changed during release: v3/src/adopt_promotion.rs")
            return original(before, after, changed)
        self.runner.promote_checkout = conflicts_once
        receipt = self.call("v3_build_work", {"action": "finish",
            "task_id": "adopt-promotion", "expected_inputs_sha256": digest})
        self.assertEqual("uncertain", self.wait(receipt)["status"])
        mutations = len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")])
        local = {"user_id": "codex-local", "session_id": host.LOCAL_WORKSPACE,
                 "local_caller": True, "lease_until": time.time() + 30,
                 "access_fingerprint": "a" * 64}
        # A later completed release republished the assets over this one; an unrelated pointer is refused.
        job = self.broker.jobs[receipt["job_id"]]
        job.setdefault("asset_previous", "earlier-release")
        later = {"job_id": "later-asset-release", "operation": "host_service_deploy", "status": "completed",
                 "isolated": True, "asset_previous": "unrelated", "created_at": time.time(), "finished_at": time.time()}
        self.broker.jobs[later["job_id"]] = later
        self.runner.asset_id = later["job_id"]
        with self.assertRaisesRegex(ValueError, "does not match healthy runtime"):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                      trusted=local, workspace=host.LOCAL_WORKSPACE)
        later["asset_previous"] = receipt["job_id"]
        # A release that lost its session's lease stays adoptable by the local operator only.
        job["revoked"] = True
        with self.assertRaisesRegex(ValueError, "needs the local operator"):
            self.broker._reconcile_build_promotion(job)
        accepted = self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                             trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertEqual((accepted["status"], accepted["checkout_promotion"], accepted["effects_replayed"]),
                         ("completed", "promoted", False))
        job = self.broker.jobs[receipt["job_id"]]
        self.assertEqual(job["phase"], "finished")
        self.assertEqual(bases[1], (self.state / receipt["job_id"] / "admitted_base.tar").read_bytes())
        self.assertEqual(mutations, len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")]))
        self.assertFalse(self.broker._has_unresolved_release())

    def test_operator_adopts_release_stuck_at_loop_health_check(self):
        """A loop that became healthy only after its check is adopted; nothing is replayed."""
        self.call("v3_build_work", {"action": "begin", "task_id": "adopt-loop-health",
            "summary": "Adopt loop health", "mode": "isolated"})
        status = self.call("v3_build_work", {"action": "status", "task_id": "adopt-loop-health"})["own"][0]
        source = Path(status["workspace_path"], "src", "adopt_loop.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("loop")
        digest = self.call("v3_build_work", {"action": "status",
            "task_id": "adopt-loop-health"})["own"][0]["workspace_inputs_sha256"]
        original = self.runner.healthy
        self.runner.healthy = lambda name, expected: name != host.TARGETS[1] and original(name, expected)
        receipt = self.call("v3_build_work", {"action": "finish",
            "task_id": "adopt-loop-health", "expected_inputs_sha256": digest})
        result = self.wait(receipt)
        self.assertEqual(("uncertain", "checking_loop"), (result["status"], self.broker.jobs[receipt["job_id"]]["phase"]))
        self.runner.healthy = original
        mutations = len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")])
        local = {"user_id": "codex-local", "session_id": host.LOCAL_WORKSPACE,
                 "local_caller": True, "lease_until": time.time() + 30,
                 "access_fingerprint": "a" * 64}
        # A running rollback copy (the old loop) still blocks adoption.
        rollback = self.broker.jobs[receipt["job_id"]]["rollback"]["loop"]
        self.runner.containers[rollback]["State"]["Status"] = "running"
        with self.assertRaisesRegex(ValueError, "does not match healthy runtime"):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                      trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.runner.containers[rollback]["State"]["Status"] = "exited"
        accepted = self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                             trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertEqual((accepted["status"], accepted["checkout_promotion"], accepted["effects_replayed"]),
                         ("completed", "promoted", False))
        self.assertEqual(mutations, len([c for c in self.runner.calls if c[0] in ("stop", "rename", "create", "start")]))
        self.assertFalse(self.broker._has_unresolved_release())

    def test_predecessor_restarted_during_drain_is_stopped_before_replacement(self):
        """A previous loop that comes back while stopping is stopped again, never kept running as rollback."""
        self.call("v3_build_work", {"action": "begin", "task_id": "drain-restart",
            "summary": "Drain restart", "mode": "isolated"})
        status = self.call("v3_build_work", {"action": "status", "task_id": "drain-restart"})["own"][0]
        source = Path(status["workspace_path"], "src", "drain.rs")
        source.parent.mkdir(exist_ok=True)
        source.write_text("drain")
        digest = self.call("v3_build_work", {"action": "status",
            "task_id": "drain-restart"})["own"][0]["workspace_inputs_sha256"]
        original, stops = self.runner.stop, []
        def comes_back_once(name, seconds=30):
            original(name, seconds)
            stops.append(name)
            if name == host.TARGETS[1] and stops.count(name) == 1:
                self.runner.containers[name]["State"]["Status"] = "running"
        self.runner.stop = comes_back_once
        receipt = self.call("v3_build_work", {"action": "finish",
            "task_id": "drain-restart", "expected_inputs_sha256": digest})
        self.assertEqual("completed", self.wait(receipt)["status"])
        self.assertEqual(2, stops.count(host.TARGETS[1]))
        rollback = self.broker.jobs[receipt["job_id"]]["rollback"]["loop"]
        self.assertEqual("exited", self.runner.containers[rollback]["State"]["Status"])

    def test_operator_adopts_healthy_hot_ui_checkout_conflict(self):
        self.runner.hot_assets = True
        task = self.call("v3_build_work", {"action": "begin", "task_id": "adopt-hot-ui",
            "summary": "Adopt hot UI", "mode": "isolated"})
        asset = Path(task["workspace_path"], "ui/hot-adopt.css")
        asset.parent.mkdir(exist_ok=True)
        asset.write_text("body {}")
        digest = self.call("v3_build_work", {"action": "status"})["own"][0]["workspace_inputs_sha256"]
        self.runner.promote_checkout = lambda *_: (_ for _ in ()).throw(ValueError("checkout changed"))
        receipt = self.call("v3_build_work", {"action": "finish",
            "task_id": "adopt-hot-ui", "expected_inputs_sha256": digest})
        result = self.wait(receipt)
        self.assertEqual("uncertain", result["status"])
        self.assertEqual(receipt["job_id"], self.runner.asset_id)
        local = {"user_id": "codex-local", "session_id": host.LOCAL_WORKSPACE,
                 "local_caller": True, "lease_until": time.time() + 30,
                 "access_fingerprint": "a" * 64}
        self.runner.fail_verify_ui = True
        with self.assertRaisesRegex(ValueError, "does not match healthy runtime"):
            self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                      trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.runner.fail_verify_ui = False
        accepted = self.call("v3_build_adopt_release", {"job_id": receipt["job_id"]},
                             trusted=local, workspace=host.LOCAL_WORKSPACE)
        self.assertTrue(accepted["operator_adopted"])
        self.assertFalse(self.broker._has_unresolved_release())


    def test_recovery_reconciles_matching_healthy_deployment(self):
        built = self.wait(self.build())
        deployed = self.wait(self.deploy(built))
        job = self.broker.jobs[deployed["job_id"]]
        job["status"] = "running"
        self.broker._save(job)
        self.broker.shutdown()
        self.broker = host.Broker(self.state, self.runner)
        recovered = self.call("v3_worker_job", {"job_id": deployed["job_id"]})
        self.assertEqual("completed", recovered["status"])
        self.assertIn("recovered", recovered["reason"])

    def test_resource_request_waits_only_for_the_cleanup_lock(self):
        busy = RuntimeError("Protected resource operation identity failed: TimeoutError: Cleanup busy")
        runner = SimpleNamespace(resource_call=Mock(side_effect=[busy, busy, {"state": "created"}]))
        with patch.object(host.time, "sleep"):
            self.assertEqual({"state": "created"}, host.Runner.resource_request(runner, {"operation": "identity"}))
            runner.resource_call = Mock(side_effect=RuntimeError("Image identity changed"))
            with self.assertRaisesRegex(RuntimeError, "identity"):
                host.Runner.resource_request(runner, {})
            self.assertEqual(1, runner.resource_call.call_count)
            runner.resource_call = Mock(side_effect=busy)
            with self.assertRaisesRegex(RuntimeError, "Cleanup busy"):
                host.Runner.resource_request(runner, {}, wait=0)

    def test_resource_request_repeats_a_dropped_connection_only_when_repeating_is_safe(self):
        # #571 (job 1e30c0b2): one reset connection on a read failed a release whose tests had all passed.
        reset, closed = ConnectionResetError(104, "Connection reset by peer"), RuntimeError("Protected resource helper unavailable")
        with patch.object(host.time, "sleep"):
            runner = SimpleNamespace(resource_call=Mock(side_effect=[reset, closed, {"state": "created"}]))
            self.assertEqual({"state": "created"}, host.Runner.resource_request(runner, {"operation": "identity"}))
            runner.resource_call = Mock(side_effect=reset)
            with self.assertRaises(ConnectionResetError):
                host.Runner.resource_request(runner, {"operation": "stats"})
            self.assertEqual(3, runner.resource_call.call_count)
            for operation in ("memory", "seal", "freeze", "reclaim", "disk_admit", "initialize"):
                runner.resource_call = Mock(side_effect=reset)
                with self.assertRaises(ConnectionResetError):
                    host.Runner.resource_request(runner, {"operation": operation})
                self.assertEqual(1, runner.resource_call.call_count, operation)

    def test_leftover_install_reminders_do_not_stop_the_start(self):
        self.broker.shutdown()
        leftover = self.state / "install-reminders.json"
        leftover.write_text(json.dumps({"release": "r1", "sent": []}))
        self.broker = host.Broker(self.state, self.runner)
        self.assertFalse(leftover.exists())

    def test_stray_json_is_skipped_but_a_damaged_receipt_stops_the_start(self):
        self.broker.shutdown()
        for name, body in (("review-notes.json", "{}"), ("list.json", "[]"), ("broken.json", "{")):
            (self.state / name).write_text(body)
        with patch.object(host, "broker_log") as log:
            self.broker = host.Broker(self.state, self.runner)
        self.assertEqual(3, sum("not a job receipt" in str(call) for call in log.call_args_list))
        self.assertTrue((self.state / "review-notes.json").exists())
        self.broker.shutdown()
        damaged = self.state / (str(uuid.uuid4()) + ".json")
        damaged.write_text("{}")
        with self.assertRaisesRegex(ValueError, "invalid durable job"):
            host.Broker(self.state, self.runner)

    def test_only_one_broker_and_allowlisted_tar(self):
        with self.assertRaisesRegex(ValueError, "already running"):
            host.Broker(self.state, self.runner)
        for extra in ({"v3/data/session.db": "private"}, {"v3/src/../../data/secrets": "private"}):
            with self.assertRaisesRegex(ValueError, "allowlist"):
                host.context_digest(context(extra=extra))
        with self.assertRaisesRegex(ValueError, "cache"):
            host.context_digest(context(extra={"v3/tests/__pycache__/generated.pyc": "bytecode"}))
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w") as archive:
            member = tarfile.TarInfo("v3/src/link")
            member.type, member.linkname = tarfile.SYMTYPE, "/state"
            archive.addfile(member)
        with self.assertRaisesRegex(ValueError, "symlink"):
            host.context_digest(stream.getvalue())

    def test_pending_deploy_revocation_prevents_first_external_mutation(self):
        built = self.wait(self.build())
        self.runner.export_entered = threading.Event()
        self.runner.export_release = threading.Event()
        submitted = self.deploy(built)
        self.assertTrue(self.runner.export_entered.wait(5))
        revoked = self.call("administrator_host_revoke")
        self.assertEqual(1, revoked["updated"])
        self.runner.export_release.set()
        result = self.wait(submitted)
        self.assertEqual("cancelled", result["status"])
        self.assertFalse(any(c[0] in ("stop", "rename", "create", "start") for c in self.runner.calls))
        self.assertTrue((self.state / result["job_id"] / "rollback-images.tar").is_file())

    def test_self_replacement_keeps_bounded_commit_lease(self):
        built = self.wait(self.build())
        self.runner.stop_entered = threading.Event()
        self.runner.stop_release = threading.Event()
        submitted = self.deploy(built, "commit-lease")
        self.assertTrue(self.runner.stop_entered.wait(5))
        before = self.broker.jobs[submitted["job_id"]]["lease_until"]
        self.assertGreater(before - time.time(), 100)
        self.call("administrator_host_lease", trusted={**self.trusted,
                  "lease_until": time.time() + 30})
        self.assertEqual(before, self.broker.jobs[submitted["job_id"]]["lease_until"])
        self.runner.stop_release.set()
        self.assertEqual("completed", self.wait(submitted)["status"])

    def test_revocation_after_first_stop_is_uncertain_without_further_effects(self):
        built = self.wait(self.build())
        self.runner.stop_entered = threading.Event()
        self.runner.stop_release = threading.Event()
        submitted = self.deploy(built)
        self.assertTrue(self.runner.stop_entered.wait(5))
        self.call("administrator_host_revoke")
        self.runner.stop_release.set()
        result = self.wait(submitted)
        self.assertEqual("uncertain", result["status"])
        self.assertEqual(1, len([c for c in self.runner.calls if c[0] == "stop"]))
        self.assertFalse(any(c[0] in ("rename", "start") for c in self.runner.calls))
        # Replacements are only ever created, stopped, before the first consumer stop.
        stop = next(i for i, c in enumerate(self.runner.calls) if c[0] == "stop")
        self.assertTrue(all(i < stop for i, c in enumerate(self.runner.calls) if c[0] == "create"))

    def test_rejected_create_leaves_running_consumers_untouched(self):
        built = self.wait(self.build())
        original = self.runner.create
        def reject_loop(name, *args, **kwargs):
            if name == host.TARGETS[1]:
                raise RuntimeError("development container create failed (400): Duplicate mount point: /code")
            return original(name, *args, **kwargs)
        self.runner.create = reject_loop
        deployed = self.wait(self.deploy(built))
        self.assertEqual(("failed", "creating_candidates"), (deployed["status"], deployed["phase"]))
        self.assertIn("Duplicate mount point", deployed["reason"])
        self.assertFalse(any(c[0] in ("stop", "start", "activate_assets", "promote") for c in self.runner.calls))
        for name in host.TARGETS:
            self.assertEqual(("running", "sha256:" + "1" * 64), (self.runner.containers[name]["State"]["Status"], self.runner.containers[name]["Image"]))
        # The API candidate created first is quarantined under its failed name, never deleted.
        failed = self.runner.containers[host.TARGETS[0] + "-failed-build-" + deployed["job_id"]]
        self.assertEqual(("created", "sha256:" + "a" * 64), (failed["State"]["Status"], failed["Image"]))
        self.assertNotIn(host.candidate_name(host.TARGETS[0], deployed["job_id"]), self.runner.containers)

    def test_changed_fingerprint_stops_job_and_expired_lease_cannot_revive(self):
        self.runner.block = threading.Event()
        submitted = self.build()
        changed = {**self.trusted, "access_fingerprint": "e" * 64, "lease_until": time.time() + 30}
        result = self.call("administrator_host_lease", trusted=changed)
        self.assertEqual(1, result["updated"])
        self.runner.block.set()
        self.assertEqual("cancelled", self.wait(submitted)["status"])
        with self.assertRaisesRegex(ValueError, "lease"):
            self.call("administrator_host_lease", trusted={**self.trusted, "lease_until": time.time() - 1})

    def test_another_sessions_lease_cannot_revoke_this_sessions_job(self):
        # Every chat of an Administrator user renews its own jobs every few seconds. A
        # renewal or revoke for one chat must reach only that chat's job.
        self.runner.block = threading.Event()
        submitted = self.build()
        other = str(uuid.uuid4())
        elsewhere = {**self.trusted, "session_id": other, "administrator": True,
                     "lease_until": time.time() + 30, "access_fingerprint": "e" * 64}
        renewed = self.call("administrator_host_lease", trusted=elsewhere, workspace=other)
        self.assertEqual(0, renewed["updated"])
        revoked = self.call("administrator_host_revoke", trusted=elsewhere, workspace=other)
        self.assertEqual(0, revoked["updated"])
        self.assertFalse(self.broker.jobs[submitted["job_id"]].get("revoked"))
        self.runner.block.set()
        self.assertEqual("completed", self.wait(submitted)["status"])

    def test_cancelled_workspace_operation_revokes_only_its_own_lease(self):
        self.runner.block = threading.Event()
        self.addCleanup(self.runner.block.set)
        submitted = self.build()
        job = self.broker.jobs[submitted["job_id"]]
        self.broker.workspace_leases["op"] = {
            key: job[key] for key in ("user_id", "session_id", "workspace", "owner") if key in job}
        self.broker.workspace_leases["op"].update(access_fingerprint="d" * 64, lease_until=time.time() + 30)
        revoked = self.call("administrator_host_revoke", trusted={**self.trusted, "access_fingerprint": "d" * 64})
        self.assertEqual(1, revoked["updated"])
        self.assertTrue(self.broker.workspace_leases["op"].get("revoked"))
        self.assertFalse(job.get("revoked"))
        self.runner.block.set()
        self.assertEqual("completed", self.wait(submitted)["status"])

    def test_revocation_records_its_reason_on_the_job(self):
        self.runner.block = threading.Event()
        self.addCleanup(self.runner.block.set)
        submitted = self.build()
        self.call("administrator_host_revoke", trusted={**self.trusted, "revoke_reason": "revoked: session stopped"})
        self.runner.block.set()
        ended = self.wait(submitted)
        self.assertEqual("cancelled", ended["status"])
        self.assertEqual("revoked: session stopped", self.broker.jobs[submitted["job_id"]]["revoke_reason"])
        self.assertIn("revoked: session stopped", ended["reason"])

    def test_changed_fingerprint_records_build_permission_changed(self):
        self.runner.block = threading.Event()
        self.addCleanup(self.runner.block.set)
        submitted = self.build()
        changed = {**self.trusted, "access_fingerprint": "e" * 64, "lease_until": time.time() + 30}
        self.call("administrator_host_lease", trusted=changed)
        self.runner.block.set()
        self.assertIn("revoked: build permission changed", self.wait(submitted)["reason"])

    def test_a_workspace_operation_lease_does_not_touch_build_authority(self):
        # A source report or workspace seed renews its own transient lease while it runs.
        # That lease is not build authority in either direction.
        self.runner.block = threading.Event()
        submitted = self.build()
        entry = {"user_id": self.trusted["user_id"], "workspace": self.workspace,
                 "lease_until": time.time() + 180, "access_fingerprint": "a" * 64}
        self.broker.workspace_leases["fixture-operation"] = entry
        self.call("administrator_host_lease")
        self.assertNotIn("revoked", entry)
        self.assertFalse(self.broker.jobs[submitted["job_id"]].get("revoked"))
        operation = {**self.trusted, "lease_until": time.time() + 180, "access_fingerprint": "a" * 64}
        renewed = self.call("administrator_host_lease", trusted=operation)
        self.assertEqual(1, renewed["updated"])
        self.assertGreater(entry["lease_until"], time.time() + 100)
        self.runner.block.set()
        self.assertEqual("completed", self.wait(submitted)["status"])
        self.broker.workspace_leases.clear()

    def test_public_log_and_failure_reason_fit_model_budget(self):
        value = self.wait(self.build())
        job = self.broker.jobs[value["job_id"]]
        job["log"] = "あ" * 100000
        job["reason"] = "あ" * 100000 + "final failure"
        view = self.call("v3_worker_job", {"job_id": value["job_id"]})
        self.assertLessEqual(len(view["log"].encode()), host.PUBLIC_LOG)
        self.assertLessEqual(len(view["reason"].encode()), 4096)
        self.assertTrue(view["reason"].endswith("final failure"))
        self.assertTrue(view["log_truncated"])
        self.assertEqual(300000, view["log_bytes"])
        self.assertLess(len(json.dumps(view, ensure_ascii=False).encode()), 22000)

    def test_agent_status_lists_oversized_fields_and_record_pages_them(self):
        job_id = self.wait(self.build())["job_id"]
        job = self.broker.jobs[job_id]
        job["linked_stable"] = {"proof": "x" * 90000}
        job["failing_tests"] = ["a::b"]
        job["reason"] = "y" * 9000
        view = host.agent_job_view(self.call("v3_worker_job", {"job_id": job_id}))
        # Big fields are named with their size instead of filling the agent's tool budget.
        self.assertNotIn("linked_stable", view)
        self.assertGreater(view["omitted_fields"]["bytes"]["linked_stable"], 90000)
        self.assertTrue(view["reason"].startswith("failing tests: a::b"))
        self.assertIn("summary", view)
        self.assertLess(len(json.dumps(view).encode()), 8192)
        # Many fields each under the per-field cap still fit in total (issue 320).
        view = host.agent_job_view({**self.call("v3_worker_job", {"job_id": job_id}),
            **{"observation_%d" % n: {"value": "z" * 1200} for n in range(12)}})
        self.assertLessEqual(len(json.dumps(view, ensure_ascii=False).encode()), host.AGENT_VIEW_BYTES)
        self.assertIn("summary", view)
        self.assertTrue(view["reason"].startswith("failing tests: a::b"))
        self.assertIn("observation_0", view["omitted_fields"]["bytes"])
        # detail=record pages the whole record, so the omitted field is still reachable.
        text, offset = "", 0
        while offset is not None:
            page = self.call("v3_worker_job", {"job_id": job_id, "detail": "record", "offset": offset})
            self.assertLessEqual(len(page["record"]), host.DETAIL_PAGE_BYTES)
            text, offset = text + page["record"], page["next_offset"]
        self.assertEqual("x" * 90000, json.loads(text)["linked_stable"]["proof"])

    def test_job_view_carries_the_test_fault_lists_with_its_log(self):
        """#476: a view of a failed job with both lists set reads (its log excerpt included) and shows them
        as the same names as failing_tests."""
        job_id = self.wait(self.build())["job_id"]
        job = self.broker.jobs[job_id]
        job["failing_tests"] = ["a::pre", "b::flaky", "c::mine"]
        job["rust_test_base"] = {"status": "compared", "tests": {"a::pre": "failed", "b::flaky": "passed"}}
        job["rust_test_rerun"] = {"status": "rerun", "tests": {"b::flaky": "passed", "c::mine": "failed"}}
        view = self.call("v3_worker_job", {"job_id": job_id})
        self.assertEqual(view["failing_on_published"], ["a::pre"])
        self.assertEqual(view["passed_alone"], ["b::flaky"])
        self.assertIn("summary", host.agent_job_view(view))

    def test_status_is_compact_and_detail_pages_long_lists(self):
        job_id = self.wait(self.build())["job_id"]
        job = self.broker.jobs[job_id]
        job["preparation"] = {"required_tests": [f"tests/t{i}.rs" for i in range(60)],
                              "attempts": 2, "stale_attempts": list(range(6))}
        job["plugin_artifacts"] = [{"package": f"plugin-{i}", "artifact_sha256": "a" * 64} for i in range(40)]
        job["engine_artifacts"] = {"api": {"artifact_sha256": "b" * 64}}
        job["phase_timings"] = [{"phase": f"phase-{i}", "seconds": 1, "outcome": "completed"} for i in range(60)]
        view = self.call("v3_worker_job", {"job_id": job_id})
        # The default result leads with counts; the long lists are paged on request.
        self.assertNotIn("required_tests", view.get("preparation", {}))
        self.assertNotIn("plugin_artifacts", view)
        self.assertNotIn("engine_artifacts", view)
        self.assertEqual(60, view["counts"]["required_tests"])
        self.assertEqual(40, view["counts"]["plugin_artifacts"])
        self.assertEqual(1, view["counts"]["engine_artifacts"])
        self.assertEqual(60, view["counts"]["phase_timings"])
        self.assertEqual(host.COMPACT_PHASES, len(view["phase_timings"]))
        self.assertEqual(3, len(view["preparation"]["stale_attempts"]))
        self.assertEqual(6, view["preparation"]["stale_attempts_total"])
        self.assertEqual(list(host.DETAIL_SECTIONS), view["detail_sections"]["sections"])
        first = self.call("v3_worker_job", {"job_id": job_id, "detail": "tests"})
        self.assertEqual(("tests", 60, 0, host.DETAIL_PAGE),
                         (first["detail"], first["total"], first["offset"], first["next_offset"]))
        self.assertEqual(host.DETAIL_PAGE, len(first["entries"]))
        last = self.call("v3_worker_job", {"job_id": job_id, "detail": "tests", "offset": 50})
        self.assertEqual((50, 10, None), (last["offset"], len(last["entries"]), last["next_offset"]))
        phases = self.call("v3_worker_job", {"job_id": job_id, "detail": "phases", "offset": 50})
        self.assertEqual([f"phase-{i}" for i in range(50, 60)], [row["phase"] for row in phases["entries"][:-1]])
        # The list ends with the job's own stage and outcome, and every page leads with the job's status.
        self.assertEqual((61, True, job["status"], job.get("reason")),
                         (phases["total"], phases["entries"][-1]["current"], phases["entries"][-1]["outcome"],
                          phases["entries"][-1]["reason"]))
        self.assertEqual(job["status"], phases["status"])
        self.assertEqual(job["status"], first["status"])
        saved = {key: job[key] for key in ("status", "phase", "reason") if key in job}
        job.update(status="failed", phase="building_api", reason="Image checkpoint source changed")
        failed = self.call("v3_worker_job", {"job_id": job_id, "detail": "phases", "offset": 60})
        self.assertEqual(("failed", "Image checkpoint source changed"), (failed["status"], failed["reason"]))
        self.assertEqual([{"phase": "building_api", "outcome": "failed", "reason": "Image checkpoint source changed", "current": True}],
                         failed["entries"])
        job.pop("reason", None)
        job.update(saved)
        artifacts = self.call("v3_worker_job", {"job_id": job_id, "detail": "artifacts", "offset": 40})
        self.assertEqual([("engine", "api")], [(row["kind"], row.get("id")) for row in artifacts["entries"]])
        with self.assertRaisesRegex(ValueError, "detail must be one of"):
            self.call("v3_worker_job", {"job_id": job_id, "detail": "everything"})
        with self.assertRaisesRegex(ValueError, "offset"):
            self.call("v3_worker_job", {"job_id": job_id, "detail": "tests", "offset": -1})
        # The administrator route keeps the whole record for the Builds page.
        admin = {"user_id": "admin", "administrator": True, "session_id": "00000000-0000-0000-0000-000000000000",
                 "lease_until": time.time() + 30, "access_fingerprint": "a" * 64}
        full = self.call("v3_build_result", {"job_id": job_id}, trusted=admin,
                         workspace=admin["session_id"])["job"]
        self.assertEqual(60, len(full["preparation"]["required_tests"]))
        self.assertEqual(40, len(full["plugin_artifacts"]))
        self.assertEqual(60, len(full["phase_timings"]))
        self.assertNotIn("counts", full)

    def test_a_failed_release_drops_its_rollback_save_and_a_good_one_hurries_it(self):
        build = self.runner.build
        for fail in (True, False):
            paced = host.PacedSave()
            early = {"rollback": Mock(paced=paced, result=lambda: None)}
            def broken(*args):
                raise RuntimeError("compile failed")
            with patch.object(self.broker, "_start_early", return_value=early), patch.object(self.runner, "build", broken if fail else build):
                done = self.wait(self.build("save-" + str(fail)))
            self.assertEqual("failed" if fail else "completed", done["status"])
            self.assertEqual((not fail, fail), (paced.hurry.is_set(), paced.drop.is_set()))

    def test_atomic_export_is_unpublished_until_command_succeeds(self):
        runner = host.Runner()
        destination = Path(self.temp.name) / "rollback-images.tar"
        def command(argv, **kwargs):
            self.assertFalse(destination.exists())
            Path(argv[argv.index("-o") + 1]).write_bytes(b"image archive")
            return ""
        with patch.object(runner, "command", command):
            runner.export(["sha256:" + "a" * 64], destination)
        self.assertEqual(b"image archive", destination.read_bytes())
        self.assertEqual(0o600, destination.stat().st_mode & 0o777)
        def fail(argv, **kwargs):
            Path(argv[argv.index("-o") + 1]).write_bytes(b"incomplete")
            raise RuntimeError("export failed")
        with patch.object(runner, "command", fail), self.assertRaises(RuntimeError):
            runner.export(["sha256:" + "a" * 64], destination)
        self.assertEqual(b"image archive", destination.read_bytes())
        self.assertFalse(list(destination.parent.glob(".rollback-*")))

    def test_shutdown_revokes_active_job_without_replaying(self):
        self.runner.block = threading.Event()
        submitted = self.build()
        self.broker.request_shutdown()
        self.runner.block.set()
        self.assertEqual("cancelled", self.wait(submitted)["status"])
        with self.assertRaisesRegex(PermissionError, "stopping"):
            self.build("after-shutdown")

    def test_shutdown_keeps_queued_isolated_release_for_restart(self):
        waiting = {"job_id": "q", "status": "queued", "isolated": True}
        started = {"job_id": "s", "status": "queued", "isolated": True, "effects_started": True}
        self.broker.jobs.update(q=waiting, s=started)
        with patch.object(self.broker, "_save"):
            self.broker.request_shutdown()
        self.assertNotIn("revoked", waiting)
        self.assertTrue(started["revoked"])

    def test_shutdown_leaves_a_running_check_for_the_restart_to_requeue(self):
        check = {"job_id": "c", "status": "running", "operation": "check"}
        build = {"job_id": "b", "status": "running", "operation": "build_deploy"}
        self.broker.jobs.update(c=check, b=build)
        with patch.object(self.broker, "_save"):
            self.broker.request_shutdown()
        self.assertNotIn("revoked", check)
        self.assertTrue(check["shutdown_requeue"])
        self.assertTrue(build["revoked"])

    def test_replacement_adopts_defaults_keeps_explicit_credentials(self):
        old = {"Env": ["MODE=old", "TOKEN=default"], "Cmd": ["old"], "Labels": {"image": "old"}}
        new = {"Env": ["MODE=new", "ADDED=yes"], "Cmd": ["new"], "Labels": {"image": "new"}}
        current = {"Env": ["MODE=old", "TOKEN=private", "CUSTOM=yes"], "Cmd": ["old"], "Labels": {"image": "old", "custom": "yes"}}
        value = host.replacement_config(current, old, new)
        self.assertEqual(["new"], value["Cmd"])
        self.assertEqual({"MODE=new", "ADDED=yes", "TOKEN=private", "CUSTOM=yes"}, set(value["Env"]))
        self.assertEqual({"image": "new", "custom": "yes"}, value["Labels"])

    def test_replacement_drops_retired_browser_login_environment(self):
        old = {"Env": ["MODE=old"]}
        current = {"Env": ["MODE=old", "CUSTOM=yes"] + [name + "=fixture" for name in host.RETIRED_ENV]}
        value = host.replacement_config(current, old, {"Env": ["MODE=new"]})
        self.assertEqual({"MODE=new", "CUSTOM=yes"}, set(value["Env"]))
        # Also when an image were to declare one as a default.
        value = host.replacement_config({"Env": []}, {"Env": []}, {"Env": [host.RETIRED_ENV[0] + "=x"]})
        self.assertEqual([], value["Env"])


    # #408 (12-23): the 60 s tick ran admission without the broker lock, so a request path could admit the same
    # job again or a cancel could land between admission's read and its writes.

    def _queued_release(self):
        """A real finished task whose release waits in the queue (the slot is held), then the slot frees."""
        self.runner.blob = context(extra={"v3/README.md": "released"})
        digest = self.plan_fixture()
        plan = self.call("v3_build_work", {"action": "preflight", "task_id": "plan-task"})["release_plan"]
        self.broker.active = "held"
        job = self.call("v3_build_work", {"action": "finish", "task_id": "plan-task", "expected_inputs_sha256": digest,
                                          "expected_paths": ["README.md"], "expected_operation": plan["operation"]})
        self.broker.active = None
        return self.broker.jobs[job["job_id"]]

    def _blocked_tick(self, job):
        entered, go = threading.Event(), threading.Event()
        real = host.release.candidate
        first = [True]
        def slow(*args, **kwargs):
            if first[0] and threading.current_thread().name == "tick":
                first[0] = False
                entered.set(); go.wait(10)
            return real(*args, **kwargs)
        submits = []
        patches = [patch.object(host.release, "candidate", slow),
                   patch.object(self.broker.pool, "submit", lambda fn, *a: submits.append((fn.__name__, a[0]["job_id"] if a and isinstance(a[0], dict) else None)))]
        for p in patches:
            p.start(); self.addCleanup(p.stop)
        tick = threading.Thread(target=self.broker.queue_tick, name="tick")
        tick.start()
        return entered, go, tick, submits

    def test_a_cancel_during_tick_admission_waits_for_it_and_is_never_lost_race(self):
        job = self._queued_release()
        entered, go, tick, submits = self._blocked_tick(job)
        self.assertTrue(entered.wait(10))
        cancel = threading.Thread(target=self.call, args=("v3_build_cancel", {
            "job_id": job["job_id"], "request_id": "cancel-race", "expected_job_ids": [job["job_id"]]}))
        cancel.start(); cancel.join(0.3)
        self.assertTrue(cancel.is_alive())  # the cancel waits for the admission holding the broker lock
        self.assertNotEqual("cancelled", self.broker.jobs[job["job_id"]]["status"])
        go.set(); tick.join(10); cancel.join(10)
        job = self.broker.jobs[job["job_id"]]
        # Admitted first, so the cancel reaches the started job: its cancel request is kept and _run is told to stop;
        # the receipt is never "cancelled" while a run was submitted for it.
        self.assertTrue(job.get("cancel_request"))
        self.assertTrue(self.broker.job_cancellations[job["job_id"]].is_set() or job["job_id"] not in [s[1] for s in submits])
        self.assertFalse(job["status"] == "cancelled" and job["job_id"] in [s[1] for s in submits])

    def test_a_job_is_admitted_once_when_the_tick_and_a_locked_caller_race(self):
        job = self._queued_release()
        entered, go, tick, submits = self._blocked_tick(job)
        self.assertTrue(entered.wait(10))
        def locked_caller():
            with self.broker.lock:
                self.broker._start_next()
        caller = threading.Thread(target=locked_caller); caller.start(); caller.join(0.3)
        self.assertTrue(caller.is_alive())  # a locked caller waits for the tick's admission
        go.set(); tick.join(10); caller.join(10)
        self.assertEqual(len([s for s in submits if s[1] == job["job_id"]]), 1)


class InheritedSocketTests(unittest.IsolatedAsyncioTestCase):
    async def test_codex_and_webagent_share_work_registry(self):
        with tempfile.TemporaryDirectory() as temp:
            path = str(Path(temp) / "broker.sock")
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.bind(path)
            listener.listen(4)
            broker = host.Broker(Path(temp) / "jobs", FakeRunner())
            service = asyncio.create_task(host.serve(broker, listener))

            async def local(name, arguments):
                reader, writer = await asyncio.open_unix_connection(path)
                writer.write(json.dumps({"id": "local-test", "name": name, "arguments": arguments}).encode() + b"\n")
                await writer.drain()
                response = json.loads(await reader.readline())
                writer.close()
                await writer.wait_closed()
                return response

            try:
                await asyncio.sleep(.02)
                own_session = str(uuid.uuid4())
                trusted = {"user_id": "v3-user", "session_id": own_session,
                           "lease_until": time.time() + 30, "access_fingerprint": "f" * 64}
                def app(action, task_id, **more):
                    return broker.handle({"name": "v3_build_work", "workspace": own_session,
                                          "trusted": trusted, "arguments": {"action": action,
                                          "task_id": task_id, **more}})
                self.assertEqual("success", (await local("v3_build_work", {
                    "action": "begin", "task_id": "codex-task", "summary": "Codex change"}))["status"])
                app("begin", "webagent-task", summary="WebAgent change")
                self.assertEqual(2, (await local("v3_build_work", {"action": "status"}))["output"]["open_count"])
                forbidden = await local("v3_worker_submit", {"operation": "deploy"})
                self.assertEqual("failed", forbidden["status"])
                digest = host.context_digest(broker.runner.snapshot())[0]
                first = await local("v3_build_work", {"action": "finish", "task_id": "codex-task",
                                                       "expected_inputs_sha256": digest})
                self.assertIsNone(first["output"]["job_id"])
                second = app("finish", "webagent-task", expected_inputs_sha256=digest)
                job_id = second["job_id"]
                self.assertEqual("success", (await local("v3_worker_job", {"job_id": job_id}))["status"])
                for _ in range(100):
                    result = broker.handle({"name": "v3_worker_job", "workspace": own_session,
                                            "trusted": trusted, "arguments": {"job_id": job_id}})
                    if result["status"] not in ("queued", "running"):
                        break
                    await asyncio.sleep(.01)
                self.assertEqual("completed", result["status"])
                self.assertEqual(2, len([c for c in broker.runner.calls if c[0] == "build"]))
            finally:
                service.cancel()
                try:
                    await service
                except asyncio.CancelledError:
                    pass
                listener.close()
                broker.shutdown()

    async def test_root_fd_address_needs_no_child_path_cleanup(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = os.open(temp, os.O_RDONLY | os.O_DIRECTORY)
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.bind("/proc/self/fd/" + str(directory) + "/broker.sock")
            listener.listen(1)
            os.close(directory)  # Closed across the broker's privilege-drop exec.
            broker = type("FixtureBroker", (), {"runner": FakeRunner()})()
            task = asyncio.create_task(host.serve(broker, listener))
            try:
                await asyncio.sleep(.02)
                self.assertFalse(task.done(), "inherited listener failed to start")
            finally:
                task.cancel()
                try:
                    await task
                except asyncio.CancelledError:
                    pass
                listener.close()


class ServeFaultLogTests(unittest.IsolatedAsyncioTestCase):
    async def test_unexpected_scheduler_fault_logs_type_and_place_once_and_still_answers(self):
        # #409: an unexpected fault through the real serve() transport leaves one log line, no request content.
        with tempfile.TemporaryDirectory() as temp:
            path = str(Path(temp) / "broker.sock")
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.bind(path); listener.listen(4)
            broker = host.Broker(Path(temp) / "jobs", FakeRunner())
            service = asyncio.create_task(host.serve(broker, listener))
            async def local(arguments, name="v3_build_work"):
                reader, writer = await asyncio.open_unix_connection(path)
                writer.write(json.dumps({"id": "x", "name": name, "arguments": arguments}).encode() + b"\n")
                await writer.drain()
                response = json.loads(await reader.readline())
                writer.close(); await writer.wait_closed()
                return response
            try:
                await asyncio.sleep(.02)
                self.assertEqual("success", (await local({"action": "begin", "task_id": "fault-task", "summary": "fault"}))["status"])
                value = broker.scheduler.store.get(next(i["key"] for i in broker.work.values() if i.get("task_id") == "fault-task"))
                hidden = "-".join(["private", "argument", "value"])
                with patch.object(type(broker.scheduler), "_handle", side_effect=OSError(hidden)), \
                        patch.object(host, "broker_log") as log:
                    answer = await local({"action": "reserve", "task_id": "fault-task", "request_id": "fault-request-1",
                                          "paths": [hidden], "expected_revision": value["revision"],
                                          "expected_epoch": value["epoch"]}, "build_work")
                self.assertEqual("failed", answer["status"])
                lines = [c.args[0] for c in log.call_args_list if c.args[0].startswith("unexpected broker error")]
                self.assertEqual(1, len(lines), answer)
                self.assertRegex(lines[0], r"^unexpected broker error OSError at scheduler\.py:handle:\d+$")
                self.assertNotIn(hidden, lines[0]); self.assertNotIn("fault-request-1", lines[0])
            finally:
                service.cancel()
                try:
                    await service
                except asyncio.CancelledError:
                    pass
                listener.close()
                broker.shutdown()


class CoalescedReadTests(unittest.IsolatedAsyncioTestCase):
    async def test_identical_operator_reads_share_one_handler_run(self):
        with tempfile.TemporaryDirectory() as temp:
            path = str(Path(temp) / "broker.sock")
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.bind(path); listener.listen(8)
            runs = []
            class SlowBroker:
                runner = FakeRunner()
                def handle(self, request):
                    runs.append(request["name"]); time.sleep(.3)
                    return {"name": request["name"]}
            service = asyncio.create_task(host.serve(SlowBroker(), listener))
            async def ask(name, arguments):
                reader, writer = await asyncio.open_unix_connection(path)
                writer.write(json.dumps({"id": "x", "name": name, "arguments": arguments}).encode() + b"\n")
                await writer.drain()
                response = json.loads(await reader.readline())
                writer.close(); await writer.wait_closed()
                return response
            try:
                await asyncio.sleep(.02)
                answers = await asyncio.gather(*(ask("v3_build_status", {}) for _ in range(3)),
                                               ask("build_work", {"action": "heartbeat", "task_id": "t"}),
                                               ask("build_work", {"action": "heartbeat", "task_id": "t"}))
                self.assertTrue(all(a["status"] == "success" for a in answers), answers)
                # Three identical reads ran once; mutating heartbeats are never shared.
                self.assertEqual(1, runs.count("v3_build_status"))
                self.assertEqual(2, runs.count("build_work"))
            finally:
                service.cancel()
                try:
                    await service
                except asyncio.CancelledError:
                    pass
                listener.close()



class RunnerSpaceTests(unittest.TestCase):
    def test_task_cargo_test_uses_binary_test_target(self):
        runner = host.Runner()
        with tempfile.TemporaryDirectory() as root, patch.object(runner, "command", return_value="ok") as command, patch.object(runner,"compiler_runtime",return_value={"image":"sha256:"+"7"*64}):
            host.release.extract(Path(root)/"source",context(),host.context_digest)
            self.assertEqual("ok", runner.cargo_task(Path(root)/"source", Path(root) / "checks", "test", 60))
        argv = command.call_args.args[0]
        self.assertEqual(["cargo", "test", "--locked", "--", "--test-threads=1"], argv[-5:])
        self.assertIn("CARGO_BUILD_JOBS=3",argv)
        self.assertIn("RUSTFLAGS=-C debuginfo=0 -C link-arg=-fuse-ld=mold",argv)
        self.assertIn("sha256:"+"7"*64,argv)

    def test_preflight_accepts_adequate_space_without_pruning(self):
        runner = host.Runner()
        with patch.dict(host.CONFIG, {"scheduler": {}}), \
                patch.object(host.shutil, "disk_usage", return_value=type("Usage", (), {"free": host.MIN_SEQUENCE_FREE})()), \
                patch.object(runner, "command") as command:
            self.assertEqual(host.MIN_SEQUENCE_FREE, runner.prepare_build_space())
        command.assert_not_called()

    def test_preflight_rejects_inadequate_space_without_pruning(self):
        runner = host.Runner()
        with patch.dict(host.CONFIG, {"scheduler": {}}), \
                patch.object(host.shutil, "disk_usage", return_value=type("Usage", (), {"free": host.MIN_SEQUENCE_FREE - 1})()), \
                patch.object(runner, "command") as command:
            with self.assertRaisesRegex(ValueError, "needs 5 GiB free"):
                runner.prepare_build_space()
        command.assert_not_called()


    def test_whole_build_uses_protected_disk_floor_at_exact_boundary(self):
        """The JSON floor governs initial admission; no fixed 16 GiB gate remains."""
        runner = host.Runner()
        self.assertEqual(host.MIN_SEQUENCE_FREE, 5 * 1024 ** 3)
        for minimum in (5 * 1024 ** 3, 6 * 1024 ** 3):
            with patch.dict(host.CONFIG, {"scheduler": {"disk_min_free_bytes": minimum}}), \
                    patch.object(host.shutil, "disk_usage", return_value=type("Usage", (), {"free": minimum})()):
                self.assertEqual(runner.prepare_build_space(), minimum)
            with patch.dict(host.CONFIG, {"scheduler": {"disk_min_free_bytes": minimum}}), \
                    patch.object(host.shutil, "disk_usage", return_value=type("Usage", (), {"free": minimum - 1})()):
                with self.assertRaisesRegex(ValueError, f"needs {minimum // (1024 ** 3)} GiB free"):
                    runner.prepare_build_space()


if __name__ == "__main__":
    unittest.main()
