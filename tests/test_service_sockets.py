"""The sockets of the root services lie below a folder other accounts can change (#438): a real server in real folders.
No root needed: "root" is this test's own account, and another owner is shown by changing what the service sees."""
import contextlib
import importlib.util
import inspect
import io
import json
import os
import socket
import stat
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1] / "build-service"


def load(name):
    spec = importlib.util.spec_from_file_location("sockets_" + name, ROOT / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


helper, files, board, relay = (load(name) for name in ("host_helper", "host_files", "board_host", "local_models_relay"))
buildctl, lifecycle = load("buildctl"), load("lifecycle")
SERVERS = (helper, files, board, relay)


class SocketFolderTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.runtime = Path(os.path.realpath(temporary.name)) / "runtime"  # another account's folder in real life
        self.runtime.mkdir()
        self.path = self.runtime / "host" / "helper.sock"

    def listen(self, module=helper, waits=None):
        """The service's listener and what it wrote to its log. A wait means it could not be made: one more try, then stop."""
        log = io.StringIO()
        def wait(seconds):
            if waits is None:
                raise AssertionError(log.getvalue())
            waits.append(seconds)
            waits_action = getattr(self, "during_wait", None)
            if waits_action:
                waits_action()
            else:
                raise InterruptedError
        with contextlib.redirect_stderr(log):
            listener = module.listen_at(self.path, wait)
        self.addCleanup(listener.close)
        return listener, log.getvalue()

    def assert_reachable(self, listener):
        folder, sock = os.lstat(self.path.parent), os.lstat(self.path)
        # The app's API and loop run as other uids: they pass the folder and may write to the socket.
        self.assertEqual((0o755, 0o666), (stat.S_IMODE(folder.st_mode), stat.S_IMODE(sock.st_mode)))
        self.assertEqual(os.geteuid(), folder.st_uid)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
            peer.connect(str(self.path))
            listener.accept()[0].close()

    def test_the_copies_are_the_same(self):
        for name in ("socket_folder", "listen_at"):
            self.assertEqual(1, len({inspect.getsource(getattr(m, name)) for m in SERVERS}), name)

    def test_first_start_restart_and_strict_umask(self):
        for module in SERVERS:
            with self.subTest(module=module.__name__):
                before = os.umask(0o077)  # the units run with it
                try:
                    listener, log = self.listen(module)  # nothing there: a fresh or restored computer
                    self.assertEqual("", log)
                    self.assert_reachable(listener)
                    inode = os.stat(self.path.parent).st_ino
                    listener.close()
                    listener, log = self.listen(module)  # a restart over the old socket, as after a reboot
                finally:
                    os.umask(before)
                self.assertEqual("", log)
                self.assert_reachable(listener)
                self.assertEqual(inode, os.stat(self.path.parent).st_ino)

    def test_a_missing_runtime_folder_is_made(self):
        self.runtime.rmdir()
        listener, _ = self.listen()
        self.assert_reachable(listener)

    def test_a_folder_with_wrong_rights_is_put_right_in_place(self):
        for mode in (0o777, 0o775, 0o700):
            with self.subTest(mode=oct(mode)):
                self.path.parent.mkdir(exist_ok=True)
                self.path.parent.chmod(mode)
                inode = os.stat(self.path.parent).st_ino
                listener, log = self.listen()
                self.assertIn("took it over", log)
                self.assert_reachable(listener)
                self.assertEqual(inode, os.stat(self.path.parent).st_ino)  # containers mount this very folder

    def test_another_owners_folder_is_taken_over_in_place(self):
        self.path.parent.mkdir()
        inode, owners, mine = os.stat(self.path.parent).st_ino, [], os.geteuid()
        with mock.patch.object(helper.os, "geteuid", lambda: mine + 1), \
                mock.patch.object(helper.os, "fchown", lambda fd, uid, gid: owners.append((os.fstat(fd).st_ino, uid))):
            _, log = self.listen()
        self.assertEqual([(inode, mine + 1)], owners)
        self.assertIn("belonged to uid " + str(mine), log)

    def test_a_folder_with_other_content_is_set_aside_not_opened_up(self):
        self.path.parent.mkdir()
        private = self.path.parent / "private.txt"
        private.write_text("keep")
        self.path.parent.chmod(0o700)
        listener, log = self.listen()
        self.assert_reachable(listener)
        aside = [p for p in self.runtime.iterdir() if p.name.startswith("host.set-aside-")]
        self.assertEqual(1, len(aside))
        self.assertEqual((0o700, "keep"), (stat.S_IMODE(aside[0].stat().st_mode), (aside[0] / "private.txt").read_text()))
        self.assertIn("Containers that mount it", log)

    def test_a_link_at_the_folders_name_is_never_followed(self):
        # Before the fix the service made the link's target readable for everyone and worked in it.
        outside = self.runtime.parent / "root-only"
        outside.mkdir(mode=0o700)
        (outside / "helper.sock").write_text("keep")
        self.path.parent.symlink_to(outside)
        listener, _ = self.listen()
        self.assert_reachable(listener)
        self.assertEqual((0o700, "keep"), (stat.S_IMODE(outside.stat().st_mode), (outside / "helper.sock").read_text()))

    def test_a_folder_swapped_after_the_check_changes_nothing_outside(self):
        outside = self.runtime.parent / "root-only"
        outside.mkdir(mode=0o700)
        (outside / "helper.sock").write_text("keep")
        checked = helper.socket_folder
        def then_swapped(*args):
            handle = checked(*args)
            self.path.parent.rename(self.runtime / "moved")
            self.path.parent.symlink_to(outside)
            return handle
        with mock.patch.object(helper, "socket_folder", then_swapped):
            self.listen()
        self.assertEqual((0o700, "keep"), (stat.S_IMODE(outside.stat().st_mode), (outside / "helper.sock").read_text()))
        self.assertTrue(stat.S_ISSOCK(os.stat(self.runtime / "moved" / "helper.sock").st_mode))

    def test_a_socket_that_cannot_be_made_is_said_and_tried_again(self):
        moved = self.runtime.parent / "moved"
        self.runtime.rename(moved)
        self.runtime.symlink_to(moved)  # a link higher up: refused, since any folder could be behind it
        def repaired():
            self.runtime.unlink()
            moved.rename(self.runtime)
        self.during_wait, waits = repaired, []
        listener, log = self.listen(waits=waits)
        self.assertEqual([30], waits)
        self.assertIn("nobody can reach this service", log)
        self.assert_reachable(listener)


class RootAnswersTests(unittest.TestCase):
    """Clients send nothing to a server that is not root; with a root server (the old or the new one) all is as before."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.path = self.root / "board" / "board.sock"
        self.path.parent.mkdir()
        self.received = []
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        listener.bind(str(self.path))
        listener.listen(4)
        self.addCleanup(listener.close)
        def serve():
            while True:
                try:
                    peer, _ = listener.accept()
                except OSError:
                    return
                with peer:
                    line = peer.makefile("rb").readline()
                    if line:
                        self.received.append(json.loads(line))
                        peer.sendall(b'{"status":"success","output":"answer"}\n')
        threading.Thread(target=serve, daemon=True).start()

    def clients(self):
        value = {"runtime_root": str(self.root / "build")}
        fake = type("H", (), {"build_config": lambda _self: value, "profile": {"socket": str(self.path)}})()
        return {"operator": (lambda: helper.call(str(self.path), {"op": "list"}), SystemExit),
                "buildctl host": (lambda: buildctl.host_call({"op": "status"}, str(self.path)), RuntimeError),
                "board client": (lambda: board.call(self.path, {"action": "list"}), OSError),
                "helper note": (lambda: helper.Helper.board_note(fake, "task", "text"), None),
                "update probe": (lambda: helper.Helper.helper_answers(fake), False),
                "installer note": (lambda: lifecycle.board_note(value, "task", "text"), None)}

    def as_uid(self, uid):
        import struct
        real = socket.socket.getsockopt
        return mock.patch.object(socket.socket, "getsockopt", lambda sock, level, name, *size: struct.pack("3i", 1, uid, uid)
                                 if name == socket.SO_PEERCRED else real(sock, level, name, *size), create=True)

    def test_a_server_that_is_not_root_gets_nothing(self):
        for name, (send, refusal) in self.clients().items():
            with self.subTest(client=name), self.as_uid(1000):
                if refusal:
                    with self.assertRaisesRegex(refusal, "not served by root"):
                        send()
                else:
                    self.assertEqual(refusal, send())
        self.assertEqual([], self.received)

    def test_a_root_server_is_used_as_before(self):
        for name, (send, refusal) in self.clients().items():
            with self.subTest(client=name), self.as_uid(0):
                self.assertEqual({None: None, False: True}.get(refusal, "answer"), send())
        self.assertEqual(6, len(self.received))


if __name__ == "__main__":
    unittest.main()
