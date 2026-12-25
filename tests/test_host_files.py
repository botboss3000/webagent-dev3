"""Root host file service: grants, locked folders, the checkout hand-off and the change log (no root needed)."""
import base64
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("host_files", Path(__file__).resolve().parents[1] / "build-service" / "host_files.py")
files_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(files_module)
APP, OTHER = 1100, 4242


def operator_account(test, home):
    """The test user's account name. The broker's check container runs as uid 1100 with no passwd entry (12-21):
    there a stand-in account for that uid and gid is looked up instead, so the file service still becomes "the
    operator" (its own ids, no root needed)."""
    import pwd
    from unittest import mock
    try:
        return pwd.getpwuid(os.getuid()).pw_name
    except KeyError:
        name, real = "operator-stand-in", files_module.pwd.getpwnam
        entry = pwd.struct_passwd((name, "x", os.getuid(), os.getgid(), "", str(home), "/bin/sh"))
        stand_in = mock.patch.object(files_module.pwd, "getpwnam", lambda wanted: entry if wanted == name else real(wanted))
        stand_in.start()
        test.addCleanup(stand_in.stop)
        return name


class FilesBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.root = root
        self.state = root / "host-state"
        self.state.mkdir()
        self.home = root / "home"
        for name in ("code", "state", "runtime", "projects"):
            (self.home / name).mkdir(parents=True)
        (self.home / "state" / "encryption.key").write_text("secret")
        (self.home / "projects" / "notes.txt").write_text("hello\n")
        self.now = 1000.0
        import pwd
        from unittest import mock
        # File operations run as the operator account; here the test user, setgroups stubbed (no root).
        patch = mock.patch.object(files_module.os, "setgroups", lambda groups: None)
        patch.start()
        self.addCleanup(patch.stop)
        profile = {**files_module.DEFAULTS, "state": str(self.state), "app_uid": APP,
                   "operator_account": operator_account(self, root),
                   "files_checkout": str(self.home / "code"),
                   "files_locked": [str(self.home / "state"), str(self.home / "runtime")]}
        self.files = files_module.Files(profile, clock=lambda: self.now)

    def tearDown(self):
        self.temp.cleanup()

    def grant(self, admin="admin", until=None):
        (self.state / "file-grants.json").write_text(json.dumps({admin: until or self.now + 3600}))

    def call(self, op, uid=APP, admin="admin", **args):
        return files_module.reply_for(self.files, uid, {"op": op, "admin": admin, **args})

    def ok(self, op, **args):
        reply = self.call(op, **args)
        self.assertEqual("success", reply["status"], reply)
        return reply["output"]


