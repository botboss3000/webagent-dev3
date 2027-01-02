"""Root host helper: approvals, expiry, allow-all windows and caller checks (no root needed)."""
import importlib.util
import os
import shutil
import time
import tempfile
import threading
import unittest
from unittest import mock
from pathlib import Path

spec = importlib.util.spec_from_file_location("host_helper", Path(__file__).resolve().parents[1] / "build-service" / "host_helper.py")
helper_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper_module)
# Fixed caller uids, never the process uid: a check sandbox may itself run as the app uid (1100),
# which would make every "operator" call a trusted app call.
APP, OPERATOR, OTHER, ROOT = 1100, 2001, 4242, 0
TEST_OPERATOR = "webagent-test-operator"
# 12-23, Night S: a broker release that installs from a staged copy (release A): the marker line and an installer
# that takes `staged`. Task trees in these tests carry both, so the running release published from them does too.
STAGED_LIFECYCLE = "STAGED_INSTALL = 1\ndef trial(args):pass\ndef install(args):pass\n"
STAGED_INSTALLER = "def install(tree=None, merged=None, staged=None):\n    pass\n"


# The running user's account name; build sandboxes may run as a uid with no passwd entry, so fall back
# to an account that always exists (the helper resolves operator_account with getpwnam).
def operator_name():
    import pwd
    try:
        return pwd.getpwuid(os.getuid()).pw_name
    except KeyError:
        return "root"

PASS = "correct horse battery"


class HelperTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.now = 1000.0
        import pwd
        profile = {**helper_module.DEFAULTS, "state": self.temp.name, "app_uid": APP,
                   "operator_account": TEST_OPERATOR, "window_openers": ["app", "host"],
                   "approvers": ["app", "host"]}
        # The test host has no operator account; only its name-to-uid lookup is stood in for.
        real = pwd.getpwnam
        account = lambda name: type("P", (), {"pw_uid": OPERATOR, "pw_gid": OPERATOR, "pw_name": name})() if name == TEST_OPERATOR else real(name)
        with mock.patch.object(helper_module.pwd, "getpwnam", side_effect=account):
            self.helper = helper_module.Helper(profile, clock=lambda: self.now,
                                               runner=lambda *a, **k: type("R", (), {"stdout": "up"})())
        assert (self.helper.operator_uid, self.helper.app_uid) == (OPERATOR, APP)

    def tearDown(self):
        self.temp.cleanup()

    def request(self, action="noop", uid=OPERATOR, session=None):
        return self.helper.handle(uid, {"op": "request", "action": action, "requester": {"identity": "t480", **({"session": session} if session else {})}})

    def test_write_waits_for_an_app_decision(self):
        record = self.request()
        self.assertEqual("pending", record["state"])
        with self.assertRaises(PermissionError):
            self.helper.handle(OPERATOR, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "me"})
        done = self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin"})
        self.assertEqual(("done", "admin"), (done["state"], done["decided_by"]))
        self.assertEqual("done", self.helper.handle(OPERATOR, {"op": "status", "id": record["id"]})["state"])

    def test_denied_and_expired_requests_never_run(self):
        denied = self.request()
        self.assertEqual("denied", self.helper.handle(APP, {"op": "decide", "id": denied["id"], "decision": "deny", "admin": "admin"})["state"])
        waiting = self.request()
        self.now += 10 ** 6
        self.assertEqual("pending", self.helper.handle(APP, {"op": "status", "id": waiting["id"]})["state"])  # no expiry by default
        self.helper.profile["request_ttl_seconds"] = 1800
        late = self.request()
        self.now += 1801
        self.assertEqual("expired", self.helper.handle(APP, {"op": "status", "id": late["id"]})["state"])
        with self.assertRaisesRegex(ValueError, "expired"):
            self.helper.handle(APP, {"op": "decide", "id": late["id"], "decision": "approve", "admin": "admin"})

    def test_reads_run_at_once_and_allow_all_covers_a_session_until_it_ends(self):
        self.assertEqual("done", self.request("host_status")["state"])
        self.helper.handle(ROOT, {"op": "allow", "session": "s1", "seconds": 600, "admin": "host:ar"})
        self.helper.handle(ROOT, {"op": "allow", "session": "ssh:t480", "seconds": 600, "admin": "host:ar"})
        app = lambda session: self.helper.handle(APP, {"op": "request", "action": "noop", "requester": {"session": session}})
        self.assertEqual("done", app("s1")["state"])
        self.assertEqual("pending", app("s2")["state"])
        self.assertEqual("done", self.request()["state"])  # SSH identity t480
        self.now += 601
        self.assertEqual("pending", app("s1")["state"])
        self.helper.handle(ROOT, {"op": "allow", "session": "*", "seconds": 600, "admin": "host:ar"})  # page-wide
        self.assertEqual(("done", "done"), (app("s9")["state"], self.request()["state"]))
        self.assertIn("*", self.helper.handle(APP, {"op": "list"})["windows"])
        # The page's time bar: when each live window was opened, never for one that ended.
        opened = self.now
        self.now += 60
        self.assertEqual({"*": opened}, self.helper.handle(APP, {"op": "list"})["window_starts"])
        self.helper.handle(ROOT, {"op": "allow", "session": "*", "seconds": 0, "admin": "host:ar"})
        self.assertEqual({}, self.helper.handle(APP, {"op": "list"})["window_starts"])
        with self.assertRaises(ValueError):
            self.helper.handle(ROOT, {"op": "allow", "session": "s1", "seconds": 86401, "admin": "host:ar"})

    def test_unknown_callers_and_actions_are_refused(self):
        with self.assertRaises(PermissionError):
            self.request(uid=OTHER)
        with self.assertRaises(PermissionError):
            self.helper.handle(OPERATOR, {"op": "list"})
        with self.assertRaises(ValueError):
            self.request("rm_rf")
        # Removed 2026-11-23 with the diagnostics browser-login bridge it rotated the key of.
        with self.assertRaises(ValueError):
            self.request("rotate_browser_login_token")
        self.assertEqual([], self.helper.handle(APP, {"op": "list"})["pending"])

    def wait(self, request_id):
        import time
        for _ in range(200):
            record = self.helper.handle(APP, {"op": "status", "id": request_id})
            if record["state"] not in ("running", "approved"):
                return record
            time.sleep(.01)
        return record

    def approve(self, record, **more):
        self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin", **more})
        return self.wait(record["id"])

    def public_folder(self):
        """A folder every account may enter, in the test's own temporary folder: the card shows a diff only there."""
        import stat
        if not all(os.stat(p).st_mode & stat.S_IXOTH for p in Path(self.temp.name).parents):
            self.skipTest("the temporary folder's parents are not searchable by every account here")
        os.chmod(self.temp.name, 0o755)
        folder = Path(self.temp.name) / "etc"
        folder.mkdir(exist_ok=True)
        os.chmod(folder, 0o755)
        return folder

    def file_write(self, path, content):
        self.helper.profile["editable"] = [self.temp.name + "/*"]
        return self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": str(path), "content": content},
                                        "requester": {"session": "s"}})

    def test_file_write_snapshots_and_reverts_exactly(self):
        target = self.public_folder() / "app.conf"
        target.write_text("old\n")
        os.chmod(target, 0o644)
        self.helper.profile["editable"] = [str(target.parent) + "/*"]
        write = self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": str(target), "content": "new\n"}, "requester": {"session": "s"}})
        self.assertIn("-old", write["preview"]); self.assertIn("+new", write["preview"])
        self.assertEqual(("pending", True), (write["state"], write["root"]))
        self.helper.set_passphrase(PASS)
        self.assertEqual("done", self.approve(write, passphrase=PASS)["state"])
        self.assertEqual("new\n", target.read_text())
        revert = self.helper.handle(APP, {"op": "request", "action": "host_revert", "args": {"request_id": write["id"]}, "requester": {"session": "s"}})
        self.assertEqual("done", self.approve(revert, passphrase=PASS)["state"])
        self.assertEqual("old\n", target.read_text())
        with self.assertRaises(ValueError):  # a write is reverted once
            self.helper.handle(APP, {"op": "request", "action": "host_revert", "args": {"request_id": write["id"]}, "requester": {"session": "s"}})

    def test_the_card_never_shows_a_file_not_every_account_can_read(self):
        """12-23: the card showed the current content of root-only files to the requester before any decision."""
        import hashlib
        secret = self.public_folder() / "secret.conf"
        secret.write_text("token-abc\n")
        os.chmod(secret, 0o600)
        for content in ("token-abc\n", "other\n"):  # the same bytes too: no "No change" answer to test a guess with
            card = self.file_write(secret, content)["preview"]
            current, _, proposed = card.partition("New content")
            self.assertNotIn("token-abc", current)
            self.assertNotIn(hashlib.sha256(b"token-abc\n").hexdigest()[:12], card)
            self.assertIn("10 bytes", current)
            self.assertIn("mode 0600", current)
            self.assertIn("content not shown: only administrators can read this file", current)
            self.assertNotIn("No change", card)
            self.assertTrue(proposed.endswith(content))
        # The same file readable by every account shows the usual diff, unless an ACL could deny one account.
        os.chmod(secret, 0o644)
        card = self.file_write(secret, "other\n")["preview"]
        self.assertIn("-token-abc", card)
        self.assertIn("+other", card)
        with mock.patch.object(helper_module.os, "listxattr", return_value=["system.posix_acl_access"]):
            card = self.file_write(secret, "third\n")["preview"]
        self.assertNotIn("token-abc", card.partition("New content")[0])
        self.assertIn("content not shown", card)

    def test_file_write_never_reads_or_writes_through_a_link(self):
        """12-23: write() used a fixed temporary name and the snapshot copied through links."""
        folder = self.public_folder()
        outside = Path(self.temp.name) / "outside"
        outside.mkdir()
        victim = outside / "victim.conf"
        victim.write_text("victim\n")
        # A link for a folder on the path: refused before anything is read.
        (Path(self.temp.name) / "linked").symlink_to(outside)
        with self.assertRaisesRegex(PermissionError, "link"):
            self.file_write(Path(self.temp.name) / "linked" / "victim.conf", "new\n")
        # A link left at the old fixed temporary name is never written through.
        target = folder / "app.conf"
        target.write_text("old\n")
        (folder / ".app.conf.webagent-host").symlink_to(victim)
        self.helper.set_passphrase(PASS)
        self.assertEqual("done", self.approve(self.file_write(target, "new\n"), passphrase=PASS)["state"])
        self.assertEqual(("new\n", "victim\n"), (target.read_text(), victim.read_text()))
        # The file swapped for a link after the card was made: the write is refused and the link's target untouched.
        record = self.file_write(target, "newer\n")
        target.unlink()
        target.symlink_to(victim)
        self.assertEqual("failed", self.approve(record, passphrase=PASS)["state"])
        self.assertEqual("victim\n", victim.read_text())

    def test_write_replaces_a_link_at_the_name(self):
        folder = Path(self.temp.name)
        victim = folder / "victim"
        victim.write_text("victim")
        name = folder / "answer.json"
        name.symlink_to(victim)
        helper_module.Helper.write(name, b"new", 0o640)
        self.assertEqual(("victim", "new", False), (victim.read_text(), name.read_text(), name.is_symlink()))
        self.assertEqual(0o640, name.stat().st_mode & 0o777)
        self.assertEqual([], [p.name for p in folder.iterdir() if p.name.endswith(".webagent-host")])
        (folder / "linked").symlink_to(folder)
        with self.assertRaises(OSError):
            helper_module.Helper.write(folder / "linked" / "victim", b"x")
        with self.assertRaises(OSError):
            helper_module.remove_file(folder / "linked" / "victim")
        self.assertEqual("victim", victim.read_text())

    def test_paths_outside_the_profile_and_boot_paths(self):
        with self.assertRaises(PermissionError):
            self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": "/etc/passwd", "content": "x"}, "requester": {"session": "s"}})
        boot = Path(self.temp.name) / "boot.cfg"
        self.helper.profile["boot_disk_paths"] = [str(boot)]
        self.helper.handle(ROOT, {"op": "allow", "session": "s", "seconds": 600, "admin": "host:ar"})
        record = self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": str(boot), "content": "x"}, "requester": {"session": "s"}})
        self.assertEqual(("pending", True), (record["state"], record["boot_disk"]))  # allow-all never covers boot/disk
        with self.assertRaisesRegex(PermissionError, "no host approval passphrase"):
            self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin"})
        self.helper.set_passphrase("correct horse battery")
        with self.assertRaisesRegex(PermissionError, "wrong"):
            self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin", "passphrase": "guess"})
        self.assertEqual("done", self.approve(record, passphrase="correct horse battery")["state"])

    def test_file_grants_need_the_passphrase_and_can_be_revoked(self):
        self.helper.handle(ROOT, {"op": "allow", "session": "*", "seconds": 600, "admin": "host:ar"})
        ask = lambda: self.helper.handle(APP, {"op": "request", "action": "files_grant", "args": {"admin": "alex"}, "requester": {"user": "alex"}})
        record = ask()
        self.assertEqual(("pending", True), (record["state"], record["passphrase"]))  # allow-all never covers it
        self.assertEqual(record["id"], ask()["id"])  # a second click finds the same request
        with self.assertRaises(ValueError):
            self.helper.handle(APP, {"op": "request", "action": "files_grant", "args": {"admin": "a/b"}, "requester": {"user": "a/b"}})
        for requester in ({"user": "alex", "session": "chat-1"}, {"user": "someone"}):  # agents and other admins
            with self.assertRaises(PermissionError):
                self.helper.handle(APP, {"op": "request", "action": "files_grant", "args": {"admin": "alex"}, "requester": requester})
        with self.assertRaises(PermissionError):
            self.helper.handle(OPERATOR, {"op": "request", "action": "files_grant", "args": {"admin": "alex"}, "requester": {"user": "alex"}})
        with self.assertRaisesRegex(PermissionError, "no host approval passphrase"):
            self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin"})
        self.helper.set_passphrase("correct horse battery")
        with self.assertRaisesRegex(ValueError, "grant time"):
            self.approve(record, passphrase="correct horse battery", seconds=86401)
        self.assertEqual("done", self.approve(record, passphrase="correct horse battery")["state"])
        page = self.helper.handle(APP, {"op": "list"})
        self.assertEqual(self.now + 3600, page["file_grants"]["alex"])  # 1 h unless the approver sets a time
        terminal = self.helper.handle(APP, {"op": "request", "action": "terminal_grant", "args": {"admin": "alex"}, "requester": {"user": "alex"}})
        self.assertEqual("done", self.approve(terminal, passphrase="correct horse battery", seconds=7200)["state"])
        self.assertEqual(self.now + 7200, self.helper.handle(APP, {"op": "list"})["terminal_grants"]["alex"])
        self.assertTrue(self.helper.handle(APP, {"op": "files_revoke", "kind": "terminal", "admin": "alex", "by": "admin"})["revoked"])
        self.assertEqual({}, self.helper.handle(APP, {"op": "list"})["terminal_grants"])
        self.now += 3601
        self.assertEqual({}, self.helper.handle(APP, {"op": "list"})["file_grants"])  # expired
        self.now -= 3601
        with self.assertRaises(PermissionError):
            self.helper.handle(OPERATOR, {"op": "files_revoke", "admin": "alex", "by": "me"})
        self.assertTrue(self.helper.handle(APP, {"op": "files_revoke", "admin": "alex", "by": "admin"})["revoked"])
        self.assertEqual({}, self.helper.handle(APP, {"op": "list"})["file_grants"])

    def write_request(self, content):
        """A file_write (a root action) from chat session s to an editable temporary file."""
        folder = Path(self.temp.name) / "etc"
        folder.mkdir(exist_ok=True)
        self.helper.profile["editable"] = [str(folder) + "/*"]
        return self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": str(folder / "w.conf"), "content": content}, "requester": {"session": "s"}})

    def test_root_actions_need_the_passphrase_from_the_app(self):
        plain = self.helper.handle(APP, {"op": "request", "action": "noop", "requester": {"session": "s"}})
        self.assertFalse(plain["root"])
        self.assertEqual("done", self.approve(plain)["state"])  # not root-equivalent: no passphrase
        self.assertFalse(any(helper_module.ACTIONS[a].get("root") for a in ("unit_restart", "container_restart", "noop")))
        install = lambda: self.write_request("x")
        record = install()
        self.assertEqual(("pending", True), (record["state"], record["root"]))
        with self.assertRaisesRegex(PermissionError, "no host approval passphrase"):
            self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin"})
        self.helper.set_passphrase(PASS)
        for given, refusal in ((None, "type the host approval passphrase"), ("", "type the host"), ("guess", "wrong")):
            with self.assertRaisesRegex(PermissionError, refusal):
                self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin", "passphrase": given})
        self.assertEqual("pending", self.helper.handle(APP, {"op": "status", "id": record["id"]})["state"])
        self.assertEqual("denied", self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "deny", "admin": "admin"})["state"])
        with mock.patch.object(self.helper, "run_approved"):  # approved; the supervisor itself is not started here
            approved = self.helper.handle(APP, {"op": "decide", "id": install()["id"], "decision": "approve", "admin": "admin", "passphrase": PASS})
        self.assertEqual("approved", approved["state"])

    def test_app_windows_need_the_passphrase_and_then_cover_root_actions(self):
        allow = lambda seconds, **more: self.helper.handle(APP, {"op": "allow", "session": "s", "seconds": seconds, "admin": "admin", **more})
        with self.assertRaisesRegex(PermissionError, "no host approval passphrase"):
            allow(600)
        self.helper.set_passphrase(PASS)
        with self.assertRaisesRegex(PermissionError, "wrong"):
            allow(600, passphrase="guess")
        self.assertEqual({}, self.helper.windows())
        self.assertEqual(self.now + 600, allow(600, passphrase=PASS)["until"])
        write = self.write_request("x\n")
        self.assertEqual(("done", "allow-all"), (self.wait(write["id"])["state"], write["decided_by"]))  # one prompt per window (D1)
        self.assertIsNone(allow(0)["until"])  # ending a window needs no passphrase
        self.assertNotIn("s", self.helper.windows())

    def test_the_host_operator_route_is_root_only(self):
        record = self.write_request("x")
        self.assertEqual([record["id"]], [r["id"] for r in self.helper.handle(ROOT, {"op": "list"})["pending"]])
        self.assertEqual("pending", self.helper.handle(ROOT, {"op": "status", "id": record["id"]})["state"])
        if OPERATOR != ROOT:  # the operator account (release keys) never decides, lists or opens windows
            for message in ({"op": "decide", "id": record["id"], "decision": "approve", "admin": "me"},
                            {"op": "allow", "session": "*", "seconds": 600, "admin": "me"}, {"op": "list"}):
                with self.assertRaises(PermissionError):
                    self.helper.handle(OPERATOR, message)
        with self.assertRaises(PermissionError):
            self.helper.handle(OTHER, {"op": "allow", "session": "*", "seconds": 600, "admin": "me"})
        with mock.patch.object(self.helper, "run_approved"):  # no passphrase is set: root needs none
            decided = self.helper.handle(ROOT, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "host:ar"})
        self.assertEqual(("approved", "host:ar"), (decided["state"], decided["decided_by"]))
        self.assertEqual(self.now + 3600, self.helper.handle(ROOT, {"op": "allow", "session": "*", "seconds": 3600, "admin": "host:ar"})["until"])
        self.assertIn('"caller": "host"', (Path(self.temp.name) / "log.jsonl").read_text())

    def test_window_openers_choose_who_may_open_a_window(self):
        self.helper.set_passphrase(PASS)
        app = lambda seconds: self.helper.handle(APP, {"op": "allow", "session": "*", "seconds": seconds, "admin": "admin", "passphrase": PASS})
        root = lambda seconds: self.helper.handle(ROOT, {"op": "allow", "session": "*", "seconds": seconds, "admin": "host:ar"})
        # Development: both callers open windows.
        self.assertEqual(["app", "host"], self.helper.handle(APP, {"op": "list"})["window_openers"])
        self.assertIsNotNone(app(600)["until"])
        self.assertIsNotNone(root(600)["until"])
        # Production: only the host operator over SSH; the app is refused even with the right
        # passphrase, but may still end a window.
        self.helper.profile["window_openers"] = ["host"]
        self.assertEqual(["host"], self.helper.handle(APP, {"op": "list"})["window_openers"])
        with self.assertRaisesRegex(PermissionError, "sudo buildctl host allow"):
            app(600)
        self.assertIsNone(app(0)["until"])
        self.assertIsNotNone(root(600)["until"])
        # And the reverse, for completeness: an app-only host refuses root's window.
        self.helper.profile["window_openers"] = ["app"]
        with self.assertRaisesRegex(PermissionError, "in the app"):
            root(600)
        self.assertIsNone(root(0)["until"])

    def test_profile_window_openers_are_checked_and_default_to_host_only(self):
        import json
        path = Path(self.temp.name) / "profile.json"
        self.assertEqual(["host"], helper_module.load_profile(path)["window_openers"])  # no file: defaults
        for good in (["app", "host"], ["host"], []):
            path.write_text(json.dumps({"window_openers": good}))
            self.assertEqual(good, helper_module.load_profile(path)["window_openers"])
        for bad in (["app", "everyone"], "app"):
            path.write_text(json.dumps({"window_openers": bad}))
            with self.assertRaises(ValueError):
                helper_module.load_profile(path)

    def test_approvers_choose_who_may_approve_root_requests(self):
        self.helper.set_passphrase(PASS)
        boot = Path(self.temp.name) / "boot.cfg"
        self.helper.profile["boot_disk_paths"] = [str(boot)]
        requests = lambda: [self.write_request("x"),
                            self.helper.handle(APP, {"op": "request", "action": "file_write", "args": {"path": str(boot), "content": "x"}, "requester": {"session": "s"}}),
                            self.helper.handle(APP, {"op": "request", "action": "files_grant", "args": {"admin": "admin"}, "requester": {"user": "admin"}})]
        app = lambda record: self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin", "passphrase": PASS})
        root = lambda record: self.helper.handle(ROOT, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "host:ar"})
        # Development: the page (with the passphrase) and root over SSH both approve.
        self.assertEqual(["app", "host"], self.helper.handle(APP, {"op": "list"})["approvers"])
        with mock.patch.object(self.helper, "run_approved"):
            for record in requests():
                self.assertEqual("approved", app(record)["state"])
            for record in requests():
                self.assertEqual("approved", root(record)["state"])
        # Production: root-equivalent, boot/disk and grant approvals only over SSH, even with
        # the right passphrase; the app may still deny them and approve ordinary actions.
        self.helper.profile["approvers"] = ["host"]
        self.assertEqual(["host"], self.helper.handle(APP, {"op": "list"})["approvers"])
        write, disk, grant = requests()
        for record in (write, disk, grant):
            with self.assertRaisesRegex(PermissionError, "sudo buildctl host approve " + record["id"]):
                app(record)
            self.assertEqual("pending", self.helper.handle(APP, {"op": "status", "id": record["id"]})["state"])
        self.assertEqual("denied", self.helper.handle(APP, {"op": "decide", "id": write["id"], "decision": "deny", "admin": "admin"})["state"])
        self.assertEqual("done", self.approve(self.helper.handle(APP, {"op": "request", "action": "noop", "requester": {"session": "s"}}))["state"])
        with mock.patch.object(self.helper, "run_approved"):
            self.assertEqual("approved", root(disk)["state"])
        # An app-only host refuses root's approvals of the same requests.
        self.helper.profile["approvers"] = ["app"]
        with self.assertRaisesRegex(PermissionError, "in the app"):
            root(grant)

    def test_profile_approvers_are_checked_and_default_to_host_only(self):
        import json
        path = Path(self.temp.name) / "profile.json"
        self.assertEqual(["host"], helper_module.load_profile(path)["approvers"])  # no file: defaults
        path.write_text(json.dumps({"approvers": ["app", "host"]}))
        self.assertEqual(["app", "host"], helper_module.load_profile(path)["approvers"])
        for bad in (["app", "everyone"], "host"):
            path.write_text(json.dumps({"approvers": bad}))
            with self.assertRaisesRegex(ValueError, "approvers"):
                helper_module.load_profile(path)

    def test_helper_update_installs_extras_from_the_new_file(self):
        import json
        service, helper_dir = Path(self.temp.name) / "service", Path(self.temp.name) / "lib"
        service.mkdir()
        helper_dir.mkdir()
        (service / "host_helper.py").write_text("new helper\n")
        (helper_dir / "host_helper.py").write_text("old helper\n")
        config = Path(self.temp.name) / "build.json"
        config.write_text(json.dumps({"service_dir": str(service)}))
        self.helper.profile.update(build_config=str(config), helper_dir=str(helper_dir))
        calls = []

        def runner(command, **_):
            calls.append(command)
            failed = "install" in command and self.fail_install
            return type("R", (), {"returncode": int(failed), "stdout": "files_service current", "stderr": "boom"})()
        self.helper.runner = runner
        self.fail_install = True
        with mock.patch.object(helper_module.os, "chown"), mock.patch.object(helper_module.os, "fchown"), mock.patch.object(self.helper, "install_extras") as old_extras:
            with self.assertRaisesRegex(RuntimeError, "install step failed"):
                self.helper.update_helper("r1")
            self.assertEqual("old helper\n", (helper_dir / "host_helper.py").read_text())  # restored
            self.fail_install = False
            with mock.patch.object(self.helper, "helper_answers", return_value=True), mock.patch.object(helper_module.time, "sleep"):
                self.assertTrue(self.helper.update_helper("r2")["changed"])
            old_extras.assert_not_called()  # the running (old) code no longer installs the extras itself
        self.assertEqual("new helper\n", (helper_dir / "host_helper.py").read_text())
        self.assertIn(["/usr/bin/python3", "-I", str(helper_dir / "host_helper.py"), "install", "r2"], calls)
        install_at = calls.index(["/usr/bin/python3", "-I", str(helper_dir / "host_helper.py"), "install", "r2"])
        self.assertTrue(any("restart" in c for c in calls[install_at + 1:]))  # installed before the restart

    def test_supervisor_update_installs_the_root_owned_operator_command(self):
        target = Path(self.temp.name) / "sbin" / "buildctl"
        target.parent.mkdir()
        self.helper.profile["operator_command"] = str(target)
        with mock.patch.object(helper_module.os, "chown"), mock.patch.object(helper_module.os, "fchown"):
            self.assertTrue(self.helper.update_operator_command())
            self.assertFalse(self.helper.update_operator_command())  # current: unchanged
        text = target.read_text()
        self.assertIn(str(self.helper.helper_path()) + ' operator "$@"', text)
        self.assertNotIn("buildctl.py", text.split("\n", 2)[2])  # never runs a checkout's buildctl
        self.assertEqual(0o755, target.stat().st_mode & 0o777)

    def test_file_log_reads_newest_first(self):
        import json
        with (Path(self.temp.name) / "files-log.jsonl").open("w") as stream:
            for n in range(3):
                stream.write(json.dumps({"op": "write", "n": n}) + "\n")
        self.assertEqual([2, 1], [e["n"] for e in self.helper.file_log(2)])

    def test_wrong_passphrases_lock_for_fifteen_minutes(self):
        self.helper.set_passphrase("correct horse battery")
        for _ in range(5):
            with self.assertRaisesRegex(PermissionError, "wrong"):
                self.helper.check_passphrase("nope")
        with self.assertRaisesRegex(PermissionError, "too many"):
            self.helper.check_passphrase("correct horse battery")
        self.now += 901
        self.helper.check_passphrase("correct horse battery")
        # An empty or missing passphrase is refused without counting towards the lock.
        for _ in range(6):
            for given in ("", None):
                with self.assertRaisesRegex(PermissionError, "type the host approval passphrase"):
                    self.helper.check_passphrase(given)
        self.helper.check_passphrase("correct horse battery")
        with self.assertRaises(ValueError):
            self.helper.set_passphrase("short")

    def test_units_and_containers_come_from_the_profile(self):
        with self.assertRaises(ValueError):
            self.request("unit_restart")  # missing args refused first

    def test_unlisted_unit_is_refused(self):
        with self.assertRaises(PermissionError):
            self.helper.handle(APP, {"op": "request", "action": "unit_restart", "args": {"unit": "ssh.service"}, "requester": {"session": "s"}})

    def test_log_records_every_step(self):
        record = self.request()
        self.helper.handle(APP, {"op": "decide", "id": record["id"], "decision": "approve", "admin": "admin"})
        events = [line for line in (Path(self.temp.name) / "log.jsonl").read_text().splitlines()]
        self.assertEqual(3, len(events))



