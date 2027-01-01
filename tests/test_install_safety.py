"""Broker install safety (build-service/README.md "Install trial, stacking and automatic rollback").

12-19 incident: task module-stamps-tests' broker install went live before any of its own release stages ran; its UI-test
mount copy wrote into the frozen release's read-only files, so every session's UI stage failed with Errno 13, and the
uncommitted-install refusal then blocked every other install until its owner committed."""
import threading
import importlib.util
import io
import json
import re
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import types
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


lifecycle = module("install_safety_lifecycle", ROOT / "build-service/lifecycle.py")
SETTINGS = lifecycle.install_safety({})
ROOT_USER = os.geteuid() == 0


def blob(files):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w") as archive:
        for name, body in files.items():
            data = body.encode() if isinstance(body, str) else body
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), 0o644
            archive.addfile(info, io.BytesIO(data))
    return stream.getvalue()


# A live release with stamped web modules, as the broker freezes them (release.stamp_web_assets).
LIVE = {"v3/web/index.html": '<script type="module" src="/web/shell/app.js?v=dev"></script>',
        "v3/web/shell/app.js": "import { v } from './version.js';\nexport const app = v;\n",
        "v3/web/shell/version.js": "export const WEB_ASSET_VERSION = 'dev';\nexport const v = 1;\n",
        "v3/web/shell/signed-out.browser.test.mjs": "import test from 'node:test';\n",
        "v3/Cargo.toml": "fixture"}


class TrialTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: lifecycle.remove_tree(self.root))
        self.state = self.root / "jobs"
        job = str(uuid.uuid4())
        (self.state / job).mkdir(parents=True)
        (self.state / job / "candidate.tar").write_bytes(blob(LIVE))
        (self.state / (job + ".json")).write_text(json.dumps({"job_id": job, "isolated": True, "status": "completed", "finished_at": 5}))
        self.code = self.root / "code"
        self.code.mkdir()
        shutil.copy(ROOT / "build-service/release.py", self.code / "release.py")
        self.value = {"state_root": str(self.state), "app_uid": os.getuid(), "app_gid": os.getgid(),
                      "scheduler": {"ui_test_image": "sha256:" + "e" * 64}}

    def trial(self, stages, returncode=0):
        commands = []
        def run(command, **_):
            commands.append(command)
            mount = Path(command[command.index("--mount") + 1].split(",")[1].removeprefix("src="))
            commands.append((mount / "v3/web/shell/app.js").read_text())
            return types.SimpleNamespace(returncode=returncode, stdout="✖ fixture" if returncode else "ok", stderr="")
        with patch.object(lifecycle.subprocess, "run", run):
            report = lifecycle.run_trial(self.code, self.value, SETTINGS, stages, self.root / "scratch")
        return report, commands

    def test_the_trial_writes_no_bytecode_into_the_task_tree(self):
        """12-20: trial stages import the tree's modules; their __pycache__ made buildctl close refuse the tree."""
        source = (ROOT / "build-service/lifecycle.py").read_text()
        self.assertIn('["/usr/bin/python3","-I","-B",str(Path(__file__).resolve()),"trial-run"', source)
        self.assertIn('"PYTHONDONTWRITEBYTECODE":"1"', source)

    def test_stages_follow_the_changed_broker_files(self):
        self.assertEqual(lifecycle.trial_stages(["README.md"]), [])
        self.assertEqual(lifecycle.trial_stages(["ui_publication.py"]), ["startup", "stage_assets", "ui_mount", "deploy_dry_run"])
        self.assertEqual(lifecycle.trial_stages(["executor.py"]), ["startup", "stage_assets", "deploy_dry_run"])
        # Broker code no stage list names (scheduler.py) runs every stage.
        self.assertEqual(lifecycle.trial_stages(["scheduler.py", "README.md"]), list(lifecycle.TRIAL_STAGES))

    def test_settings_merge_reviewed_defaults_with_the_installation(self):
        self.assertEqual(SETTINGS["rollback_min_tasks"], 2)
        self.assertEqual(lifecycle.install_safety({"install_safety": {"rollback_min_tasks": 3}})["rollback_min_tasks"], 3)
        defaults = json.loads((ROOT / "build-service/scheduler-defaults.json").read_text())["install_safety"]
        self.assertEqual(set(defaults), set(lifecycle.SAFETY_DEFAULTS))

    def test_a_passing_trial_freezes_mounts_runs_one_fixture_and_dry_runs_a_deploy(self):
        # The start-up stage needs a whole broker folder (StartupCheckTests); this code folder holds release.py only.
        stages = [s for s in lifecycle.TRIAL_STAGES if s != "startup"]
        report, commands = self.trial(stages)
        self.assertEqual(set(report), set(stages))
        command = commands[0]
        self.assertEqual(command[-1], "/candidate/v3/web/shell/signed-out.browser.test.mjs")
        self.assertIn("sha256:" + "e" * 64, command)
        self.assertIn("--network", command)
        # The fixture saw plain module imports (release.unstamp_web_tree) read from the frozen copy.
        self.assertIn("from './version.js';", commands[1])

    def test_a_failing_fixture_names_the_stage(self):
        with self.assertRaisesRegex(RuntimeError, "^ui_mount: RuntimeError: fixture v3/web/shell/signed-out.browser.test.mjs failed"):
            self.trial(["stage_assets", "ui_mount"], returncode=1)

    @unittest.skipIf(ROOT_USER, "root ignores file modes")
    def test_the_incident_copy_that_writes_into_frozen_files_fails_the_trial(self):
        """The 12-19 mount copy rewrote stamped modules in place; the frozen copy's 0444 files refuse that."""
        text = (self.code / "release.py").read_text()
        broken = text.replace("def _write_copy(path, data):\n", "def _write_copy(path, data):\n    path.write_bytes(data)\n    return\n", 1)
        self.assertNotEqual(text, broken)
        (self.code / "release.py").write_text(broken)
        # The release stamps its imports, so the mount copy has something to unstamp.
        with self.assertRaisesRegex(RuntimeError, "^ui_mount: PermissionError"):
            self.trial(["stage_assets", "ui_mount"])

    def test_no_live_release_archive_is_a_stage_assets_failure(self):
        shutil.rmtree(self.state)
        self.state.mkdir()
        with self.assertRaisesRegex(RuntimeError, "^stage_assets: RuntimeError: no live release source archive"):
            self.trial(["stage_assets"])