class FilesTests(FilesBase):
    def test_only_the_app_uid_is_served(self):
        self.grant()
        self.assertEqual("failed", self.call("tree", uid=OTHER, path=str(self.home))["status"])

    def test_locate_needs_no_grant(self):
        self.assertEqual(str(self.home), self.ok("locate")["parent"])

    def test_no_grant_expired_grant_or_other_admin_asks_for_authorization(self):
        reply = self.call("tree", path=str(self.home))
        self.assertEqual("authorization_required", reply.get("code"))
        self.grant(until=self.now - 1)
        self.assertEqual("authorization_required", self.call("tree", path=str(self.home)).get("code"))
        self.grant(admin="someone-else")
        self.assertEqual("authorization_required", self.call("tree", path=str(self.home)).get("code"))

    def test_tree_shows_locked_folders_and_maps_the_checkout(self):
        self.grant()
        tree = self.ok("tree", path=str(self.home))
        entries = {e["name"]: e for e in tree["entries"]}
        self.assertTrue(entries["state"].get("locked"))
        self.assertTrue(entries["runtime"].get("locked"))
        self.assertEqual("/live-checkout", entries["code"]["path"])
        self.assertNotIn("locked", entries["projects"])
        self.assertEqual(str(self.home.parent), tree["parent"])

    def test_locked_folders_and_the_checkout_cannot_be_read_or_changed(self):
        self.grant()
        key = str(self.home / "state" / "encryption.key")
        self.assertIn("Locked", self.call("read", path=key)["output"])
        self.assertIn("Locked", self.call("tree", path=str(self.home / "state"))["output"])
        self.assertIn("Locked", self.call("write", path=key, content="x", encoding="utf-8", expected_sha256="")["output"])
        self.assertIn("checkout", self.call("create", path=str(self.home / "code" / "x"), kind="file")["output"])
        # A symlink does not open a way into a locked folder.
        (self.home / "projects" / "link").symlink_to(self.home / "state")
        self.assertIn("Locked", self.call("read", path=str(self.home / "projects" / "link" / "encryption.key"))["output"])
        rows = {e["name"]: e for e in self.ok("tree", path=str(self.home / "projects"), show_hidden=True)["entries"]}
        self.assertTrue(rows["link"].get("locked"))  # from where the link leads, not its own path
        self.assertNotIn("target", rows["link"])
        # Folders holding a locked folder cannot be deleted or moved.
        self.assertIn("locked", self.call("delete", path=str(self.home))["output"])
        self.assertIn("locked", self.call("rename", path=str(self.home), new_path=str(self.root / "moved"))["output"])
        self.assertTrue((self.home / "state" / "encryption.key").exists())

    def test_read_write_create_rename_delete_and_log(self):
        self.grant()
        notes = str(self.home / "projects" / "notes.txt")
        read = self.ok("read", path=notes)
        self.assertEqual("hello\n", read["content"])
        stale = self.call("write", path=notes, content="x", encoding="utf-8", expected_sha256="0" * 64)
        self.assertIn("changed", stale["output"])
        os.chmod(notes, 0o640)
        saved = self.ok("write", path=notes, content="bye\n", encoding="utf-8", expected_sha256=read["sha256"])
        self.assertEqual(hashlib.sha256(b"bye\n").hexdigest(), saved["sha256"])
        self.assertEqual(0o640, os.stat(notes).st_mode & 0o777)  # edits keep the mode
        made = str(self.home / "projects" / "new")
        self.ok("create", path=made, kind="dir")
        self.assertEqual(0o700, os.stat(made).st_mode & 0o777)  # new folders 700, files 600
        self.ok("write", path=made + "/a.txt", content="a", encoding="utf-8", expected_sha256="")
        self.assertEqual((os.getuid(), 0o600), (os.stat(made + "/a.txt").st_uid, os.stat(made + "/a.txt").st_mode & 0o777))
        self.assertIn("exists", self.call("rename", path=notes, new_path=made + "/a.txt")["output"])
        self.ok("rename", path=made + "/a.txt", new_path=made + "/b.txt")
        self.ok("delete", path=made)
        self.assertFalse(os.path.exists(made))
        log = [json.loads(line) for line in (self.state / "files-log.jsonl").read_text().splitlines()]
        self.assertEqual(["write", "create", "write", "rename", "delete"], [entry["op"] for entry in log])
        self.assertTrue(all(entry["admin"] == "admin" for entry in log))

    def test_operations_run_as_the_operator_account(self):
        from unittest import mock
        self.grant()
        seen = []
        with mock.patch.object(files_module.os, "setuid", lambda uid: seen.append(uid)):
            self.ok("tree", path=str(self.home))
        self.assertEqual([], seen)  # the change happened in the child, not in this process
        private = self.home / "projects" / "private.txt"
        private.write_text("x")
        os.chmod(private, 0)
        if os.geteuid() != 0:  # denied as the account: the File Manager asks for its sudo password
            self.assertEqual("sudo_required", self.call("read", path=str(private)).get("code"))

    def test_editor_limit_and_binary_files(self):
        self.grant()
        big = self.home / "projects" / "big.bin"
        big.write_bytes(b"\0" * (files_module.MAX_FILE + 1))
        self.assertIn("one MiB", self.call("read", path=str(big))["output"])
        small = self.home / "projects" / "small.bin"
        small.write_bytes(b"\xff\x00")
        self.assertEqual("base64", self.ok("read", path=str(small))["encoding"])


MINE = hashlib.sha256(b"mine\n").hexdigest()


