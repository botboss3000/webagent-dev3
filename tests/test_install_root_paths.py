"""Root path work in broker installs (12-23, Night S: safe install copy, release A items 6, 7, 9 and 10).

lifecycle.py install runs as root and works inside folders the broker account owns. A link that account plants there
must never make root write, chown, chmod or delete another file, and the checkout's own git config must never run a
program as root. Root is faked through os.geteuid; nothing here needs or uses real root."""
import fnmatch
import hashlib
import importlib.util
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


lifecycle = module("install_root_paths_lifecycle", ROOT / "build-service/lifecycle.py")
SETTINGS = lifecycle.install_safety({})
REAL_RUN, REAL_MODULE = subprocess.run, lifecycle.module
REAL_MKDIR, REAL_CHMOD, REAL_FCHMOD = os.mkdir, os.chmod, os.fchmod


def fake_root():
    return patch.object(lifecycle.os, "geteuid", lambda: 0)


def fd_path(fd):
    return os.readlink("/proc/self/fd/%d" % fd)


def baseline(path, files):
    with tarfile.open(path, "w") as archive:
        for name, body in files.items():
            info = tarfile.TarInfo("v3/build-service/" + name)
            info.size, info.mode = len(body), 0o644
            archive.addfile(info, io.BytesIO(body))


def task_tree(folder, base, files):
    (folder / "v3/build-service").mkdir(parents=True)
    baseline(folder / "baseline.tar", base)
    for name, body in files.items():
        (folder / "v3/build-service" / name).write_bytes(body)
    return folder