class QueueAndSessionTests(unittest.TestCase):
    def test_a_peek_at_the_install_queue_changes_nothing(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        tasks = {"a": ("task-a", "open"), "b": ("task-b", "open")}
        self.assertIsNone(lifecycle.install_turn(root, "a", tasks, 100.0, 900, blocked=True))
        line = (root / lifecycle.INSTALL_QUEUE).read_text()
        ahead = lifecycle.install_turn(root, "b", tasks, 101.0, 900, peek=True)
        self.assertEqual((ahead["task_id"], ahead["position"]), ("task-a", 2))
        self.assertEqual((root / lifecycle.INSTALL_QUEUE).read_text(), line)

    def test_holders_are_named_with_the_session_from_the_task_summary(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        (root / "coordination").mkdir()
        (root / "coordination/items.json").write_text(json.dumps({
            "t1": {"task_id": "task-a", "summary": "Fix it [origin=claude-code; session=Agent tools cleanup; session_id=x]"},
            "t2": {"task_id": "task-b", "provenance": {"session_name": "Chat form tool"}, "summary": "[session=ignored]"},
            "t3": {"task_id": "task-c", "summary": "no provenance"}}))
        self.assertEqual(lifecycle.task_sessions(root), {"t1": "Agent tools cleanup", "t2": "Chat form tool", "t3": None})
        holder = {"file": "host.py", "tree": "t1", "task_id": "task-a", "status": "open", "session": "Agent tools cleanup"}
        self.assertEqual(lifecycle.describe_holder(holder), "host.py=task task-a (open, session Agent tools cleanup)")

    def test_a_same_lines_holder_makes_the_trial_wait_before_anything_drains(self):
        source = (ROOT / "build-service/lifecycle.py").read_text()
        trial = source[source.index("\ndef trial(args):"):source.index("\nROLLBACK_REQUEST")]
        # The queue and the holders are checked before the stages run; an open holder means wait, anything else refuses.
        self.assertLess(trial.index("except StackConflict"), trial.index("ensure_trial("))
        self.assertLess(trial.index("peek=True"), trial.index("ensure_trial("))
        self.assertIn('h.get("status") in ("open","releasing")', trial)
        self.assertEqual(lifecycle.TRIAL_WAIT, 75)

    def test_an_install_that_waits_for_a_holder_is_not_recorded_as_refused(self):
        """#611: the event ended the task's release-when-live order although the install went live later."""
        tree = "a" * 64
        args = types.SimpleNamespace(install_tree=tree, config="/config", allow_stale_tree=False)
        value = {"state_root": "/state", "service_dir": "/installed", "checkout_root": "/checkout", "install_root": "/install"}
        for status, waits in (("open", True), ("abandoned", False)):
            holder = {"file": "host.py", "tree": "b" * 64, "task_id": "task-b", "status": status, "session": "B"}
            events = []
            with patch.object(lifecycle.os, "geteuid", return_value=0), patch.object(lifecycle.cfg, "load", return_value=value), \
                    patch.object(lifecycle, "task_states", return_value={}), \
                    patch.object(lifecycle, "audit_gate", return_value={"decision": "allow", "reason": ""}), \
                    patch.object(lifecycle, "install_conflict", return_value={"stale": [holder], "replaced": []}), \
                    patch.object(lifecycle, "merge_holders", return_value=[holder]), patch.object(lifecycle, "secure_dirs"), \
                    patch.object(lifecycle, "base_refusals", return_value=[]), \
                    patch.object(lifecycle.os, "chmod"), patch.object(lifecycle, "install_turn", return_value=[]), \
                    patch.object(lifecycle, "steward_spool", lambda root, kind, detail: events.append((kind, detail["tree"]))):
                if waits:
                    self.assertIn("task task-b", lifecycle.trial(args)["waiting"])
                else:
                    with self.assertRaises(lifecycle.StackConflict):
                        lifecycle.trial(args)
            self.assertEqual(events, [] if waits else [("install_refused", tree)])


class DecisionParkTests(unittest.TestCase):
    """Item 5: a release paused on a UI-test decision gives up its place after decision_hold_seconds."""
    HOLD = SETTINGS["decision_hold_seconds"]


    def test_only_a_broker_that_is_down_lets_an_unjudged_install_go_on(self):
        source = (ROOT / "build-service/lifecycle.py").read_text()
        trial = source[source.index("\ndef trial(args):"):source.index("\nROLLBACK_REQUEST")]
        self.assertLess(trial.index("audit_gate("), trial.index("install_turn("))
        value, notes = {"checkout_root": str(ROOT), "service_dir": "/nowhere"}, []
        def gate(code=0, out="", error=None, task="task-1"):
            result = types.SimpleNamespace(returncode=code, stdout=out, stderr="no open task has that task_id")
            with patch.object(lifecycle.subprocess, "run", return_value=result, side_effect=error), \
                    patch.object(lifecycle, "board_note", lambda _v, _t, text, passive=False: notes.append(text)):
                return lifecycle.audit_gate(value, "/config", task)
        refused = gate(1)
        self.assertEqual(refused["decision"], "revise")
        self.assertIn("no open task", refused["reason"])
        for out in ("not json", "[]", "{}"):
            self.assertEqual(gate(0, out)["decision"], "revise", out)
        self.assertEqual(gate(error=lifecycle.subprocess.TimeoutExpired("buildctl", 1))["decision"], "hold")
        self.assertEqual(gate(task=None)["decision"], "hold")
        self.assertEqual(gate(0, '{"decision": "hold", "reason": "judging"}')["decision"], "hold")
        self.assertEqual(notes, [])
        down = gate(0, '{"decision": "unreachable"}')
        self.assertEqual((down["decision"], len(notes)), ("allow", 1))
        self.assertIn("not audited", down["reason"])

    def test_the_gate_command_tells_a_broker_that_is_down_from_one_that_is_busy_or_refuses(self):
        import contextlib
        buildctl = module("install_safety_buildctl", ROOT / "build-service/buildctl.py")
        args = types.SimpleNamespace(install_gate=True, task_id="task-1")
        def ask(*answers):
            queue = list(answers)
            def request(*_):
                answer = queue.pop(0) if len(queue) > 1 else queue[0]
                if isinstance(answer, Exception):
                    raise answer
                return answer
            with contextlib.redirect_stdout(io.StringIO()) as out:
                buildctl.audit_command(args, request, pause=lambda _s: None)
            return json.loads(out.getvalue())["decision"]
        self.assertEqual(ask(ConnectionRefusedError()), "unreachable")
        self.assertEqual(ask(ConnectionRefusedError(), {"decision": "hold"}), "hold")  # it was only restarting
        for busy in (buildctl.BrokerUnresponsive("75s"), buildctl.BrokerRestarting("closed"), TimeoutError()):
            self.assertEqual(ask(busy), "hold")
        with self.assertRaises(RuntimeError):
            ask(RuntimeError("no open task"))

    def paused(self, at, **extra):
        return {"status": "needs_decision", "phase": "awaiting_ui_test_decision", "operation": "ui_deploy",
                "ui_test_failure": {"at": at}, "created_at": at - 500, **extra}

    def test_a_paused_release_holds_installs_only_for_its_hold_time(self):
        self.assertEqual(self.HOLD, 300)
        job = self.paused(1000.0)
        self.assertTrue(lifecycle.holds_install(job, 1000.0 + self.HOLD - 1, self.HOLD))
        self.assertFalse(lifecycle.holds_install(job, 1000.0 + self.HOLD, self.HOLD))
        self.assertFalse(lifecycle.decision_parked(job, 1000.0 + self.HOLD - 1, self.HOLD))
        # One whose deployment effects started always holds; running release work always holds.
        self.assertTrue(lifecycle.holds_install(self.paused(1000.0, effects_started=True), 10 ** 9, self.HOLD))
        self.assertTrue(lifecycle.holds_install({"status": "running", "operation": "ui_deploy"}, 10 ** 9, self.HOLD))
        # A synchronization decision times from when it paused.
        sync = {"status": "needs_decision", "phase": "checking_checkout", "synchronization_at": 50.0}
        self.assertTrue(lifecycle.decision_parked(sync, 50.0 + self.HOLD, self.HOLD))

    def test_queue_views_drop_a_parked_release_and_it_keeps_its_first_place(self):
        source = (ROOT / "build-service/host.py").read_text()
        self.assertIn("and (value is job or not self._decision_parked(value))", source)
        self.assertIn("and not self._decision_parked(peer)", source)
        # Deciding requeues it with its original created_at (the accept path never resets it).
        accept = source[source.index("Same durable requeue as a synchronization"):][:600]
        self.assertNotIn("created_at", accept)


class InstallQueueFileTests(unittest.TestCase):
    def test_an_abandoned_task_leaves_the_queue_and_the_next_turn_starts(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        tasks = {"a": ("task-a", "open"), "b": ("task-b", "open")}
        lifecycle.install_turn(root, "a", tasks, 100.0, 900, blocked=True)
        lifecycle.install_turn(root, "b", tasks, 101.0, 900, blocked=True)
        path = root / lifecycle.INSTALL_QUEUE
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertTrue(lifecycle.leave_install_queue(root, "a"))
        line = json.loads(path.read_text())
        self.assertEqual([e["tree"] for e in line], ["b"])
        self.assertGreater(line[0]["front_since"], 101.0)
        self.assertFalse(lifecycle.leave_install_queue(root, "a"))
        source = (ROOT / "build-service/host.py").read_text()
        self.assertIn('self._lifecycle().leave_install_queue(self.state, item.get("key") or "")', source)

    def test_every_abandon_route_leaves_the_install_queue(self):
        """The sync-decision cancel and the ownership transfer marked tasks abandoned without leaving the queue;
        every route now goes through mark_abandoned, which does."""
        import types
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        tasks = {"a": ("task-a", "open"), "b": ("task-b", "open")}
        lifecycle.install_turn(root, "a", tasks, 100.0, 900, blocked=True)
        lifecycle.install_turn(root, "b", tasks, 101.0, 900, blocked=True)
        host = module("install_safety_host", ROOT / "build-service/host.py")
        broker = types.SimpleNamespace(state=root, _save_work=lambda: None, _lifecycle=lambda: lifecycle)
        item = {"key": "a", "status": "open"}
        host.Broker.mark_abandoned(broker, item)
        self.assertEqual(item["status"], "abandoned")
        self.assertEqual([e["tree"] for e in json.loads((root / lifecycle.INSTALL_QUEUE).read_text())], ["b"])
        hostsrc = (ROOT / "build-service/host.py").read_text()
        schedsrc = (ROOT / "build-service/scheduler.py").read_text()
        self.assertEqual(hostsrc.count('item.update(status="abandoned"'), 1)
        self.assertNotIn('item["status"]="abandoned"', schedsrc)


class StackingTests(unittest.TestCase):
    def layout(self, base, tree):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        folder = root / ("%064x" % uuid.uuid4().int)
        (folder / "v3/build-service").mkdir(parents=True)
        with tarfile.open(folder / "baseline.tar", "w") as archive:
            for name, body in base.items():
                info = tarfile.TarInfo("v3/build-service/" + name)
                info.size = len(body)
                archive.addfile(info, io.BytesIO(body))
        for name, body in tree.items():
            (folder / "v3/build-service" / name).write_bytes(body)
        return folder

    def test_a_second_install_merges_the_first_tasks_uncommitted_bytes(self):
        base = {"host.py": b"one\ntwo\nthree\nfour\nfive\n"}
        installed = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, installed)
        (installed / "host.py").write_bytes(b"one\nfrom A\ntwo\nthree\nfour\nfive\n")
        b = self.layout(base, {"host.py": b"one\ntwo\nthree\nfour\nfive\nfrom B\n"})
        merged = installed.parent / (installed.name + "-merged")
        self.addCleanup(shutil.rmtree, merged, True)
        self.assertEqual(lifecycle.merge_holders(b, installed, [{"file": "host.py"}], merged), [])
        self.assertEqual((merged / "host.py").read_bytes(), b"one\nfrom A\ntwo\nthree\nfour\nfive\nfrom B\n")
        # The same lines changed by both refuse; the first task's bytes are never dropped silently.
        (installed / "host.py").write_bytes(b"one\ntwo\nthree\nfour\nfive\nfrom A\n")
        self.assertEqual(lifecycle.merge_holders(b, installed, [{"file": "host.py"}], merged), [{"file": "host.py"}])

    def test_a_stacked_install_keeps_its_merged_tasks_bytes_alive(self):
        """B stacked on A; B's release committed while A is still open: a third tree must not drop A's lines."""
        base = {"host.py": b"one\n"}
        b = self.layout(base, {"host.py": b"one\nfrom A\nfrom B\n"})
        install_root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, install_root)
        a_tree = "a" * 64
        lifecycle.record_lineage(install_root, b, "r2", merged_trees=[a_tree])
        lineage = lifecycle.read_lineage(install_root)
        self.assertEqual(lineage[-1]["merged_trees"], [a_tree])
        release = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, release)
        (release / "host.py").write_bytes(b"one\nfrom A\nfrom B\n")
        c = self.layout(base, {"host.py": b"one\nfrom C\n"})
        report = {}
        tasks = {b.name: ("task-b", "closed"), a_tree: ("task-a", "open")}
        self.assertEqual(lifecycle.stale_tree(c, release, lineage=lineage, tasks=tasks, report=report), ["host.py"])
        self.assertEqual(report["holders"]["host.py"]["task_id"], "task-a")
        self.assertEqual(lifecycle.stacked_trees([{"tree": b.name}], lineage), sorted([a_tree, b.name]))
        # Once A is closed too, the bytes are committed or dead and C replaces them.
        tasks[a_tree] = ("task-a", "closed")
        self.assertEqual(lifecycle.stale_tree(c, release, lineage=lineage, tasks=tasks), [])

    def test_the_trial_folders_belong_to_the_account_that_runs_the_stages(self):
        """12-19: the first real trial failed with Errno 13: root made coordination/install-trials and only chowned its child."""
        source = (ROOT / "build-service/lifecycle.py").read_text()
        ensure = source[source.index("\ndef ensure_trial("):source.index("\ndef tree_base(")]
        self.assertIn("os.chown(trials,account.pw_uid,account.pw_gid)", ensure)
        self.assertLess(ensure.index("os.chown(trials"), ensure.index("os.chown(scratch"))
        self.assertIn("lines[-1][:600]", ensure)

    def test_the_old_refusal_is_gone_and_install_merges(self):
        source = (ROOT / "build-service/lifecycle.py").read_text()
        self.assertNotIn("foreign_refusal", source)
        self.assertIn("merged=stack(value,tree_dir,installed,conflict[\"stale\"])", source)
        self.assertIn("ensure_trial(value,reviewed,tree_dir", source)
        # #611: during the install itself the same conflict is final, so there it is recorded as refused.
        after = source[source.index("merged=stack(value,tree_dir,installed,conflict[\"stale\"])"):]
        self.assertLess(after.index("conflict_refused(value,args.install_tree,error.holders)"), after.index("blocked=True,check_seconds=check_seconds);raise"))