class SwapTests(FilesBase):
    """A program that controls a folder may swap a name for a link between the File Manager's check
    and its change. Real folders on disk; the swap is made at that exact moment. Every operation must
    act on the checked folder and file or refuse, never on the link's target, both as the operator
    account and in the elevated repeat (`elevated=True`: the account is denied and the same call
    runs again in this process, as it does as root)."""

    def setUp(self):
        super().setUp()
        self.work = self.home / "projects" / "work"
        self.work.mkdir()
        (self.work / "notes.txt").write_text("mine\n")
        self.outside = self.root / "outside"  # stands for a root-only folder such as /etc
        self.outside.mkdir()
        (self.outside / "notes.txt").write_text("keep\n")
        (self.outside / "secret.txt").write_text("keep\n")
        self.grant()

    def outside_unchanged(self):
        self.assertEqual(["notes.txt", "secret.txt"], sorted(os.listdir(self.outside)))
        self.assertEqual("keep\n", (self.outside / "notes.txt").read_text())
        self.assertEqual("keep\n", (self.outside / "secret.txt").read_text())

    def run_op(self, op, elevated, **args):
        from unittest import mock
        if not elevated:
            return self.call(op, **args)
        def denied(admin, op, message):
            raise PermissionError(13, "Permission denied")
        ok = type("R", (), {"returncode": 0})()
        with mock.patch.object(self.files, "as_operator", denied), \
                mock.patch.object(files_module.subprocess, "run", lambda command, **_: ok):
            reply = self.call(op, **args)
        return reply

    def swap_folder_after_check(self, folder):
        """Right after the service checked `folder`, replace it with a link to the outside folder."""
        from unittest import mock
        check, done = self.files.check, []
        def check_then_swap(real):
            check(real)
            if real == str(folder) and not done:
                done.append(True)
                os.rename(folder, str(folder) + ".moved")
                os.symlink(self.outside, folder)
        return mock.patch.object(self.files, "check", check_then_swap)

    def swap_file_after_compare(self, path, target):
        """Right after the service hashed `path` to compare it, replace the name with a link."""
        from unittest import mock
        digest, done = files_module.sha256, []
        def hash_then_swap(data):
            if not done:
                done.append(True)
                os.rename(path, str(path) + ".moved")
                os.symlink(target, path)
            return digest(data)
        return mock.patch.object(files_module, "sha256", hash_then_swap)

    def test_a_save_writes_only_the_file_it_compared(self):
        from unittest import mock
        for elevated in (False, True):
            for someone_elses in (False, True):
                with self.subTest(elevated=elevated, someone_elses=someone_elses):
                    notes = self.work / "notes.txt"
                    for leftover in (notes, Path(str(notes) + ".moved")):
                        if leftover.is_symlink() or leftover.exists():
                            leftover.unlink()
                    notes.write_text("mine\n")
                    expected = hashlib.sha256(b"mine\n").hexdigest()
                    owner = os.geteuid() + (1 if someone_elses else 0)
                    with mock.patch.object(files_module.os, "geteuid", lambda: owner), \
                            mock.patch.object(files_module.os, "fchown", lambda *a: None), \
                            self.swap_file_after_compare(notes, self.outside / "secret.txt"):
                        reply = self.run_op("write", elevated, path=str(notes), content="changed\n",
                                            encoding="utf-8", expected_sha256=expected)
                    self.outside_unchanged()
                    self.assertEqual("success", reply["status"], reply)
                    # The new file took the name; the link was replaced, not followed.
                    self.assertFalse(notes.is_symlink())
                    self.assertEqual("changed\n", notes.read_text())

    def save_theirs(self, notes, chown=None, **patches):
        """The elevated save of another account's file, in this process: this account is shown as root."""
        from unittest import mock
        self.assertNotEqual(0, os.geteuid(), "run these tests as an ordinary account")
        with mock.patch.object(files_module.os, "geteuid", lambda: 0), \
                mock.patch.multiple(files_module.os, fchown=chown or (lambda *a: None), **patches):
            return self.run_op("write", True, path=str(notes), content="new text\n", encoding="utf-8", expected_sha256=MINE)

    def test_a_save_that_stops_partway_leaves_another_accounts_file_whole(self):
        # #495: the file was rewritten in place, so a full disk or a restart left it shortened.
        notes = self.work / "notes.txt"
        def full(*_args, **_kwargs):
            raise OSError(28, "No space left on device")
        for step in ("fsync", "fchmod", "replace"):
            with self.subTest(step=step):
                reply = self.save_theirs(notes, **{step: full})
                self.assertIn("No space left on device); nothing was changed", reply["output"])
                self.assertEqual("mine\n", notes.read_text())
                self.assertEqual([], [p.name for p in self.work.iterdir() if p.name.startswith(".webagent-files-")])

    def test_the_new_text_is_on_the_disk_before_it_takes_the_name(self):
        notes, order, fsync, replace = self.work / "notes.txt", [], os.fsync, os.replace
        def synced(fd):
            order.append(("synced", os.fstat(fd).st_size))
            return fsync(fd)
        def named(*args, **kwargs):
            order.append(("named", notes.read_text()))
            return replace(*args, **kwargs)
        reply = self.save_theirs(notes, fsync=synced, replace=named)
        self.assertEqual("success", reply["status"], reply)
        self.assertEqual([("synced", 9), ("named", "mine\n")], order)
        self.assertEqual("new text\n", notes.read_text())

    def test_a_save_of_another_accounts_file_keeps_owner_group_mode_and_attributes(self):
        notes, owners = self.work / "notes.txt", []
        notes.chmod(0o664)
        try:
            os.setxattr(notes, "user.fixture", b"kept")
        except OSError:
            self.skipTest("this file system keeps no user attributes")
        reply = self.save_theirs(notes, chown=lambda fd, uid, gid: owners.append((uid, gid)))
        self.assertEqual("success", reply["status"], reply)
        info = os.stat(notes)
        self.assertEqual([(info.st_uid, info.st_gid)], owners)
        self.assertEqual(0o664, info.st_mode & 0o7777)
        self.assertEqual(b"kept", os.getxattr(notes, "user.fixture"))

    @staticmethod
    def access_list(owner, group, everyone, limit=None, user=None):
        """The kernel's form of an access list (version 2; tag, rights, id), with one named user when given."""
        import struct
        rows = [(1, owner, 0xffffffff)] + ([(2, user[1], user[0])] if user else []) + [(4, group, 0xffffffff)]
        rows += ([(16, limit, 0xffffffff)] if user else []) + [(32, everyone, 0xffffffff)]
        return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *row) for row in rows)

    def test_a_save_keeps_the_access_list_and_takes_none_from_the_folder(self):
        # Seen in review: a dropped list turned its limit into write access for the whole group.
        notes, name = self.work / "notes.txt", "system.posix_acl_access"
        for owner in ("own", "theirs"):
            with self.subTest(owner=owner):
                def save():
                    if owner == "theirs":
                        return self.save_theirs(notes)
                    return self.run_op("write", True, path=str(notes), content="new text\n", encoding="utf-8", expected_sha256=MINE)
                notes.write_text("mine\n")
                try:
                    os.setxattr(notes, name, self.access_list(6, 4, 0, limit=6, user=(4242, 6)))
                except OSError:
                    self.skipTest("this file system keeps no access lists")
                before = os.getxattr(notes, name), os.stat(notes).st_mode
                reply = save()
                self.assertEqual("success", reply["status"], reply)
                self.assertEqual(before, (os.getxattr(notes, name), os.stat(notes).st_mode))
                notes.unlink()
                notes.write_text("mine\n")
                notes.chmod(0o640)
                os.setxattr(self.work, "system.posix_acl_default", self.access_list(7, 7, 0, limit=7, user=(4242, 7)))
                reply = save()
                os.removexattr(self.work, "system.posix_acl_default")
                self.assertEqual("success", reply["status"], reply)
                self.assertNotIn(name, os.listxattr(notes))
                self.assertEqual(0o640, os.stat(notes).st_mode & 0o7777)

    def test_attributes_never_stop_a_save_of_ones_own_file(self):
        from unittest import mock
        notes, name = self.work / "notes.txt", "system.posix_acl_access"
        write = lambda: self.files.write("admin", str(notes), "new text\n", "utf-8", MINE)
        def unsupported(*_args):
            raise OSError(95, "Operation not supported")
        with mock.patch.object(files_module.os, "listxattr", unsupported), \
                mock.patch.object(files_module.os, "removexattr", unsupported):
            self.assertEqual("ok", write()["status"])
        self.assertEqual("new text\n", notes.read_text())
        notes.write_text("mine\n")
        try:
            os.setxattr(notes, "user.fixture", b"kept")
            os.setxattr(notes, name, self.access_list(4, 4, 4, limit=4, user=(4242, 4)))
        except OSError:
            self.skipTest("this file system keeps no attributes")
        real = os.listxattr  # a read-only file whose access list comes first
        with mock.patch.object(files_module.os, "listxattr", lambda fd: sorted(real(fd))):
            self.assertEqual("ok", write()["status"])
        self.assertEqual({name, "user.fixture"}, set(os.listxattr(notes)))
        self.assertEqual(0o444, os.stat(notes).st_mode & 0o7777)

    def test_roots_own_file_with_more_names_is_refused_too(self):
        from unittest import mock
        notes, real = self.work / "notes.txt", os.fstat
        os.link(notes, self.work / "second.txt")
        as_roots = lambda fd: os.stat_result([*real(fd)[:4], 0, *real(fd)[5:]])
        with mock.patch.object(files_module.os, "fstat", as_roots):
            self.assertIn("more than one name", self.save_theirs(notes)["output"])

    def test_another_accounts_file_with_more_names_is_refused_whole(self):
        notes, second = self.work / "notes.txt", self.work / "second.txt"
        os.link(notes, second)
        reply = self.save_theirs(notes)
        self.assertIn("more than one name", reply["output"])
        self.assertEqual(("mine\n", 2), (second.read_text(), os.stat(notes).st_nlink))

    def test_the_operator_is_asked_for_sudo_and_root_is_told_why_it_cannot(self):
        notes = self.work / "notes.txt"
        def denied(*_args):
            raise PermissionError(1, "Operation not permitted")
        # The operator account may not give a file away, so the save goes on through sudo.
        from unittest import mock
        other = os.geteuid() + 1
        with mock.patch.object(files_module.os, "geteuid", lambda: other), \
                mock.patch.object(files_module.os, "fchown", denied), self.assertRaises(PermissionError):
            self.files.write("admin", str(notes), "new text\n", "utf-8", MINE)
        self.assertIn("does not allow a second file", self.save_theirs(notes, chown=denied)["output"])
        self.assertEqual("mine\n", notes.read_text())

    # Each case starts from fresh folders, with the outside file holding the same bytes as the
    # compared one and names that do not exist outside, so a followed link would change it.
    def fresh(self):
        FilesBase.tearDown(self)
        self.doCleanups()
        self.setUp()
        (self.outside / "notes.txt").write_text("mine\n")
        (self.work / "sub").mkdir()
        (self.outside / "sub").mkdir()
        (self.outside / "sub" / "x").write_text("keep\n")

    def listing(self, top):
        return {str(p.relative_to(top)): (p.read_text() if p.is_file() else "dir") for p in sorted(top.rglob("*"))}

    def swap(self, folder, link_to):
        os.rename(folder, str(folder) + ".moved")
        os.symlink(link_to, folder)

    def cases(self):
        w = str(self.work)
        return [("save own", "write", dict(path=w + "/notes.txt", content="x", encoding="utf-8", expected_sha256=MINE)),
                ("save new", "write", dict(path=w + "/fresh.txt", content="x", encoding="utf-8", expected_sha256="")),
                ("new file", "create", dict(path=w + "/planted.txt", kind="file")),
                ("new folder", "create", dict(path=w + "/made", kind="dir")),
                ("delete file", "delete", dict(path=w + "/notes.txt")),
                ("delete folder", "delete", dict(path=w + "/sub")),
                ("rename away", "rename", dict(path=w + "/notes.txt", new_path=str(self.home / "projects" / "taken.txt"))),
                ("rename into", "rename", dict(path=str(self.home / "projects" / "notes.txt"), new_path=w + "/planted.txt")),
                ("rename inside", "rename", dict(path=w + "/notes.txt", new_path=w + "/planted.txt")),
                ("read", "read", dict(path=w + "/notes.txt")),
                ("list", "tree", dict(path=w, show_hidden=True))]

    def each(self, arrange, refused=True):
        for elevated in (False, True):
            for index in range(len(self.cases())):
                self.fresh()  # new folders: the case's paths are taken after it
                label, op, args = self.cases()[index]
                (self.home / "projects" / "notes.txt").write_text("theirs\n")
                if not refused:  # the opened folder is used: the outside file must differ from it
                    (self.outside / "notes.txt").write_text("outside text, longer than the compared one\n")
                with self.subTest(label=label, elevated=elevated):
                    manager = arrange()
                    before = self.listing(self.outside)
                    with manager:
                        reply = self.run_op(op, elevated, **args)
                    self.assertEqual(before, self.listing(self.outside), (label, reply))
                    self.assertNotIn("keep", json.dumps(reply))
                    if refused:
                        self.assertIn("goes through a link", json.dumps(reply), (label, reply))
                    else:
                        self.assertEqual("success", reply["status"], (label, reply))
                        moved = Path(str(self.work) + ".moved")
                        if op == "tree":
                            self.assertEqual(sorted(os.listdir(moved)),
                                             sorted(e["name"] for e in reply["output"]["entries"]))
                        if op == "read":
                            self.assertEqual("mine\n", reply["output"]["content"])

    def test_a_folder_that_was_a_link_before_the_call_is_refused_and_named(self):
        from unittest import mock
        def arrange():
            self.swap(self.work, self.outside)
            return mock.patch.object(self, "fresh", self.fresh)  # nothing to patch: the link is in place
        self.each(arrange)

    def test_a_folder_swapped_for_a_link_after_the_check_is_refused(self):
        from unittest import mock
        def arrange():
            check, done = self.files.check, []
            def check_then_swap(real):
                check(real)
                if real.startswith(str(self.work)) and not done:
                    done.append(True)
                    self.swap(self.work, self.outside)
            return mock.patch.object(self.files, "check", check_then_swap)
        self.each(arrange)

    def test_a_folder_higher_up_swapped_after_the_check_is_refused(self):
        from unittest import mock
        def arrange():
            (self.outside / "work").mkdir()
            (self.outside / "work" / "notes.txt").write_text("mine\n")
            (self.outside / "work" / "sub").mkdir()
            (self.outside / "notes.txt").write_text("theirs\n")
            check, done, upper = self.files.check, [], self.home / "projects"
            def check_then_swap(real):
                check(real)
                if real.startswith(str(self.work)) and not done:
                    done.append(True)
                    self.swap(upper, self.outside)
            return mock.patch.object(self.files, "check", check_then_swap)
        self.each(arrange)

    def test_a_swap_after_the_folder_was_opened_changes_only_the_opened_folder(self):
        from unittest import mock
        def arrange():
            opened, done, work = self.files.open_folder, [], self.work
            def open_then_swap(real, *args, **kwargs):
                fd = opened(real, *args, **kwargs)
                if real == str(work) and not done:
                    done.append(True)
                    self.swap(work, self.outside)
                return fd
            return mock.patch.object(self.files, "open_folder", open_then_swap)
        self.each(arrange, refused=False)

    def test_a_name_swapped_between_the_look_and_the_open_of_a_save_is_not_followed(self):
        from unittest import mock
        for elevated in (False, True):
            for someone_elses in (False, True):
                self.fresh()
                notes = self.work / "notes.txt"
                (self.outside / "secret.txt").write_text("mine\n")
                with self.subTest(elevated=elevated, someone_elses=someone_elses):
                    real_stat, done = os.stat, []
                    def stat_then_swap(path, *args, **kwargs):
                        value = real_stat(path, *args, **kwargs)
                        if path == "notes.txt" and not done:
                            done.append(True)
                            os.rename(notes, str(notes) + ".moved")
                            os.symlink(self.outside / "secret.txt", notes)
                        return value
                    owner = os.geteuid() + (1 if someone_elses else 0)
                    with mock.patch.object(files_module.os, "geteuid", lambda: owner), \
                            mock.patch.object(files_module.os, "stat", stat_then_swap):
                        reply = self.run_op("write", elevated, path=str(notes), content="changed\n",
                                            encoding="utf-8", expected_sha256=MINE)
                    self.assertEqual("mine\n", (self.outside / "secret.txt").read_text(), reply)

    def test_a_rename_never_moves_a_file_into_or_out_of_a_linked_folder(self):
        cases = [("into", lambda: self.swap(self.home / "projects" / "out", self.outside),
                  "in/a.sh", "out/a.sh"),
                 ("out of", lambda: self.swap(self.home / "projects" / "in", self.outside),
                  "in/secret.txt", "out/secret.txt")]
        for elevated in (False, True):
            for label, plant, source, target in cases:
                self.fresh()
                for name in ("in", "out"):
                    (self.home / "projects" / name).mkdir()
                (self.home / "projects" / "in" / "a.sh").write_text("echo hi\n")
                with self.subTest(label=label, elevated=elevated):
                    plant()
                    before = self.listing(self.outside)
                    reply = self.run_op("rename", elevated, path=str(self.home / "projects" / source),
                                        new_path=str(self.home / "projects" / target))
                    self.assertEqual(before, self.listing(self.outside), reply)
                    self.assertIn("goes through a link", json.dumps(reply), reply)

    def test_a_stale_save_of_a_file_this_account_cannot_write_says_it_changed(self):
        from unittest import mock
        notes = self.work / "notes.txt"
        notes.chmod(0o444)
        owner = os.geteuid() + 1  # someone else's file
        with mock.patch.object(files_module.os, "geteuid", lambda: owner):
            stale = self.call("write", path=str(notes), content="x", encoding="utf-8", expected_sha256="0" * 64)
        self.assertIn("File changed", json.dumps(stale), stale)
        self.assertNotIn("sudo", json.dumps(stale))

    def leaks_in_own_process(self, forget=False):
        """leaks() in a process of its own: background threads of other tests open files too, and a count of the whole
        test process then changed for no fault of these calls (12-24)."""
        code = ("import json, test_host_files as t\n"
                "case = t.SwapTests('test_no_handle_stays_open_after_any_call')\n"
                "case.setUp()\n"
                "print(json.dumps(case.leaks(%r)))\n"
                "case.tearDown(); case.doCleanups()\n") % forget
        done = subprocess.run([sys.executable, "-B", "-c", code], cwd=Path(__file__).parent, capture_output=True, text=True, timeout=50)
        self.assertEqual(0, done.returncode, done.stderr)
        return json.loads(done.stdout.splitlines()[-1])

    def test_no_handle_stays_open_after_any_call(self):
        self.assertEqual([], self.leaks_in_own_process())

    def test_a_call_that_forgets_to_close_a_file_is_found(self):
        self.assertIn(["save stale", True], [leak[:2] for leak in self.leaks_in_own_process(forget=True)])

    def leaks(self, forget):
        """The calls that left a file open, as [label, elevated, output]. forget: the elevated stale save (it runs
        in this process) skips one close."""
        from unittest import mock
        self.fresh()
        handles = lambda: len(os.listdir("/proc/self/fd"))
        rows = self.cases() + [
            ("read missing", "read", dict(path=str(self.work / "nope"))),
            ("read a folder", "read", dict(path=str(self.work))),
            ("save in a missing folder", "write", dict(path=str(self.work / "no" / "x"), content="x",
                                                       encoding="utf-8", expected_sha256="")),
            ("save stale", "write", dict(path=str(self.outside / "secret.txt"), content="x", encoding="utf-8",
                                         expected_sha256="0" * 64)),
            ("new file over one", "create", dict(path=str(self.outside / "secret.txt"), kind="file")),
            ("rename onto one", "rename", dict(path=str(self.outside / "secret.txt"),
                                               new_path=str(self.outside / "notes.txt"))),
            ("delete missing", "delete", dict(path=str(self.work / "nope"))),
            ("through a link", "read", dict(path=str(self.home / "projects" / "linked" / "notes.txt")))]
        os.symlink(self.work, self.home / "projects" / "linked")
        leaks, close = [], os.close
        for elevated in (False, True):
            for label, op, args in rows:
                skip = [1] if forget and elevated and label == "save stale" else []
                before = handles()
                with mock.patch.object(files_module.os, "close", lambda handle: skip.pop() if skip else close(handle)):
                    reply = self.run_op(op, elevated, **args)
                if handles() != before:
                    leaks.append([label, elevated, reply.get("output")])
        return leaks

    def test_deleting_a_folder_that_became_a_link_after_the_check_removes_nothing_outside(self):
        from unittest import mock
        doomed = self.work / "doomed"
        doomed.mkdir()
        (doomed / "inside.txt").write_text("x\n")
        locked_check = self.files.no_locked_inside
        def check_then_swap(real):
            locked_check(real)
            if real == str(doomed) and not doomed.is_symlink():
                os.rename(doomed, str(doomed) + ".moved")
                os.symlink(self.outside, doomed)
        for elevated in (False, True):
            with self.subTest(elevated=elevated):
                with mock.patch.object(self.files, "no_locked_inside", check_then_swap):
                    reply = self.run_op("delete", elevated, path=str(doomed))
                self.assertNotEqual("success", reply.get("status"), reply)
                self.outside_unchanged()
                self.assertTrue(doomed.is_symlink())
                doomed.unlink()
                os.rename(str(doomed) + ".moved", doomed)

    def test_a_file_in_the_middle_of_a_path_is_not_called_a_link(self):
        (self.home / "projects" / "plain").write_text("x\n")
        for elevated in (False, True):
            with self.subTest(elevated=elevated):
                reply = self.run_op("read", elevated, path=str(self.home / "projects" / "plain" / "a.txt"))
                self.assertIn("folder on this path changed", json.dumps(reply), reply)
                self.assertNotIn("link", json.dumps(reply))

    def test_a_save_keeps_the_files_group(self):
        groups = [g for g in os.getgroups() if g != os.getegid()]
        if not groups:
            self.skipTest("the test account has no second group")
        notes = self.work / "notes.txt"
        os.chown(notes, -1, groups[0])
        saved = self.call("write", path=str(notes), content="new\n", encoding="utf-8", expected_sha256=MINE)
        self.assertEqual("success", saved["status"], saved)
        self.assertEqual(groups[0], os.stat(notes).st_gid)

    def test_ordinary_use_works_and_a_linked_folder_is_named_not_followed(self):
        linked = self.home / "projects" / "linked"
        os.symlink(self.work, linked)
        for elevated in (False, True):
            with self.subTest(elevated=elevated):
                refused = self.run_op("create", elevated, path=str(linked) + "/x", kind="dir")
                self.assertIn("open its real location " + str(self.work), json.dumps(refused), refused)
                listed = self.run_op("tree", elevated, path=str(self.home / "projects"), show_hidden=True)
                link_row = [e for e in listed["output"]["entries"] if e["name"] == "linked"][0]
                self.assertTrue(link_row.get("symlink"))
                self.assertEqual(str(self.work), link_row.get("target"))
                base = str(self.work) + ("/up" if elevated else "/plain")
                self.assertEqual("success", self.run_op("create", elevated, path=base, kind="dir")["status"])
                self.assertEqual(0o700, os.stat(base).st_mode & 0o777)
                saved = self.run_op("write", elevated, path=base + "/a.txt", content="a", encoding="utf-8",
                                    expected_sha256="")
                self.assertEqual("success", saved["status"], saved)
                read = self.run_op("read", elevated, path=base + "/a.txt")
                self.assertEqual("a", read["output"]["content"])
                again = self.run_op("write", elevated, path=base + "/a.txt", content="b", encoding="utf-8",
                                    expected_sha256=read["output"]["sha256"])
                self.assertEqual("success", again["status"], again)
                self.assertEqual("success", self.run_op("rename", elevated, path=base + "/a.txt",
                                                        new_path=base + "/b.txt")["status"])
                self.assertEqual("b", Path(base, "b.txt").read_text())
                self.assertEqual("success", self.run_op("delete", elevated, path=base)["status"])
                self.assertFalse(os.path.exists(base))
        self.outside_unchanged()


