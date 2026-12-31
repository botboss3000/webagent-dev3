import importlib.util
import json
import os
import sys
import tempfile
import threading
import types
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("harness_bridge", ROOT / "tools" / "harness-bridge" / "harness-bridge.py")
bridge = importlib.util.module_from_spec(SPEC)
# The bridge reads its user's home at import; the test container's user has no passwd entry.
_HOME = tempfile.mkdtemp()
with mock.patch.dict(os.environ, {"HOME": _HOME}), \
        mock.patch("pwd.getpwuid", return_value=types.SimpleNamespace(pw_dir=_HOME)):
    SPEC.loader.exec_module(bridge)

CALL = {"role": "assistant", "content": "checking",
        "tool_calls": [{"id": "c1", "function": {"name": "build_work", "arguments": "{}"}}]}


class RenderToolNameTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())

    def test_claude_history_names_past_calls_by_their_callable_mcp_name(self):
        shown = bridge.render(CALL, self.folder, full=True, prefix=bridge.CLAUDE_TOOL_PREFIX)
        self.assertIn("→ mcp__harness__build_work({})", shown)
        self.assertNotIn("→ build_work(", shown)

    def test_claude_continued_prompt_uses_the_full_name(self):
        body = {"model": "m", "messages": [{"role": "user", "content": "go"}, CALL]}
        shown = bridge.continued_prompt({"body": body}, 0, self.folder, prefix=bridge.CLAUDE_TOOL_PREFIX)
        self.assertIn("→ mcp__harness__build_work({})", shown)

    def test_other_harnesses_keep_the_bare_name(self):
        self.assertIn("→ build_work({})", bridge.render(CALL, self.folder, full=True))