def release_job(task, operation="build_deploy", status="failed", phase="frontend_tests", at=1000.0, reason="", history=("frontend_tests",)):
    return {"job_id": str(uuid.uuid4()), "task_id": task, "operation": operation, "status": status, "phase": phase,
            "created_at": at - 50, "started_at": at - 40, "finished_at": at, "reason": reason,
            "phase_history": [{"phase": p, "at": at - 30} for p in history]}


class RollbackTests(unittest.TestCase):
    INSTALL = 10000.0
    ERRNO = "PermissionError: [Errno 13] Permission denied: '/home/ar/webagent-dev3/build-jobs/ui-test-mounts/tmp%s/v3/web/x.js'"

    def due(self, jobs, owner=("task-x", "releasing"), now=None):
        lineage = [{"release": "r0", "tree": "t0", "at": 1.0}, {"release": "r1", "tree": "tx", "at": self.INSTALL}]
        return lifecycle.rollback_due(jobs, lineage, "r1", now or self.INSTALL + 600, SETTINGS, {"tx": owner})

    def test_two_tasks_failing_the_same_new_way_after_an_install_revert_it(self):
        passed = release_job("task-p", status="completed", phase="finished", at=self.INSTALL - 100)
        jobs = [passed, release_job("task-a", at=self.INSTALL + 100, reason=self.ERRNO % "ab12"),
                release_job("task-b", operation="build_deploy", at=self.INSTALL + 200, reason=self.ERRNO % "cd34")]
        due = self.due(jobs)
        self.assertEqual((due["kind"], due["stage"], due["tasks"], due["task"]), ("cross_task", "frontend_tests", ["task-a", "task-b"], "task-x"))
        self.assertEqual(due["passed_before"], passed["job_id"])
        # One task twice is not two tasks.
        self.assertIsNone(self.due([passed, release_job("task-a", at=self.INSTALL + 100, reason=self.ERRNO % "1"),
                                    release_job("task-a", at=self.INSTALL + 200, reason=self.ERRNO % "2")]))

    def test_task_caused_failures_differ_and_old_failures_are_not_new(self):
        passed = release_job("task-p", status="completed", phase="finished", at=self.INSTALL - 100)
        a = release_job("task-a", at=self.INSTALL + 100, reason="fixed command failed:\n✖ chat panel shows the composer")
        b = release_job("task-b", at=self.INSTALL + 200, reason="fixed command failed:\n✖ sidebar keeps its width")
        self.assertIsNone(self.due([passed, a, b]))
        # The same failure already seen before the install (published source broke) is not the broker's.
        before = release_job("task-c", at=self.INSTALL - 50, reason=self.ERRNO % "zz")
        jobs = [passed, before, release_job("task-a", at=self.INSTALL + 100, reason=self.ERRNO % "1"),
                release_job("task-b", at=self.INSTALL + 200, reason=self.ERRNO % "2")]
        self.assertIsNone(self.due(jobs))

    def test_a_stage_that_never_passed_under_the_previous_broker_proves_nothing(self):
        failing_before = release_job("task-p", at=self.INSTALL - 100, reason="other error")
        jobs = [failing_before, release_job("task-a", at=self.INSTALL + 100, reason=self.ERRNO % "1"),
                release_job("task-b", at=self.INSTALL + 200, reason=self.ERRNO % "2")]
        self.assertIsNone(self.due(jobs))
        # Admission and checks are not release stages.
        jobs = [release_job("task-p", status="completed", phase="finished", at=self.INSTALL - 100, history=("admission_failed",)),
                release_job("task-a", phase="admission_failed", at=self.INSTALL + 100, reason="source conflict: a"),
                release_job("task-b", phase="admission_failed", at=self.INSTALL + 200, reason="source conflict: b")]
        self.assertIsNone(self.due(jobs))

    def test_a_ui_test_decision_counts_as_a_frontend_failure(self):
        passed = release_job("task-p", status="completed", phase="finished", at=self.INSTALL - 100)
        paused = [dict(release_job(t, status="needs_decision", phase="awaiting_ui_test_decision", at=self.INSTALL + 100 * i),
                       ui_test_failure={"at": self.INSTALL + 100 * i, "output_tail": "TypeError: x is not a function"}) for i, t in ((1, "task-a"), (2, "task-b"))]
        self.assertEqual(self.due([passed, *paused])["stage"], "frontend_tests")

    def test_the_installing_tasks_own_release_decides(self):
        def own(status, effects=True, **extra):
            return {**release_job("task-x", operation="host_service_deploy", status=status, phase="finished", at=self.INSTALL + 100),
                    **({"effects_started": True} if effects else {}), **extra}
        self.assertEqual(self.due([own("failed")])["kind"], "own_release")
        self.assertIn("cancelled", self.due([own("cancelled")])["why"])
        # Its broker test gate failing judges the installed bytes even though nothing was published yet.
        self.assertEqual(self.due([own("failed", effects=False, python_test_result={"status": "failed"})])["kind"], "own_release")
        # 12-20 cf27852c: a release ended before any effect for another reason (a parallel release at admission, its
        # owner's cancel) proves nothing about the install: it stays for a retry until the unreleased limit.
        for status in ("failed", "cancelled"):
            early = own(status, effects=False, python_test_result={"status": "passed"})
            self.assertIsNone(self.due([early], now=self.INSTALL + SETTINGS["unreleased_limit_seconds"] - 1))
            self.assertIn("no release", self.due([early], now=self.INSTALL + SETTINGS["unreleased_limit_seconds"])["why"])
        self.assertIsNone(self.due([own("queued")], now=self.INSTALL + 10 ** 6))
        self.assertIsNone(self.due([own("completed")], owner=("task-x", "closed")))
        self.assertIn("abandoned", self.due([], owner=("task-x", "abandoned"))["why"])
        # Unreleased: nothing within the limit.
        self.assertIsNone(self.due([], owner=("task-x", "open"), now=self.INSTALL + SETTINGS["unreleased_limit_seconds"] - 1))
        self.assertIn("no release", self.due([], owner=("task-x", "open"), now=self.INSTALL + SETTINGS["unreleased_limit_seconds"])["why"])
        # A failure before this install belongs to an earlier attempt.
        early = release_job("task-x", operation="host_service_deploy", status="failed", at=self.INSTALL - 10)
        self.assertIsNone(self.due([early], owner=("task-x", "open")))

    def test_an_install_below_a_stacked_one_is_still_watched(self):
        """Review 12-20 #2: once B stacked on A, A's failure was never reverted, and after B's revert A was unwatched."""
        lineage = [{"release": "r1", "tree": "tx", "at": self.INSTALL, "previous": "r0"},
                   {"release": "r2", "tree": "ty", "at": self.INSTALL + 1, "previous": "r1"}]
        own = {**release_job("task-x", operation="host_service_deploy", status="failed", at=self.INSTALL + 100), "effects_started": True}
        tasks = {"tx": ("task-x", "releasing"), "ty": ("task-y", "open")}
        due = lifecycle.rollback_due([own], lineage, "r2", self.INSTALL + 200, SETTINGS, tasks)
        # The running install (task-y's) goes first; task-x is named as the cause and both are advised.
        self.assertEqual((due["release"], due["task"], due["cause_task"]), ("r2", "task-y", "task-x"))
        self.assertEqual(set(due["advice"]), {"task-x", "task-y"})
        # After that revert task-x's own install is running and is due itself.
        due = lifecycle.rollback_due([own], lineage, "r1", self.INSTALL + 200, SETTINGS, tasks)
        self.assertEqual((due["release"], due["task"], due["cause_task"]), ("r1", "task-x", "task-x"))
        self.assertIsNone(lifecycle.rollback_due([own], lineage[:1], "r0", self.INSTALL + 200, SETTINGS, tasks))

    def test_the_chain_follows_the_release_each_install_went_over(self):
        lineage = [{"release": "r1", "tree": "ta", "previous": "r0"}, {"release": "r2", "tree": "tx", "previous": "r1"},
                   {"release": "r3", "tree": "tb", "previous": "r1"}]
        tasks = {"ta": ("task-a", "open"), "tx": ("task-x", "open"), "tb": ("task-b", "releasing")}
        # r2 was reverted and r3 installed over r1: the chain skips the reverted install.
        self.assertEqual([o[0] for _, o in lifecycle.install_chain(lineage, "r3", tasks)], ["task-a", "task-b"])
        # A committed install ends the chain: nothing below it can be reverted any more.
        self.assertEqual([o[0] for _, o in lifecycle.install_chain(lineage, "r3", {**tasks, "ta": ("task-a", "closed")})], ["task-b"])
        self.assertEqual(lifecycle.install_chain(lineage, "r9", tasks), [])

    def test_a_committed_install_is_never_reverted_for_other_tasks_failures(self):
        """Review 12-20 #5: the cross-task rule fired after the install's own release had committed."""
        passed = release_job("task-p", status="completed", phase="finished", at=self.INSTALL - 100)
        jobs = [passed, release_job("task-a", at=self.INSTALL + 100, reason=self.ERRNO % "1"),
                release_job("task-b", at=self.INSTALL + 200, reason=self.ERRNO % "2")]
        self.assertEqual(self.due(jobs)["kind"], "cross_task")
        self.assertIsNone(self.due(jobs, owner=("task-x", "closed")))

    def test_signatures_drop_paths_ids_and_numbers(self):
        self.assertEqual(lifecycle.failure_signature(self.ERRNO % "ab12cd34ef"), lifecycle.failure_signature(self.ERRNO % "0099"))
        self.assertEqual(lifecycle.failure_signature("Traceback\n  File x\nPermissionError: [Errno 13] Permission denied: '/a/b'"),
                         "PermissionError: [Errno #] Permission denied: <q>")
        self.assertEqual(lifecycle.failure_signature(None), "")