class SudoTests(FilesBase):
    """A denied operation asks for the sudo password, then runs as root (here: in this process)."""

    def denied_then(self, sudo_ok=False, password_ok=False):
        from unittest import mock
        def as_operator(admin, op, message):
            raise PermissionError(13, "Permission denied")
        def run(command, **_):
            ok = password_ok if "-S" in command else sudo_ok
            return type("R", (), {"returncode": 0 if ok else 1})()
        return [mock.patch.object(self.files, "as_operator", as_operator),
                mock.patch.object(files_module.subprocess, "run", run)]

    def test_denied_asks_then_wrong_then_right_password(self):
        self.grant()
        notes = str(self.home / "projects" / "notes.txt")
        patches = self.denied_then()
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)
        self.assertEqual("sudo_required", self.call("read", path=notes).get("code"))
        wrong = self.call("read", path=notes, sudo_password="nope")
        self.assertEqual("sudo_required", wrong.get("code"))
        self.assertIn("Wrong", wrong["output"])
        patches[1].stop()
        from unittest import mock
        ok = type("R", (), {"returncode": 0})
        fail = type("R", (), {"returncode": 1})
        with mock.patch.object(files_module.subprocess, "run", lambda c, **_: ok() if "-S" in c else fail()):
            self.assertTrue(self.ok("read", path=notes, sudo_password="right")["as_root"])
        with mock.patch.object(files_module.subprocess, "run", lambda c, **_: fail()):
            self.assertTrue(self.ok("read", path=notes)["as_root"])  # within the 15-minute window
            self.now += 901
            self.assertEqual("sudo_required", self.call("read", path=notes).get("code"))
        patches[1].start()
        log = [json.loads(line)["op"] for line in (self.state / "files-log.jsonl").read_text().splitlines()]
        self.assertIn("sudo", log)

    def test_passwordless_sudo_needs_no_prompt(self):
        self.grant()
        for patch in self.denied_then(sudo_ok=True):
            patch.start()
            self.addCleanup(patch.stop)
        self.assertTrue(self.ok("read", path=str(self.home / "projects" / "notes.txt"))["as_root"])

    def test_five_wrong_passwords_lock_for_fifteen_minutes(self):
        self.grant()
        for patch in self.denied_then():
            patch.start()
            self.addCleanup(patch.stop)
        notes = str(self.home / "projects" / "notes.txt")
        for _ in range(5):
            self.call("read", path=notes, sudo_password="nope")
        self.assertIn("Too many", self.call("read", path=notes, sudo_password="nope")["output"])