class OneMessagePerCallTests(unittest.TestCase):
    """WebAgent's tool results come with the next prompt, so a run must end with the message that asks for them."""

    def setUp(self):
        self.chat = Path(tempfile.mkdtemp())

    def run_claude(self, *runs, stub=None):
        """Each run is its events; a mcp__harness__ call among them is recorded, as the MCP stub does."""
        commands, prompts, pending = [], [], list(runs)

        def start(command, **_):
            commands.append(command)
            events = pending.pop(0)
            for event in events:
                for block in (event.get("message") or {}).get("content") or []:
                    if str(block.get("name")).startswith("mcp__harness__"):
                        with open((stub or self.chat) / "calls.jsonl", "a") as log:
                            log.write(json.dumps({"name": block["name"][len("mcp__harness__"):], "arguments": {}}) + "\n")
            lines = "\n".join(json.dumps(event) for event in events)

            def communicate(prompt=None, timeout=None):
                prompts.append(prompt)
                return lines, ""
            return types.SimpleNamespace(communicate=communicate, returncode=1)
        with mock.patch.object(bridge, "start_harness", start), mock.patch.object(bridge, "check_stopped"):
            command = bridge.claude_command({"model": "m"}, stub or self.chat) + ["--resume", "base", "--fork-session"]
            return bridge.run_claude(command, "go", self.chat, *([stub] if stub else [])), commands, prompts

    @staticmethod
    def calls(*names, text=None):
        """The events of a run that ends at --max-turns after one message calling these tools."""
        blocks = ([{"type": "text", "text": text}] if text else []) + [{"type": "tool_use", "name": n} for n in names]
        return [{"type": "assistant", "message": {"content": blocks}},
                {"type": "result", "subtype": "error_max_turns", "is_error": True, "session_id": "s1"}]

    DONE = [{"type": "result", "subtype": "success", "is_error": False, "result": "A cat.", "session_id": "s1"}]

    def test_a_message_with_tool_calls_ends_the_run_with_its_own_text(self):
        for names in (["mcp__harness__file_read"], ["Read", "mcp__harness__file_read"]):
            (self.chat / "calls.jsonl").unlink(missing_ok=True)
            output, commands, _ = self.run_claude(self.calls(*names, text="I'll read it."))
            self.assertEqual(len(commands), 1)
            self.assertEqual(commands[0][commands[0].index("--max-turns") + 1], "1")
            self.assertEqual((output["result"], output["is_error"]), ("I'll read it.", False))
            self.assertEqual([c["name"] for c in bridge.stub_calls(self.chat)], ["file_read"])

    def test_without_a_webagent_call_the_model_goes_on_in_the_same_session(self):
        for name in ("Read", "file_read"):  # an image it opened itself; a bare name Claude refuses
            output, commands, prompts = self.run_claude(self.calls(name, text="Looking."), self.DONE)
            self.assertEqual((output["result"], prompts), ("A cat.", ["go", "Continue."]))
            self.assertEqual(commands[1][-2:], ["--resume", "s1"])
            self.assertNotIn("--fork-session", commands[1])
            self.assertEqual(commands[1].count("--resume"), 1)

    def test_a_fork_looks_at_its_own_recorded_calls(self):
        stub = self.chat / "forks" / "c1"
        stub.mkdir(parents=True)
        _, commands, _ = self.run_claude(self.calls("mcp__harness__file_read"), stub=stub)
        self.assertEqual(len(commands), 1)
        self.assertEqual(bridge.stub_calls(self.chat), [])

    def test_a_fork_call_passes_its_stub_folder(self):
        seen = []

        def run(command, prompt, folder, stub=None):
            seen.append((folder, stub))
            raise RuntimeError("enough")
        call = {"id": "c9", "session": "s", "body": {"model": "m"}}
        with mock.patch.object(bridge, "run_claude", run), \
                mock.patch.object(bridge, "fork_delta", return_value=(self.chat, {"claude_session": "base"}, {})), \
                mock.patch.object(bridge, "fork_plan", return_value={}), mock.patch.object(bridge, "prompt_for"):
            with self.assertRaisesRegex(RuntimeError, "enough"):
                bridge.fork_claude(call)
        self.assertEqual(seen, [(self.chat, self.chat / "forks" / "c9")])

    def test_runs_without_a_reply_or_a_call_fail_instead_of_ending_half_way(self):
        for name in ("Read", "file_read"):
            with self.assertRaisesRegex(RuntimeError, "without a reply"):
                self.run_claude(*[self.calls(name, text="Half")] * bridge.CLAUDE_RUNS)

    def test_other_failures_still_raise(self):
        with self.assertRaisesRegex(RuntimeError, "claude error"):
            self.run_claude([{"type": "result", "subtype": "error_during_execution", "is_error": True, "result": "x"}])

    def test_invented_results_beside_tool_calls_are_dropped_and_a_final_answer_is_kept(self):
        body = {"tools": [{"type": "function", "function": {"name": "file_read"}}]}
        text = "Reading it.\n\n[user]\n[tool result call_1]\n{\"made\": \"up\"}"
        calls = [{"name": "file_read", "arguments": {}}]
        reply = bridge.parse_reply(json.dumps({"content": text, "tool_calls": calls}), body)
        self.assertEqual(reply["content"], "Reading it.")
        self.assertEqual(bridge.parse_reply(json.dumps({"content": text}), body)["content"], text)


class RemovedBridgeTests(unittest.TestCase):
    MUSE = {"id": "m", "provider": "muse_bridge", "sandbox": "off-acknowledged"}
    CLAUDE = {"id": "c", "provider": "claude_bridge", "sandbox": "off-acknowledged"}

    def test_a_leftover_route_is_ignored_and_can_be_removed(self):
        saved = Path(tempfile.mkdtemp()) / "routes.json"
        saved.write_text(json.dumps([self.MUSE, self.CLAUDE]))
        with mock.patch.object(bridge, "ROUTES_FILE", saved):
            self.assertEqual([r["id"] for r in bridge.load_routes()], ["c"])
            self.assertFalse(bridge.only_removed_routes())
            bridge.cmd_remove_route("m")
            self.assertEqual([r["id"] for r in json.loads(saved.read_text())], ["c"])
            saved.write_text(json.dumps([self.MUSE]))
            self.assertTrue(bridge.only_removed_routes())
            with mock.patch.object(bridge, "PAIRINGS", [{"client_id": "x"}]), self.assertRaises(SystemExit) as stop:
                bridge.cmd_auto("s")
            self.assertIn("removed bridge", str(stop.exception))
        with self.assertRaises(ValueError):
            bridge.validate_routes([{**self.CLAUDE, "provider": "other_bridge"}])