class BrokerSideTests(unittest.TestCase):
    """host.py: the stacked byte check, the revert request and the queue front."""
    @classmethod
    def setUpClass(cls):
        import sys
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import test_admin_build as fixtures
        cls.host = fixtures.host

    def test_installed_bytes_that_carry_the_candidates_change_pass(self):
        checkout = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, checkout)
        (checkout / "build-service").mkdir()
        (checkout / "build-service/host.py").write_bytes(b"one\ntwo\nthree\nfour\n")
        with patch.dict(self.host.CONFIG, {"checkout_root": str(checkout)}):
            carries = self.host.Broker._stacked_carries
            stacked = b"one\nfrom A\ntwo\nthree\nfour\nfrom B\n"
            self.assertTrue(carries("host.py", b"one\ntwo\nthree\nfour\nfrom B\n", stacked))
            self.assertTrue(carries("host.py", b"one\nfrom A\ntwo\nthree\nfour\n", stacked))
            # A change the installed broker does not run is still refused.
            self.assertFalse(carries("host.py", b"one\ntwo\nthree\nfour\nfrom C\n", stacked))
            self.assertFalse(carries("host.py", b"one\ntwo\nthree\nfour\nfrom B\n", b"one\ntwo\nthree\nfour\n"))

    def test_the_watcher_asks_once_and_notes_the_tasks(self):
        import threading
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        (root / "coordination").mkdir()
        install_root = root / "install"
        install_root.mkdir()
        (install_root / "install-lineage.json").write_text(json.dumps([{"release": "r1", "tree": "tx", "at": 1000.0}]))
        notes = []
        broker = types.SimpleNamespace(lock=threading.Lock(), state=root, work={"tx": {"task_id": "task-x", "status": "open"}},
                                       jobs={"j": {**release_job("task-x", operation="host_service_deploy", status="failed", at=1100.0), "effects_started": True}},
                                       scheduler=types.SimpleNamespace(board=types.SimpleNamespace(call=notes.append)),
                                       _lifecycle=lambda: lifecycle)
        broker._install_tasks = types.MethodType(self.host.Broker._install_tasks, broker)
        with patch.dict(self.host.CONFIG, {"install_root": str(install_root), "service_dir": "/releases/r1"}):
            self.host.Broker._install_watch(broker)
            request = json.loads((root / lifecycle.ROLLBACK_REQUEST).read_text())
            self.assertEqual((request["release"], request["task"], request["kind"]), ("r1", "task-x", "own_release"))
            self.assertEqual([n["to_task"] for n in notes], ["task-x"])
            self.host.Broker._install_watch(broker)
            self.assertEqual(len(notes), 1)
            # Review 12-20 #3: the helper answered (here: it could not revert) and archived the request; the broker
            # never asks again for this running release, so no new request and no new notes every minute.
            done = {"request": request, "outcome": {"reverted": False, "why": "no supervised broker_install installed the running broker"}}
            (root / lifecycle.ROLLBACK_REQUEST).rename(root / "coordination" / lifecycle.ROLLBACK_DONE)
            (root / "coordination" / lifecycle.ROLLBACK_DONE).write_text(json.dumps(done))
            self.host.Broker._install_watch(broker)
            self.assertFalse((root / lifecycle.ROLLBACK_REQUEST).exists())
            self.assertEqual(len(notes), 1)
        with patch.dict(self.host.CONFIG, {"install_root": str(install_root), "service_dir": "/releases/r0"}):
            self.host.Broker._install_watch(broker)
            self.assertFalse((root / lifecycle.ROLLBACK_REQUEST).exists())
        # #789: the same broker files installed again (same release id, later install) whose own release fails again
        # is a new install: it is asked for again, not taken as answered by the earlier revert.
        (install_root / "install-lineage.json").write_text(json.dumps([{"release": "r1", "tree": "tx", "at": 2000.0}]))
        broker.jobs["j2"] = {**release_job("task-x", operation="host_service_deploy", status="failed", at=2100.0), "effects_started": True}
        with patch.dict(self.host.CONFIG, {"install_root": str(install_root), "service_dir": "/releases/r1"}):
            self.host.Broker._install_watch(broker)
            request = json.loads((root / lifecycle.ROLLBACK_REQUEST).read_text())
            self.assertEqual((request["release"], request["installed_at"]), ("r1", 2000.0))
            self.assertEqual(len(notes), 2)

    def test_an_undo_puts_running_checks_back_in_the_queue_instead_of_waiting_for_them(self):
        """12-27: the undo of needless-wakes stood 20 min behind one running check, and the whole queue with it."""
        self.assertIn('REVERT_LABEL = "%s"' % self.host.scheduler_module.ownership.UNDO_DRAIN, (ROOT / "build-service/host_helper.py").read_text())
        notes = []
        check = lambda n, **extra: {"job_id": n * 8, "operation": "check", "status": "running", "task_id": "task-" + n, **extra}
        jobs = {j["job_id"]: j for j in (check("a"), check("b", status="queued"), check("c", cancel_request=True), check("d", operation="build_deploy"))}
        state = {"drained": True, "task_id": "task-x"}
        free = self.freeing(jobs, state, notes)
        with patch.object(self.host, "broker_log"):
            self.assertEqual(free(), [])  # an ordinary install waits for running checks, as before
            state["task_id"] = "broker-auto-revert"
            self.assertEqual(free(), [])  # the undo waits for the running release anyway: the checks may use that time
            jobs["d" * 8]["status"] = "completed"
            self.assertEqual(free(), ["a" * 8])
            self.assertEqual(free(), [])  # it is stopping already
            state["drained"] = False
            self.assertEqual(free(), [])
        self.assertTrue(free.broker.job_cancellations["a" * 8].is_set())
        self.assertEqual((jobs["a" * 8]["preempt_requeue"]["by"], list(free.broker.job_cancellations)), ("undo", ["a" * 8]))
        self.assertEqual([n["to_task"] for n in notes], ["task-a"])
        self.assertIn("broker install is being undone", notes[0]["text"])

    def freeing(self, jobs, state, notes, hold=None):
        import functools, threading
        broker = types.SimpleNamespace(lock=threading.RLock(), jobs=jobs, job_cancellations={}, _maintenance=lambda: state, _save=lambda job: None,
                                       _install_hold=lambda: hold, resources=types.SimpleNamespace(stopped_need=lambda job_id: None),
                                       scheduler=types.SimpleNamespace(board=types.SimpleNamespace(call=notes.append)))
        broker._preempt_checks = types.MethodType(self.host.Broker._preempt_checks, broker)
        free = functools.partial(self.host.Broker._install_frees_checks, broker)
        free.broker = broker
        return free

    def test_checks_that_only_just_began_make_way_for_a_waiting_install(self):
        """12-27: two checks started 1:42 before needless-wakes asked for a gap held its install and the queue for 15 min."""
        now = time.time()
        def outcome(hold="task-x", **extra):
            jobs = {n: {"job_id": n, "operation": "check", "status": "running", "task_id": "task-" + n, "started_at": now - 100} for n in ("aaaaaaaa", "bbbbbbbb")}
            jobs["release"] = {"job_id": "release", "operation": "ui_deploy", "status": "running", "task_id": "task-r", "started_at": now - 200}
            jobs["ahead"] = {"job_id": "ahead", "operation": "check", "check_task": "compile_ahead", "status": "running", "started_at": now - 900}
            jobs["bbbbbbbb"].update(extra)
            notes = []
            with patch.object(self.host, "broker_log"):
                stopped = self.freeing(jobs, {"drained": False, "held": True, "task_id": hold}, notes, hold)()
            self.assertEqual([jobs[n]["preempt_requeue"]["by"] for n in stopped], ["install"] * len(stopped))
            self.assertEqual(len(notes), len(stopped))
            return stopped
        self.assertEqual(outcome(), ["aaaaaaaa", "bbbbbbbb"])  # beside a release too: once it ends they would no longer be new
        self.assertEqual(outcome(claim_free=True), ["aaaaaaaa"])  # a dependency refresh cannot be queued again
        self.assertEqual(outcome(started_at=now - 301), [])  # an older one keeps the install waiting anyway
        self.assertEqual(outcome(task_id="task-x"), [])  # the install's own check would start again at once
        self.assertEqual(outcome(hold=None), [])

    def test_queued_behind_lists_only_what_starts_first(self):
        """12-20 032cee7c: a broker install's release was shown queued behind older jobs it starts before."""
        order = self.host.Broker._start_order
        build = {"operation": "build_deploy", "task_id": "task-b", "created_at": 1.0}
        release = {"operation": "host_service_deploy", "task_id": "task-x", "created_at": 2.0}
        self.assertLess(order(release, {"task-x"}), order(build, {"task-x"}))
        self.assertLess(order(build, set()), order(release, set()))
        source = (ROOT / "build-service/host.py").read_text()
        self.assertIn('self._start_order(other, first) < mine', source)
        self.assertIn("key=lambda value: self._start_order(value, first)", source)

    def test_every_uncommitted_install_of_the_chain_goes_first_oldest_first(self):
        source = (ROOT / "build-service/host.py").read_text()
        # 12-21: an install owner's release of any kind goes first (group C's plugin_deploy got no priority).
        self.assertIn('not (value.get("operation") in RELEASE_OPERATIONS and value.get("task_id") in first)', source)
        self.assertIn("waits for the release of the broker install it went over", source)
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        (root / "install-lineage.json").write_text(json.dumps([{"release": "r1", "tree": "ta", "at": 1.0, "previous": "r0"},
                                                               {"release": "r2", "tree": "tx", "at": 2.0, "previous": "r1"}]))
        def broker(work):
            value = types.SimpleNamespace(work=work, jobs={}, _lifecycle=lambda: lifecycle)
            value._install_tasks = types.MethodType(self.host.Broker._install_tasks, value)
            return value
        work = {"tx": {"task_id": "task-x", "status": "open"}, "ta": {"task_id": "task-a", "status": "open"}}
        with patch.dict(self.host.CONFIG, {"install_root": str(root), "service_dir": "/releases/r2"}):
            self.assertEqual(self.host.Broker._install_owner(broker(work)), ("task-a", "task-x"))
        # Review 12-20 #2: after task-x's install is reverted, task-a's is still watched and still goes first.
        with patch.dict(self.host.CONFIG, {"install_root": str(root), "service_dir": "/releases/r1"}):
            self.assertEqual(self.host.Broker._install_owner(broker(work)), ("task-a",))
        with patch.dict(self.host.CONFIG, {"install_root": str(root), "service_dir": "/releases/r0"}):
            self.assertEqual(self.host.Broker._install_owner(broker(work)), ())