class TerminalTests(unittest.TestCase):
    """Shells run as the operator account; here the test user, with setgroups stubbed (no root)."""

    def setUp(self):
        import pwd
        from unittest import mock
        self.temp = tempfile.TemporaryDirectory()
        self.state = Path(self.temp.name)
        self.now = 1000.0
        profile = {**files_module.DEFAULTS, "state": str(self.state), "app_uid": APP,
                   "operator_account": operator_account(self, self.state), "terminal_max": 2}
        self.files = files_module.Files(profile, clock=lambda: self.now)
        patch = mock.patch.object(files_module.os, "setgroups", lambda groups: None)
        patch.start()
        self.addCleanup(patch.stop)

    def tearDown(self):
        for terminal in list(self.files.terminals.values()):
            terminal.close()
        self.temp.cleanup()

    def call(self, op, admin="admin", **args):
        return files_module.reply_for(self.files, APP, {"op": op, "admin": admin, **args})

    def grant(self, admin="admin"):
        (self.state / "terminal-grants.json").write_text(json.dumps({admin: self.now + 3600}))

    def test_shells_drop_the_docker_group_by_default(self):
        import grp
        from unittest import mock
        self.assertEqual(["docker"], files_module.DEFAULTS["terminal_drop_groups"])
        docker = type("G", (), {"gr_gid": 4113})()
        with mock.patch.object(files_module.grp, "getgrnam", lambda name: docker if name == "docker" else grp.getgrnam(name)), \
                mock.patch.object(files_module.os, "getgrouplist", lambda name, gid: [gid, 27, 4113]):
            _, groups = self.files.shell_identity()
        self.assertNotIn(4113, groups)
        self.assertIn(27, groups)  # sudo stays: it asks for the password

    def test_shells_can_wait_for_their_children_while_the_service_ignores_sigchld(self):
        """apt failed with "wasn't there": an ignored SIGCHLD survives exec into the shell."""
        import signal
        previous = signal.signal(signal.SIGCHLD, signal.SIG_IGN)  # as main() sets it
        self.addCleanup(signal.signal, signal.SIGCHLD, previous)
        self.grant()
        opened = self.call("terminal_open", cwd=self.temp.name, cols=80, rows=24)["output"]
        self.call("terminal_send", id=opened["id"],
                  data="python3 -c 'import os;p=os.fork();p or os._exit(3);print(\"wait-%d\" % os.waitstatus_to_exitcode(os.waitpid(p,0)[1]))'\n")
        seen, offset = b"", 0
        for _ in range(20):
            read = self.call("terminal_read", id=opened["id"], offset=offset, wait=1)["output"]
            seen += base64.b64decode(read["data"])
            offset = read["offset"]
            if b"wait-3" in seen or b"Error" in seen:
                break
        self.assertIn(b"wait-3", seen)

    def test_terminals_need_their_own_grant(self):
        (self.state / "file-grants.json").write_text(json.dumps({"admin": self.now + 3600}))
        self.assertEqual("authorization_required", self.call("terminal_open").get("code"))

    def test_open_send_read_close_and_log(self):
        self.grant()
        opened = self.call("terminal_open", cwd=self.temp.name, cols=80, rows=24)["output"]
        self.assertEqual(os.path.realpath(self.temp.name), opened["cwd"])
        self.call("terminal_send", id=opened["id"], data="echo from-$((40+2))\n")
        seen, offset = b"", 0
        for _ in range(20):
            read = self.call("terminal_read", id=opened["id"], offset=offset, wait=1)["output"]
            seen += base64.b64decode(read["data"])
            offset = read["offset"]
            if b"from-42" in seen:
                break
        self.assertIn(b"from-42", seen)
        (self.state / "terminal-grants.json").write_text(json.dumps({"admin": self.now + 3600, "other": self.now + 3600}))
        self.assertEqual("No such terminal", self.call("terminal_read", admin="other", id=opened["id"])["output"])
        self.assertEqual(1, len(self.call("terminal_list")["output"]["terminals"]))
        self.call("terminal_open")
        self.assertIn("At most 2", self.call("terminal_open")["output"])
        self.call("terminal_close", id=opened["id"])
        ops = [json.loads(line)["op"] for line in (self.state / "files-log.jsonl").read_text().splitlines()]
        self.assertEqual(["terminal_open", "terminal_open", "terminal_close"], ops)

    def test_reaper_closes_terminals_when_the_grant_ends(self):
        self.grant()
        opened = self.call("terminal_open")["output"]
        self.now += 3601
        self.files.reap()
        self.assertEqual({}, self.files.terminals)
        log = [json.loads(line) for line in (self.state / "files-log.jsonl").read_text().splitlines()]
        self.assertEqual(("terminal_close", "grant ended", opened["id"]), (log[-1]["op"], log[-1]["reason"], log[-1]["terminal"]))


if __name__ == "__main__":
    unittest.main()