class InstallQueueWriteTests(unittest.TestCase):
    """X1: the queue file is written through its folder's handle, never through a link planted in that folder."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        self.state = self.root / "state"
        (self.state / "coordination").mkdir(parents=True)
        self.victim = self.root / "victim"
        self.victim.write_text("keep")
        self.victim.chmod(0o640)

    def test_planted_links_leave_their_target_untouched(self):
        queue = self.state / lifecycle.INSTALL_QUEUE
        old_temp = queue.with_suffix(".tmp")
        old_temp.symlink_to(self.victim)  # the fixed temporary name root wrote through before
        queue.symlink_to(self.victim)
        owned = []
        with fake_root(), patch.object(lifecycle.os, "fchown", lambda fd, uid, gid: owned.append((uid, gid))):
            lifecycle.write_install_queue(queue, [{"tree": "a"}])
        self.assertEqual((self.victim.read_text(), self.victim.stat().st_mode & 0o777), ("keep", 0o640))
        self.assertFalse(queue.is_symlink())
        self.assertEqual(json.loads(queue.read_text()), [{"tree": "a"}])
        self.assertEqual(queue.stat().st_mode & 0o777, 0o600)
        self.assertTrue(old_temp.is_symlink())
        # As root the file gets the folder's owner, so the broker can rewrite it.
        folder = queue.parent.stat()
        self.assertEqual(owned, [(folder.st_uid, folder.st_gid)])
        # As the broker account itself nothing is chowned.
        owned.clear()
        with patch.object(lifecycle.os, "fchown", lambda fd, uid, gid: owned.append((uid, gid))):
            self.assertTrue(lifecycle.leave_install_queue(self.state, "a"))
        self.assertEqual((owned, json.loads(queue.read_text())), ([], []))

    def test_a_link_for_the_folder_refuses(self):
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir()
        shutil.rmtree(self.state / "coordination")
        (self.state / "coordination").symlink_to(elsewhere)
        with fake_root(), self.assertRaises(PermissionError):
            lifecycle.write_install_queue(self.state / lifecycle.INSTALL_QUEUE, [])
        self.assertEqual(list(elsewhere.iterdir()), [])


class CommittedBlobsTests(unittest.TestCase):
    """X2: git never runs a program the checkout's own .git/config names (log.showSignature with gpg.program)."""
    GIT_ENV = {"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_AUTHOR_NAME": "t",
               "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}

    def repo(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        repo = root / "checkout"
        (repo / "build-service").mkdir(parents=True)
        body = b"print('host')\n"
        (repo / "build-service/host.py").write_bytes(body)
        env = {**self.GIT_ENV, "HOME": str(root)}
        git = lambda *a, **k: REAL_RUN(["git", "-C", str(repo), *a], check=True, capture_output=True, env=env, **k)
        git("init", "-q")
        git("add", "-A")
        git("commit", "-qm", "base")
        # A signature header on the commit that adds host.py: `git log` with log.showSignature runs gpg.program on it.
        head, _, message = git("cat-file", "commit", "HEAD").stdout.partition(b"\n\n")
        signed = head + b"\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\n" + message
        git("update-ref", "HEAD", git("hash-object", "-t", "commit", "-w", "--stdin", input=signed).stdout.strip().decode())
        marker, program = root / "gpg-ran", root / "gpg"
        program.write_text("#!/bin/sh\ntouch '%s'\nexit 1\n" % marker)
        program.chmod(0o755)
        git("config", "log.showSignature", "true")
        git("config", "gpg.program", str(program))
        return repo, marker, lifecycle.git_blob(body)

    def test_the_checkout_config_never_runs_a_program(self):
        repo, marker, blob = self.repo()
        # The command root ran before (with safe.directory) runs the planted program: the local reproduction.
        REAL_RUN(["git", "-c", "safe.directory=" + str(repo), "-C", str(repo), "log", "--format=", "--raw", "--no-abbrev", "HEAD", "--",
                  "build-service/host.py"], capture_output=True, env={"PATH": "/usr/bin:/bin", "HOME": str(repo.parent)})
        if not marker.exists():
            self.skipTest("this machine cannot run the stand-in gpg program (no-exec temporary folder)")
        marker.unlink()
        with patch.dict(os.environ, {"GIT_DIR": str(repo.parent), "GIT_CONFIG_PARAMETERS": "'core.pager'='touch %s'" % marker}):
            blobs = lifecycle.committed_blobs(repo, "host.py")
        self.assertEqual(blobs[0], blob)
        self.assertFalse(marker.exists())

    def test_as_root_git_runs_as_the_checkout_owner_with_a_fixed_environment(self):
        repo, _, blob = self.repo()
        calls = []
        def run(command, **kwargs):
            calls.append((command, kwargs))
            return subprocess.CompletedProcess(command, 0, ":000000 100644 %s %s A\tbuild-service/host.py\n" % ("0" * 40, blob), "")
        with fake_root(), patch.object(lifecycle.subprocess, "run", run), patch.dict(os.environ, {"GIT_DIR": "/elsewhere"}):
            self.assertEqual(lifecycle.committed_blobs(repo, "host.py")[0], blob)
        (command, kwargs), = calls
        self.assertEqual(command[:4], ["/usr/bin/git", "--no-pager", "-C", str(repo)])
        self.assertIn("--no-show-signature", command)
        self.assertFalse(any("safe.directory" in part for part in command) or "-c" in command)
        self.assertEqual(kwargs["env"], {"PATH": "/usr/bin:/bin", "HOME": "/nonexistent", "GIT_CONFIG_NOSYSTEM": "1",
                                         "GIT_CONFIG_GLOBAL": "/dev/null", "LC_ALL": "C"})
        info = repo.stat()
        self.assertEqual((kwargs["user"], kwargs["group"], kwargs["extra_groups"]), (info.st_uid, info.st_gid, []))
        # The broker account (not root) runs git as itself.
        calls.clear()
        with patch.object(lifecycle.subprocess, "run", run):
            lifecycle.committed_blobs(repo, "host.py")
        self.assertNotIn("user", calls[0][1])

    def test_root_never_runs_git_itself_and_a_failure_counts_nothing_committed(self):
        def run(command, **kwargs):
            raise AssertionError("git must not run as root")
        repo, _, _ = self.repo()
        (repo.parent / "linked").symlink_to(repo)
        with fake_root(), patch.object(lifecycle.subprocess, "run", run):
            self.assertEqual(lifecycle.committed_blobs(Path("/"), "host.py"), [])  # a root-owned folder
            self.assertEqual(lifecycle.committed_blobs(repo.parent / "linked", "host.py"), [])  # reached through a link
        def missing(command, **kwargs):
            raise FileNotFoundError(2, "No such file or directory", command[0])
        with patch.object(lifecycle.subprocess, "run", missing):
            self.assertEqual(lifecycle.committed_blobs(Path("/nonexistent"), "host.py"), [])


class TrialFolderTests(unittest.TestCase):
    """X3: as root, the install-trials folders are made and removed by a child running as the service account."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, self.root)
        self.state = self.root / "state"
        (self.state / "coordination").mkdir(parents=True)
        self.trials = self.state / "coordination/install-trials"
        # Changed broker code, so the trial runs its stages.
        self.tree = task_tree(self.root / "trees" / ("b" * 64), {"scheduler.py": b"x = 1\n"}, {"scheduler.py": b"x = 2\n"})
        self.value = {"state_root": str(self.state), "install_root": str(self.root / "install"), "service_account": "svc", "scheduler": {}}
        self.account = SimpleNamespace(pw_name="svc", pw_uid=os.getuid(), pw_gid=os.getgid(), pw_dir=str(self.root))
        for target, name, value in ((lifecycle.pwd, "getpwnam", lambda name: self.account), (lifecycle, "board_note", lambda *a, **k: None),
                                    (lifecycle, "steward_spool", lambda *a: None),
                                    (lifecycle, "secure_dirs", lambda path: Path(path).mkdir(parents=True, exist_ok=True))):
            self.enterContext(patch.object(target, name, value))

    def trial(self):
        children, seen, touched = [], [], []
        def run(command, **kwargs):
            if lifecycle.TRIAL_FOLDER in command:
                children.append((command[-1], kwargs["user"], kwargs["group"], kwargs["extra_groups"]))
                # The child runs as the service account: here the test's own account, so the switch itself is left out.
                return REAL_RUN(command, **{k: v for k, v in kwargs.items() if k not in ("user", "group", "extra_groups")})
            scratch = Path(command[command.index("--scratch") + 1])
            seen.append((scratch.is_dir(), scratch.stat().st_mode & 0o777))
            REAL_MKDIR(scratch / "frozen")
            (scratch / "frozen/file").write_text("x")
            REAL_CHMOD(scratch / "frozen", 0o555)  # a frozen copy, as the stages leave one
            return subprocess.CompletedProcess(command, 0, '{"startup": 0.1}\n', "")
        def record(name, owner=os):
            real = getattr(owner, name)
            def call(path, *args, **kwargs):
                touched.append(os.path.abspath(path))
                return real(path, *args, **kwargs)
            return call
        with fake_root(), patch.object(lifecycle.subprocess, "run", run), patch.object(os, "chown", record("chown")), \
                patch.object(os, "chmod", record("chmod")), patch.object(os, "mkdir", record("mkdir")), \
                patch.object(os, "rmdir", record("rmdir")), patch.object(os, "unlink", record("unlink")), \
                patch.object(shutil, "rmtree", record("rmtree", shutil)):
            try:
                return lifecycle.ensure_trial(self.value, self.tree / "v3/build-service", self.tree, SETTINGS, "/etc/build.json"), children, seen
            finally:
                # Root itself never made, chowned, chmodded or removed anything in the service account's folder.
                self.assertEqual([p for p in touched if p.startswith(str(self.trials))], [])

    def test_root_leaves_the_folder_work_to_the_service_account(self):
        result, children, seen = self.trial()
        self.assertTrue(result["passed"])
        uid, gid = os.getuid(), os.getgid()
        self.assertEqual(children, [("make", uid, gid, []), ("remove", uid, gid, [])])
        self.assertEqual(seen, [(True, 0o700)])
        self.assertEqual(list(self.trials.iterdir()), [])
        # The broker account calls it as itself (tests, a non-root caller): the same folders, made directly.
        lifecycle.trial_folder(self.account, self.trials / "direct", True)
        self.assertEqual((self.trials / "direct").stat().st_mode & 0o777, 0o700)
        lifecycle.trial_folder(self.account, self.trials / "direct", False)
        self.assertFalse((self.trials / "direct").exists())

    def test_a_planted_link_is_never_followed(self):
        victim = self.root / "victim"
        victim.mkdir()
        (victim / "keep").write_text("keep")
        victim.chmod(0o750)
        self.trials.mkdir()
        (self.trials / self.tree.name).symlink_to(victim)
        with self.assertRaisesRegex(PermissionError, "service account could not make it"):
            self.trial()
        self.assertEqual(((victim / "keep").read_text(), victim.stat().st_mode & 0o777), ("keep", 0o750))
        self.assertTrue((self.trials / self.tree.name).is_symlink())
        # A link standing for install-trials itself refuses before any child runs.
        (self.trials / self.tree.name).unlink()
        self.trials.rmdir()
        self.trials.symlink_to(victim)
        with self.assertRaisesRegex(PermissionError, "Install trial folder symlink"):
            self.trial()
        self.assertEqual(sorted(p.name for p in victim.iterdir()), ["keep"])


class FolderOwnerTests(unittest.TestCase):
    """X4: the state and runtime folders get owner and mode through a handle reached without following a link."""

    def test_a_link_on_the_way_or_for_the_folder_is_refused(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        real = root / "real"
        (real / "build-jobs").mkdir(parents=True)
        (real / "build-jobs").chmod(0o755)
        (root / "swapped").symlink_to(real)
        (root / "state").symlink_to(real / "build-jobs")
        owned = []  # chown by path is recorded too, so a non-root run cannot pass by its own EPERM
        with patch.object(os, "fchown", lambda fd, uid, gid: owned.append((fd_path(fd), uid, gid))), \
                patch.object(os, "chown", lambda path, uid, gid, *a, **k: owned.append((os.path.abspath(path), uid, gid))):
            for path in (root / "swapped/build-jobs", root / "state"):
                with self.assertRaises(PermissionError):
                    lifecycle.set_folder_owner(path, 2300, 2300, 0o700)
            self.assertEqual(((real / "build-jobs").stat().st_mode & 0o777, owned), (0o755, []))
            lifecycle.set_folder_owner(real / "build-jobs", 2300, 2301, 0o700)
        self.assertEqual(((real / "build-jobs").stat().st_mode & 0o777, owned), (0o700, [(str(real / "build-jobs"), 2300, 2301)]))


class InstallEffectsTests(unittest.TestCase):
    """A7, X4, R6: install under fake roots. Every path it writes outside the new release folder is listed by
    `lifecycle.py effects`, every restored path is one the run wrote, and setfacl never follows a link."""
    TREE, RUNNING = "d" * 64, "a" * 64

    def setUp(self):
        root = self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, root)
        self.units = root / "etc/systemd/system"
        self.units.mkdir(parents=True)
        tools = tuple((str(root / folder.lstrip("/")), *rest) for folder, *rest in lifecycle.TOOLS)
        for folder, *_ in tools:
            Path(folder).mkdir(parents=True, exist_ok=True)
        self.accounts = {"svc": 2300, "src": 2301}
        account = lambda name, uid: SimpleNamespace(pw_name=name, pw_uid=uid, pw_gid=2300, pw_dir=str(root / "home"))
        def getpwnam(name):
            if name not in self.accounts:
                raise KeyError(name)
            return account(name, self.accounts[name])
        self.commands, self.owners, self.modes, self.release = [], [], [], None
        self.copying_fails, self.edit_while_copying = False, None
        for target, name, value in ((lifecycle, "UNIT_ROOT", str(self.units)), (lifecycle, "LIB_ROOT", str(root / "var/lib/webagent")),
                                    (lifecycle, "TOOLS", tools), (lifecycle.pwd, "getpwnam", getpwnam),
                                    (lifecycle.pwd, "getpwuid", lambda uid: account("svc", 2300)), (lifecycle.cfg, "load", self.load),
                                    (lifecycle, "module", self.module), (lifecycle, "board_note", lambda *a, **k: None),
                                    (lifecycle, "secure_dirs", lambda path: Path(path).mkdir(parents=True, exist_ok=True)),
                                    (sys, "dont_write_bytecode", True)):
            self.enterContext(patch.object(target, name, value))
        self.enterContext(patch.dict(os.environ))

    @staticmethod
    def load(path=None, newer_keys=True):
        # config.load wants a root-owned file; it validates the same way after that check.
        return lifecycle.cfg.validate(json.loads(Path(path).read_text()), newer_keys=newer_keys)

    def module(self, name, path):
        if name == "reviewed_service_installer":
            return SimpleNamespace(install=self.installer)
        loaded = REAL_MODULE(name, path)
        if Path(path).name == "config.py":
            loaded.load = lambda path=None, newer_keys=True: loaded.validate(json.loads(Path(path).read_text()), newer_keys=newer_keys)
        return loaded

    def installer(self, tree=None, merged=None):
        """The running installer stands in: like install.py it writes only the new release folder."""
        service = Path(json.loads(Path(os.environ["WEBAGENT_BUILD_CONFIG"]).read_text())["service_dir"])
        # #1048: operator commands look their program up in the live config, so it names the new folder only once that is full.
        self.live_while_copying = Path(json.loads(self.config.read_text())["service_dir"]).name
        if self.edit_while_copying:
            live = json.loads(self.config.read_text()); self.edit_while_copying(live["scheduler"])
            self.config.write_text(json.dumps(live))
        if self.copying_fails:
            raise ValueError("Installation raced source edit")
        service.mkdir(exist_ok=True)
        source = Path(merged) if merged else self.state / "coordination/trees" / tree / "v3/build-service"
        for item in source.iterdir():
            if item.is_file():
                shutil.copyfile(item, service / ("bootstrap.py" if item.name == "install.py" else item.name))
        self.release = service

    def layout(self, source_owner="svc"):
        root = self.root
        self.checkout, self.state = root / "checkout", root / "state"
        self.checkout.mkdir()
        (self.state / "coordination/events-spool").mkdir(parents=True)
        install_root = root / "var/lib/webagent/development/build-service"
        running = install_root / "releases" / self.RUNNING
        running.mkdir(parents=True)
        files = {p.name: p.read_bytes() for p in sorted((ROOT / "build-service").iterdir()) if p.is_file()}
        for name, body in files.items():
            (running / name).write_bytes(body)
        task_tree(self.state / "coordination/trees" / self.TREE, files, files)
        pin = self.units / "webagent-boot-development.service.d"
        pin.mkdir()
        (pin / lifecycle.BOOT_PIN).write_text("[Service]\nExecStart=\nExecStart=/usr/bin/python3 -B %s/boot_host.py\n" % running)
        value = lifecycle.cfg.defaults(self.checkout)
        value.update(state_root=str(self.state), workspace_root=str(root / "workspaces"), runtime_root=str(root / "runtime/build"),
                     app_state_root=str(root / "data"), install_root=str(install_root), service_dir=str(running),
                     service_account="svc", source_owner=source_owner,
                     gate_container="retired")  # a retired key: the install drops it and keeps a dated copy
        self.config = root / "etc/webagent/development/build-service.json"
        self.config.parent.mkdir(parents=True)
        self.config.write_text(json.dumps(value))

    def fake_run(self, command, *args, **kwargs):
        command = [str(part) for part in command]
        self.commands.append(command)
        if Path(command[0]).name == "git":
            if "merge-file" in command:
                return REAL_RUN(command, *args, **{k: v for k, v in kwargs.items() if k not in ("user", "group", "extra_groups")})
            return subprocess.CompletedProcess(command, 128, "", "fatal: not a git repository")
        if command[:2] == ["systemctl", "is-active"]:
            quiet = "--quiet" in command  # only the broker's own unit, which an install needs stopped
            return subprocess.CompletedProcess(command, 3 if quiet else 0, "inactive\n" if quiet else "active\n", "")
        return subprocess.CompletedProcess(command, 0, "", "")

    def chmod(self, path, mode, *args, **kwargs):
        if not isinstance(path, int):
            self.modes.append(os.path.abspath(path))
        return REAL_CHMOD(path, mode, *args, **kwargs)

    def fchmod(self, fd, mode):
        self.modes.append(fd_path(fd))
        return REAL_FCHMOD(fd, mode)

    def snapshot(self):
        seen = {}
        for folder, dirs, files in os.walk(self.root):
            for name in dirs + files:
                path = os.path.join(folder, name)
                info = os.lstat(path)
                body = (hashlib.sha256(Path(path).read_bytes()).hexdigest() if stat.S_ISREG(info.st_mode)
                        else os.readlink(path) if stat.S_ISLNK(info.st_mode) else None)
                seen[path] = (stat.S_IFMT(info.st_mode), info.st_mode & 0o7777, body)
        return seen

    def install(self):
        args = SimpleNamespace(config=str(self.config), instance="development", checkout_root=str(self.checkout), service_account="svc",
                               api_container=None, loop_container=None, bind_address="127.0.0.1", port=8081,
                               public_origin="http://127.0.0.1:8081", install_tree=self.TREE, allow_stale_tree=False)
        before = self.snapshot()
        with fake_root(), patch.object(lifecycle.subprocess, "run", self.fake_run), patch.object(shutil, "which", lambda name, *a, **k: "/usr/bin/" + name), \
                patch.object(os, "fchown", lambda fd, uid, gid: self.owners.append((fd_path(fd), uid, gid))), \
                patch.object(os, "chown", lambda path, uid, gid, *a, **k: self.owners.append((os.path.abspath(path), uid, gid))), \
                patch.object(os, "chmod", self.chmod), patch.object(os, "fchmod", self.fchmod), redirect_stdout(io.StringIO()):
            lifecycle.install(args)
        return before, self.snapshot()

    def check(self, before, after):
        """Each path the install wrote, or whose owner or mode it set, is listed; each restored path was written (or, for
        an enablement, asked of systemctl). Returns the effects list."""
        effects = lifecycle.install_effects(self.load(str(self.config)), str(self.config))
        listed = [e["path"] for e in effects]
        release = str(self.release)
        inside = lambda path: path == release or path.startswith(release + "/")
        covered = lambda path: any(fnmatch.fnmatchcase(path, pattern) for pattern in listed)
        made_on_the_way = lambda path: (path not in before and after[path][0] == stat.S_IFDIR
                                        and any(p.startswith(path + "/") for p in listed + [release]))
        written = {p for p, state in after.items() if before.get(p) != state and not inside(p)}
        set_on = {p for p in self.modes + [o[0] for o in self.owners] if os.path.lexists(p) and not inside(p)}
        self.assertEqual([p for p in sorted(written | set_on) if not covered(p) and not made_on_the_way(p)], [])
        enabled = {c[-1] for c in self.commands if c[:2] == ["systemctl", "enable"]}
        self.assertEqual(enabled, {Path(p).name for p in listed if ".wants/" in p})
        for entry in effects:
            if entry["restored"] and ".wants/" not in entry["path"]:
                self.assertTrue(any(fnmatch.fnmatchcase(p, entry["path"]) for p in written), entry["path"])
        return effects

    def test_every_path_a_fake_root_install_writes_is_listed(self):
        self.layout()
        effects = self.check(*self.install())
        self.assertIsNotNone(self.release)
        self.assertEqual([c for c in self.commands if c[0] == "setfacl"], [])  # one account: no ACLs
        # X4: the state and runtime folders got owner and mode through their handles.
        runtime = self.root / "runtime/build"
        self.assertIn((str(self.state), 2300, 2300), self.owners)
        self.assertIn((str(runtime), 0, 2300), self.owners)
        self.assertEqual((self.state.stat().st_mode & 0o777, runtime.stat().st_mode & 0o777), (0o700, 0o751))
        kept = {e["path"] for e in effects if not e["restored"]}
        self.assertTrue({str(self.state / lifecycle.INSTALL_QUEUE), str(self.state), str(runtime)} <= kept)
        # B2-1 (Night R): growing config copies (and resource-policy receipts) are kept, never snapshotted or reverted.
        history = {str(self.config.parent / "history/*.json"), str(self.config.with_name(self.config.name + ".before-drop-*"))}
        self.assertTrue(history <= kept)
        self.assertFalse(history & {e["path"] for e in effects if e["restored"]})

    def test_the_live_config_names_the_new_folder_only_once_its_files_are_there(self):
        self.layout()
        self.install()
        self.assertEqual(self.live_while_copying, self.RUNNING)
        self.assertEqual(json.loads(self.config.read_text())["service_dir"], str(self.release))
        self.assertEqual(os.environ["WEBAGENT_BUILD_CONFIG"], str(self.config))
        self.assertEqual(list(self.config.parent.glob("*.installing*")), [])

    def test_a_setting_changed_while_the_install_works_is_kept(self):
        self.layout()
        live = json.loads(self.config.read_text()); live["scheduler"].update(max_rust_checks=2, test_threads=6); self.config.write_text(json.dumps(live))
        def edit(policy): policy["max_rust_checks"] = 3; del policy["test_threads"]
        self.edit_while_copying = edit
        self.install()
        written = json.loads(self.config.read_text())
        self.assertEqual(written["scheduler"]["max_rust_checks"], 3); self.assertNotEqual(written["scheduler"].get("test_threads"), 6)
        self.assertEqual(written["service_dir"], str(self.release))

    def test_a_changed_setting_the_new_release_refuses_is_named(self):
        self.layout()
        self.edit_while_copying = lambda policy: policy.update(max_rust_checks="many")
        with self.assertRaisesRegex(RuntimeError, "changed during the install does not fit.*max_rust_checks"):
            self.install()

    def test_an_install_that_fails_while_copying_leaves_the_live_config_alone(self):
        self.layout()
        before, self.copying_fails = self.config.read_bytes(), True
        with self.assertRaisesRegex(ValueError, "raced source edit"):
            self.install()
        self.assertEqual(self.config.read_bytes(), before)
        self.assertEqual(list(self.config.parent.glob("*.installing*")), [])

    def test_the_production_layout_acls_never_follow_a_link(self):
        self.layout(source_owner="src")
        for folder in ("src/a", "web", "plugins/gates"):
            (self.checkout / folder).mkdir(parents=True)
        (self.checkout / "Cargo.toml").write_text("[workspace]\n")
        self.check(*self.install())
        acls = [c for c in self.commands if c[0] == "setfacl"]
        self.assertEqual(len(acls), 9)  # the checkout, three folder walks, four folders' defaults, Cargo.toml
        self.assertTrue(all("-P" in c for c in acls), acls)
        # The ACL entry covers every target.
        self.assertTrue(all(c[-1] == str(self.checkout) or c[-1].startswith(str(self.checkout) + "/") for c in acls))
        # A folder on the way swapped for a link: refused before setfacl walks it, the config left as it was.
        victim = self.root / "victim"
        (victim / "gates").mkdir(parents=True)
        shutil.rmtree(self.checkout / "plugins")
        (self.checkout / "plugins").symlink_to(victim)
        config = self.config.read_bytes()
        self.commands.clear()
        with self.assertRaisesRegex(PermissionError, "link or file stands for a folder"):
            self.install()
        self.assertFalse([c for c in self.commands if c[0] == "setfacl" and "plugins" in c[-1]])
        self.assertEqual(self.config.read_bytes(), config)

    def test_the_effects_verb_prints_the_list(self):
        self.layout()
        out = io.StringIO()
        with patch.object(sys, "argv", ["lifecycle.py", "effects", "--config", str(self.config)]), redirect_stdout(out):
            lifecycle.main()
        printed = json.loads(out.getvalue())["effects"]
        self.assertEqual(printed, lifecycle.install_effects(self.load(str(self.config)), str(self.config)))
        self.assertEqual({type(e["restored"]) for e in printed}, {bool})
        self.assertIn({"path": str(self.config), "restored": True, "what": "broker config"}, printed)


class LeaveQueueTests(unittest.TestCase):
    """A6: the host helper takes a refused install out of the install queue after its trial passed."""

    def test_a_refused_install_leaves_the_queue_and_the_next_front_is_told(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        state = root / "state"
        (state / "coordination").mkdir(parents=True)
        tree = "c" * 64
        tasks = {tree: ("task-c", "open"), "d": ("task-d", "open")}
        lifecycle.install_turn(state, tree, tasks, 100.0, 900, blocked=True)
        lifecycle.install_turn(state, "d", tasks, 101.0, 900, blocked=True)
        value, notes = {"state_root": str(state), "runtime_root": str(root / "runtime/build")}, []
        def call(*argv):
            out = io.StringIO()
            with patch.object(sys, "argv", ["lifecycle.py", *argv]), patch.object(lifecycle.cfg, "load", lambda path, *a, **k: value), \
                    patch.object(lifecycle, "board_note", lambda v, task, text, passive=False: notes.append((task, text))), \
                    patch.object(lifecycle, "task_states", lambda state_root: tasks), patch.dict(os.environ), redirect_stdout(out):
                lifecycle.main()
            return json.loads(out.getvalue())
        self.assertEqual(call("leave-queue", "--config", "/etc/build.json", "--install-tree", tree), {"left": True})
        self.assertEqual([e["tree"] for e in json.loads((state / lifecycle.INSTALL_QUEUE).read_text())], ["d"])
        self.assertEqual([n[0] for n in notes], ["task-d"])
        self.assertIn("task task-c's install request failed", notes[0][1])
        self.assertEqual(call("leave-queue", "--config", "/etc/build.json", "--install-tree", tree), {"left": False})
        self.assertEqual(len(notes), 1)
        with self.assertRaisesRegex(ValueError, "Exact reviewed tree hash"):
            call("leave-queue", "--config", "/etc/build.json", "--install-tree", "../d")


class CarriedHolderTests(unittest.TestCase):
    """A10 (S3-4): a tree reinstalling over its own stacked install keeps the change of a task it carried while that task
    is open or releasing; a second install of the same tree dropped it."""

    def test_a_reinstall_keeps_a_live_carried_holders_change(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        base = {"host.py": b"one\ntwo\nthree\nfour\nfive\n", "scheduler.py": b"s\n"}
        a = task_tree(root / ("a" * 64), base, {**base, "host.py": b"one\nfrom A\ntwo\nthree\nfour\nfive\n"})
        x = task_tree(root / ("e" * 64), base, {"host.py": b"one\ntwo\nthree\nfour\nfive\nfrom X\n", "scheduler.py": b"s\nfrom X\n"})
        install_root, merged, release = root / "install", root / "merged", root / "release"
        install_root.mkdir()
        lifecycle.record_lineage(install_root, a, "r1", previous="r0")
        # X stacked on A's uncommitted install: the running bytes carry both changes.
        merged.mkdir()
        (merged / "host.py").write_bytes(b"one\nfrom A\ntwo\nthree\nfour\nfive\nfrom X\n")
        (merged / "scheduler.py").write_bytes(b"s\nfrom X\n")
        lifecycle.record_lineage(install_root, x, "r2", [{"file": "host.py", "tree": a.name, "merged": True}], merged, [a.name], "r1")
        shutil.copytree(merged, release)
        lineage = lifecycle.read_lineage(install_root)
        tasks = {a.name: ("task-a", "open"), x.name: ("task-x", "releasing")}
        report = {}
        self.assertEqual(lifecycle.stale_tree(x, release, lineage=lineage, tasks=tasks, report=report), ["host.py"])
        self.assertEqual((report["holders"]["host.py"]["task_id"], report["holders"]["host.py"]["tree"]), ("task-a", a.name))
        # X changed its own file again: A never changed scheduler.py, so X's new bytes replace its old ones there.
        (x / "v3/build-service/scheduler.py").write_bytes(b"s\nfrom X, revised\n")
        self.assertEqual(lifecycle.stale_tree(x, release, lineage=lineage, tasks=tasks), ["host.py"])
        # Once A committed or was abandoned, X's own install is X's to replace.
        for status in ("closed", "abandoned"):
            self.assertEqual(lifecycle.stale_tree(x, release, lineage=lineage, tasks={**tasks, a.name: ("task-a", status)}), [])
        # A carried holder whose own install has left the lineage counts for every file (unknown is kept).
        self.assertEqual(lifecycle.stale_tree(x, release, lineage=lineage[1:], tasks=tasks), ["host.py", "scheduler.py"])

    def test_a_correction_never_waits_behind_its_own_earlier_install(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        old, new = b"one\ntwo\nthree\nfour\nfive\n", b"one\ntwo\nthree\nfour\nfive\nfrom B\n"
        a = task_tree(root / ("a" * 64), {"host.py": old}, {"host.py": b"one\nfirst try\ntwo\nthree\nfour\nfive\n"})
        b = task_tree(root / ("b" * 64), {"host.py": old}, {"host.py": new})
        install_root, release = root / "install", root / "release"
        (install_root / "releases").mkdir(parents=True)
        lifecycle.record_lineage(install_root, a, "r1", previous="r0")
        # B's install went over A's uncommitted one; B then committed and closed, A corrects the line it changed.
        release.mkdir()
        (release / "host.py").write_bytes(b"one\nfirst try\ntwo\nthree\nfour\nfive\nfrom B\n")
        lifecycle.record_lineage(install_root, b, "r2", [{"file": "host.py", "tree": a.name, "merged": True}], release, [a.name], "r1")
        lineage = lifecycle.read_lineage(install_root)
        tasks = {a.name: ("task-a", "open"), b.name: ("task-b", "closed")}
        history = lambda name: [lifecycle.git_blob(new), lifecycle.git_blob(old)]
        def holders(tree, tasks=tasks, lineage=lineage):
            report = {}
            lifecycle.stale_tree(tree, release, history, lineage, tasks, report)
            return [h["tree"] for h in report.get("holders", {}).values()]
        # Still on the older commit: replacing would drop B's committed line, so it is refused, never waited for.
        (a / "v3/build-service/host.py").write_bytes(b"one\nsecond try\ntwo\nthree\nfour\nfive\n")
        self.assertEqual(holders(a), [a.name])
        value = {"install_root": str(install_root), "state_root": str(root / "state")}
        found = [{"file": "host.py", "tree": a.name, "task_id": "task-a", "status": "open"}]
        with patch.object(lifecycle, "secure_dirs", lambda path: Path(path).mkdir(parents=True, exist_ok=True)), \
                patch.object(lifecycle, "steward_spool") as told, self.assertRaisesRegex(lifecycle.StackBase, "apply again to rebase"):
            lifecycle.stack(value, a, release, found)
        told.assert_called_once()
        # Rebased onto B's commit, the correction replaces its own first version.
        shutil.rmtree(a)
        task_tree(a, {"host.py": new}, {"host.py": b"one\nsecond try\ntwo\nthree\nfour\nfive\nfrom B\n"})
        self.assertEqual(holders(a), [])
        # Another live task whose change is only in the running bytes still holds the file, as does B while it is open.
        c, r2 = "c" * 64, {**lineage[-1], "merged_trees": [a.name, "c" * 64]}
        self.assertEqual(holders(a, {**tasks, c: ("task-c", "open")}, [*lineage[:-1], r2]), [c])
        self.assertEqual(holders(a, {**tasks, b.name: ("task-b", "open")}), [b.name])

    def test_a_committed_file_the_task_never_changed_still_merges_in(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        base = {"host.py": b"one\ntwo\n", "scheduler.py": b"s\n"}
        a = task_tree(root / ("a" * 64), base, {**base, "host.py": b"one\ntwo\nfrom A\n"})
        b = task_tree(root / ("b" * 64), base, {**base, "scheduler.py": b"s\nfrom B\n"})
        install_root, release = root / "install", root / "release"
        install_root.mkdir()
        lifecycle.record_lineage(install_root, a, "r1", previous="r0")
        release.mkdir()
        (release / "host.py").write_bytes(b"one\ntwo\nfrom A\n")
        (release / "scheduler.py").write_bytes(b"s\nfrom B\n")
        lifecycle.record_lineage(install_root, b, "r2", [{"file": "host.py", "tree": a.name, "merged": True}], release, [a.name], "r1")
        # B changed only scheduler.py, committed and closed; A adds a line to host.py and still has the older scheduler.py.
        (a / "v3/build-service/host.py").write_bytes(b"one\ntwo\nfrom A\nmore from A\n")
        history = lambda name: [lifecycle.git_blob(t) for t in ([b"s\nfrom B\n", b"s\n"] if name == "scheduler.py" else [base[name]])]
        tasks, report = {a.name: ("task-a", "open"), b.name: ("task-b", "closed")}, {}
        self.assertEqual(lifecycle.stale_tree(a, release, history, lifecycle.read_lineage(install_root), tasks, report), ["scheduler.py"])
        holder = report["holders"]["scheduler.py"]
        self.assertEqual((holder["tree"], holder["status"]), (b.name, "closed"))
        self.assertEqual(lifecycle.merge_holders(a, release, [holder], root / "merged"), [])
        self.assertEqual((root / "merged/scheduler.py").read_bytes(), b"s\nfrom B\n")
        self.assertEqual((root / "merged/host.py").read_bytes(), b"one\ntwo\nfrom A\nmore from A\n")


if __name__ == "__main__":
    unittest.main()