class FrontCheckTests(unittest.TestCase):
    """Install queue step 1 (12-23): the front install keeps its place while the broker tests run on its exact bytes."""
    LIMIT = SETTINGS["front_check_timeout_seconds"]

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, self.root)
        self.state = self.root / "jobs"
        (self.state / "coordination").mkdir(parents=True)
        self.tasks = {"a": ("task-a", "open"), "b": ("task-b", "open")}
        self.value = {"state_root": str(self.state), "install_root": str(self.root / "install"), "runtime_root": str(self.root / "run"),
                      "service_dir": str(self.root / "installed")}
        mkdir = lambda path: Path(path).mkdir(parents=True, exist_ok=True)
        self.enterContext(patch.object(lifecycle, "secure_dirs", mkdir))
        self.notes = []
        self.enterContext(patch.object(lifecycle, "board_note", lambda value, task, text, passive=False: self.notes.append((task, text))))

    def tree(self, name="a", changed=b"x = 2\n", test=None):
        folder = self.root / "trees" / name
        (folder / "v3/build-service").mkdir(parents=True)
        (folder / "v3/tests").mkdir(parents=True)
        old_test = b'lifecycle = load("build-service/lifecycle.py")\n'
        with tarfile.open(folder / "baseline.tar", "w") as archive:
            for member, body in (("v3/build-service/lifecycle.py", b"x = 1\n"), ("v3/tests/test_life.py", old_test)):
                info = tarfile.TarInfo(member)
                info.size = len(body)
                archive.addfile(info, io.BytesIO(body))
        (folder / "v3/build-service/lifecycle.py").write_bytes(changed)
        (folder / "v3/tests/test_life.py").write_bytes(test or old_test)
        (folder / "v3/tests/test_other.py").write_text("import json\n")
        return folder

    def queue(self):
        return json.loads((self.state / lifecycle.INSTALL_QUEUE).read_text())

    def two_waiting(self):
        lifecycle.install_turn(self.state, "a", self.tasks, 100.0, 900, blocked=True)
        lifecycle.install_turn(self.state, "b", self.tasks, 101.0, 900, blocked=True)

    def test_the_front_keeps_its_place_while_its_check_runs_and_the_pause_is_credited(self):
        self.two_waiting()
        self.assertTrue(lifecycle.front_check_mark(self.state, "a", 200.0, True))
        # Far past the 15-minute front limit, but the check is still inside its own limit: b waits.
        ahead = lifecycle.install_turn(self.state, "b", self.tasks, 1300.0, 900, check_seconds=self.LIMIT)
        self.assertEqual(ahead["task_id"], "task-a")
        lifecycle.front_check_mark(self.state, "a", 1400.0, False)
        line = self.queue()
        self.assertNotIn("checking_since", line[0])
        self.assertEqual(line[0]["front_since"], 100.0 + 1200.0)

    def test_a_hung_check_or_a_restart_mid_turn_cannot_hold_the_line(self):
        self.two_waiting()
        lifecycle.front_check_mark(self.state, "a", 200.0, True)
        # The check (or the broker that ran it) is gone: past its upper limit the front timeout applies again.
        self.assertIsNone(lifecycle.install_turn(self.state, "b", self.tasks, 200.0 + self.LIMIT + 1, 900, check_seconds=self.LIMIT))
        self.assertEqual([e["tree"] for e in self.queue()], ["a"])

    def test_the_tests_are_those_naming_a_changed_module(self):
        folder = self.tree()
        self.assertEqual(lifecycle.front_test_names(folder / "v3/tests", ["lifecycle.py"]), ["test_life"])
        self.assertEqual(lifecycle.front_test_names(folder / "v3/tests", ["host.py"]), [])

    def run_turn(self, runner, stack_again=None, test=None):
        folder = self.tree(test=test)
        code = folder / "v3/build-service"
        with patch.object(lifecycle, "run_front_tests", runner):
            return lifecycle.front_turn(self.value, folder, code, [], {"a": ("task-a", "open"), "b": ("task-b", "open")}, SETTINGS,
                                        stack_again or (lambda: (code, [])), now=lambda: 300.0)

    def test_a_passing_check_installs_those_bytes_and_is_reused_for_them(self):
        self.two_waiting()
        calls = []
        def runner(value, tree, code, names, timeout, scratch):
            calls.append((Path(code).name, names, timeout))
            return "test_x ... ok\nRan 1 test\nOK\n", True
        code, result = self.run_turn(runner)
        self.assertTrue(result["passed"])
        self.assertEqual(calls, [("build-service", ["test_life"], self.LIMIT)])
        self.assertEqual([e["tree"] for e in self.queue()], ["a", "b"])
        self.assertNotIn("checking_since", self.queue()[0])
        # The same bytes again: the receipt is reused, nothing runs.
        lifecycle.remove_tree(self.root / "trees")
        self.assertTrue(self.run_turn(runner)[1]["reused"])
        self.assertEqual(len(calls), 1)

    def test_a_failing_front_gives_the_turn_to_the_next_change_with_notes(self):
        self.two_waiting()
        failing = "ERROR: test_x (test_life.T.test_x)\nRan 1 test\nFAILED (errors=1)\n"
        runner = lambda value, tree, code, names, timeout, scratch: (failing, True) if Path(code).name == "build-service" else ("Ran 1 test\nOK\n", True)
        with self.assertRaisesRegex(RuntimeError, "front check failed.*test_life.T.test_x"):
            self.run_turn(runner)
        self.assertEqual([e["tree"] for e in self.queue()], ["b"])
        self.assertEqual([n[0] for n in self.notes], ["task-a", "task-b"])
        self.assertIn("test_life.T.test_x", self.notes[0][1])

    def test_a_failure_the_installed_release_has_too_is_known(self):
        failing = "FAIL: test_x (test_life.T.test_x)\nRan 1 test\nFAILED (failures=1)\n"
        code, result = self.run_turn(lambda *a: (failing, True))
        self.assertTrue(result["passed"])
        self.assertEqual(result["known"], ["test_life.T.test_x"])

    def test_a_new_or_edited_test_failing_on_both_releases_is_refused(self):
        self.two_waiting()
        failing = "FAIL: test_x (test_life.T.test_x)\nRan 1 test\nFAILED (failures=1)\n"
        calls = []
        def runner(*args):
            calls.append(Path(args[2]).name)
            return failing, True
        edited = b'lifecycle = load("build-service/lifecycle.py")\n# new test\n'
        with self.assertRaisesRegex(RuntimeError, "test_life.T.test_x"):
            self.run_turn(runner, test=edited)
        # The installed release is never asked: an edited test module cannot hold a known failure.
        self.assertEqual(calls, ["build-service"])

    def test_a_changed_shared_test_helper_makes_no_failure_known(self):
        folder = self.tree()
        self.assertEqual(lifecycle.tree_tests_unchanged(folder, {"test_life"}), {"test_life"})
        (folder / "v3/tests/support.py").write_text("HELPER = 2\n")
        self.assertEqual(lifecycle.tree_tests_unchanged(folder, {"test_life"}), set())

    def test_the_receipt_covers_the_test_files_too(self):
        ok = lambda *a: ("Ran 1 test\nOK\n", True)
        self.assertTrue(self.run_turn(ok)[1]["passed"])
        lifecycle.remove_tree(self.root / "trees")
        result = self.run_turn(ok, test=b'lifecycle = load("build-service/lifecycle.py")\n# edited\n')[1]
        self.assertNotIn("reused", result)

    def test_the_installed_release_run_gets_only_what_is_left_of_the_limit(self):
        failing = "FAIL: test_x (test_life.T.test_x)\nRan 1 test\nFAILED (failures=1)\n"
        limits = []
        import itertools
        # Calls: the result's "at", the check's start, then the time left before the installed release's run.
        clock = itertools.chain([1000.0, 1000.0], itertools.repeat(1000.0 + self.LIMIT - 100))
        def runner(value, tree, code, names, timeout, scratch):
            limits.append(timeout)
            return failing, True
        # lifecycle.time is the shared time module: only this test's thread reads the fake clock, so tests
        # running beside it neither use up its readings nor see fake time (issue 750).
        real, me = time.time, threading.current_thread()
        with patch.object(lifecycle.time, "time", lambda: next(clock) if threading.current_thread() is me else real()):
            self.run_turn(runner)
        self.assertEqual(limits, [self.LIMIT, 100])

    def test_a_hung_check_fails_the_turn(self):
        self.two_waiting()
        with self.assertRaisesRegex(RuntimeError, "upper limit"):
            self.run_turn(lambda *a: ("", False))
        self.assertEqual([e["tree"] for e in self.queue()], ["b"])

    def test_stacked_bytes_that_change_during_the_check_are_checked_again(self):
        self.two_waiting()
        other = self.root / "merged"
        other.mkdir()
        (other / "lifecycle.py").write_bytes(b"x = 2\ny = 3\n")
        seen = []
        def runner(value, tree, code, names, timeout, scratch):
            seen.append((Path(code) / "lifecycle.py").read_bytes())
            return "Ran 1 test\nOK\n", True
        stale = [{"file": "lifecycle.py", "task_id": "task-c"}]
        code, result = self.run_turn(runner, lambda: (other, stale))
        self.assertEqual(code, other)
        self.assertEqual(seen, [b"x = 2\n", b"x = 2\ny = 3\n"])
        self.assertEqual(result["merged"], ["lifecycle.py"])

    def test_a_stacked_install_needs_a_passed_front_check_on_exactly_its_merged_bytes(self):
        merged = self.root / "merged-copy"
        merged.mkdir()
        (merged / "lifecycle.py").write_bytes(b"x = 2\ny = 3\n")
        folder = self.tree()
        with self.assertRaisesRegex(RuntimeError, "needs a front-check pass"):
            lifecycle.front_checked(self.value, folder, merged)
        ok = lambda *a: ("Ran 1 test\nOK\n", True)
        with patch.object(lifecycle, "run_front_tests", ok):
            lifecycle.front_turn(self.value, folder, merged, [{"file": "lifecycle.py"}], self.tasks, SETTINGS, lambda: (merged, []))
        self.assertTrue(lifecycle.front_checked(self.value, folder, merged)["passed"])
        # The holder's bytes changed after the check: the new merge is not the checked one.
        (merged / "lifecycle.py").write_bytes(b"x = 2\ny = 4\n")
        with self.assertRaisesRegex(RuntimeError, "differ from the front-checked bytes"):
            lifecycle.front_checked(self.value, folder, merged)
        source = (ROOT / "build-service/lifecycle.py").read_text()
        install = source[source.index("\ndef install(args):"):]
        self.assertLess(install.index("front_checked(value,tree_dir,merged)"), install.index("reviewed=merged"))

    def test_an_unstacked_or_rescue_install_never_needs_a_front_check(self):
        """Rescue path: a direct install of an unstacked change (or --allow-stale-tree) works with the broker down."""
        source = (ROOT / "build-service/lifecycle.py").read_text()
        install = source[source.index("\ndef install(args):"):source.index("\ndef ", source.index("\ndef install(args):") + 5)]
        branch = install.index('if conflict["stale"] and not args.allow_stale_tree:')
        guard = install.index("front_checked(value,tree_dir,merged)")
        self.assertLess(branch, guard)
        self.assertLess(guard, install.index('ahead=install_turn(value["state_root"],args.install_tree,states,time.time(),front_seconds,check_seconds=check_seconds)'))
        self.assertEqual(install.count("front_checked("), 1)

    def test_a_stacked_install_waiting_from_before_gets_a_clear_retry_message(self):
        merged = self.root / "merged-copy"
        merged.mkdir()
        (merged / "lifecycle.py").write_bytes(b"x = 3\n")
        with self.assertRaisesRegex(RuntimeError, "a stacked install needs a front-check pass.*request the install again: its trial runs the check"):
            lifecycle.front_checked(self.value, self.tree(), merged)

    def test_the_queue_line_names_why_and_never_a_compile_ahead(self):
        # The broker side (queued_behind, waiting_reason) is tested on a broker in test_scheduler_broker.py.
        client = module("install_safety_buildctl", ROOT / "build-service/buildctl.py")
        line = client.status_line({"status": "queued", "queued_behind": [],
                                   "waiting_reason": "held by the broker install of task x: starts by itself once the install ends"})
        self.assertEqual(line, "queued; waiting: held by the broker install of task x: starts by itself once the install ends")

    def test_a_same_lines_conflict_at_the_front_gives_the_turn_away(self):
        self.two_waiting()
        self.assertEqual(lifecycle.yield_turn(self.state, "a", 400.0)["tree"], "b")
        self.assertEqual([e["tree"] for e in self.queue()], ["b", "a"])
        self.assertIsNone(lifecycle.yield_turn(self.state, "a", 401.0))

    def test_the_scratch_holds_the_trees_whole_v3_folder_with_the_install_bytes_as_its_broker(self):
        """Review 12-23 M2-1: tests read repo files beside tests/ (the guard test reads Dockerfile, deploy.sh, build.rs),
        so a task editing test_admin_build.py and host.py must find them in the scratch, as python_test_check does."""
        folder = self.tree()
        (folder / "v3/Dockerfile").write_text("FROM x\n")
        (folder / "v3/target/debug").mkdir(parents=True)
        (folder / "v3/target/debug/big").write_text("artifact")
        (folder / "v3/data").mkdir()
        (folder / "v3/data/admin.db").write_text("private snapshot")
        (folder / "v3/tests/test_admin_build.py").write_text("edited\n")
        code = self.root / "merged"
        code.mkdir()
        (code / "host.py").write_text("merged host\n")
        seen = {}
        def run(command, **kwargs):
            if command[:2] == ["docker", "run"]:
                scratch = self.root / "scratch" / "v3"
                seen.update(dockerfile=(scratch / "Dockerfile").is_file(), target=(scratch / "target").exists(),
                            data=(scratch / "data").exists(),
                            test=(scratch / "tests/test_admin_build.py").read_text(),
                            host=(scratch / "build-service/host.py").read_text(),
                            tree_broker=(scratch / "build-service/lifecycle.py").exists())
            return subprocess.CompletedProcess(command, 0, "Ran 1 test\nOK\n", "")
        value = {**self.value, "scheduler": {"ui_test_image": "sha256:" + "0" * 64}, "app_uid": 1100, "app_gid": 1100}
        with patch.object(lifecycle.subprocess, "run", run), patch.object(lifecycle, "bounded_run", lambda command, timeout: run(command)):
            output, finished = lifecycle.run_front_tests(value, folder, code, ["test_admin_build"], 60, self.root / "scratch")
        self.assertTrue(finished)
        self.assertEqual(len(value["_front_copy_seconds"]), 1)  # the copy time front_check keeps in its receipt
        self.assertEqual(seen, {"dockerfile": True, "target": False, "data": False, "test": "edited\n", "host": "merged host\n", "tree_broker": False})

    def test_the_front_check_removes_only_its_own_container(self):
        """Its docker rm (listed in test_boot_supervisor KNOWN) targets only the name run_front_tests made in the same
        call: webagent-front-check-<tree>, a prefix no app, runtime or other broker container name starts with."""
        folder = self.tree()
        code = self.root / "merged"
        code.mkdir()
        commands = []
        leftover = "webagent-front-check-" + "c" * 16  # another tree's, from a trial killed from outside
        def run(command, **kwargs):
            commands.append(command)
            if command[:2] == ["docker", "run"]:
                raise subprocess.TimeoutExpired(command, 1)
            if command[:2] == ["docker", "ps"]:
                self.assertIn("name=^/webagent-front-check-", command)
                return subprocess.CompletedProcess(command, 0, leftover + "\nwebagent-front-check-evil;x\n", "")
            return subprocess.CompletedProcess(command, 0, "", "")
        value = {**self.value, "scheduler": {"ui_test_image": "sha256:" + "0" * 64}, "app_uid": 1100, "app_gid": 1100}
        with patch.object(lifecycle.subprocess, "run", run), patch.object(lifecycle, "bounded_run", lambda command, timeout: run(command)):
            lifecycle.run_front_tests(value, folder, code, ["test_life"], 1, self.root / "scratch")
        run_name = next(c[c.index("--name") + 1] for c in commands if c[:2] == ["docker", "run"])
        removed = [c[-1] for c in commands if c[:2] == ["docker", "rm"]]
        self.assertEqual(run_name, "webagent-front-check-" + folder.name[:16])
        # Before the run: every leftover front-check container (a malformed name is skipped) and its own; after the
        # timeout its own. Nothing else.
        self.assertEqual(removed, sorted([leftover, run_name]) + [run_name])
        self.assertLess(commands.index(["docker", "rm", "-f", leftover]), [c[:2] for c in commands].index(["docker", "run"]))
        # Every container name literal in the broker, deploy and runtime sources: none starts like a front-check name.
        files = [*(ROOT / "build-service").glob("*.py"), ROOT / "deploy.sh"]
        sources = "".join(f.read_text() for f in files if f.is_file() and f.name != "lifecycle.py")
        names = set(re.findall(r"webagent-[a-z0-9-]*", sources))
        self.assertEqual(sorted(n for n in names if "webagent-front-check-".startswith(n) and n != "webagent-" or n.startswith("webagent-front")), [])
        # The only bare "webagent-" prefixes are instance-named ("webagent-<instance>-ui-test-retain-..."); instances
        # are development and production, never "front".
        self.assertEqual(sources.count('"webagent-"+'), 1)

    def test_a_killed_or_failed_docker_run_is_not_a_finished_check(self):
        """Only unittest's own exit codes (0, 1) finish a run: 137 (killed) or 125 (docker error) never counts."""
        folder = self.tree()
        code = self.root / "merged"
        code.mkdir()
        value = {**self.value, "scheduler": {"ui_test_image": "sha256:" + "0" * 64}, "app_uid": 1100, "app_gid": 1100}
        for returncode, finished in ((0, True), (1, True), (137, False), (125, False)):
            run = lambda command, **kwargs: subprocess.CompletedProcess(command, returncode if command[:2] == ["docker", "run"] else 0, "Ran 1 test\nOK\n", "")
            with patch.object(lifecycle.subprocess, "run", run), patch.object(lifecycle, "bounded_run", lambda command, timeout: run(command)):
                output, done = lifecycle.run_front_tests(value, folder, code, ["test_life"], 60, self.root / "scratch")
                self.assertEqual(done, finished, returncode)
        # The refusal names the exit code, not the time limit; the time limit wording stays for a real timeout.
        self.assertEqual(lifecycle.front_unfinished(output, 1200), "the front check's test container ended with exit code 125 "
                         "(docker error) before the tests finished; request the install again")
        killed = lifecycle.front_unfinished("Ran 0 tests\n\n" + lifecycle.FRONT_EXIT + "137\n", 1200)
        self.assertIn("exit code 137 (killed) before the tests finished", killed)
        self.assertEqual(lifecycle.front_unfinished("partial output", 1200), "the front check passed its upper limit (1200 s) and was stopped")
        self.assertIn("exit code 5 (no tests ran)", lifecycle.front_unfinished(lifecycle.FRONT_EXIT + "5\n", 1200))

    def test_a_flood_of_test_output_keeps_only_its_tail_in_memory(self):
        """Review 12-24: root never holds more than the byte limit of a front check's output, and keeps its end."""
        flood = [sys.executable, "-c", "import sys\nfor i in range(3000): sys.stdout.write('x' * 9999 + chr(10))\nprint('Ran 7 tests')"]
        out = lifecycle.bounded_run(flood, 60, limit=100000)
        self.assertEqual((out.returncode, len(out.stdout.encode())), (0, 100000))
        self.assertTrue(out.stdout.endswith("Ran 7 tests\n"))
        with self.assertRaises(subprocess.TimeoutExpired) as caught:
            lifecycle.bounded_run([sys.executable, "-c", "import time\nprint('started', flush=True)\ntime.sleep(30)"], 1, limit=1000)
        self.assertIn(b"started", caught.exception.stderr)

    def test_the_install_queue_in_install_uses_the_live_front_check_limit(self):
        """Review 12-24: install()'s own queue reads keep a running front check's turn for the live limit, not the built-in one."""
        source = (ROOT / "build-service/lifecycle.py").read_text()
        install = source[source.index("\ndef install(args):"):]
        install = install[:install.index("\ndef ", 1)]
        calls = re.findall(r"install_turn\([^\n]*", install)
        self.assertEqual(len(calls), 2)
        self.assertTrue(all("check_seconds=check_seconds" in call for call in calls), calls)
        self.assertIn('check_seconds=install_safety(live)["front_check_timeout_seconds"]', install)
        live = lifecycle.install_safety({"install_safety": {"front_check_timeout_seconds": 300}})
        self.assertEqual(live["front_check_timeout_seconds"], 300)

    def test_a_reused_receipt_records_the_current_stacking(self):
        """Review 12-24: the same bytes passed before, stacked differently now: the receipt names today's merged files."""
        folder = self.tree()
        code = folder / "v3/build-service"
        ok = lambda value, tree, code, names, timeout, scratch: ("Ran 1 test\nOK\n", True)
        self.assertTrue(lifecycle.front_check(self.value, code, folder, SETTINGS, merged=(), runner=ok)["passed"])
        again = lifecycle.front_check(self.value, code, folder, SETTINGS, merged=("host.py",), runner=ok)
        self.assertEqual((again["reused"], again["merged"]), (True, ["host.py"]))
        receipt = json.loads((Path(self.value["install_root"]) / "front-checks" / (folder.name + ".json")).read_text())
        self.assertEqual(receipt["merged"], ["host.py"])

    def test_the_scratch_is_under_the_root_owned_install_root(self):
        """Review 12-23 F2-3: root copies and chmods the scratch, so it must not sit in the ar-owned state folder."""
        self.two_waiting()
        used = []
        runner = lambda value, tree, code, names, timeout, scratch: (used.append(Path(scratch)), ("Ran 1 test\nOK\n", True))[1]
        self.run_turn(runner)
        self.assertEqual(used, [Path(self.value["install_root"]) / "front-check-scratch" / "a"])

    def test_a_trial_error_after_joining_the_front_gives_the_turn_to_the_next_session(self):
        """Review 12-23 M2-2: a refusal after the tree joined the front (here ensure_trial) must not hold the front for
        the park limit: the tree leaves the line and the next session gets its note."""
        tree = "a" * 64
        folder = self.state / "coordination/trees" / tree
        (folder / "v3/build-service").mkdir(parents=True)
        tasks = {tree: ("task-a", "open"), "b": ("task-b", "open")}
        lifecycle.install_turn(self.state, "b", tasks, 50.0, 900, blocked=True)
        lifecycle.leave_install_queue(self.state, "b")
        value = {**self.value, "checkout_root": str(self.root), "scheduler": {}}
        args = SimpleNamespace(install_tree=tree, config="unused", allow_stale_tree=True)
        def queue_b_behind(*a, **k):
            lifecycle.install_turn(self.state, "b", tasks, 101.0, 900, blocked=True)
            return folder / "v3/build-service", {"passed": True}
        def refuse(*a, **k):
            raise RuntimeError("trial failed")
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: value), \
                patch.object(lifecycle, "task_states", lambda root: tasks), patch.object(lifecycle, "front_turn", queue_b_behind), \
                patch.object(lifecycle, "config_dry_run", lambda *a: {}), patch.object(lifecycle, "ensure_trial", refuse), \
                patch.object(lifecycle, "audit_gate", return_value={"decision": "allow", "reason": ""}):
            with self.assertRaisesRegex(RuntimeError, "trial failed"):
                lifecycle.trial(args)
        self.assertEqual([e["tree"] for e in self.queue()], ["b"])
        self.assertEqual([n[0] for n in self.notes], ["task-b"])
        self.assertNotIn("trial failed", self.notes[0][1])  # another task's error stays in its own session (N12-3)
        self.assertIn("task-a's install request failed", self.notes[0][1])

    def test_the_check_runs_before_anything_holds_so_queued_releases_keep_starting(self):
        source = (ROOT / "build-service/lifecycle.py").read_text()
        trial = source[source.index("\ndef trial(args):"):source.index("\nROLLBACK_REQUEST")]
        self.assertLess(trial.index("front_turn("), trial.index("ensure_trial("))
        self.assertIn("yield_turn(", trial)
        helper = (ROOT / "build-service/host_helper.py").read_text()
        broker = helper[helper.index("    def install_broker("):]
        self.assertLess(broker.index("self.install_trial("), broker.index('self.maintenance("hold"'))
        self.assertIn('"front_check_timeout_seconds"', helper)
        # A queued release is not install work until it starts, so the check never waits on it.
        self.assertFalse(lifecycle.holds_install({"status": "queued", "operation": "build_deploy"}, 0, 300))