class SupervisorTests(unittest.TestCase):
    """broker_install keeps the last-known-good release and restores it when the health test fails."""
    TREE = "ab" * 32

    def setUp(self):
        import json, pwd
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.state_root = root / "jobs"
        build = self.state_root / "coordination/trees" / self.TREE / "v3/build-service"
        build.mkdir(parents=True)
        (build / "lifecycle.py").write_text(STAGED_LIFECYCLE)
        (build / "install.py").write_text(STAGED_INSTALLER)
        (self.state_root / "job1.json").write_text(json.dumps({"status": "completed"}))
        self.install_root = root / "install"
        self.install_root.mkdir()
        os.chmod(self.install_root, 0o755)
        self.config = root / "build-service.json"
        self.config.write_text(json.dumps({"service_dir": "/releases/old", "state_root": str(self.state_root), "instance": "development",
                                           "install_root": str(self.install_root)}))
        (root / "units").mkdir()
        self.unit = root / "units" / "webagent-build-development.service"
        self.unit.write_text("ExecStart=/releases/old/bootstrap.py\n")
        self.commands, self.healthy, self.trial_rc = [], True, 0
        profile = {**helper_module.DEFAULTS, "state": str(root / "host"), "app_uid": APP, "health_seconds": 120,
                   "operator_account": operator_name(), "build_config": str(self.config), "unit_dir": str(root / "units")}
        self.helper = helper_module.Helper(profile, clock=lambda: 1000.0, runner=self.fake)
        # Release folders live under the temporary root; install.py's copy is the task tree's bytes when first read.
        self.helper.release_dir = self.release_dir
        # Root is faked: the staged copy and the task trees belong to the account running the tests.
        self.helper.ROOT = (os.getuid(), os.getgid())
        self.helper.service_uid = os.getuid
        # The install waits (wait_for_gap, wait_for_running_jobs) look twice 5 s apart with time.sleep; their loops run
        # on the injected clock, so only the real pause is skipped here (12-22: 19 tests x 10 s of each broker gate).
        import time as real_time
        from unittest import mock
        fast = type("FastTime", (), {name: staticmethod(getattr(real_time, name)) for name in dir(real_time)
                                     if not name.startswith("_") and callable(getattr(real_time, name))})
        fast.sleep = staticmethod(lambda seconds: None)
        patcher = mock.patch.object(helper_module, "time", fast)
        patcher.start()
        self.addCleanup(patcher.stop)

    def tearDown(self):
        self.temp.cleanup()

    def release_dir(self, service_dir):
        """A release folder as install.py leaves it: published on first use from the task tree's current bytes."""
        import json
        folder = Path(self.temp.name) / "published" / Path(service_dir).name
        if not folder.exists():
            folder.mkdir(parents=True)
            fixed = {source: (installed, key) for installed, (key, source) in helper_module.INSTALLED_FILES.items()}
            manifest = {"modules": {}}
            for path in sorted((self.helper.tree_root(self.TREE) / "v3/build-service").glob("*")):
                # Only plain files: a planted fifo would block this read forever when a helper without the staged
                # install (12-25 review: HEAD's) reaches the install instead of refusing first.
                if path.is_symlink() or not path.is_file():
                    continue
                body = path.read_bytes()
                digest = helper_module.hashlib.sha256(body).hexdigest()
                installed, key = fixed.get(path.name, (path.name, None))
                (folder / installed).write_bytes(body)
                if key:
                    manifest[key] = digest
                else:
                    manifest["modules"][path.name] = digest
            (folder / "installed.json").write_text(json.dumps(manifest))
        return folder

    def fake(self, command, **_):
        import json
        self.commands.append(command)
        out = ""
        if "maintenance" in command:
            self.broker_maintenance(command)
        if "install" in command:  # the installer repoints config and unit at the new release
            self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
            self.unit.write_text("ExecStart=/releases/new/bootstrap.py\n")
            out = json.dumps({"installed": True, "version": "new"})
        if command[:2] == ["systemctl", "is-active"]:
            out = "active" if self.healthy else "failed"
        if "trial" in command:  # lifecycle.py trial: a passing report, or the stage that failed
            return type("R", (), {"returncode": self.trial_rc, "stdout": '{"passed": true}' if not self.trial_rc else "",
                                  "stderr": "Install trial failed, nothing installed: ui_mount: PermissionError: [Errno 13]"})()
        return type("R", (), {"returncode": 0, "stdout": out, "stderr": ""})()

    def broker_maintenance(self, command):
        """What the broker writes to coordination/maintenance.json for a maintenance call that took effect."""
        import json
        action = command[command.index("maintenance") + 1]
        task = command[command.index("--task-id") + 1] if "--task-id" in command else None
        if action in ("drain", "hold", "resume"):
            folder = self.state_root / "coordination"
            folder.mkdir(exist_ok=True)
            (folder / "maintenance.json").write_text(json.dumps({"drained": action == "drain",
                                                                 "task_id": task if action != "resume" else None,
                                                                 **({"held": True, "since": 1.0} if action == "hold" else {})}))

    def maintenance_file(self, state=None):
        import json
        path = self.state_root / "coordination" / "maintenance.json"
        if state is not None:
            path.parent.mkdir(exist_ok=True)
            path.write_text(json.dumps(state))
        return json.loads(path.read_text()) if path.exists() else None

    def install(self, task="t-1"):
        request = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                           "args": {"task_id": task, "tree_hash": self.TREE}})
        self.assertIn("old", request["preview"])
        run = lambda command, timeout=30: self.fake(command).stdout
        return request, lambda: self.helper.install_broker(request["args"], request["id"], run)

    def test_a_running_production_release_counts_as_busy(self):
        import json
        (self.state_root / "production").mkdir()
        record = self.state_root / "production" / "f7749ee1-5023-45eb-afec-79b2ca271d05.json"
        record.write_text(json.dumps({"status": "running"}))
        with self.assertRaisesRegex(RuntimeError, "production f7749ee1"):
            self.helper.require_idle()
        record.write_text(json.dumps({"status": "published"}))
        self.helper.require_idle()

    def test_healthy_install_keeps_the_new_release(self):
        request, install = self.install()
        result = install()
        self.assertEqual(("new", "/releases/old", True), (result["installed_release"], result["previous_release"], result["health"]["healthy"]))
        self.assertIn("/releases/new", self.config.read_text())
        # lifecycle.py install leaves the unit stopped; the helper starts it before the health test.
        self.assertIn(["systemctl", "start", "webagent-build-development.service"], self.commands)
        # Drained only once approved, resumed after the install.
        maintenance = [c[c.index("maintenance") + 1] for c in self.commands if "maintenance" in c]
        self.assertEqual(["hold", "drain", "resume"], maintenance)  # 12-21: new starts held during the gap wait
        self.assertEqual(("trial", "runuser"), (self.commands[0][3], self.commands[1][0]))  # 12-23, Night S: always tried first

    def scripted_maintenance(self, replies, late=None):
        """Maintenance calls answer from replies: "ok" (takes effect), "fail" (refused, no effect), "timeout" (no answer,
        no effect) or "landed" (no answer, took effect). late=(reads, call): the broker carries out that call once the
        helper has read its maintenance file that many times (a call that landed after its client gave up)."""
        import subprocess
        calls, real, reads = [], self.fake, [0]
        def runner(command, **kwargs):
            if "maintenance" not in command:
                return real(command, **kwargs)
            calls.append(command[command.index("maintenance") + 1])
            reply = replies.pop(0) if replies else "ok"
            if reply in ("ok", "landed"):
                self.broker_maintenance(command)
            if reply in ("timeout", "landed"):
                raise subprocess.TimeoutExpired(command, 60)
            return type("R", (), {"returncode": 0 if reply == "ok" else 1, "stdout": "", "stderr": "[Errno 11] busy"})()
        read = type(self.helper).maintenance_state.__get__(self.helper)  # the real read, not an earlier script's
        def state():
            reads[0] += 1
            if late and reads[0] == late[0]:
                self.broker_maintenance(late[1])
            return read()
        self.helper.runner, self.helper.maintenance_state = runner, state
        self.helper.profile["health_seconds"] = 10
        return calls

    def test_a_refused_drain_or_resume_is_sent_again_until_it_answers(self):
        """A broker just (re)started refuses its socket for a few seconds."""
        calls = self.scripted_maintenance(["fail", "fail", "ok"])
        self.helper.maintenance("drain", "t-1")
        self.assertEqual(calls, ["drain"] * 3)
        calls = self.scripted_maintenance(["fail", "ok"])
        self.helper.resume_when_answering("t-1")
        self.assertEqual(calls, ["resume"] * 2)
        self.assertEqual({"drained": False, "task_id": None}, self.maintenance_file())
        # Hold is asked once, as before.
        calls = self.scripted_maintenance(["fail"] * 5)
        with self.assertRaisesRegex(RuntimeError, "maintenance hold failed"):
            self.helper.maintenance("hold", "t-1")
        self.assertEqual(calls, ["hold"])

    def test_a_timed_out_call_is_never_sent_again_and_its_effect_decides(self):
        """12-20: a drain that timed out drained the broker minutes later; another one sent meanwhile could land after
        a resume. The broker's file decides, and nothing more is sent."""
        calls = self.scripted_maintenance(["landed"])
        self.helper.maintenance("drain", "t-1")
        self.assertEqual(calls, ["drain"])
        calls = self.scripted_maintenance(["timeout"], late=(3, ["maintenance", "drain", "--task-id", "t-1"]))
        self.helper.maintenance("drain", "t-1")
        self.assertEqual(calls, ["drain"])
        calls = self.scripted_maintenance(["landed"])
        self.helper.maintenance("resume", "t-1")
        self.assertEqual(calls, ["resume"])
        # Drained by another task is not this drain; a call that never lands fails after a bounded wait (the test's
        # clock stands still, so the attempt cap ends it), sending nothing more.
        self.maintenance_file({"drained": True, "task_id": "other"})
        calls = self.scripted_maintenance(["timeout"])
        with self.assertRaisesRegex(helper_module.MaintenanceUnanswered, "no answer within 60 s"):
            self.helper.maintenance("drain", "t-1")
        self.assertEqual(calls, ["drain"])
        # A held broker is not resumed.
        self.maintenance_file({"drained": False, "task_id": "t-1", "held": True})
        self.scripted_maintenance(["timeout"])
        with self.assertRaises(helper_module.MaintenanceUnanswered):
            self.helper.maintenance("resume", "t-1")

    def test_the_wait_is_bounded_by_health_seconds(self):
        ticks = iter(range(1000, 10**6, 3))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        calls = self.scripted_maintenance(["fail"] * 100)
        with mock.patch.object(helper_module.time, "sleep", sleeps.append):
            with self.assertRaisesRegex(RuntimeError, "drain failed"):
                self.helper.maintenance("drain", "t-1")
        self.assertLessEqual(len(calls), 5)  # 10 s at 3 s a tick, 2 s apart
        self.assertEqual(len(calls) - 1, len(sleeps))

    def refused_install(self, replies, late=None, before=None):
        request, install = self.install()
        calls = self.scripted_maintenance(replies, late)
        if before:
            self.helper.maintenance_state = (lambda read: lambda: (before(), read())[1])(self.helper.maintenance_state)
        with self.assertRaisesRegex(RuntimeError, "maintenance drain"):
            install()
        self.assertFalse(any("install" in c and "trial" not in c and "leave-queue" not in c for c in self.commands[1:]),
                         "nothing installed")
        self.assertNotIn("drain", calls[calls.index("resume"):] if "resume" in calls else [])
        return calls

    def test_a_refused_drain_resumes_its_own_hold_and_installs_nothing(self):
        calls = self.refused_install(["ok"] + ["fail"] * 6 + ["ok"])
        self.assertEqual(["hold"] + ["drain"] * 6 + ["resume"], calls)
        self.assertEqual({"drained": False, "task_id": None}, self.maintenance_file())

    def test_a_drain_that_lands_after_the_request_gave_up_is_resumed(self):
        """12-20 DRAIN TIMEOUT LEAVES DRAINED: the call timed out, the drain landed later, and nothing resumed it. Here it
        lands while the refused request still watches (the 9th read of the file); one landing after that is not caught."""
        calls = self.refused_install(["ok", "timeout"], late=(9, ["maintenance", "drain", "--task-id", "t-1"]))
        self.assertEqual(["hold", "drain", "resume"], calls)
        self.assertEqual({"drained": False, "task_id": None}, self.maintenance_file())

    def test_an_unreadable_maintenance_file_resumes_nothing(self):
        """Without the broker's file nothing proves whose drain it is: the hold lapses by itself (park_after_minutes)."""
        calls = self.refused_install(["ok"] + ["fail"] * 20, before=lambda: self.maintenance_file({"drained": True, "task_id": "t-1"})
                                     and (self.state_root / "coordination" / "maintenance.json").write_text("{not json"))
        self.assertNotIn("resume", calls)

    def test_another_tasks_drain_is_never_resumed(self):
        calls = self.refused_install(["ok"] + ["fail"] * 20,
                                     before=lambda: self.maintenance_file({"drained": True, "task_id": "other"}))
        self.assertNotIn("resume", calls)
        self.assertEqual({"drained": True, "task_id": "other"}, self.maintenance_file())

    def with_trial(self):
        """Point the running release at a lifecycle.py that has the trial (12-23, Night S: release_dir maps it to the published
        release "old", which has it as well)."""
        import json
        old = Path(self.temp.name) / "releases/old"
        old.mkdir(parents=True)
        (old / "lifecycle.py").write_text("def install(args):pass\ndef trial(args):pass\n")
        config = json.loads(self.config.read_text())
        config["service_dir"] = str(old)
        self.config.write_text(json.dumps(config))

    def test_the_trial_runs_before_the_drain_and_a_failure_installs_nothing(self):
        """12-19: an untested broker install broke every session's UI stage; the trial runs first, beside the running broker."""
        self.with_trial()
        self.trial_rc = 1
        request, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "ui_mount: PermissionError"):
            install()
        # Nothing drained, stopped or installed: only the trial ran.
        self.assertEqual(len(self.commands), 1)
        self.assertIn("/releases/old", self.config.read_text())
        self.trial_rc = 0
        request, install = self.install()
        result = install()
        trial = [c for c in self.commands if "trial" in c]
        self.assertEqual(self.commands[1], trial[1])
        staged = str(self.install_root / "staged" / request["id"])
        self.assertEqual(trial[1][-4:], ["--install-tree", self.TREE, "--staged", staged])  # 12-23, Night S: the staged copy
        self.assertEqual(result["trial"], {"passed": True})

    def test_an_install_the_trial_holds_back_waits_and_starts_by_itself(self):
        """A refused install no longer fails: it waits (nothing drained) and is retried from its retry time on."""
        self.with_trial()
        self.trial_rc = helper_module.TRIAL_WAIT
        waiting = '{"waiting": "behind task task-a (session Agent tools cleanup): it changes the same lines"}'
        real = self.fake
        def fake(command, **kw):
            if "trial" in command and self.trial_rc == helper_module.TRIAL_WAIT:
                self.commands.append(command)
                return type("R", (), {"returncode": helper_module.TRIAL_WAIT, "stdout": waiting, "stderr": ""})()
            return real(command, **kw)
        self.helper.runner = fake
        notes = []
        self.helper.board_note = lambda task, text, passive=False: notes.append((task, text))
        request = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                           "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        record = self.helper.load(request["id"])
        record["state"] = "running"
        self.helper.settle(record)
        record = self.helper.load(request["id"])
        self.assertEqual(record["state"], "approved")
        self.assertIn("behind task task-a (session Agent tools cleanup)", record["waiting_for"])
        self.assertEqual(record["retry_at"], 1000.0 + helper_module.ROLLBACK_SECONDS)
        self.assertEqual([c for c in self.commands if "maintenance" in c], [])
        self.assertEqual([t for t, _ in notes], ["t-1"])
        # Not before its retry time; a second wait posts no second note.
        self.helper.start_waiting()
        self.assertEqual([c for c in self.commands if c[0] == "systemd-run"], [])
        record["state"] = "running"
        self.helper.settle(record)
        self.assertEqual(len(notes), 1)
        self.helper.clock = lambda: 1000.0 + helper_module.ROLLBACK_SECONDS
        self.helper.start_waiting()
        self.assertEqual(len([c for c in self.commands if c[0] == "systemd-run"]), 1)

    def test_a_repeat_install_request_gets_the_one_already_made(self):
        """Item 4: rerunning the install (its caller stopped by a harness limit) reports the real request, not a new one."""
        first = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        again = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        self.assertEqual((again["id"], again["repeat"]), (first["id"], True))
        # Done and still the running broker: the same; refused (failed) or reverted: a new request.
        record = self.helper.load(first["id"])
        record.update(state="done", result={"installed_release": "old"})
        self.helper.save(record)
        self.assertEqual(self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                                  "args": {"task_id": "t-1", "tree_hash": self.TREE}})["id"], first["id"])
        record.update(state="failed")
        self.helper.save(record)
        self.assertNotEqual(self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                                     "args": {"task_id": "t-1", "tree_hash": self.TREE}})["id"], first["id"])

    def test_the_owner_gets_a_note_when_its_install_goes_live(self):
        notes = []
        self.helper.board_note = lambda task, text, passive=False: notes.append((task, text))
        request, install = self.install()
        install()
        self.assertEqual([t for t, _ in notes], ["t-1"])
        self.assertIn("is live for every session", notes[0][1])
        self.assertIn("Finish your task now", notes[0][1])

    def test_an_ordered_release_makes_the_live_note_information_only(self):
        import json
        notes = []
        self.helper.board_note = lambda task, text, passive=False: notes.append((text, passive))
        (self.state_root / "coordination").mkdir(exist_ok=True)
        (self.state_root / "coordination/items.json").write_text(json.dumps(
            {"k": {"task_id": "t-1", "install_release": {"state": "pending"}}}))
        request, install = self.install()
        install()
        text, passive = notes[-1]
        self.assertTrue(passive)
        self.assertIn("The broker now sends the release you ordered", text)
        self.assertNotIn("Finish your task now", text)
        for unread in ("{", "[]", json.dumps({"k": {"task_id": "t-1", "install_release": {"state": "ended"}}})):
            (self.state_root / "coordination/items.json").write_text(unread)
            self.assertFalse(self.helper.release_ordered("t-1"), unread)

    def test_a_paused_release_holds_the_install_drain_only_for_its_hold_time(self):
        import json
        (self.state_root / "job2.json").write_text(json.dumps({"status": "needs_decision", "operation": "ui_deploy",
                                                                "ui_test_failure": {"at": 1000.0 - 299}}))
        self.assertEqual(["job2.json"], self.helper.busy())
        (self.state_root / "job2.json").write_text(json.dumps({"status": "needs_decision", "operation": "ui_deploy",
                                                                "ui_test_failure": {"at": 1000.0 - 300}}))
        self.assertEqual([], self.helper.busy())

    def test_a_release_without_the_staged_install_is_refused_before_the_trial(self):
        """12-23, Night S (was: a release without the trial skipped it): neither the running release nor the task's copy
        carries the staged install, so nothing runs; the refusal names the one way out."""
        old = Path(self.temp.name) / "published/old"
        old.mkdir(parents=True)
        (old / "lifecycle.py").write_text("def install(args):pass\n")
        (self.helper.tree_root(self.TREE) / "v3/build-service/lifecycle.py").write_text("def install(args):pass\n")
        request, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "carry the staged install.*Rebase the task.*request the install again"):
            install()
        self.assertEqual(self.commands, [])

    def revert_request(self, release, task="t-1"):
        import json
        folder = self.state_root / "coordination"
        folder.mkdir(exist_ok=True)
        (folder / "broker-rollback.json").write_text(json.dumps({"release": release, "task": task, "tasks": ["t-2"],
                                                                  "why": "its own release 1234abcd failed", "kind": "own_release"}))
        return folder

    def installed(self):
        """One done supervised install of release "new" over "old"; returns its request."""
        request, install = self.install()
        target = self.helper.load(request["id"])
        target.update(state="done", result=install(), finished_at=1000.0)
        self.helper.save(target)
        self.commands.clear()
        return target

    def test_the_revert_check_closes_its_folder_on_every_path(self):
        """Review desk 12-23: the folder handle stays open from the request read to the answer; no path may leak it."""
        def open_files():  # only handles into this test's own folder: other threads of the run open files too
            inside = []
            for fd in os.listdir("/proc/self/fd"):
                try:
                    target = os.readlink("/proc/self/fd/" + fd)
                except OSError:  # closed meanwhile
                    continue
                if target.startswith(self.temp.name):
                    inside.append(target)
            return sorted(inside)
        before = open_files()
        self.assertIsNone(self.auto_revert([]))                       # no coordination folder yet
        folder = self.revert_request("another")                       # a request for another release
        self.assertEqual("the request does not name the running broker", self.auto_revert([])["why"])
        self.assertIsNone(self.auto_revert([]))                       # answered: no request left
        (folder / "broker-rollback.json").write_text("not json")      # an unreadable request
        self.assertEqual("the request does not name the running broker", self.auto_revert([])["why"])
        self.revert_request("old")                                    # the running broker, no supervised install
        self.assertEqual("no supervised broker_install installed the running broker", self.auto_revert([])["why"])
        self.assertEqual(before, open_files())

    def test_the_revert_answer_never_follows_a_link(self):
        """12-23: the answer was written and chowned through broker-rollback.done.json by path."""
        import json
        folder = self.revert_request("old")
        victim = self.state_root / "victim.json"
        victim.write_text("victim")
        (folder / helper_module.ROLLBACK_DONE).symlink_to(victim)
        outcome = self.auto_revert([])
        done = folder / helper_module.ROLLBACK_DONE
        self.assertEqual(("victim", False), (victim.read_text(), done.is_symlink()))
        self.assertEqual(json.loads(done.read_text())["outcome"]["why"], outcome["why"])
        self.assertFalse((folder / "broker-rollback.json").exists())

    def test_a_pipe_or_link_as_the_revert_request_is_answered_without_blocking(self):
        """12-23: a pipe at the request's name blocked the helper's revert thread; a link was refused every pass."""
        import json, threading
        folder = self.state_root / "coordination"
        folder.mkdir(exist_ok=True)
        request = folder / "broker-rollback.json"
        os.mkfifo(request)
        # A blocking open would wait for a writer: this opens the other end after 10 s, so a regression fails the
        # timing check below instead of hanging the suite.
        finished = threading.Event()
        def unblock():
            if not finished.wait(10):
                try:
                    os.close(os.open(request, os.O_WRONLY | os.O_NONBLOCK))
                except OSError:
                    pass
        threading.Thread(target=unblock, daemon=True).start()
        started = time.monotonic()
        outcome = self.auto_revert([])
        finished.set()
        self.assertLess(time.monotonic() - started, 5)
        self.assertEqual(outcome["why"], "the request does not name the running broker")
        self.assertFalse(os.path.lexists(request))
        # A link at the request's name is answered the same way and never read through.
        secret = self.state_root / "secret.json"
        secret.write_text(json.dumps({"release": "old", "token": "abc"}))
        request.symlink_to(secret)
        outcome = self.auto_revert([])
        self.assertEqual(outcome["why"], "the request does not name the running broker")
        self.assertNotIn("abc", (folder / helper_module.ROLLBACK_DONE).read_text())
        self.assertFalse(os.path.lexists(request))

    def auto_revert(self, notes):
        with mock.patch.object(helper_module.time, "sleep"), \
                mock.patch.object(self.helper, "board_note", lambda task, text, passive=False: notes.append((task, text))):
            return self.helper.auto_revert()

    def test_a_revert_rechecks_the_running_broker_after_taking_the_install_lock(self):
        """Review 12-20 #1: an install finishing while the revert waited for the lock was reverted to the release before."""
        import fcntl, json
        self.installed()
        self.revert_request("new")
        real = fcntl.flock
        def newer_install_meanwhile(fd, op):
            # Another task's stacked install completes while this revert waits for the lock.
            config = json.loads(self.config.read_text())
            config["service_dir"] = "/releases/newer"
            self.config.write_text(json.dumps(config))
            later = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                             "args": {"task_id": "t-9", "tree_hash": self.TREE}})
            record = self.helper.load(later["id"])
            record.update(state="done", result={"installed_release": "newer"}, finished_at=2000.0)
            self.helper.save(record)
            return real(fd, op)
        notes = []
        with mock.patch.object(fcntl, "flock", newer_install_meanwhile):
            outcome = self.auto_revert(notes)
        self.assertFalse(outcome["reverted"])
        self.assertIn("changed while this revert waited for the install lock", outcome["why"])
        self.assertIn("/releases/newer", self.config.read_text())
        self.assertEqual([c for c in self.commands if "maintenance" in c], [])

    def test_a_revert_that_cannot_run_is_answered_once_where_the_broker_reads_it(self):
        """Review 12-20 #3: an impossible revert was requested again every minute with new notes and drains."""
        import json
        folder = self.revert_request("old")  # the running broker, but no supervised install made it
        notes = []
        outcome = self.auto_revert(notes)
        self.assertEqual(outcome["why"], "no supervised broker_install installed the running broker")
        done = json.loads((folder / helper_module.ROLLBACK_DONE).read_text())
        self.assertEqual((done["request"]["release"], done["outcome"]["reverted"]), ("old", False))
        self.assertEqual((folder / helper_module.ROLLBACK_DONE).stat().st_uid, folder.stat().st_uid)
        self.assertEqual([t for t, _ in notes], ["t-1", "t-2"])
        self.assertIn("could not be reverted", notes[0][1])
        self.assertIn("an operator decides", notes[0][1])
        self.assertEqual([c for c in self.commands if "maintenance" in c], [])

    def test_a_revert_reports_a_failed_health_test(self):
        """Review 12-20 #4: the revert's health result was ignored and the notes said "reverted, retry"."""
        self.installed()
        self.revert_request("new")
        self.helper.profile["health_seconds"] = 0
        self.healthy = False
        notes = []
        outcome = self.auto_revert(notes)
        self.assertEqual((outcome["reverted"], outcome["healthy"]), (True, False))
        self.assertIn("the health test failed", notes[0][1])
        self.assertNotIn("Retry", notes[0][1])

    def test_a_drain_left_by_a_stopped_or_failed_resume_is_resumed_later(self):
        """Review 12-20 #4: a failed resume, or a helper stopped after the restore, left the broker drained."""
        self.installed()
        self.revert_request("new")
        notes = []
        with mock.patch.object(self.helper, "resume_when_answering", side_effect=RuntimeError("Connection refused")):
            outcome = self.auto_revert(notes)
        self.assertTrue(outcome["reverted"])
        self.assertIn("Connection refused", outcome["resume"])
        self.assertIn("still drained", notes[0][1])
        # The mark stays until a resume succeeds: the next pass (or the helper starting again) resumes the drain.
        self.assertTrue(self.helper.revert_mark().exists())
        self.commands.clear()
        self.assertTrue(self.helper.resume_leftover_revert())
        self.assertFalse(self.helper.revert_mark().exists())
        self.assertEqual([c[c.index("maintenance") + 1:] for c in self.commands if "maintenance" in c],
                         [["resume", "--task-id", "broker-auto-revert"]])
        self.assertIsNone(self.helper.resume_leftover_revert())
        # The watcher's first pass runs at once, before any sleep, so a restarted helper resumes without delay.
        import inspect
        loop = inspect.getsource(helper_module.watch_rollbacks)
        self.assertLess(loop.index("resume_leftover_revert"), loop.index("time.sleep"))

    def test_a_corrected_tree_under_the_same_hash_is_a_new_request(self):
        """12-22: the tree hash names the folder, not its bytes; a correction got the old finished request back."""
        args = {"task_id": "t-1", "tree_hash": self.TREE}
        ask = lambda: self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"}, "args": dict(args)})
        first = ask()
        self.assertEqual(ask()["id"], first["id"])  # a true repeat still gets the same one
        (self.helper.tree_root(self.TREE) / "v3/build-service/host.py").write_text("# corrected\n")
        second = ask()
        self.assertNotEqual(second["id"], first["id"])
        self.assertFalse(second.get("repeat"))
        self.assertEqual(ask()["id"], second["id"])  # and repeating the correction gets the correction

    def test_the_same_bytes_from_another_tree_folder_are_a_repeat(self):
        """12-23: a repeat is recognised by the broker files' content, not by the tree folder's name."""
        first = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        other = "cd" * 32
        shutil.copytree(self.helper.tree_root(self.TREE), self.helper.tree_root(other))
        again = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": other}})
        self.assertEqual((again["id"], again["repeat"]), (first["id"], True))
        # Review 12-23: a request not started yet moves to the new folder, so pruning the old one cannot break it.
        shutil.rmtree(self.helper.tree_root(self.TREE))
        self.assertEqual(again["args"]["tree_hash"], other)
        self.assertEqual(self.helper.load(first["id"])["args"]["tree_hash"], other)
        self.assertIn(other[:12], self.helper.load(first["id"])["preview"])
        # An approved request never switches folders: a third folder with the same bytes gets it back unchanged.
        record = self.helper.load(first["id"])
        record["state"] = "approved"
        self.helper.save(record)
        third = "ef" * 32
        shutil.copytree(self.helper.tree_root(other), self.helper.tree_root(third))
        kept = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                        "args": {"task_id": "t-1", "tree_hash": third}})
        self.assertEqual((kept["id"], kept["args"]["tree_hash"]), (first["id"], other))
        (self.helper.tree_root(other) / "v3/build-service/host.py").write_text("# changed\n")
        changed = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                           "args": {"task_id": "t-1", "tree_hash": other}})
        self.assertNotEqual(changed["id"], first["id"])

    def test_an_install_without_per_file_digests_is_refused_before_anything_stops(self):
        """A request made before 12-23 (no files/base_files) is refused up front: no trial, drain or stop, and it says to request again."""
        request, install = self.install()
        record = self.helper.load(request["id"])
        for missing in ("files", "base_files"):  # each half of the check
            kept = dict(record)
            kept.pop(missing, None)
            self.helper.save(kept)
            with self.assertRaisesRegex(RuntimeError, "no approved per-file or merge-base digests.*request the install again"):
                install()
            self.assertEqual([c for c in self.commands if "trial" in c or "install" in c or c[:2] == ["systemctl", "stop"]], [])

    def test_an_approved_install_refuses_bytes_other_than_the_approved_ones(self):
        """12-23 security fix: the task folder stays writable after approval; the install checks its bytes again."""
        request, install = self.install()
        content = self.helper.load(request["id"])["content"]
        self.assertIn("Broker files sha256 " + content[:16], request["preview"])
        host = self.helper.tree_root(self.TREE) / "v3/build-service/host.py"
        # Changed after approval: refused before the trial, nothing run.
        host.write_text("# changed after approval\n")
        with self.assertRaisesRegex(RuntimeError, "changed after approval.*request the install again"):
            install()
        self.assertEqual([c for c in self.commands if "trial" in c or "install" in c], [])
        # Changed between the trial and the install: refused before the broker is stopped.
        record = self.helper.load(request["id"])
        record["content"], record["files"] = self.helper.tree_content(self.TREE, with_files=True)
        self.helper.save(record)
        real = self.helper.install_trial
        def trial_then_edit(args, request_id, *staged):
            result = real(args, request_id, *staged)
            host.write_text("# changed during the trial\n")
            return result
        self.helper.install_trial = trial_then_edit
        with self.assertRaisesRegex(RuntimeError, "changed after approval"):
            install()
        self.assertEqual([c for c in self.commands if c[:2] == ["systemctl", "stop"]], [])
        self.helper.install_trial = real
        # Bytecode planted after approval counts too (Python loads it even under -B).
        host.write_text("# changed during the trial\n")
        record = self.helper.load(request["id"])
        record["content"], record["files"] = self.helper.tree_content(self.TREE, with_files=True)
        self.helper.save(record)
        cache = host.parent / "__pycache__"
        cache.mkdir()
        (cache / "host.cpython-313.pyc").write_bytes(b"planted")
        with self.assertRaisesRegex(RuntimeError, "changed after approval"):
            install()
        shutil.rmtree(cache)
        # A request made before this change has no digest: refused.
        record = self.helper.load(request["id"])
        record.pop("content")
        self.helper.save(record)
        with self.assertRaisesRegex(RuntimeError, "no approved content digest.*request the install again"):
            install()

    def test_bytes_changed_between_the_last_check_and_the_copy_are_never_started(self):
        """12-23: the new release folder may hold only the files install.py's manifest names, each hashed from disk equal
        to the approved bytes or the helper's own merge (stacking); otherwise the old release is restored and the new
        broker never starts. Night S: the running release's own bytes no longer pass."""
        import json
        host = self.helper.tree_root(self.TREE) / "v3/build-service/host.py"
        host.write_text("# approved\n")
        old = Path(self.temp.name) / "published/old"
        old.mkdir(parents=True)
        (old / "installed.json").write_text(json.dumps({"modules": {}}))  # the running release publishes nothing here
        request, install = self.install()
        real = self.fake
        def edit_during_copy(command, **kwargs):
            if "install" in command and "trial" not in command:
                host.write_text("# swapped after the last check\n")
            return real(command, **kwargs)
        self.helper.runner = edit_during_copy
        run = lambda command, timeout=30: edit_during_copy(command).stdout
        with self.assertRaisesRegex(RuntimeError, r"installed files differ from the approved bytes \(host.py\); restored release old"):
            self.helper.install_broker(request["args"], request["id"], run)
        self.assertEqual([c for c in self.commands if c[:2] == ["systemctl", "start"] and "webagent-build" in c[-1]], [])
        self.assertIn("/releases/old", self.config.read_text())
        # The swapped file is refused even when the running release has the same bytes (12-23, Night S: that fallback
        # went); the approved bytes pass, an unlisted file or a planted .pyc does not:
        self.helper.runner = real
        new = Path(self.temp.name) / "published/new"
        (old / "host.py").write_bytes((new / "host.py").read_bytes())
        (old / "installed.json").write_text(json.dumps({"host_sha256": "x", "modules": {}}))
        self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
        record = self.helper.load(request["id"])
        with self.assertRaisesRegex(RuntimeError, r"differ from the approved bytes \(host.py\)"):
            self.helper.check_installed(record, "/releases/old")
        (new / "host.py").write_text("# approved\n")
        (new / "__pycache__").mkdir()
        (new / "__pycache__/host.cpython-313.pyc").write_bytes(b"planted")
        self.helper.check_installed(record, "/releases/old")  # approved bytes pass; __pycache__ removed
        self.assertFalse((new / "__pycache__").exists())
        (new / "extra.py").write_text("planted\n")
        with self.assertRaisesRegex(RuntimeError, r"differ from the approved bytes \(extra.py\)"):
            self.helper.check_installed(record, "/releases/old")
        # A request recorded without per-file digests is refused.
        record.pop("files")
        with self.assertRaisesRegex(RuntimeError, "no approved per-file or merge-base digests"):
            self.helper.check_installed(record, "/releases/old")

    def test_a_stacked_install_is_checked_against_the_helpers_own_merge(self):
        """12-23: stacking (lifecycle.merge_holders) three-way merges the running holder's file into the tree's; the
        installed bytes must equal the helper's own `git merge-file` of the approved tree file, the recorded merge base
        and the running release's file. A tampered output, base or tree file is refused. Night S: ours and base come
        from the staged copy, and the base must pass rule A3 (the release the holder went over had it)."""
        import io, json, tarfile
        tree = self.helper.tree_root(self.TREE)
        def baseline(body):
            buffer = io.BytesIO()
            with tarfile.open(fileobj=buffer, mode="w") as archive:
                info = tarfile.TarInfo("v3/build-service/host.py"); info.size = len(body)
                archive.addfile(info, io.BytesIO(body))
            (tree / "baseline.tar").write_bytes(buffer.getvalue())
        baseline(b"a\nb\nc\nd\ne\n")
        (tree / "v3/build-service/host.py").write_bytes(b"A\nb\nc\nd\ne\n")  # this task: line 1
        old, new = Path(self.temp.name) / "published/old", Path(self.temp.name) / "published/new"
        for folder, body in ((old, b"a\nb\nc\nd\nE\n"), (new, b"A\nb\nc\nd\nE\n")):  # holder: line 5; merged
            folder.mkdir(parents=True)
            (folder / "host.py").write_bytes(body)
            (folder / "installed.json").write_text(json.dumps({"host_sha256": "x", "modules": {}}))
        # The release the holder's install went over (install-lineage.json) had the base's line 5.
        older = Path(self.temp.name) / "published/older"
        older.mkdir(parents=True)
        (older / "host.py").write_bytes(b"a\nb\nc\nd\ne\n")
        (self.install_root / "install-lineage.json").write_text(json.dumps([{"release": "old", "previous": "older"}]))
        request, _ = self.install()
        record = self.helper.load(request["id"])
        self.helper.stage(record)
        copy = self.install_root / "staged" / record["id"] / self.TREE
        baseline_copy = (copy / "baseline.tar").read_bytes()
        def staged_baseline(body):
            buffer = io.BytesIO()
            with tarfile.open(fileobj=buffer, mode="w") as archive:
                info = tarfile.TarInfo("v3/build-service/host.py"); info.size = len(body)
                archive.addfile(info, io.BytesIO(body))
            (copy / "baseline.tar").write_bytes(buffer.getvalue())
        self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
        self.helper.check_installed(record, "/releases/old")  # a real merge passes
        for tamper, restore in (
                (lambda: (new / "host.py").write_bytes(b"A\nb\nX\nd\nE\n"), lambda: (new / "host.py").write_bytes(b"A\nb\nc\nd\nE\n")),
                (lambda: staged_baseline(b"a\nb\nc\nd\ne\nevil\n"), lambda: (copy / "baseline.tar").write_bytes(baseline_copy)),
                (lambda: (copy / "v3/build-service/host.py").write_bytes(b"A\nb\nc\nd\ne\nevil\n"),
                 lambda: (copy / "v3/build-service/host.py").write_bytes(b"A\nb\nc\nd\ne\n")),
                # Rule A3: without the lineage no release in the running one's ancestry had the base's line 5.
                (lambda: (self.install_root / "install-lineage.json").unlink(),
                 lambda: (self.install_root / "install-lineage.json").write_text(json.dumps([{"release": "old", "previous": "older"}])))):
            tamper()
            with self.assertRaisesRegex(RuntimeError, r"differ from the approved bytes \(host.py\)"):
                self.helper.check_installed(record, "/releases/old")
            restore()
        self.helper.check_installed(record, "/releases/old")
        # A record made before the merge base was recorded is refused.
        record.pop("base_files")
        with self.assertRaisesRegex(RuntimeError, "merge-base digests.*request the install again"):
            self.helper.check_installed(record, "/releases/old")

    def test_the_front_checked_stack_is_what_the_helper_accepts(self):
        """12-23 joint test (install-front-check + install-manifest-verify): the broker's own stacking (merge_holders)
        makes the merged bytes, the front check passes on exactly them (front_checked), and the helper's own merge
        (check_installed) accepts the same bytes once live. Tampered output fails both."""
        import io, json, tarfile
        spec_l = importlib.util.spec_from_file_location("joint_lifecycle", Path(__file__).resolve().parents[1] / "build-service" / "lifecycle.py")
        lifecycle = importlib.util.module_from_spec(spec_l)
        spec_l.loader.exec_module(lifecycle)
        tree = self.helper.tree_root(self.TREE)
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w") as archive:
            body = b"a\nb\nc\nd\ne\n"
            info = tarfile.TarInfo("v3/build-service/host.py"); info.size = len(body)
            archive.addfile(info, io.BytesIO(body))
        (tree / "baseline.tar").write_bytes(buffer.getvalue())
        (tree / "v3/build-service/host.py").write_bytes(b"A\nb\nc\nd\ne\n")  # this task: line 1
        (tree / "v3/tests").mkdir(parents=True, exist_ok=True)
        (tree / "v3/tests/test_host_joint.py").write_text('load("build-service/host.py")\n')
        old, new = Path(self.temp.name) / "published/old", Path(self.temp.name) / "published/new"
        old.mkdir(parents=True)
        (old / "host.py").write_bytes(b"a\nb\nc\nd\nE\n")  # holder: line 5, uncommitted and running
        (old / "installed.json").write_text(json.dumps({"host_sha256": "x", "modules": {}}))
        # The broker side: stack the holder into the tree's files, then front-check exactly those bytes.
        value = {"install_root": str(Path(self.temp.name) / "install"), "state_root": str(Path(self.temp.name) / "jobs")}
        merged = Path(value["install_root"]) / "merged" / tree.name
        with mock.patch.object(lifecycle, "secure_dirs", lambda path: Path(path).mkdir(parents=True, exist_ok=True)):
            self.assertEqual(lifecycle.merge_holders(tree, old, [{"file": "host.py"}], merged), [])
            ran = []
            runner = lambda v, t, code, names, timeout, scratch: (ran.append((Path(code), names)), ("Ran 1 test\nOK\n", True))[1]
            result = lifecycle.front_check(value, merged, tree, lifecycle.install_safety({}), ["host.py"], runner=runner)
        self.assertTrue(result["passed"])
        self.assertEqual(ran, [(merged, ["test_host_joint"])])
        self.assertEqual((merged / "host.py").read_bytes(), b"A\nb\nc\nd\nE\n")
        lifecycle.front_checked(value, tree, merged)
        # The helper side: those merged bytes go live; its own merge agrees.
        new.mkdir(parents=True)
        shutil.copy(merged / "host.py", new / "host.py")
        (new / "installed.json").write_text(json.dumps({"host_sha256": "x", "modules": {}}))
        # Night S (B1): the helper merges from its staged copy, and rule A3 needs the release the holder went over.
        older = Path(self.temp.name) / "published/older"
        older.mkdir(parents=True)
        (older / "host.py").write_bytes(b"a\nb\nc\nd\ne\n")
        (self.install_root / "install-lineage.json").write_text(json.dumps([{"release": "old", "previous": "older"}]))
        request, _ = self.install()
        record = self.helper.load(request["id"])
        self.helper.stage(record)
        self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
        self.helper.check_installed(record, "/releases/old")
        # Bytes other than the front-checked merge are refused by both.
        (merged / "host.py").write_bytes(b"A\nb\nX\nd\nE\n")
        with self.assertRaisesRegex(RuntimeError, "differ from the front-checked bytes"):
            lifecycle.front_checked(value, tree, merged)
        (new / "host.py").write_bytes(b"A\nb\nX\nd\nE\n")
        with self.assertRaisesRegex(RuntimeError, r"differ from the approved bytes \(host.py\)"):
            self.helper.check_installed(record, "/releases/old")

    def test_a_missing_or_linked_tree_is_refused_by_name(self):
        root = self.helper.tree_root(self.TREE) / "v3/build-service"
        os.symlink("/etc/passwd", root / "passwd.py")
        with self.assertRaisesRegex(RuntimeError, "symbolic links \\(passwd.py\\)"):
            self.helper.tree_content(self.TREE)
        (root / "passwd.py").unlink()
        shutil.rmtree(root)
        with self.assertRaisesRegex(RuntimeError, "tree folder .*" + self.TREE + ".* is missing"):
            self.helper.tree_content(self.TREE)

    def test_the_lock_holder_reads_only_recent_receipts(self):
        """12-23: a refusal used to parse every receipt in build-jobs; old ones are now skipped by mtime alone."""
        import json
        root = Path(self.helper.build_config()["state_root"])
        old = root / "old.json"
        old.write_text(json.dumps({"status": "running", "operation": "deploy", "job_id": "11111111-old"}))
        stamp = time.time() - helper_module.LOCK_HOLDER_RECENT_SECONDS - 60
        os.utime(old, (stamp, stamp))
        (root / "broken.json").write_text("{not json")
        self.assertEqual(self.helper.boot_lock_holder(), "a reconfigure, boot recovery or boot launcher update")
        (root / "new.json").write_text(json.dumps({"status": "running", "operation": "build_deploy", "job_id": "22222222-new"}))
        self.assertEqual(self.helper.boot_lock_holder(), "running deploy: job 22222222")

    def test_a_repeat_request_with_another_stale_tree_choice_is_a_new_request(self):
        """Review 12-20 #6: the idempotent match ignored allow_stale_tree."""
        first = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        forced = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                          "args": {"task_id": "t-1", "tree_hash": self.TREE, "allow_stale_tree": True}})
        self.assertNotEqual(forced["id"], first["id"])
        self.assertFalse(forced.get("repeat"))

    def test_an_automatic_revert_restores_the_running_install_and_notes_the_tasks(self):
        import json
        request, install = self.install()
        target = self.helper.load(request["id"])
        target.update(state="done", result=install(), finished_at=1000.0)
        self.helper.save(target)
        self.assertIn("/releases/new", self.config.read_text())
        # A release paused on a decision never holds the revert (it survives the restart).
        (self.state_root / "job2.json").write_text(json.dumps({"status": "needs_decision", "operation": "ui_deploy"}))
        folder = self.revert_request("new")
        notes = []
        self.commands.clear()
        with mock.patch.object(helper_module.time, "sleep"), mock.patch.object(self.helper, "board_note", lambda task, text, passive=False: notes.append((task, text))):
            outcome = self.helper.auto_revert()
        self.assertTrue(outcome["reverted"], outcome)
        self.assertIn("/releases/old", self.config.read_text())
        self.assertEqual(outcome["request"], self.helper.load(request["id"])["reverted_by"])
        record = self.helper.load(outcome["request"])
        self.assertEqual((record["action"], record["state"], record["decided_by"]), ("host_revert", "done", "auto-rollback"))
        maintenance = [c[c.index("maintenance") + 1:] for c in self.commands if "maintenance" in c]
        self.assertEqual(maintenance, [["drain", "--task-id", "broker-auto-revert"], ["resume", "--task-id", "broker-auto-revert"]])
        self.assertEqual([t for t, _ in notes], ["t-1", "t-2"])
        self.assertIn("reverted to old", notes[0][1])
        # Archived, so it runs once.
        self.assertFalse((folder / "broker-rollback.json").exists())
        self.assertTrue(json.loads((folder / "broker-rollback.done.json").read_text())["outcome"]["reverted"])
        self.assertIsNone(self.helper.auto_revert())

    def test_a_revert_skips_a_reinstall_of_the_running_release(self):
        """12-21: the auto-revert after 77077f27 restored the snapshot of a reinstall of 595e2896, i.e. 595e2896
        itself, and the broker never asked again. The install that brought the release in over another one is reverted."""
        first = self.installed()
        again = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                         "args": {"task_id": "t-1", "tree_hash": self.TREE, "allow_stale_tree": True}})
        record = self.helper.load(again["id"])
        record.update(state="done", result={"installed_release": "new", "previous_release": "/releases/new"}, finished_at=2000.0)
        self.helper.save(record)
        self.assertEqual(self.helper.revert_target("new")["id"], first["id"])
        self.revert_request("new")
        outcome = self.auto_revert([])
        self.assertTrue(outcome["reverted"], outcome)
        self.assertIn("/releases/old", self.config.read_text())
        self.assertEqual(self.helper.load(first["id"])["reverted_by"], outcome["request"])
        # Only reinstalls left: nothing a revert could go back to.
        first = self.helper.load(first["id"]); first.pop("reverted_by"); first["result"]["previous_release"] = "/releases/new"
        self.helper.save(first)
        self.assertIsNone(self.helper.revert_target("new"))

    def test_a_revert_request_for_another_release_changes_nothing(self):
        request, install = self.install()
        target = self.helper.load(request["id"])
        target.update(state="done", result=install())
        self.helper.save(target)
        folder = self.revert_request("old")
        self.commands.clear()
        outcome = self.helper.auto_revert()
        self.assertEqual(outcome, {"reverted": False, "release": "new", "why": "the request does not name the running broker"})
        self.assertEqual(self.commands, [])
        self.assertIn("/releases/new", self.config.read_text())
        self.assertFalse((folder / "broker-rollback.json").exists())

    def test_failed_health_test_restores_the_previous_release(self):
        self.healthy = False
        self.helper.profile["health_seconds"] = 0
        request, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "restored release"):
            install()
        self.assertIn("/releases/old", self.config.read_text())
        self.assertIn("/releases/old", self.unit.read_text())
        self.assertIn(["systemctl", "restart", "webagent-build-development.service"], self.commands)
        # The broker and buildctl read the restored config as non-root users.
        self.assertEqual(0o644, self.config.stat().st_mode & 0o777)
        # A failed install still resumes the broker.
        self.assertIn("resume", self.commands[-1])

    def test_a_failed_start_after_the_install_restores_the_previous_release(self):
        self.helper.profile["health_seconds"] = 0
        request, install = self.install()
        def run(command, timeout=30):
            if command[:2] == ["systemctl", "start"]:
                raise RuntimeError("Job for webagent-build-development.service failed")
            return self.fake(command).stdout
        with self.assertRaisesRegex(RuntimeError, "failed"):
            self.helper.install_broker(request["args"], request["id"], run)
        self.assertIn("/releases/old", self.config.read_text())
        self.assertIn("/releases/old", self.unit.read_text())

    def test_a_status_call_that_times_out_is_one_failed_attempt_not_a_refusal(self):
        """12-21: dc5ec0ff was refused because its broker took 60 s to start and the first status call timed out."""
        import subprocess
        real, calls = self.fake, []
        def fake(command, **kwargs):
            if "status" in command:
                calls.append(1)
                if len(calls) == 1:
                    raise subprocess.TimeoutExpired(command, 60)
            return real(command, **kwargs)
        self.helper.runner = fake
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            result = install()
        self.assertEqual("new", result["installed_release"]); self.assertTrue(result["health"]["healthy"])
        self.assertEqual(len(calls), 2)
    def test_a_refused_install_restores_the_boot_pin_and_restarts_only_the_boot_host(self):
        """12-21: the refused dc5ec0ff install left webagent-boot pinned to the refused release."""
        folder = self.unit.parent / "webagent-boot-development.service.d"; folder.mkdir()
        pin = folder / "50-reviewed-broker-release.conf"
        pin.write_text("[Service]\nExecStart=\nExecStart=/usr/bin/python3 -B /releases/old/boot_host.py\n")
        real = self.fake
        def fake(command, **kwargs):
            if "install" in command:  # the installer repoints the boot host too
                pin.write_text(pin.read_text().replace("/releases/old", "/releases/new"))
            return real(command, **kwargs)
        self.helper.runner = fake; self.fake = fake
        self.healthy = False
        self.helper.profile["health_seconds"] = 0
        request, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "restored release"):
            install()
        self.assertIn("/releases/old/boot_host.py", pin.read_text())
        self.assertIn(["systemctl", "restart", "webagent-boot-development.service"], self.commands)
    def test_reverting_an_install_restores_the_previous_release_and_checks_health(self):
        request, install = self.install()
        target = self.helper.load(request["id"])
        target.update(state="done", result=install())
        self.helper.save(target)
        result = self.helper.execute("host_revert", {"request_id": request["id"]}, "revert-1")
        self.assertEqual(("/releases/old", True), (result["restored_release"], result["health"]["healthy"]))
        self.assertIn("/releases/old", self.config.read_text())
        self.assertEqual("revert-1", self.helper.load(request["id"])["reverted_by"])

    def test_busy_broker_and_bad_trees_are_refused(self):
        import json
        with self.assertRaisesRegex(ValueError, "tree"):
            self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                     "args": {"task_id": "t-1", "tree_hash": "cd" * 32}})

    def test_a_job_running_past_the_cap_is_waited_for_never_killed_and_logged(self):
        import json
        config = json.loads(self.config.read_text())
        # The gap phase gives up after park_after_minutes (5 here); the drain then waits past its own cap (10 s).
        config["scheduler"] = {"install_drain_seconds": 10, "park_after_minutes": 5}
        self.config.write_text(json.dumps(config))
        job = self.state_root / "job2.json"
        job.write_text(json.dumps({"status": "running"}))
        ticks = iter(range(1000, 10**6, 60))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        def sleep(_):
            sleeps.append(1)
            if len(sleeps) == 12:  # the release build ends on its own, long after both caps
                job.write_text(json.dumps({"status": "completed"}))
            self.assertFalse(any("install" in c for c in self.commands))
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", sleep):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertEqual((["job2.json"], 10, True), (result["drain"]["waited_on"], result["drain"]["cap_seconds"],
                                                     result["drain"]["past_cap"]))
        self.assertGreater(result["drain"]["waited_seconds"], 10)
        events = [json.loads(line) for line in (self.helper.state / "log.jsonl").read_text().splitlines()]
        waiting = [e for e in events if e["event"] == "broker_install_waiting"]
        self.assertEqual(1, len(waiting))
        self.assertEqual(["job2.json"], waiting[0]["waiting_on"])
        self.assertTrue(any(e["event"] == "broker_install_drained" for e in events))
        self.assertFalse(any("cancel" in c for c in self.commands))

    def test_queued_jobs_do_not_hold_the_drain(self):
        import json
        (self.state_root / "job2.json").write_text(json.dumps({"status": "queued"}))
        request, install = self.install()
        result = install()
        self.assertEqual(([], False), (result["drain"]["waited_on"], result["drain"]["past_cap"]))
        self.assertEqual(600, result["drain"]["cap_seconds"])

    def test_running_checks_do_not_hold_the_drain_but_release_builds_do(self):
        import json
        # busy() lists what a restart would cut off for good; running checks are waited for separately
        # (running_checks, up to the install queue's front timeout) and requeued only past it.
        (self.state_root / "job2.json").write_text(json.dumps({"status": "running", "operation": "check"}))
        self.assertEqual([], self.helper.busy())
        (self.state_root / "job3.json").write_text(json.dumps({"status": "running", "operation": "build_deploy"}))
        self.assertEqual(["job3.json"], self.helper.busy())

    def test_an_install_waits_for_a_running_check_then_installs(self):
        """10:56 12-20: an install restart requeued two running checks. Now the install waits for them."""
        import json
        check = self.state_root / "job2.json"
        check.write_text(json.dumps({"status": "running", "operation": "check"}))
        ticks = iter(range(1000, 10**6, 5))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        def sleep(_):
            sleeps.append(1)
            if len(sleeps) == 3:
                check.write_text(json.dumps({"status": "completed", "operation": "check"}))
            self.assertFalse(any("install" in c for c in self.commands))
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", sleep):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertEqual((["job2.json"], [], 900), (result["drain"]["gap"]["waited_on"], result["drain"]["checks_requeued"],
                                                    result["drain"]["check_cap_seconds"]))

    def test_a_check_past_the_install_queue_timeout_is_requeued_and_named(self):
        import json
        config = json.loads(self.config.read_text())
        config["scheduler"] = {"park_after_minutes": 1}
        self.config.write_text(json.dumps(config))
        (self.state_root / "job2.json").write_text(json.dumps({"status": "running", "operation": "check"}))
        ticks = iter(range(1000, 10**6, 20))
        self.helper.clock = lambda: next(ticks)
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertEqual((["job2.json"], 60), (result["drain"]["checks_requeued"], result["drain"]["check_cap_seconds"]))
        self.assertGreaterEqual(result["drain"]["waited_seconds"], 60)

    def test_an_install_waits_for_a_gap_without_draining(self):
        """DRAIN IDLE (12-20: a drain that only waited kept the Rust slot empty 15:14-15:35): while a release runs the
        install does not drain, so queued releases keep starting; it drains only at the first gap."""
        import json
        job = self.state_root / "job2.json"
        job.write_text(json.dumps({"status": "running", "operation": "build_deploy"}))
        drains = []
        real = self.helper.maintenance
        def maintenance(action, task):
            drains.append((action, job.read_text()));return real(action, task)
        self.helper.maintenance = maintenance
        ticks = iter(range(1000, 10**6, 5))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        def sleep(_):
            sleeps.append(1)
            if len(sleeps) == 3:
                job.write_text(json.dumps({"status": "completed", "operation": "build_deploy"}))
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", sleep):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertTrue(result["drain"]["gap"]["found"])
        # The drain came only once the release had ended.
        self.assertIn('"completed"', [text for action, text in drains if action == "drain"][0])
        wait = self.helper.load(request["id"]).get("install_wait") or {}
        self.assertEqual(("draining", True), (wait.get("phase"), wait.get("gap")))

    def test_the_install_holds_new_starts_while_it_waits_for_the_gap(self):
        """12-21: with checks starting non-stop no gap came (page-tests-faster waited 27 min): the install asks the broker
        to hold new starts before it waits, drains at the gap, and resumes as before."""
        actions = []
        real = self.helper.maintenance
        self.helper.maintenance = lambda action, task: (actions.append(action), real(action, task))[1]
        request, install = self.install()
        install()
        self.assertEqual(actions[:2], ["hold", "drain"]); self.assertIn("resume", actions)
    def test_a_broker_without_the_hold_still_installs(self):
        real = self.helper.maintenance
        def maintenance(action, task):
            if action == "hold": raise RuntimeError("maintenance hold failed: invalid choice: 'hold'")
            return real(action, task)
        self.helper.maintenance = maintenance
        request, install = self.install()
        self.assertEqual("new", install()["installed_release"])
    def test_a_gap_wait_that_fails_releases_the_hold(self):
        actions = []
        real = self.helper.maintenance
        self.helper.maintenance = lambda action, task: (actions.append(action), real(action, task))[1]
        resumed = []
        self.helper.resume_when_answering = lambda task: resumed.append(task)
        def broken(request_id, task_id): raise PermissionError("install request cancelled")
        self.helper.wait_for_gap = broken
        request, install = self.install()
        with self.assertRaises(PermissionError): install()
        self.assertEqual(actions, ["hold"]); self.assertEqual(len(resumed), 1)

    def test_a_check_past_its_compile_is_never_thrown_away(self):
        """12-20 check 4498366b was sent back to its start by three installs in a row. Past the check cap, a check whose
        compile has finished is still waited for; one still compiling is queued again and named."""
        import json
        config = json.loads(self.config.read_text())
        config["scheduler"] = {"park_after_minutes": 5}
        self.config.write_text(json.dumps(config))
        compiled = self.state_root / "job2.json"
        compiled.write_text(json.dumps({"status": "running", "operation": "check",
                                        "phase_timings": [{"phase": "compile_test", "outcome": "completed"}]}))
        compiling = self.state_root / "job3.json"
        compiling.write_text(json.dumps({"status": "running", "operation": "check",
                                         "active_phases": [{"phase": "compile_test"}]}))
        ticks = iter(range(1000, 10**6, 10))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        def sleep(_):
            sleeps.append(1)
            if len(sleeps) == 20:  # past the 5-minute check cap, inside the 30-minute past-compile cap
                compiled.write_text(json.dumps({"status": "completed", "operation": "check"}))
            self.assertFalse(any("install" in c for c in self.commands))
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", sleep):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertGreaterEqual(len(sleeps), 20)
        self.assertEqual(["job3.json"], result["drain"]["checks_requeued"])
        self.assertEqual([], result["drain"]["checks_past_compile_requeued"])

    def test_a_check_past_its_compile_is_waited_for_at_most_30_minutes(self):
        """Planning review 18:32: an install never sits an hour behind one check; past 30 minutes it is named."""
        import json
        config = json.loads(self.config.read_text())
        config["scheduler"] = {"park_after_minutes": 5}
        self.config.write_text(json.dumps(config))
        (self.state_root / "job2.json").write_text(json.dumps({"status": "running", "operation": "check",
                                                               "active_phases": [{"phase": "test"}]}))
        ticks = iter(range(1000, 10**7, 60))
        self.helper.clock = lambda: next(ticks)
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            result = install()
        self.assertEqual("new", result["installed_release"])
        self.assertEqual(["job2.json"], result["drain"]["checks_past_compile_requeued"])

    def test_parked_decisions_hold_the_drain_only_after_effects_started(self):
        import json
        (self.state_root / "job2.json").write_text(json.dumps({"status": "needs_decision", "operation": "ui_deploy"}))
        self.assertEqual([], self.helper.busy())
        (self.state_root / "job3.json").write_text(json.dumps({"status": "needs_decision", "operation": "build_deploy", "effects_started": True}))
        self.assertEqual(["job3.json"], self.helper.busy())

    def test_a_second_install_waits_while_one_runs_and_starts_when_it_ends(self):
        first, _ = self.install()
        # Another task: a repeat request for the same task and tree would get the first one back.
        second, _ = self.install("t-2")
        started = lambda: [c for c in self.commands if c[0] == "systemd-run"]
        self.helper.run_approved(self.helper.load(first["id"]))
        self.helper.run_approved(self.helper.load(second["id"]))
        waiting = self.helper.load(second["id"])
        self.assertEqual(("approved", first["id"], 1), (waiting["state"], waiting["waiting_for"], len(started())))
        done = self.helper.load(first["id"])
        done.update(state="done")
        self.helper.save(done)
        self.helper.start_waiting()
        self.assertEqual(("running", 2), (self.helper.load(second["id"])["state"], len(started())))

    def test_an_approved_install_can_be_cancelled_until_it_starts(self):
        first, _ = self.install()
        # Another task: a repeat request for the same task and tree would get the first one back.
        second, _ = self.install("t-2")
        self.helper.run_approved(self.helper.load(first["id"]))
        self.helper.run_approved(self.helper.load(second["id"]))
        cancelled = self.helper.handle(APP, {"op": "cancel", "id": second["id"], "by": "admin"})
        self.assertEqual(("cancelled", "admin"), (cancelled["state"], cancelled["cancelled_by"]))
        with self.assertRaisesRegex(ValueError, "not started"):
            self.helper.handle(APP, {"op": "cancel", "id": first["id"]})
        self.helper.start_waiting()
        self.assertEqual("cancelled", self.helper.load(second["id"])["state"])

    def ssh_install(self, task, session="chat-1"):
        self.helper.operator_uid = OPERATOR  # the test host has no such account
        return self.helper.handle(OPERATOR, {"op": "request", "action": "broker_install",
                                             "requester": {"identity": "ar", **({"session": session} if session else {})},
                                             "args": {"task_id": task, "tree_hash": self.TREE}})

    def withdraw(self, record, uid=OPERATOR, **changes):
        return self.helper.handle(uid, {"op": "withdraw", "id": record["id"], "task_id": record["args"]["task_id"],
                                        "session": "chat-1", **changes})

    def test_the_operator_withdraws_its_own_waiting_install_and_it_never_starts(self):
        """#407: only root and the app could end an approved install that waits behind another one."""
        first, mine = self.ssh_install("t-1", "chat-0"), self.ssh_install("t-2")
        self.helper.run_approved(self.helper.load(first["id"]))
        self.helper.run_approved(self.helper.load(mine["id"]))
        ended = self.withdraw(mine)
        self.assertEqual(("cancelled", "requester: chat-1"), (ended["state"], ended["cancelled_by"]))
        self.helper.save({**self.helper.load(first["id"]), "state": "done"})
        self.helper.start_waiting()
        self.assertEqual("cancelled", self.helper.load(mine["id"])["state"])
        self.assertEqual(1, len([c for c in self.commands if c[0] == "systemd-run"]))

    def test_a_withdrawal_is_refused_for_anything_but_ones_own_unstarted_install(self):
        mine = {**self.ssh_install("t-1"), "state": "approved"}
        self.helper.save(mine)
        for error, uid, changes in ((PermissionError, OPERATOR, {"session": "chat-2"}), (PermissionError, OPERATOR, {"task_id": "t-9"}),
                                    (ValueError, OPERATOR, {"session": ""}), (ValueError, OPERATOR, {"session": None}),
                                    (ValueError, OPERATOR, {"task_id": ""}), (ValueError, OPERATOR, {"by": "admin"}),
                                    (PermissionError, OTHER, {}), (PermissionError, APP, {}), (PermissionError, ROOT, {})):
            with self.subTest(uid=uid, **changes), self.assertRaises(error):
                self.withdraw(mine, uid, **changes)
        for state in ("pending", "running", "done", "failed", "cancelled"):
            self.helper.save({**mine, "state": state, "cancelled_by": "admin", "install_wait": {"phase": "draining"}})
            with self.subTest(state), self.assertRaisesRegex(ValueError, "until it stops other work"):
                self.withdraw(mine)
            self.assertNotIn("withdrawn_by", self.helper.load(mine["id"]))
        for changed in ({"action": "supervisor_update"}, {"requester": {"channel": "app", "session": "chat-1"}},
                        {"requester": {"channel": "ssh", "identity": "ar"}}):
            self.helper.save({**mine, **changed})
            with self.subTest(**changed), self.assertRaises((ValueError, PermissionError)):
                self.withdraw(mine)
            self.assertEqual("approved", self.helper.load(mine["id"])["state"])

    def test_a_withdrawal_names_the_tasks_other_install_and_can_be_repeated(self):
        """Two installs of one tree share its place in the install queue; the client drops it only without another."""
        mine, other = self.ssh_install("t-1"), self.ssh_install("t-2")
        self.helper.save({**mine, "state": "approved"})
        newer = {**other, "args": mine["args"], "state": "running"}
        self.helper.save(newer)
        self.assertIs(True, self.withdraw(mine)["other_install"])
        self.assertEqual("running", self.helper.load(newer["id"])["state"])
        self.helper.save({**newer, "state": "failed"})
        again = self.withdraw(mine)
        self.assertEqual(("cancelled", False), (again["state"], again["other_install"]))
        self.assertNotIn("other_install", self.helper.load(mine["id"]))

    def test_a_start_that_read_the_request_before_its_withdrawal_does_not_start_it(self):
        """The supervisor of the previous install starts the next one from its own process, so its copy can be stale."""
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "approved"})
        stale = self.helper.load(mine["id"])
        self.withdraw(mine)
        self.helper.run_approved(stale)
        self.assertEqual("cancelled", self.helper.load(mine["id"])["state"])
        self.assertEqual([], [c for c in self.commands if c[0] == "systemd-run"])

    def test_a_stale_copy_never_starts_an_install_twice(self):
        mine = self.ssh_install("t-1")
        for state in ("running", "done", "failed"):
            self.helper.save({**mine, "state": state})
            self.helper.run_approved({**mine, "state": "approved"})
            self.assertEqual(state, self.helper.load(mine["id"])["state"])
        self.assertEqual([], [c for c in self.commands if c[0] == "systemd-run"])

    def waiting_for_its_gap(self, during_wait):
        """Run a session's own install while another release is running; during_wait(record) is called at its first pause."""
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "running"})
        (self.state_root / "job9.json").write_text('{"status": "running", "operation": "build_deploy"}')
        actions, real, calls = [], self.helper.maintenance, []
        self.helper.maintenance = lambda action, task: (actions.append(action), real(action, task))[1]
        def sleep(_):
            calls.append(1)
            if len(calls) == 1:
                during_wait(mine)
            (self.state_root / "job9.json").unlink(missing_ok=True)
        helper_module.time.sleep = staticmethod(sleep)
        self.helper.settle(self.helper.load(mine["id"]))
        return self.helper.load(mine["id"]), actions

    def test_an_install_waiting_for_its_gap_can_be_withdrawn_and_frees_the_hold(self):
        """#714: an install started a minute into a long release held every new check and release for up to 15 minutes."""
        replies = []
        ended, actions = self.waiting_for_its_gap(lambda mine: replies.append(self.withdraw(mine)))
        self.assertEqual("running", replies[0]["state"])
        self.assertEqual(("cancelled", "requester: chat-1"), (ended["state"], ended["cancelled_by"]))
        self.assertEqual(["hold", "resume"], actions)
        self.assertFalse([c for c in self.commands if "install" in c and "--staged" in c and "trial" not in c])

    def test_an_install_withdrawn_during_a_trial_that_says_wait_never_starts_again(self):
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "running"})
        def trial(*_):
            self.withdraw(mine)
            raise helper_module.InstallWaiting("another install is ahead")
        self.helper.install_trial = trial
        self.helper.settle(self.helper.load(mine["id"]))
        self.assertEqual("cancelled", self.helper.load(mine["id"])["state"])
        # The trial may have joined the install queue again after the withdrawal dropped its place.
        self.assertEqual(1, len([c for c in self.commands if "leave-queue" in c]))
        self.helper.start_waiting()
        self.assertEqual([], [c for c in self.commands if c[0] == "systemd-run"])

    def test_an_install_told_to_wait_keeps_its_place(self):
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "running"})
        def trial(*_):
            raise helper_module.InstallWaiting("another install is ahead")
        self.helper.install_trial = trial
        self.helper.settle(self.helper.load(mine["id"]))
        self.assertEqual("approved", self.helper.load(mine["id"])["state"])
        self.assertEqual([], [c for c in self.commands if "leave-queue" in c])

    def test_a_withdrawal_never_puts_running_back_over_a_failed_install(self):
        """The final state waits for the lock a withdrawal holds from its read to its save."""
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "running"})
        def trial(*_):
            raise RuntimeError("the trial failed")
        self.helper.install_trial = trial
        with self.helper.transition():
            settling = threading.Thread(target=self.helper.settle, args=(self.helper.load(mine["id"]),)); settling.start()
            settling.join(0.3)
            self.assertEqual("running", self.helper.load(mine["id"])["state"])
        settling.join(10)
        with self.assertRaisesRegex(ValueError, "this request is failed"):
            self.withdraw(mine)
        self.assertEqual("failed", self.helper.load(mine["id"])["state"])

    def test_a_withdrawal_in_the_last_look_still_wins_over_the_drain(self):
        mine = self.ssh_install("t-1")
        self.helper.save({**mine, "state": "running"})
        actions, real, log = [], self.helper.maintenance, self.helper.log
        self.helper.maintenance = lambda action, task: (actions.append(action), real(action, task))[1]
        self.helper.log = lambda event: (log(event), event["event"] == "broker_install_gap" and self.withdraw(mine))
        self.helper.settle(self.helper.load(mine["id"]))
        self.assertEqual("cancelled", self.helper.load(mine["id"])["state"])
        self.assertEqual(["hold", "resume"], actions)

    def test_once_an_install_drains_a_withdrawal_is_refused_and_it_goes_on(self):
        refused = []
        gap = self.helper.wait_for_gap
        def then_withdraw(request_id, task_id):
            result = gap(request_id, task_id)
            try:
                self.withdraw(self.helper.load(request_id))
            except ValueError as error:
                refused.append(str(error))
            return result
        self.helper.wait_for_gap = then_withdraw
        ended, actions = self.waiting_for_its_gap(lambda mine: None)
        self.assertIn("already past that point", refused[0])
        self.assertEqual("done", ended["state"], ended.get("error"))
        self.assertIn("drain", actions)

    def test_a_withdrawal_racing_the_start_has_exactly_one_winner(self):
        for number in range(40):
            mine = self.ssh_install("race-%d" % number)
            self.helper.save({**mine, "state": "approved"})
            stale, gate, won = self.helper.load(mine["id"]), threading.Barrier(2), []
            def withdraw():
                gate.wait()
                try:
                    self.withdraw(mine); won.append("withdrawn")
                except ValueError:
                    pass
            thread = threading.Thread(target=withdraw); thread.start()
            before = len(self.commands)
            gate.wait(); self.helper.run_approved(stale); thread.join()
            started = any(c[0] == "systemd-run" for c in self.commands[before:])
            after = self.helper.load(mine["id"])
            # Withdrawn first: it never starts. Started first: it runs on to its gap wait, which reads the withdrawal (#714).
            self.assertEqual((["withdrawn"], "running" if started else "cancelled"), (won, after["state"]))
            self.assertEqual("requester: chat-1", after["withdrawn_by" if started else "cancelled_by"])
            self.helper.save({**self.helper.load(mine["id"]), "state": "done"})

    def test_the_install_lock_lets_only_one_supervisor_settle_at_a_time(self):
        import fcntl, threading
        request, _ = self.install()
        record = self.helper.load(request["id"])
        record["state"] = "running"
        self.helper.save(record)
        settled = []
        self.helper.settle = lambda r: settled.append(r["id"])
        with (self.helper.state / "install.lock").open("a") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            second = threading.Thread(target=self.helper.supervise, args=(request["id"],))
            second.start()
            second.join(0.5)
            self.assertEqual([], settled)
        second.join(5)
        self.assertEqual([request["id"]], settled)

    def test_the_installed_releases_own_health_test_judges_the_install(self):
        import json
        root = self.state_root.parent
        config = json.loads(self.config.read_text())
        config["service_dir"] = str(root) + "/releases/old"
        self.config.write_text(json.dumps(config))
        (root / "releases/new").mkdir(parents=True)
        (root / "releases/new/host_helper.py").write_text(
            "class Helper:\n"
            "    def __init__(self, profile, clock=None, runner=None):\n        pass\n"
            "    def broker_health(self, before, checks=()):\n"
            "        return {'healthy': False, 'problem': 'candidate says no'}\n")
        request, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "candidate says no"):
            install()

    def start_writes_receipts(self, writes):
        """Runner whose broker start rewrites receipts, as jobs do while an install runs."""
        import json
        real = self.fake
        def fake(command, **kw):
            if command[:2] == ["systemctl", "start"]:
                for name, status in writes.items():
                    (self.state_root / name).write_text(json.dumps({"status": status}))
            return real(command, **kw)
        self.helper.runner = fake
        return fake

    def test_receipts_jobs_update_during_the_install_keep_the_new_release(self):
        import json
        (self.state_root / "job2.json").write_text(json.dumps({"status": "queued"}))
        fake = self.start_writes_receipts({"job2.json": "running", "job3.json": "queued"})
        request, _ = self.install()
        run = lambda command, timeout=30: fake(command).stdout
        result = self.helper.install_broker(request["args"], request["id"], run)
        self.assertEqual(("new", True), (result["installed_release"], result["health"]["healthy"]))
        self.assertIn("/releases/new", self.config.read_text())

    def test_a_rewritten_or_lost_finished_receipt_still_restores_the_previous_release(self):
        fake = self.start_writes_receipts({"job1.json": "running"})
        self.helper.profile["health_seconds"] = 30
        ticks = iter(range(1000, 10**6))
        self.helper.clock = lambda: next(ticks)
        request, _ = self.install()
        run = lambda command, timeout=30: fake(command).stdout
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            with self.assertRaisesRegex(RuntimeError, "job receipts changed: job1.json.*restored release"):
                self.helper.install_broker(request["args"], request["id"], run)
        self.assertIn("/releases/old", self.config.read_text())
        (self.state_root / "job1.json").unlink()
        self.assertFalse(self.helper.broker_health({"job1.json": "queued"})["healthy"])

    def test_the_restart_may_requeue_interrupt_or_drop_a_check_but_never_a_finished_receipt(self):
        import json
        (self.state_root / "done.json").write_text(json.dumps({"status": "completed"}))
        (self.state_root / "chk.json").write_text(json.dumps({"status": "running", "operation": "check"}))
        (self.state_root / "chq.json").write_text(json.dumps({"status": "queued", "operation": "check"}))
        before, checks = self.helper.jobs(), self.helper.unsettled_checks()
        (self.state_root / "chk.json").unlink()
        (self.state_root / "chq.json").write_text(json.dumps({"status": "failed", "operation": "check"}))
        self.assertTrue(self.helper.broker_health(before, checks)["healthy"])
        (self.state_root / "done.json").write_text(json.dumps({"status": "failed"}))
        self.assertFalse(self.helper.broker_health(before, checks)["healthy"])

    def test_resume_retries_until_the_restarted_broker_answers(self):
        refusals = [2]
        real = self.fake
        def fake(command, **kw):
            if "maintenance" in command and command[command.index("maintenance") + 1] == "resume" and refusals[0]:
                refusals[0] -= 1
                self.commands.append(command)  # refused: the broker's file stays drained
                return type("R", (), {"returncode": 1, "stdout": "", "stderr": "[Errno 111] Connection refused"})()
            return real(command, **kw)
        self.helper.runner = fake
        ticks = iter(range(1000, 10**6, 5))
        self.helper.clock = lambda: next(ticks)
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            result = install()
        self.assertEqual("new", result["installed_release"])
        maintenance = [c[c.index("maintenance") + 1] for c in self.commands if "maintenance" in c]
        self.assertEqual(["hold", "drain", "resume", "resume", "resume"], maintenance)

    def test_a_failing_resume_never_hides_the_install_error(self):
        def fake(command, **kw):
            if "maintenance" in command and command[command.index("maintenance") + 1] == "resume":
                self.commands.append(command)
                return type("R", (), {"returncode": 1, "stdout": "", "stderr": "[Errno 111] Connection refused"})()
            if "install" in command:
                self.commands.append(command)
                raise RuntimeError("Tree would revert the installed broker release")
            return self.fake(command, **kw)
        self.helper.runner = fake
        self.helper.profile["health_seconds"] = 0
        request = self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                           "args": {"task_id": "t-1", "tree_hash": self.TREE}})
        run = lambda command, timeout=30: fake(command).stdout
        with mock.patch.object(helper_module.time, "sleep", lambda _: None):
            with self.assertRaisesRegex(RuntimeError, "^Tree would revert.*resume failed too.*still be drained.*Connection refused"):
                self.helper.install_broker(request["args"], request["id"], run)
        # A resume failure after a successful install is still reported.
        self.helper.runner = lambda command, **kw: (type("R", (), {"returncode": 1, "stdout": "", "stderr": "refused"})()
                                                    if "maintenance" in command and "resume" in command else self.fake(command, **kw))
        with self.assertRaisesRegex(RuntimeError, "maintenance resume failed: refused"):
            self.helper.resume_when_answering("t-1")

    def test_install_waits_for_a_running_job_to_end(self):
        import json
        job = self.state_root / "job2.json"
        job.write_text(json.dumps({"status": "running"}))
        ticks = iter(range(1000, 10**6, 5))
        self.helper.clock = lambda: next(ticks)
        sleeps = []
        def sleep(_):
            sleeps.append(1)
            job.write_text(json.dumps({"status": "completed"}))
        request, install = self.install()
        with mock.patch.object(helper_module.time, "sleep", sleep):
            result = install()
        # DRAIN IDLE: it waits for the gap before draining; the drain then finds nothing running.
        self.assertEqual("new", result["installed_release"])
        self.assertEqual((["job2.json"], True), (result["drain"]["gap"]["waited_on"], result["drain"]["gap"]["found"]))
        self.assertEqual(([], False), (result["drain"]["waited_on"], result["drain"]["past_cap"]))