class FreebuffTests(unittest.TestCase):
    def test_cleanup_removes_an_idle_chats_private_freebuff_folder(self):
        # A killed client leaves this folder behind, and it holds a copy of the sign-in.
        root = Path(tempfile.mkdtemp())
        chat, private = root / "sessions" / "c1", root / "freebuff" / "c1"
        for folder in (chat, private):
            folder.mkdir(parents=True)
        (private / "credentials.json").write_text("{}")
        os.utime(chat, (0, 0))
        with mock.patch.object(bridge, "chat_folders", return_value=[(chat, root)]), \
                mock.patch.object(bridge, "usage_report", return_value={"total_bytes": 0}), \
                mock.patch.object(bridge, "CLEANUP_FILE", root / "none.json"), \
                mock.patch.object(bridge, "CLEANUP_LOG", root / "log"):
            self.assertEqual(bridge.cleanup()["chats_removed"], 1)
        self.assertFalse(private.exists())

    def test_the_adapter_outlives_the_thread_that_answers_a_call(self):
        # bubblewrap's --die-with-parent ends the adapter with the thread that started it.
        root, starters = Path(tempfile.mkdtemp()), []
        fake = root / "acp.py"
        fake.write_text(bridge.FAKE_ACP)
        (root / "chat").mkdir()
        start = bridge.start_harness

        def recorded(*args, **options):
            starters.append(threading.current_thread())
            return start(*args, **options)

        with mock.patch.object(bridge, "start_harness", recorded), \
                mock.patch.object(bridge, "harness_dir", lambda name: root / name), \
                mock.patch.object(bridge, "freebuff_command", lambda: [sys.executable, str(fake)]):
            chats = []
            call = threading.Thread(target=lambda: chats.append(bridge.FreebuffChat(root / "chat", "[]", 0)))
            call.start()
            call.join(30)
            self.assertIsNot(starters[0], call)
            self.assertTrue(starters[0].is_alive())
            chats[0].close()

    def test_a_late_chat_file_never_returns_the_previous_answer(self):
        chat = object.__new__(bridge.FreebuffChat)
        chat.config = Path(tempfile.mkdtemp())
        file = chat.config / "projects" / "p" / "chats" / "c" / "chat-messages.json"
        file.parent.mkdir(parents=True)
        old = [{"variant": "user"}, {"variant": "ai", "content": "the previous, longer answer"}]
        file.write_text(json.dumps(old))
        self.assertEqual(chat.written(), (1, "the previous, longer answer"))
        self.assertEqual(chat.finished("new", 1), "new")
        file.write_text(json.dumps(old + [{"variant": "user"}, {"variant": "ai", "content": "new and whole"}]))
        self.assertEqual(chat.finished("new", 1), "new and whole")

    def test_freebuff_runs_in_the_sandbox_but_never_counts_as_sandboxed(self):
        visitor = {"provider": "freebuff_bridge", "owner_chat": False}
        with mock.patch.object(bridge, "SANDBOX", "/usr/bin/bwrap"):
            self.assertNotIn("freebuff_bridge", bridge.confined())
            self.assertFalse(bridge.may_answer(visitor))
            self.assertEqual(bridge.sandboxed(["/bin/true"], "freebuff_bridge")[0], "/usr/bin/bwrap")


if __name__ == "__main__":
    unittest.main()