if __name__ == "__main__":
    unittest.main()


class StartupCheckTests(unittest.TestCase):
    """12-21: release cc2b8b55 passed both config dry runs but crashed at every start for two minutes: the running
    installer did not copy the new retention.py, which scheduler.py loaded at import. The trial now refuses it first."""
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: lifecycle.remove_tree(self.root))
        self.code = self.root / "code"
        shutil.copytree(ROOT / "build-service", self.code, ignore=shutil.ignore_patterns("__pycache__"))
        self.installer = self.root / "running-installer.py"

    def running_installer(self, without=()):
        text = (ROOT / "build-service/install.py").read_text()
        for name in without:
            text = text.replace('"' + name + '",', "")
        self.installer.write_text(text)
        return self.installer

    def test_the_installer_list_is_read_from_the_constant_and_the_old_copy_loop(self):
        names = lifecycle.installer_files((ROOT / "build-service/install.py").read_text())
        self.assertTrue({"host.py", "bootstrap.py", "release.py", "performance.py", "scheduler.py", "retention.py"} <= names)
        old = 'publish(service, "host.py", host)\n        for name in ("config.py","scheduler.py"):\n'
        self.assertEqual(lifecycle.installer_files(old), {"host.py", "config.py", "scheduler.py"})

    def test_the_current_tree_starts(self):
        check = lifecycle.startup_check(self.running_installer(), self.code, self.root / "scratch")
        self.assertEqual((check["unguarded"], check["load"]), ({}, "ok"))
        self.assertFalse((self.root / "scratch").exists())

    def test_a_guarded_module_the_running_installer_does_not_copy_is_allowed(self):
        check = lifecycle.startup_check(self.running_installer(without=["retention.py"]), self.code, self.root / "scratch")
        self.assertEqual(check["missing"], {"retention.py": ["scheduler.py"]})
        self.assertEqual((check["unguarded"], check["load"]), ({}, "ok"))

    def test_the_incident_tree_is_refused(self):
        scheduler = self.code / "scheduler.py"
        text = scheduler.read_text()
        guarded = 'try:retention=sibling("retention")\nexcept FileNotFoundError:retention=None'
        self.assertIn(guarded, text)
        scheduler.write_text(text.replace(guarded, 'retention=sibling("retention")'))
        check = lifecycle.startup_check(self.running_installer(without=["retention.py"]), self.code, self.root / "scratch")
        self.assertEqual(check["unguarded"], {"retention.py": ["scheduler.py"]})
        self.assertTrue(check["load"].startswith("FileNotFoundError"), check["load"])

    def test_the_trial_stage_refuses_before_any_other_stage(self):
        scheduler = self.code / "scheduler.py"
        scheduler.write_text(scheduler.read_text().replace('try:retention=sibling("retention")\nexcept FileNotFoundError:retention=None', 'retention=sibling("retention")'))
        with patch.object(lifecycle, "installation_entry", lambda folder: self.running_installer(without=["retention.py"])):
            with self.assertRaisesRegex(RuntimeError, "^startup: RuntimeError: the new release would not start: modules the running installer does not copy: .*retention.py"):
                lifecycle.run_trial(self.code, {}, SETTINGS, ["startup", "stage_assets"], self.root / "scratch")


