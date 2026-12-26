"""Host helper, release B1 (12-23, Night S): an approved broker_install runs only a root-only copy of the approved bytes.

Root copies the task's broker files once into install_root/staged/<request id>/<tree>/, checks the copy against the
approved digests and installs only that copy (lifecycle.py trial|install --staged). Root is faked through the helper's
ROOT and service_uid seams; commands go to the SupervisorTests fake runner, so nothing here runs as root."""
import fcntl
import hashlib
import io
import itertools
import json
import os
import shutil
import tarfile
import unittest
from pathlib import Path
from unittest import mock

import test_host_helper as base
from test_host_helper import APP, STAGED_INSTALLER, STAGED_LIFECYCLE, helper_module


def fixture(*names):
    """SupervisorTests' fixture methods. Never bind the class itself here: unittest would run its tests again."""
    return [getattr(base.SupervisorTests, name) for name in names]


def path_digest(root):
    """tree_content as it was before Night S (a path walk, sorted as Paths): the digest a request made earlier holds."""
    digest = hashlib.sha256()
    for path in sorted(p for p in Path(root).rglob("*") if p.is_file()):
        digest.update(str(path.relative_to(root)).encode() + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


def tar(members, links=()):
    """A plain tar of {name: bytes} regular members (and symbolic link members), as release.archive writes baseline.tar."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        for name, body in members:
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(body), 0o644
            archive.addfile(info, io.BytesIO(body))
        for name in links:
            info = tarfile.TarInfo(name)
            info.type, info.linkname = tarfile.SYMTYPE, "/etc/passwd"
            archive.addfile(info)
    return buffer.getvalue()


def sha(body):
    return hashlib.sha256(body).hexdigest()


class StagedInstallTests(unittest.TestCase):
    TREE = base.SupervisorTests.TREE
    # The SupervisorTests fixture: a task tree carrying the staged install, release folders published from it on first
    # use, a fake runner, an install_root, and root faked as the account running the tests.
    setUp, tearDown, release_dir, fake, broker_maintenance, install = fixture("setUp", "tearDown", "release_dir", "fake",
                                                                              "broker_maintenance", "install")
    revert_request, installed, auto_revert = fixture("revert_request", "installed", "auto_revert")

    def tree(self, tree=None):
        return self.helper.tree_root(tree or self.TREE)

    def code(self, tree=None):
        return self.tree(tree) / "v3/build-service"

    def release(self, name, lifecycle, installer=STAGED_INSTALLER):
        """A release folder that exists before the fixture would publish it from the tree."""
        folder = Path(self.temp.name) / "published" / name
        folder.mkdir(parents=True)
        (folder / "lifecycle.py").write_text(lifecycle)
        (folder / "bootstrap.py").write_text(installer)
        return folder

    def installed_release(self, name, host):
        """A new release folder as install.py leaves it with one published file, host.py."""
        folder = Path(self.temp.name) / "published" / name
        folder.mkdir(parents=True)
        (folder / "host.py").write_bytes(host)
        (folder / "installed.json").write_text(json.dumps({"host_sha256": sha(host), "modules": {}}))
        return folder

    def runs(self):
        """(lifecycle.py, verb) of each trial and install the helper ran."""
        return [(c[2], c[3]) for c in self.commands if c[:2] == ["python3", "-B"] and c[3] in ("trial", "install")]

    def ask(self, tree=None):
        return self.helper.handle(APP, {"op": "request", "action": "broker_install", "requester": {"session": "s"},
                                        "args": {"task_id": "t-1", "tree_hash": tree or self.TREE}})

    def test_stage_refuses_every_change_after_approval_before_anything_runs(self):
        host, outside = self.code() / "host.py", Path(self.temp.name) / "outside"
        host.write_text("# approved\n")
        baseline = self.tree() / "baseline.tar"
        good = tar([("v3/build-service/host.py", b"# base\n"), ("v3/build-service/empty.py", b"")])
        baseline.write_bytes(good)
        _, install = self.install()
        def uid(value):
            self.helper.service_uid = value
        def put(name, body):
            return lambda: baseline.write_bytes(tar(body) if isinstance(body, list) else body)
        cases = [
            ("changed after approval", lambda: host.write_text("# approveD\n"), lambda: host.write_text("# approved\n")),
            ("changed after approval", lambda: (self.code() / "added.py").write_text("x\n"), lambda: (self.code() / "added.py").unlink()),
            ("build-service is a link or cannot be opened", lambda: (self.code().rename(self.tree() / "real"), os.symlink(self.tree() / "real", self.code())),
             lambda: (os.unlink(self.code()), (self.tree() / "real").rename(self.code()))),
            (r"symbolic links \(sub/passwd.py\)", lambda: ((self.code() / "sub").mkdir(), os.symlink("/etc/passwd", self.code() / "sub/passwd.py")),
             lambda: shutil.rmtree(self.code() / "sub")),
            (r"fifo, socket or device \(pipe\)", lambda: os.mkfifo(self.code() / "pipe"), lambda: (self.code() / "pipe").unlink()),
            ("host.py has a second hard link", lambda: os.link(host, outside), lambda: outside.unlink()),
            ("belongs to another account", lambda: uid(lambda: os.getuid() + 1), lambda: uid(os.getuid)),
            ("larger than", lambda: setattr(helper_module, "STAGED_FILE_MAX", 10), lambda: setattr(helper_module, "STAGED_FILE_MAX", 16 << 20)),
            ("4,096 files", lambda: setattr(helper_module, "STAGED_FILES_MAX", 2), lambda: setattr(helper_module, "STAGED_FILES_MAX", 4096)),
            ("nests folders deeper than", lambda: (setattr(helper_module, "STAGED_DEPTH_MAX", 1), (self.code() / "sub/deeper").mkdir(parents=True)),
             lambda: (setattr(helper_module, "STAGED_DEPTH_MAX", 32), shutil.rmtree(self.code() / "sub"))),
            # The merge base: a missing, changed or extra member, and a missing empty one (not the same as an empty one).
            (r"merge base \(baseline.tar: host.py\).*request the install again", put("missing", [("v3/build-service/empty.py", b"")]), put("good", good)),
            (r"merge base \(baseline.tar: host.py\)", put("changed", [("v3/build-service/host.py", b"# other\n"), ("v3/build-service/empty.py", b"")]),
             put("good", good)),
            (r"merge base \(baseline.tar: extra.py\)", put("extra", [("v3/build-service/host.py", b"# base\n"), ("v3/build-service/empty.py", b""),
                                                                    ("v3/build-service/extra.py", b"x")]), put("good", good)),
            (r"merge base \(baseline.tar: empty.py\)", put("no empty", [("v3/build-service/host.py", b"# base\n")]), put("good", good)),
            ("holds v3/build-service/host.py twice", put("twice", [("v3/build-service/host.py", b"# base\n"), ("v3/build-service/empty.py", b""),
                                                                   ("v3/build-service/host.py", b"# base\n")]), put("good", good)),
            ("member named './v3", put("dot", [("./v3/build-service/host.py", b"# base\n")]), put("good", good)),
            ("member named 'v3/build-service/../x.py'", put("dots", [("v3/build-service/../x.py", b"x")]), put("good", good)),
            ("link.py is not a regular file", put("link", tar([("v3/build-service/host.py", b"# base\n")], ["v3/build-service/link.py"])),
             put("good", good)),
            ("not a plain tar", put("gzip", b"\x1f\x8b" + b"\0" * 600), put("good", good)),
        ]
        for pattern, change, restore in cases:
            with self.subTest(pattern=pattern):
                change()
                try:
                    with self.assertRaisesRegex(RuntimeError, pattern):
                        install()
                finally:
                    restore()
                # Before any trial, hold, drain or stop: no command ran at all.
                self.assertEqual(self.commands, [])
        install()  # all restored: the same request installs
        self.assertIn(["systemctl", "start", "webagent-build-development.service"], self.commands)

    def test_the_copy_is_root_only_without_bytecode_and_the_digest_is_unchanged(self):
        """tree_content keeps the digest a request made before Night S holds (Path order: "a/x" before "a-b/x")."""
        code = self.code()
        for name, body in {"a/x.py": b"ax", "a/y.py": b"ay", "a-b/x.py": b"abx", "a.b": b"ab", "sub/deeper/z.py": b"z",
                           "__pycache__/host.cpython-313.pyc": b"pyc", "top.pyc": b"top", "sub/__pycache__/m.pyc": b"m"}.items():
            (code / name).parent.mkdir(parents=True, exist_ok=True)
            (code / name).write_bytes(body)
        (self.tree() / "baseline.tar").write_bytes(tar([("v3/build-service/a.b", b"base"), ("v3/build-service/sub/n.py", b"nested"),
                                                        ("v3/tests/test_x.py", b"t"), ("v3/data/admin.db", b"db")]))
        old = self.release("old", STAGED_LIFECYCLE)  # the fixture publishes top-level files only; this tree has folders
        digest, files = self.helper.tree_content(self.TREE, with_files=True)
        self.assertEqual(digest, path_digest(code))
        self.assertEqual(list(files), ["__pycache__/host.cpython-313.pyc", "a/x.py", "a/y.py", "a-b/x.py", "a.b", "install.py",
                                       "lifecycle.py", "sub/__pycache__/m.pyc", "sub/deeper/z.py", "top.pyc"])
        request, _ = self.install()
        record = self.helper.load(request["id"])
        self.assertEqual(record["base_files"], {"a.b": sha(b"base")})
        staged, lifecycle = self.helper.stage(record)
        self.assertEqual(staged, self.install_root / "staged" / record["id"])
        (staged / "leftover").mkdir()
        self.assertEqual(self.helper.stage(record), (staged, lifecycle))
        self.assertFalse((staged / "leftover").exists())  # the request's leftover folder goes first
        copy = staged / self.TREE
        self.assertEqual(sorted(str(p.relative_to(copy / "v3/build-service")) for p in (copy / "v3/build-service").rglob("*") if p.is_file()),
                         ["a-b/x.py", "a.b", "a/x.py", "a/y.py", "install.py", "lifecycle.py", "sub/deeper/z.py"])
        self.assertFalse([p for p in staged.rglob("*") if "__pycache__" in p.parts])
        for path in [staged, *staged.rglob("*")]:
            self.assertFalse(path.is_symlink())
            self.assertEqual((path.stat().st_mode & 0o777, path.stat().st_uid), (0o755 if path.is_dir() else 0o644, os.getuid()), path)
        with tarfile.open(copy / "baseline.tar") as archive:  # the merge base and the tests the front check chooses from
            self.assertEqual(archive.getnames(), ["v3/build-service/a.b", "v3/tests/test_x.py"])
        self.assertEqual(lifecycle, old / "lifecycle.py")  # the running release has the staged install
        self.helper.recheck(record, staged)
        (copy / "v3/build-service/a.b").write_bytes(b"changed copy")
        with self.assertRaisesRegex(RuntimeError, "staged copy of tree .* differs from the approved files"):
            self.helper.recheck(record, staged)

    def test_a_running_release_without_the_staged_install_runs_the_copys_own_lifecycle(self):
        """RD1/NS-4: no lockout. A release reverted below the staged install installs a tree that carries it again."""
        self.release("old", "def trial(args):pass\ndef install(args):pass\n")
        request, install = self.install()
        install()
        copy = str(self.install_root / "staged" / request["id"] / self.TREE / "v3/build-service/lifecycle.py")
        self.assertEqual(self.runs(), [(copy, "trial"), (copy, "install")])
        install_command = next(c for c in self.commands if c[:2] == ["python3", "-B"] and c[3] == "install")
        self.assertEqual(install_command[-2:], ["--staged", str(self.install_root / "staged" / request["id"])])

    def test_a_copy_without_the_staged_install_is_refused_even_when_the_running_release_has_it(self):
        """Design B1.3: installing it would put back a lifecycle.py without the merge-base and root path rules; going back
        below the staged install is a host_revert the user approves."""
        (self.code() / "lifecycle.py").write_text("def trial(args):pass\n")
        self.release("old", STAGED_LIFECYCLE)
        _, install = self.install()
        with self.assertRaisesRegex(RuntimeError, "do not carry the staged install.*Rebase the task.*request the install again"):
            install()
        self.assertEqual(self.runs(), [])
        self.assertEqual([c for c in self.commands if "maintenance" in c], [])

    def test_the_real_lifecycle_and_installer_are_accepted_by_stage(self):
        """Release A's own lifecycle.py and install.py (this tree's real files, not fixture strings) carry the staged
        install: the committed helper's staged_ready accepts them, and stage() installs a tree holding them, both over a
        running release that is A itself (after supervisor_update) and over one below it."""
        real = Path(__file__).resolve().parents[1] / "build-service"
        lifecycle, installer = (real / "lifecycle.py").read_bytes(), (real / "install.py").read_bytes()
        self.assertTrue(helper_module.staged_ready(lifecycle, installer))
        (self.code() / "lifecycle.py").write_bytes(lifecycle)
        (self.code() / "install.py").write_bytes(installer)
        self.release("old", lifecycle.decode(), installer.decode())
        request, install = self.install()
        folder, run = self.helper.stage(request)
        copy = Path(folder) / self.TREE / "v3/build-service"
        self.assertEqual(((copy / "lifecycle.py").read_bytes(), (copy / "install.py").read_bytes()), (lifecycle, installer))
        self.assertTrue(str(run).endswith("lifecycle.py"))

    def test_a_release_is_ready_only_with_the_marker_and_an_installer_that_takes_staged(self):
        folder = self.release("r", "")
        for lifecycle, installer, ready in (
                (STAGED_LIFECYCLE, STAGED_INSTALLER, True),
                ("import os\nSTAGED_INSTALL = 1\n", "def install(tree=None, *, staged=None):\n    pass\n", True),
                ("STAGED_INSTALL = 10\n", STAGED_INSTALLER, False),
                ("# STAGED_INSTALL = 1\n", STAGED_INSTALLER, False),
                (STAGED_LIFECYCLE, "def install(tree=None, merged=None):\n    pass\n", False),
                (STAGED_LIFECYCLE, "def other(staged=None):\n    pass\n", False),
                (STAGED_LIFECYCLE, "def install(:\n", False)):
            (folder / "lifecycle.py").write_text(lifecycle)
            (folder / "bootstrap.py").write_text(installer)
            self.assertEqual(self.helper.release_ready("/releases/r"), ready, (lifecycle, installer))
        (folder / "bootstrap.py").unlink()
        self.assertFalse(self.helper.release_ready("/releases/r"))

    def test_a_tree_changed_after_the_trial_is_refused_before_the_stop_and_leaves_the_queue(self):
        """S2-9: its release would otherwise publish other bytes than were installed. A6: a refused install never holds
        the front of the install queue; a failing leave-queue never hides the refusal."""
        request, install = self.install()
        real = self.fake
        def edit_at_drain(command, **kwargs):
            if "leave-queue" in command:
                self.commands.append(command)
                raise OSError("leave-queue unavailable")
            if "drain" in command:
                (self.code() / "host.py").write_text("# changed after the trial\n")
            return real(command, **kwargs)
        self.helper.runner = edit_at_drain
        with self.assertRaisesRegex(RuntimeError, "changed after approval .*publish other bytes.*request the install again"):
            install()
        self.assertEqual([c for c in self.commands if c[:2] == ["systemctl", "stop"]], [])
        left = [c for c in self.commands if "leave-queue" in c]
        self.assertEqual([c[-2:] for c in left], [["--install-tree", self.TREE]])
        self.assertEqual([c[c.index("maintenance") + 1] for c in self.commands if "maintenance" in c], ["hold", "drain", "resume"])
        log = (Path(self.temp.name) / "host/log.jsonl").read_text()
        self.assertIn("broker_install_left_queue", log)
        self.assertIn("leave-queue unavailable", log)

    def test_check_installed_refuses_the_running_bytes_for_a_changed_file(self):
        """Item c: the running release's own bytes no longer pass for a file the tree changed."""
        (self.code() / "host.py").write_text("# approved\n")
        old = self.release("old", STAGED_LIFECYCLE)
        (old / "host.py").write_text("# running\n")
        request, _ = self.install()
        record = self.helper.load(request["id"])
        staged, _ = self.helper.stage(record)
        new = self.installed_release("new", b"# running\n")
        self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
        with self.assertRaisesRegex(RuntimeError, r"differ from the approved bytes \(host.py\); restored release old"):
            self.helper.check_installed(record, "/releases/old", staged)
        (new / "host.py").write_text("# approved\n")
        self.helper.check_installed(record, "/releases/old", staged)

    def test_rule_a3_accepts_a_base_whose_changes_are_live_and_refuses_a_crafted_one(self):
        """NS-1: Y stacked over X and committed first, so the tree's base has y, which was never installed alone: accepted
        (the release X went over, in install-lineage.json, makes y's change live). S3-1's guard drop: a base that also
        holds a line the approved tree adds (or a fix committed but never installed) lets the clean merge drop that
        line; that base had a line no release had, so it is refused although the merge applies cleanly."""
        o = b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n"
        rx = o.replace(b"b\n", b"B\n")   # X installed first
        r = rx.replace(b"i\n", b"I\n")   # Y stacked over X: the running release
        for name, body in (("o", o), ("rx", rx), ("old", r)):
            (self.release(name, STAGED_LIFECYCLE) / "host.py").write_bytes(body)
        (self.install_root / "install-lineage.json").write_text(json.dumps([{"release": "rx", "previous": "o"},
                                                                            {"release": "old", "previous": "rx"}]))
        self.installed_release("new", b"a\nB\nc\nd\nE\nf\ng\nh\nI\nj\n")  # the stacked merge of both cases
        results = []
        for base_body in (o.replace(b"i\n", b"I\n"), o + b"X\n"):  # y committed first; crafted (X was never live)
            (self.tree() / "baseline.tar").write_bytes(tar([("v3/build-service/host.py", base_body)]))
            (self.code() / "host.py").write_bytes(base_body.replace(b"e\n", b"E\n"))
            record = self.helper.load(self.ask()["id"])
            staged, _ = self.helper.stage(record)
            self.config.write_text(self.config.read_text().replace("/releases/old", "/releases/new"))
            try:
                self.helper.check_installed(record, "/releases/old", staged)
                results.append("passed")
            except RuntimeError as error:
                results.append(str(error))
            finally:
                self.config.write_text(self.config.read_text().replace("/releases/new", "/releases/old"))
        self.assertEqual(results[0], "passed")
        self.assertRegex(results[1], r"differ from the approved bytes \(host.py\)")

    def test_rule_a3_a_base_without_the_file_matches_only_a_release_without_it(self):
        """As release A's lifecycle.base_refusals: both trees added the same new file after a release that lacked it, so
        the base's "no such file" is live (accepted); with no such release in the ancestry it is refused, and a release
        folder that is gone is skipped, not read as lacking the file."""
        body = b"a\nb\n"
        self.release("o", STAGED_LIFECYCLE)  # lacks new.py
        (self.release("old", STAGED_LIFECYCLE) / "new.py").write_bytes(body)  # the running holder added it
        # Map release folders without publishing missing ones (the fixture's release_dir would make "gone").
        self.helper.release_dir = lambda folder: Path(self.temp.name) / "published" / Path(folder).name
        results = []
        for previous in ("o", "gone"):
            (self.install_root / "install-lineage.json").write_text(json.dumps([{"release": "old", "previous": previous}]))
            results.append(self.helper.base_live("new.py", None, body, "/releases/old"))
        self.assertEqual(results, [True, False])
        self.assertFalse(self.helper.base_live("new.py", b"a\n", body, "/releases/old"))  # a base with it needs a release with it

    def test_a_moved_pending_request_takes_the_new_folders_digests(self):
        """Item e: a reopen or rebase gives the same broker files a new folder and a new merge base."""
        (self.code() / "host.py").write_text("# change\n")
        (self.tree() / "baseline.tar").write_bytes(tar([("v3/build-service/host.py", b"# base 1\n")]))
        first = self.ask()
        other = "cd" * 32
        shutil.copytree(self.tree(), self.tree(other))
        (self.tree(other) / "baseline.tar").write_bytes(tar([("v3/build-service/host.py", b"# base 2\n")]))
        again = self.ask(other)
        self.assertEqual((again["id"], again["repeat"]), (first["id"], True))
        record = self.helper.load(first["id"])
        self.assertEqual((record["args"]["tree_hash"], record["base_files"]), (other, {"host.py": sha(b"# base 2\n")}))
        self.assertEqual((record["content"], record["files"]), self.helper.tree_content(other, with_files=True))
        shutil.rmtree(self.tree())
        run = lambda command, timeout=30: self.fake(command).stdout
        # A request moved before Night S kept the old folder's merge base: refused before anything runs.
        stale = dict(record, base_files={"host.py": sha(b"# base 1\n")})
        self.helper.save(stale)
        with self.assertRaisesRegex(RuntimeError, r"merge base \(baseline.tar: host.py\).*request the install again"):
            self.helper.install_broker(record["args"], record["id"], run)
        self.assertEqual(self.commands, [])
        self.helper.save(record)
        self.assertEqual(self.helper.install_broker(record["args"], record["id"], run)["installed_release"], "new")

    def test_an_automatic_revert_never_goes_below_the_staged_install(self):
        """S4-8: a revert request the broker account writes could otherwise step back one install every 30 s."""
        self.release("old", "def trial(args):pass\ndef install(args):pass\n")
        target = self.installed()  # "new" (from the tree, which carries the staged install) over "old" (which does not)
        self.revert_request("new")
        notes = []
        outcome = self.auto_revert(notes)
        self.assertFalse(outcome["reverted"])
        self.assertIn("(old) lacks the staged install, and an automatic revert never goes back below it", outcome["why"])
        self.assertEqual([c for c in self.commands if "maintenance" in c or c[:2] == ["systemctl", "stop"]], [])
        self.assertIn("/releases/new", self.config.read_text())
        self.assertIn("an operator decides", notes[0][1])
        # A manual host_revert still can; its card says what that means.
        revert = self.helper.handle(APP, {"op": "request", "action": "host_revert", "requester": {"session": "s"},
                                          "args": {"request_id": target["id"]}})
        self.assertIn("installs then run only from trees that carry the staged install", revert["preview"])

    def test_staged_copies_are_removed_only_while_no_install_holds_the_lock(self):
        """RD3: never by request state alone; at helper start and after each supervised request."""
        request, _ = self.install()
        staged, _ = self.helper.stage(self.helper.load(request["id"]))
        with (self.helper.state / "install.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assertIsNone(self.helper.clean_staged())
            self.assertTrue(staged.is_dir())
        self.assertEqual(self.helper.clean_staged(), [request["id"]])
        self.assertFalse(staged.exists())
        # A supervised install removes its own copy once it ends.
        record = self.helper.load(request["id"])
        record.update(state="running", decided_at=1000.0)
        self.helper.save(record)
        with mock.patch.object(self.helper, "release_health", return_value={"healthy": True}):
            self.helper.supervise(record["id"])
        self.assertEqual(self.helper.load(record["id"])["state"], "done")
        self.assertEqual(os.listdir(self.install_root / "staged"), [])

    def test_a_helper_update_installs_only_the_approved_bytes_and_host_revert_puts_the_old_helper_back(self):
        """S4-9: the record keeps the digests the approver saw. S1-2: host_revert of a supervisor_update is C's direct undo."""
        service, lib = Path(self.temp.name) / "service", Path(self.temp.name) / "lib"
        service.mkdir()
        lib.mkdir()
        for folder, version in ((service, "new"), (lib, "old")):
            (folder / "host_helper.py").write_text(version + " helper\n")
            (folder / "host_files.py").write_text(version + " files\n")
        config = json.loads(self.config.read_text())
        config["service_dir"] = str(service)
        self.config.write_text(json.dumps(config))
        self.helper.profile.update(helper_dir=str(lib))
        ask = lambda: self.helper.handle(APP, {"op": "request", "action": "supervisor_update", "requester": {"session": "s"}})
        update = ask()
        self.assertEqual(update["helper_files"], {"host_helper.py": sha(b"new helper\n"), "host_files.py": sha(b"new files\n")})
        self.assertIn("Installs only host_helper.py sha256 " + sha(b"new helper\n")[:16], update["preview"])
        # A broker install that lands after approval brings other bytes: refused, nothing changed.
        (service / "host_helper.py").write_text("unapproved helper\n")
        with self.assertRaisesRegex(RuntimeError, "host_helper.py differ from the approved bytes .*request the update again"):
            self.helper.execute("supervisor_update", {}, update["id"])
        self.assertEqual((lib / "host_helper.py").read_text(), "old helper\n")
        # A request made before Night S has no digests: refused.
        old_format = dict(self.helper.load(update["id"]), id="f" * 32)
        old_format.pop("helper_files")
        self.helper.save(old_format)
        with self.assertRaisesRegex(RuntimeError, "no approved digests .*request the update again"):
            self.helper.execute("supervisor_update", {}, old_format["id"])
        (service / "host_helper.py").write_text("new helper\n")
        with mock.patch.object(self.helper, "helper_answers", return_value=True):
            result = self.helper.execute("supervisor_update", {}, update["id"])
        self.assertEqual((lib / "host_helper.py").read_text(), "new helper\n")
        # The new helper's install step replaced the file service and kept the old copy (update_files_service).
        (lib / "host_files.py").write_text("new files\n")
        (self.helper.state / "snapshots" / update["id"] / "host_files.py").write_text("old files\n")
        record = self.helper.load(update["id"])
        record.update(state="done", result=result, finished_at=1000.0)
        self.helper.save(record)
        revert = self.helper.handle(APP, {"op": "request", "action": "host_revert", "requester": {"session": "s"},
                                          "args": {"request_id": update["id"]}})
        self.assertIn("Put back the host helper saved before request " + update["id"] + " (sha256 " + sha(b"old helper\n")[:16],
                      revert["preview"])
        self.assertIn("and the host file service it replaced", revert["preview"])
        # It restarts the helper itself, so it runs in its own transient unit like the update.
        self.assertTrue(self.helper.supervised(self.helper.load(revert["id"])))
        self.commands.clear()
        self.helper.run_approved(self.helper.load(revert["id"]))
        self.assertEqual(self.commands[0][0], "systemd-run")
        self.assertEqual(self.commands[0][-2:], ["supervise", revert["id"]])
        # The restored helper does not answer: the newer one goes back and the revert fails.
        ticks = itertools.count(1000, 20)
        with mock.patch.object(self.helper, "helper_answers", return_value=False), \
                mock.patch.object(self.helper, "clock", lambda: next(ticks)):
            with self.assertRaisesRegex(RuntimeError, "restored helper did not answer within 30 seconds; the newer helper was put back"):
                self.helper.execute("host_revert", {"request_id": update["id"]}, revert["id"])
        self.assertEqual(((lib / "host_helper.py").read_text(), (lib / "host_files.py").read_text()), ("new helper\n", "new files\n"))
        with mock.patch.object(self.helper, "helper_answers", return_value=True):
            reverted = self.helper.execute("host_revert", {"request_id": update["id"]}, revert["id"])
        self.assertEqual(((lib / "host_helper.py").read_text(), (lib / "host_files.py").read_text()), ("old helper\n", "old files\n"))
        self.assertEqual((reverted["sha256"], self.helper.load(update["id"])["reverted_by"]), (sha(b"old helper\n"), revert["id"]))
        with self.assertRaisesRegex(ValueError, "can be reverted"):
            self.helper.check("host_revert", {"request_id": update["id"]})


class LinkFreeReadTests(unittest.TestCase):
    """12-23 audit of helper-leak-fixes: the helper's reads of root-owned files no longer follow a link."""

    def test_read_present_refuses_a_link_and_a_missing_file(self):
        import tempfile
        with tempfile.TemporaryDirectory() as temp:
            real, link = Path(temp) / "real.json", Path(temp) / "link.json"
            real.write_bytes(b"{}")
            link.symlink_to(real)
            self.assertEqual(helper_module.read_present(real), b"{}")
            with self.assertRaises(PermissionError):
                helper_module.read_present(link)
            with self.assertRaises(FileNotFoundError):
                helper_module.read_present(Path(temp) / "gone.json")
            (Path(temp) / "sub").mkdir()
            (Path(temp) / "via").symlink_to(Path(temp) / "sub")
            (Path(temp) / "sub" / "x").write_bytes(b"x")
            with self.assertRaises(PermissionError):
                helper_module.read_present(Path(temp) / "via" / "x")


if __name__ == "__main__":
    unittest.main()
