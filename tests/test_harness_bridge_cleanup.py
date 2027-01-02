"""The bridge program's clean-up, prompt files and refused or route-less pairings."""
import importlib.util
import json
import os
import tempfile
import types
import unittest
import urllib.parse
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("harness_bridge_cleanup", ROOT / "tools" / "harness-bridge" / "harness-bridge.py")
bridge = importlib.util.module_from_spec(SPEC)
# The bridge reads its user's home at import; the test container's user has no passwd entry.
_HOME = tempfile.mkdtemp()
with mock.patch.dict(os.environ, {"HOME": _HOME}), \
        mock.patch("pwd.getpwuid", return_value=types.SimpleNamespace(pw_dir=_HOME)):
    SPEC.loader.exec_module(bridge)

OLD = "0a205c89-9ad3-4d94-8ef9-96b93b4cf8ec"
OTHER = "1b205c89-9ad3-4d94-8ef9-96b93b4cf8ec"


class CleanupTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.home = self.root / "route-home"
        self.chat = self.root / "runtime" / "routes" / "own" / "sessions" / "chat-1"
        self.chat.mkdir(parents=True)
        self.settings = {"max_idle_hours": 1, "keep_requests_per_chat": 0}
        route = {"id": "own", "provider": "grok_bridge", "pairings": "all", "agents": [], "sandbox": "on",
                 "home": str(self.home)}
        for patch in (mock.patch.object(bridge, "RUNTIME", self.root / "runtime"),
                      mock.patch.object(bridge, "SESSIONS", self.root / "runtime" / "sessions"),
                      mock.patch.object(bridge, "CLEANUP_LOG", self.root / "cleanup.log"),
                      mock.patch.object(bridge, "cleanup_settings", lambda: self.settings),
                      mock.patch.object(bridge, "usage_report", lambda: {"total_bytes": 0}),
                      mock.patch.object(bridge, "load_routes", lambda: [route]),
                      mock.patch.object(bridge, "CODEX", str(self.root / "codex"))):
            patch.start()
            self.addCleanup(patch.stop)

    def put(self, path):
        path = self.home / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("x")
        return path

    def old_chat(self, **state):
        (self.chat / "state.json").write_text(json.dumps(state))
        for path in (self.chat / "state.json", self.chat):
            os.utime(path, (1, 1))

    def test_an_old_chat_takes_its_sessions_in_the_routes_own_home_along(self):
        folder = urllib.parse.quote(str(self.chat), safe="")
        gone = [self.put(f".grok/sessions/{folder}/{OLD}/summary.json"),
                self.put(f".copilot/session-state/{OLD}/events.jsonl"),
                self.put(".gemini/tmp/chat-1/chats/session-2026-12-05T09-27-0a205c89.jsonl"),
                self.put(f".gemini/antigravity-cli/brain/{OLD}/plan.md"),
                self.put(f".gemini/antigravity-cli/conversations/{OLD}.pb")]
        (self.home / ".gemini/tmp/chat-1/.project_root").write_text(str(self.chat))
        kept = [self.put(f".grok/sessions/%2Felsewhere/{OTHER}/summary.json"),
                self.put(f".copilot/session-state/{OTHER}/events.jsonl"),
                self.put(f".gemini/antigravity-cli/conversations/{OTHER}.pb"),
                self.put(".gemini/tmp/elsewhere/chats/session-2026-12-05T09-27-1b205c89.jsonl")]
        (self.home / ".gemini/tmp/elsewhere/.project_root").write_text("/elsewhere")
        self.old_chat(copilot_session=OLD, antigravity_session=OLD)
        entry = bridge.cleanup()
        self.assertEqual((entry["chats_removed"], entry["harness_sessions_deleted"]), (1, 4))
        self.assertEqual([path for path in gone if path.exists()], [])
        self.assertEqual([path for path in kept if not path.exists()], [])
        self.assertFalse(self.chat.exists())
        self.assertIsNone(bridge.current_route())

    def test_claude_and_gemini_sessions_go_from_the_users_own_home_too(self):
        user = self.root / "user-home"
        project = user / ".claude/projects" / bridge.claude_project(self.chat).name
        gone = [project / f"{OLD}.jsonl", user / ".gemini/tmp/chat-1/chats/session-1.jsonl"]
        kept = [user / ".claude/projects/-elsewhere" / f"{OTHER}.jsonl", user / ".gemini/tmp/elsewhere/chats/session-2.jsonl"]
        for path in gone + kept:
            path.parent.mkdir(parents=True)
            path.write_text("x")
        (user / ".gemini/tmp/chat-1/.project_root").write_text(str(self.chat))
        (user / ".gemini/tmp/elsewhere/.project_root").write_text("/elsewhere")
        self.old_chat()
        with mock.patch.object(bridge.Path, "home", return_value=user):
            self.assertEqual(bridge.cleanup()["harness_sessions_deleted"], 2)
        self.assertEqual([path for path in gone if path.exists()], [])
        self.assertEqual([path for path in kept if not path.exists()], [])

    def test_a_session_id_that_is_no_id_deletes_nothing(self):
        kept = self.put(f".copilot/session-state/{OTHER}/events.jsonl")
        self.old_chat(copilot_session="*", antigravity_session="../..")
        self.assertEqual(bridge.cleanup()["harness_sessions_deleted"], 0)
        self.assertTrue(kept.exists())

    def test_codex_deletes_the_thread_from_the_routes_home(self):
        (self.root / "codex").write_text("")
        self.old_chat(codex_session="thread-1")
        with mock.patch.object(bridge.subprocess, "run", return_value=types.SimpleNamespace(returncode=0)) as run:
            self.assertEqual(bridge.cleanup()["harness_sessions_deleted"], 1)
        self.assertEqual(run.call_args.args[0][1:], ["delete", "thread-1"])
        self.assertEqual(run.call_args.kwargs["env"]["CODEX_HOME"], str(self.home / ".codex"))

    def run_call(self, answer, runner, result, state, **values):
        """Answer one call of this chat with the program's run replaced."""
        values = {"prompt_for": lambda *a, **k: "a prompt", "resumable": lambda *a: False, "tools_of": lambda body: {},
                  "post": mock.Mock(), "pairing_of": lambda call: None, "record": mock.Mock(),
                  "codex_limits": mock.Mock(), runner: lambda *a, **k: result, **values}
        with mock.patch.multiple(bridge, **values):
            answer({"id": "c", "session": "s", "body": {"model": "m"}}, self.chat, state, [])

    def age(self):
        for path in (*self.chat.rglob("*"), self.chat):
            os.utime(path, (1, 1))

    def test_every_copilot_session_of_a_long_chat_goes(self):
        made, state = [], {}

        def run(command, folder):
            made.append(self.put(f".copilot/session-state/{command[command.index('--session-id') + 1]}/events.jsonl"))
            return "answer", {}

        for _ in range(2):
            self.run_call(bridge.answer_copilot, "run_copilot", None, state, run_copilot=run,
                          prompt_for=lambda *a, **k: "long prompt " * 20_000)
        self.assertNotIn("copilot_session", state)
        self.age()
        self.assertEqual(bridge.cleanup()["harness_sessions_deleted"], 2)
        self.assertEqual([path for path in made if path.exists()], [])

    def test_a_replaced_antigravity_conversation_goes_too(self):
        files, state = [], {}
        for session in (OLD, OTHER):
            files.append(self.put(f".gemini/antigravity-cli/conversations/{session}.pb"))
            self.run_call(bridge.answer_antigravity, "run_antigravity", (session, "answer", {}, 0), state)
        self.age()
        self.assertEqual(bridge.cleanup()["harness_sessions_deleted"], 2)
        self.assertEqual([path for path in files if path.exists()], [])

    def codex_deletes(self):
        (self.root / "codex").write_text("")
        self.age()
        with mock.patch.object(bridge.subprocess, "run", return_value=types.SimpleNamespace(returncode=0)) as run:
            bridge.cleanup()
        return sorted(call.args[0][2] for call in run.call_args_list if call.args[0][1] == "delete")

    def test_a_replaced_codex_thread_goes_too(self):
        state = {}
        for thread in (OLD, OTHER):
            self.run_call(bridge.answer_codex, "run_codex", (thread, "answer", {}), state)
        self.assertEqual(self.codex_deletes(), [OLD, OTHER])

    def test_a_fork_that_never_answered_leaves_the_original_chats_thread(self):
        (self.chat / "state.json").write_text(json.dumps({"codex_session": OLD, "codex_fork_base": OLD}))
        self.assertEqual(self.codex_deletes(), [])