class ConfigDryRunTests(unittest.TestCase):
    """installdry (12-21) as part of every install: the config the install would write, checked by both releases."""
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        # validate() looks up the service and source accounts; the broker's check container has neither
        # (bc43d613: KeyError getpwnam 'webagent-build'), so every test gets stand-ins, as StewardConfigTests does.
        uids = {}
        def account(name):
            return types.SimpleNamespace(pw_name=name, pw_uid=uids.setdefault(name, 2300 + len(uids)), pw_gid=2300, pw_dir="/srv/build-home")
        patcher = patch.object(lifecycle.cfg.pwd, "getpwnam", side_effect=account)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.config = self.root / "build-service.json"
        live = lifecycle.cfg.defaults(self.root / "checkout")
        live["scheduler"] = dict(live.get("scheduler") or {}, ui_test_concurrency=4)
        self.config.write_text(json.dumps(live))
        # load() wants a root-owned file; the tests read it as validate() does after that check.
        self.running = types.SimpleNamespace(**{k: getattr(lifecycle.cfg, k) for k in ("defaults", "validate", "IGNORED_SCHEDULER_KEYS", "DERIVED_KEYS")},
                                             load=lambda path: lifecycle.cfg.validate(json.loads(Path(path).read_text())))
        self.reviewed = types.SimpleNamespace(**vars(self.running))

    def dry(self):
        return lifecycle.config_dry_run(self.config, self.root, running=self.running, reviewed=self.reviewed)

    def test_the_current_config_passes_and_is_counted(self):
        report = self.dry()
        self.assertEqual(report["top"][0], report["top"][1])
        # validate() fills in scheduler defaults the file does not name; nothing is lost.
        self.assertGreaterEqual(report["scheduler"][1], report["scheduler"][0])
        self.assertEqual(len(report["added"]), report["scheduler"][1] - report["scheduler"][0])

    def test_a_new_release_that_rejects_the_config_refuses(self):
        def strict(value):
            if "ui_test_concurrency" in (value.get("scheduler") or {}):
                raise ValueError("Unknown scheduler setting ui_test_concurrency")
            return lifecycle.cfg.validate(value)
        self.reviewed.validate = strict
        with self.assertRaisesRegex(RuntimeError, "the new release rejects the config it would start with: Unknown scheduler setting"):
            self.dry()

    def test_derived_account_keys_would_be_refused(self):
        self.reviewed.load = lambda path: dict(lifecycle.cfg.validate(json.loads(Path(path).read_text())))
        self.reviewed.DERIVED_KEYS = ()
        with self.assertRaisesRegex(RuntimeError, "derived account keys would be written: service_gid"):
            self.dry()

    def test_a_lost_scheduler_setting_refuses(self):
        live = json.loads(self.config.read_text())
        live["scheduler"]["warm_target_in_place"] = True
        self.config.write_text(json.dumps(live))
        def drop(value):
            value = lifecycle.cfg.validate(value)
            value["scheduler"].pop("warm_target_in_place", None)
            return value
        self.running.load = lambda path: drop(json.loads(Path(path).read_text()))
        with self.assertRaisesRegex(RuntimeError, "live scheduler settings would be lost: warm_target_in_place"):
            self.dry()