class BootLauncherTests(unittest.TestCase):
    """boot_launcher_update and its revert on real files in a temporary folder; only docker and systemctl are faked."""
    OLD, NEW = b"old launcher\n", b"new launcher\n"

    def setUp(self):
        import hashlib
        import json
        self.json, self.sha = json, lambda b: hashlib.sha256(b).hexdigest()
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.home = root / "install/boot-supervisor"
        self.home.mkdir(parents=True)
        (self.home / "effects.lock").write_text("")
        (self.home / "launcher").write_bytes(self.OLD)
        self.receipt = {"version": 1, "release_id": "old-release", "sha256": self.sha(self.OLD), "stable": "/s", "stable_sha256": "a" * 64}
        (self.home / "launcher.json").write_text(json.dumps(self.receipt))
        jobs = root / "jobs"
        (jobs / "ui-assets/releases/rev1/v3").mkdir(parents=True)
        (jobs / "ui-assets/current").symlink_to("releases/rev1")
        self.image_file = root / "image-launcher"
        self.image_file.write_bytes(self.NEW)
        self.job = {"job_id": "job-1", "operation": "build_deploy", "status": "completed", "images": {"api": "img-a", "loop": "img-l"},
                    "runtime_preflight": {"boot_launcher_sha256": self.sha(self.NEW)}}
        (jobs / "job-1.json").write_text(json.dumps(self.job))
        config = root / "build.json"
        config.write_text(json.dumps({"install_root": str(root / "install/build-service"), "instance": "development",
                                      "state_root": str(jobs), "api_container": "api", "loop_container": "loop"}))
        self.jobs = jobs
        self.healthy = {self.OLD, self.NEW}
        self.answering = {self.OLD, self.NEW}
        self.old_writes_late = False
        self.now = 1000.0
        self.calls = []
        # The build sandbox has no "ar" account (the DEFAULTS operator); the running user always resolves (12-22).
        profile = {**helper_module.DEFAULTS, "state": str(root / "state"), "build_config": str(config), "boot_health_seconds": 3,
                   "operator_account": operator_name()}
        self.helper = helper_module.Helper(profile, clock=lambda: self.now, runner=self.fake)
        self.helper.sleep = self.tick

    def tearDown(self):
        self.temp.cleanup()

    def hold_lock_for(self, seconds):
        """Hold effects.lock as another process would, letting go once the fake clock passes `seconds`."""
        import fcntl
        fd = os.open(self.home / "effects.lock", os.O_RDONLY)
        fcntl.flock(fd, fcntl.LOCK_EX)
        start, tick = self.now, self.tick
        def later(step):
            tick(step)
            if fd is not None and self.now - start >= seconds:
                fcntl.flock(fd, fcntl.LOCK_UN)
        self.helper.sleep = later
        self.addCleanup(os.close, fd)

    def restarts(self):
        return [c for c in self.calls if c[:2] == ["docker", "restart"]]

    def test_container_restart_waits_for_the_effects_lock_then_restarts(self):
        self.hold_lock_for(5)
        self.assertEqual(self.helper.execute("container_restart", {"container": "api"}, "r" * 32), {"container": "api"})
        self.assertEqual(self.restarts(), [["docker", "restart", "api"]])
        self.assertGreaterEqual(self.now, 1005)

    def test_container_restart_refuses_when_the_lock_stays_held(self):
        self.hold_lock_for(10 ** 6)
        (self.jobs / "d.json").write_text(self.json.dumps({"job_id": "deploy1234567", "status": "running", "operation": "build_deploy"}))
        with self.assertRaisesRegex(RuntimeError, "job deploy12.*nothing was changed"):
            self.helper.execute("container_restart", {"container": "api"}, "r" * 32)
        self.assertEqual(self.restarts(), [])
        self.assertGreaterEqual(self.now, 1120)

    def test_container_restart_lets_go_of_the_lock_after_a_failed_restart(self):
        import fcntl
        def failing(command, **kwargs):
            if command[:2] == ["docker", "restart"]:
                raise RuntimeError("docker restart failed")
            return self.fake(command, **kwargs)
        self.helper.runner = failing
        with self.assertRaisesRegex(RuntimeError, "docker restart failed"):
            self.helper.execute("container_restart", {"container": "api"}, "r" * 32)
        fd = os.open(self.home / "effects.lock", os.O_RDONLY)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        finally:
            os.close(fd)

    def test_boot_recovery_summary_is_bounded_and_unknown_when_unreadable(self):
        self.assertEqual(self.helper.boot_recovery()["state"], "unknown")
        (self.home / "adoption.json").write_text("{")
        self.assertEqual(self.helper.boot_recovery()["state"], "unknown")
        (self.home / "adoption.json").write_text(self.json.dumps({"recovery": {"state": "waiting", "reason": "<b>" + "x" * 500,
            "services": {"api": {"state": "on", "reason": ""}, "loop": {"state": "bogus", "reason": 5}}}}))
        summary = self.helper.boot_recovery()
        self.assertEqual((summary["state"], len(summary["reason"])), ("waiting", 200))
        self.assertEqual(summary["services"]["loop"], {"state": "unknown", "reason": ""})

    def tick(self, seconds):
        self.now += seconds

    def fake(self, command, **kwargs):
        import shutil
        self.calls.append(command)
        out, code = "", 0
        if command[:2] == ["docker", "inspect"]:
            out = {"api": "img-a healthy", "loop": "img-l healthy"}[command[-1]]
        elif command[:2] == ["docker", "create"]:
            out = "cid"
        elif command[:2] == ["docker", "cp"]:
            shutil.copyfile(self.image_file, command[-1])
        elif command[:2] == ["systemctl", "stop"]:
            if self.old_writes_late:
                # The old boot host writes one healthy answer while it stops.
                (self.home / "adoption.json").write_text(self.json.dumps({"mode": "live", "required": True, "component_paused": False,
                                                                             "pending": False, "revision": "rev1"}))
                os.utime(self.home / "adoption.json", (self.now, self.now))
        elif command[:2] == ["systemctl", "start"]:
            self.now += 1
            if (self.home / "launcher").read_bytes() not in self.answering:
                return type("R", (), {"stdout": "", "stderr": "", "returncode": 0})()
            paused = (self.home / "launcher").read_bytes() not in self.healthy
            (self.home / "adoption.json").write_text(self.json.dumps({"mode": "live", "required": True, "component_paused": paused,
                                                                         "pending": False, "revision": "rev1"}))
            os.utime(self.home / "adoption.json", (self.now, self.now))
        elif command[:2] == ["systemctl", "is-active"]:
            out = "active"
        return type("R", (), {"stdout": out, "stderr": "", "returncode": code})()

    def pair(self):
        return (self.home / "launcher").read_bytes(), self.json.loads((self.home / "launcher.json").read_text())

    def install(self, request_id="1"*32):
        self.helper.save({"id": request_id, "action": "boot_launcher_update", "state": "running", "boot_disk": False,
                          "expected": {"release_id": "job-1", "sha256": self.sha(self.NEW)}})
        return self.helper.execute("boot_launcher_update", {}, request_id)

    def test_installs_the_release_launcher_and_reverts_it(self):
        self.assertIn(self.sha(self.NEW), self.helper.preview("boot_launcher_update", {}))
        result = self.install()
        self.assertEqual((True, False, "active", "img-a", "job-1"),
                         (result["changed"], result["restored"], result["unit"], result["image"], result["job_id"]))
        data, receipt = self.pair()
        self.assertEqual(self.NEW, data)
        # The unused fallback fields are dropped; the revert below brings the old receipt back whole.
        self.assertEqual({"version": 1, "sha256": self.sha(self.NEW), "release_id": "job-1"}, receipt)
        self.assertEqual(0o555, (self.home / "launcher").stat().st_mode & 0o777)
        self.assertFalse((self.helper.state / helper_module.BOOT_MARKER).exists())
        record = self.helper.load("1"*32)
        record.update(state="done", result=result)
        self.helper.save(record)
        self.helper.check("host_revert", {"request_id": "1"*32})
        self.helper.execute("host_revert", {"request_id": "1"*32}, "2"*32)
        self.assertEqual((self.OLD, self.receipt), self.pair())
        self.assertEqual("2"*32, self.helper.load("1"*32)["reverted_by"])

    def test_a_revert_that_is_not_healthy_puts_the_newer_pair_back(self):
        result = self.install()
        record = self.helper.load("1"*32)
        record.update(state="done", result=result)
        self.helper.save(record)
        self.healthy = {self.NEW}
        with self.assertRaisesRegex(RuntimeError, "newer launcher is back"):
            self.helper.execute("host_revert", {"request_id": "1"*32}, "2"*32)
        self.assertEqual(self.NEW, self.pair()[0])

    def test_failed_health_restores_the_old_launcher(self):
        self.healthy = {self.OLD}
        with self.assertRaisesRegex(RuntimeError, "old launcher put back"):
            self.install()
        self.assertEqual((self.OLD, self.receipt), self.pair())
        self.assertFalse((self.helper.state / helper_module.BOOT_MARKER).exists())

    def test_sha_mismatch_symlink_and_missing_record_are_refused(self):
        self.image_file.write_bytes(b"tampered")
        with self.assertRaisesRegex(RuntimeError, "differs"):
            self.install()
        self.image_file.write_bytes(self.NEW)
        (self.home / "launcher").rename(self.home / "real")
        (self.home / "launcher").symlink_to(self.home / "real")
        with self.assertRaisesRegex(RuntimeError, "not a regular file"):
            self.install("2"*32)
        (self.home / "launcher").unlink()
        (self.home / "real").rename(self.home / "launcher")
        self.job["runtime_preflight"] = {}
        (self.jobs / "job-1.json").write_text(self.json.dumps(self.job))
        with self.assertRaisesRegex(RuntimeError, "before releases recorded"):
            self.install("3"*32)
        self.assertEqual((self.OLD, self.receipt), self.pair())
        with self.assertRaisesRegex(ValueError, "no arguments"):
            self.helper.check("boot_launcher_update", {"path": "/x"})

    def test_a_healthy_file_written_while_the_old_host_stops_does_not_count(self):
        self.old_writes_late = True
        self.answering = {self.OLD}
        with self.assertRaisesRegex(RuntimeError, "old launcher put back"):
            self.install()
        self.assertEqual((self.OLD, self.receipt), self.pair())

    def test_a_failed_stop_or_start_is_not_healthy(self):
        real = self.fake
        self.fake = None
        self.helper.runner = lambda command, **k: type("R", (), {"stdout": "", "stderr": "boom", "returncode": 1})() \
            if command[:2] == ["systemctl", "start"] and (self.home / "launcher").read_bytes() == self.NEW else real(command, **k)
        with self.assertRaisesRegex(RuntimeError, "start failed"):
            self.install()
        self.assertEqual((self.OLD, self.receipt), self.pair())

    def test_a_release_after_approval_is_refused(self):
        self.helper.save({"id": "4"*32, "action": "boot_launcher_update", "state": "running", "boot_disk": False,
                          "expected": {"release_id": "job-0", "sha256": self.sha(self.OLD)}})
        with self.assertRaisesRegex(RuntimeError, "changed since approval"):
            self.helper.execute("boot_launcher_update", {}, "4"*32)
        self.assertEqual((self.OLD, self.receipt), self.pair())
        record = self.helper.handle(0, {"op": "request", "action": "boot_launcher_update", "requester": {"identity": "t480"}})
        self.assertEqual({"release_id": "job-1", "sha256": self.sha(self.NEW)}, record["expected"])

    def test_a_failed_swap_puts_the_kept_pair_back(self):
        real = self.helper.boot_swap
        calls = []
        def failing(home, launcher, receipt):
            calls.append(launcher)
            if len(calls) == 1:
                (home / "launcher").unlink()
                (home / "launcher").write_bytes(launcher)
                raise OSError("disk full")
            return real(home, launcher, receipt)
        self.helper.boot_swap = failing
        with self.assertRaisesRegex(RuntimeError, "disk full"):
            self.install()
        self.assertEqual((self.OLD, self.receipt), self.pair())
        self.assertFalse((self.helper.state / helper_module.BOOT_MARKER).exists())

    def test_a_held_effects_lease_refuses(self):
        import fcntl
        with open(self.home / "effects.lock") as lease:
            fcntl.flock(lease, fcntl.LOCK_EX)
            with self.assertRaisesRegex(RuntimeError, "effects lock is held"):
                self.install()

    def test_an_interrupted_swap_is_undone_when_the_helper_starts(self):
        for point in ("before", "between", "after"):
            with self.subTest(point=point):
                self.helper.save({"id": str(len(point)) * 32, "action": "boot_launcher_update", "state": "running", "boot_disk": False})
                folder = self.helper.state / "snapshots" / (str(len(point)) * 32)
                folder.mkdir(parents=True)
                (folder / "launcher").write_bytes(self.OLD)
                (folder / "launcher.json").write_text(self.json.dumps(self.receipt))
                self.helper.boot_marker(str(len(point)) * 32, folder)
                if point != "before":
                    (self.home / "launcher").unlink()
                    (self.home / "launcher").write_bytes(self.NEW)
                if point == "after":
                    (self.home / "launcher.json").write_text(self.json.dumps({**self.receipt, "sha256": self.sha(self.NEW)}))
                self.assertEqual("active", self.helper.resume_boot_swap())
                self.assertEqual((self.OLD, self.receipt), self.pair())
                self.assertEqual("failed", self.helper.load(str(len(point)) * 32)["state"])
                self.assertIsNone(self.helper.resume_boot_swap())


if __name__ == "__main__":
    unittest.main()