class PromptFileTests(unittest.TestCase):
    """An interrupted call ends after the chat's next call has written its own prompt."""

    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.call = {"id": "c1", "session": "s", "body": {"model": "m"}}

    def patched(self, **values):
        for name, value in values.items():
            patch = mock.patch.object(bridge, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def test_grok_leaves_the_next_calls_prompt(self):
        seen = []

        def run(command, folder):
            path = Path(command[command.index("--prompt-file") + 1])
            seen.append(path)
            self.assertEqual(path.read_text(), "the prompt")
            raise bridge.Stopped("")

        self.patched(run_grok=run, prompt_for=lambda *a, **k: "the prompt", resumable=lambda *a: False,
                     tools_of=lambda body: {})
        for _ in range(2):
            with self.assertRaises(bridge.Stopped):
                bridge.answer_grok(self.call, self.folder, {}, [])
        self.assertNotEqual(seen[0], seen[1])
        self.assertEqual([path for path in seen if path.exists()], [])

    def test_copilot_removes_only_its_own_instructions(self):
        instructions = self.folder / "AGENTS.md"

        def run(next_call):
            def start(command, folder):
                self.assertIn("long prompt", instructions.read_text())
                if next_call:
                    # The same message again: its file has exactly the same text, and it is still running.
                    bridge.INSTRUCTIONS_OF[folder] = object()
                raise bridge.Stopped("")
            return start

        self.patched(prompt_for=lambda *a, **k: "long prompt " * 20_000, resumable=lambda *a: False,
                     tools_of=lambda body: {})
        for next_call in (False, True):
            with mock.patch.object(bridge, "run_copilot", run(next_call)), self.assertRaises(bridge.Stopped):
                bridge.answer_copilot(self.call, self.folder, {}, [])
            self.assertEqual(instructions.exists(), next_call)


class Ended(Exception):
    """Ends the program's endless main loop in a test."""


class PairingTests(unittest.TestCase):
    def serve(self, routes, fetch):
        """Run `auto` with every thread inline; returns what it printed on stderr."""
        said = []

        class Inline:
            def __init__(self, target, args=(), daemon=None):
                self.run = (target, args)

            def start(self):
                target, args = self.run
                if target.__name__ == "serve":
                    try:
                        target(*args)
                    except Ended:
                        pass

        nothing = {name: mock.DEFAULT for name in ("only_removed_routes", "no_core_dumps", "ensure_runtime", "check_sandbox",
                                                   "reattach_servers", "maybe_import_opencode_auth")}
        with mock.patch.multiple(bridge, **nothing) as stubs, \
                mock.patch.multiple(bridge, fork_support=lambda: [], load_routes=lambda: routes, fetch=fetch,
                                    PAIRINGS=[{"client_id": "one"}, {"client_id": "two"}]), \
                mock.patch.object(bridge.threading, "Thread", Inline), \
                mock.patch.object(bridge.time, "sleep", self.sleep), \
                mock.patch.object(bridge.os, "umask"), \
                mock.patch("builtins.print", lambda *a, **k: said.append(a[0])), \
                self.assertRaises(Ended):
            stubs["only_removed_routes"].return_value = False
            bridge.cmd_auto(None)
        return said

    def sleep(self, seconds):
        if seconds != bridge.REFUSED_POLL_SECS:
            raise Ended

    def test_a_pairing_without_a_route_is_named_and_never_asks_for_work(self):
        asked = []

        def fetch(session, forks, pairing, routes):
            asked.append(pairing["client_id"])
            raise Ended

        route = {"id": "r", "provider": "grok_bridge", "pairings": ["one"], "agents": [], "sandbox": "on"}
        with mock.patch.object(bridge, "LINUX", True):
            said = self.serve([route], fetch)
            self.assertEqual(asked, ["one"])
            self.assertEqual(len([line for line in said if "two has no route" in line]), 1)
            # Without any routes every pairing answers every bridge, as before.
            asked.clear()
            self.serve([], fetch)
            self.assertEqual(asked, ["one", "two"])

    def test_a_refused_poll_is_told_once_and_tried_again(self):
        asked = []

        def fetch(session, forks, pairing, routes):
            asked.append(pairing["client_id"])
            if len(asked) % 3:
                raise SystemExit("next: HTTP 400 Route agents must be agent ids")
            raise Ended

        said = self.serve([], fetch)
        self.assertEqual(asked, ["one"] * 3 + ["two"] * 3)
        refusals = [line for line in said if "refuses this connection" in line]
        self.assertEqual(len(refusals), 2)
        self.assertIn("Route agents must be agent ids", refusals[0])


if __name__ == "__main__":
    unittest.main()
