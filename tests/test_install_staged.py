"""Night S (12-23): a broker install runs only the approved bytes. The root helper copies a task's approved broker files
once into install_root/staged/<id>/<tree>/ and runs `lifecycle.py trial|install --staged DIR`; the conflict check,
stacking, both config imports, the release digest and the installer then read only that copy, and receipts made from
it record its digest (design: Release A items 1-5 and 8). Both paths: the merge base must be live in an installed
release (A3), git merges run fixed (A2), and the front check's copy never follows a link (X6)."""
import hashlib
import importlib.util
import io
import json
import os
import pwd
import re
import stat
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


lifecycle = module("install_staged_lifecycle", ROOT / "build-service/lifecycle.py")
installer = module("install_staged_installer", ROOT / "build-service/install.py")
TREE = "c" * 64
REAL_OPEN_FOLDER = lifecycle.open_folder
GIT = Path("/usr/bin/git").is_file()
# The broker's test container runs as an app uid with no account entry: the service account is then a test name that
# Fixture maps to this process's uid and gid.
try:
    USER = pwd.getpwuid(os.getuid()).pw_name
    ACCOUNT = None
except KeyError:
    USER = "staged-test-account"
    ACCOUNT = pwd.struct_passwd((USER, "x", os.getuid(), os.getgid(), "", "/nonexistent", "/usr/sbin/nologin"))
REAL_GETPWNAM, REAL_GETPWUID = pwd.getpwnam, pwd.getpwuid
LINES = b"".join(b"line %d\n" % i for i in range(1, 13))


def change(body, number, word):
    """body with line `number` replaced by `<word> <number>`."""
    lines = body.splitlines(keepends=True)
    lines[number - 1] = b"%s %d\n" % (word.encode(), number)
    return b"".join(lines)


def insert(body, after, text):
    lines = body.splitlines(keepends=True)
    return b"".join(lines[:after] + [text] + lines[after:])


def write_tar(path, members):
    with tarfile.open(path, "w") as archive:
        for name, body in members.items():
            info = tarfile.TarInfo(name)
            info.size = len(body)
            archive.addfile(info, io.BytesIO(body))


def tidy(root):
    """Modes the helper gives its copy (folders 0755, files 0644), whatever the umask."""
    for path in [Path(root), *Path(root).rglob("*")]:
        if not path.is_symlink():
            path.chmod(0o755 if path.is_dir() else 0o644)


class Fixture(unittest.TestCase):
    """A state root, an install root with releases, and root faked as this test's uid (ROOT_UID; the walk from / to a
    staged copy is the shared open_folder, called with root_owned=True and recorded here)."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, self.root)
        # The trial asks the running broker's build audit first (7ccf1accc); these tests are about the staged copy.
        gate = patch.object(lifecycle, "audit_gate", return_value={"decision": "allow", "reason": ""})
        gate.start()
        self.addCleanup(gate.stop)
        if ACCOUNT is not None:
            account = patch.object(pwd, "getpwnam", lambda name: ACCOUNT if name == USER else REAL_GETPWNAM(name))
            account.start()
            self.addCleanup(account.stop)
            owner = patch.object(pwd, "getpwuid", lambda uid: ACCOUNT if uid == os.getuid() else REAL_GETPWUID(uid))
            owner.start()
            self.addCleanup(owner.stop)
        self.install_root = self.root / "install"
        self.state = self.root / "jobs"
        (self.state / "coordination").mkdir(parents=True)
        (self.install_root / "releases").mkdir(parents=True)
        (self.install_root / "merged").mkdir()
        self.value = {"state_root": str(self.state), "install_root": str(self.install_root), "runtime_root": str(self.root / "run"),
                      "checkout_root": str(self.root / "checkout"), "service_dir": str(self.install_root / "releases/running"),
                      "service_account": USER, "scheduler": {}}
        self.opened = []

        def open_folder(path, root_owned=False):
            self.opened.append((Path(path), root_owned))
            return REAL_OPEN_FOLDER(path)
        for item in (patch.object(lifecycle, "open_folder", open_folder), patch.object(lifecycle, "ROOT_UID", os.getuid()),
                     patch.object(lifecycle, "secure_dirs", lambda path: Path(path).mkdir(parents=True, exist_ok=True)),
                     patch.object(lifecycle, "board_note", lambda value, task, text, passive=False: None)):
            item.start()
            self.addCleanup(item.stop)

    def staged(self, files, base=None, tests=None, request="req-1"):
        """The helper's copy: DIR/<tree>/v3/build-service and a baseline.tar of the base's build-service and tests."""
        top = self.install_root / "staged" / request / TREE
        for name, body in files.items():
            (top / "v3/build-service" / name).parent.mkdir(parents=True, exist_ok=True)
            (top / "v3/build-service" / name).write_bytes(body)
        write_tar(top / "baseline.tar", {**{"v3/build-service/" + n: b for n, b in (files if base is None else base).items()},
                                         **{"v3/tests/" + n: b for n, b in (tests or {}).items()}})
        tidy(self.install_root / "staged")
        return top.parent

    def task_tree(self, files, tests=None, base=None):
        top = self.state / "coordination/trees" / TREE
        (top / "v3/build-service").mkdir(parents=True)
        (top / "v3/tests").mkdir(parents=True)
        for name, body in files.items():
            (top / "v3/build-service" / name).write_bytes(body)
        for name, body in (tests or {}).items():
            (top / "v3/tests" / name).write_bytes(body)
        write_tar(top / "baseline.tar", {"v3/build-service/" + n: b for n, b in (files if base is None else base).items()})
        return top

    def release(self, name, files):
        folder = self.install_root / "releases" / name
        folder.mkdir()
        for n, body in files.items():
            (folder / ("bootstrap.py" if n == "install.py" else n)).write_bytes(body)
        return folder

    def lineage(self, entries):
        (self.install_root / lifecycle.LINEAGE).write_text(json.dumps(entries))

    def holder(self):
        return {"file": "host.py", "tree": "t" * 64, "task_id": "task-x", "status": "open", "session": "Night X"}


class StagedCopyTests(Fixture):
    """A1: the copy must sit exactly at install_root/staged/<id> and be root's all the way; refusals name the path."""

    def test_a_root_only_copy_is_accepted_and_its_digest_covers_its_bytes_but_not_bytecode(self):
        folder = self.staged({"host.py": b"host\n", "sub/x.json": b"{}"})
        tree_dir, digest = lifecycle.staged_tree(self.value, TREE, folder)
        self.assertEqual(tree_dir, folder / TREE)
        self.assertIn((folder, True), self.opened)  # the walk from / to DIR requires root-only folders
        cache = folder / TREE / "v3/build-service/__pycache__"
        cache.mkdir()
        (cache / "host.cpython.pyc").write_bytes(b"bytecode")
        tidy(cache)
        self.assertEqual(lifecycle.staged_tree(self.value, TREE, folder)[1], digest)
        (folder / TREE / "v3/build-service/sub/x.json").write_bytes(b"[]")
        self.assertNotEqual(lifecycle.staged_tree(self.value, TREE, folder)[1], digest)

    def test_only_the_exact_staged_place_is_accepted(self):
        folder = self.staged({"host.py": b"host\n"})
        for staged, tree in ((self.root / "elsewhere/req-1", TREE), (folder.parent / "..hidden", TREE), (folder / TREE, TREE),
                             (folder, "d" * 64), (folder, "../" + TREE)):
            with self.subTest(staged=staged, tree=tree):
                with self.assertRaisesRegex(PermissionError, "Staged copy refused"):
                    lifecycle.staged_tree(self.value, tree, staged)

    def refused(self, request, change_copy, needle):
        folder = self.staged({"host.py": b"host\n", "sub/x.py": b"x\n"}, request=request)
        named = change_copy(folder / TREE)
        with self.assertRaises(PermissionError) as caught:
            lifecycle.staged_tree(self.value, TREE, folder)
        self.assertIn("Staged copy refused", str(caught.exception))
        self.assertIn(str(named), str(caught.exception))
        self.assertIn(needle, str(caught.exception))

    def test_anything_not_root_only_in_the_copy_refuses_naming_it(self):
        secret = self.root / "secret"
        secret.write_text("root only\n")

        def chmod(path, mode):
            path.chmod(mode)
            return path

        def link(path, target):
            path.symlink_to(target)
            return path

        def moved(copy):
            os.rename(copy / "v3", self.root / "v3-moved")
            return link(copy / "v3", self.root / "v3-moved")

        def fifo(copy):
            os.mkfifo(copy / "v3/build-service/pipe")
            return copy / "v3/build-service/pipe"

        def second_link(copy):
            os.link(copy / "v3/build-service/host.py", self.root / "second")
            return copy / "v3/build-service/host.py"

        def no_base(copy):
            (copy / "baseline.tar").unlink()
            return copy / "baseline.tar"
        cases = (("group-writable folder", lambda c: chmod(c / "v3/build-service/sub", 0o775), "writable by group or others"),
                 ("other-writable file", lambda c: chmod(c / "v3/build-service/host.py", 0o646), "writable by group or others"),
                 ("a link to a file", lambda c: link(c / "v3/build-service/evil.py", secret), "is a link"),
                 ("a link for a folder", moved, "is a link or not a folder"),
                 ("a fifo", fifo, "is a link or not a file or folder"),
                 ("a second hard link", second_link, "more than one link"),
                 ("no baseline", no_base, "cannot be read"))
        for number, (name, how, needle) in enumerate(cases):
            with self.subTest(name):
                self.refused("req-%d" % number, how, needle)

    def test_a_file_owned_by_another_account_refuses(self):
        folder = self.staged({"host.py": b"host\n"})
        target = folder / TREE / "v3/build-service/host.py"
        inode, real = target.stat().st_ino, os.fstat

        def fstat(fd):
            info = real(fd)
            if info.st_ino != inode:
                return info
            fields = list(info[:10])
            fields[4] = 1000 if os.getuid() != 1000 else 1001  # only root could really give it to another account
            return os.stat_result(fields)
        with patch.object(lifecycle.os, "fstat", fstat):
            with self.assertRaisesRegex(PermissionError, "Staged copy refused: .*host.py is refused: it is owned by uid"):
                lifecycle.staged_tree(self.value, TREE, folder)

    def test_the_real_walk_from_root_refuses_a_folder_not_root_only_on_the_way(self):
        folder = self.staged({"host.py": b"host\n"})
        with patch.object(lifecycle, "open_folder", REAL_OPEN_FOLDER):
            with self.assertRaisesRegex(PermissionError, "Staged copy refused: Folder not root-only on the way to " + re.escape(str(folder))):
                lifecycle.staged_tree(self.value, TREE, folder)

    def test_the_helper_finds_the_marker_and_lifecycle_takes_staged(self):
        text = (ROOT / "build-service/lifecycle.py").read_text()
        self.assertEqual(len(re.findall(r"^STAGED_INSTALL = 1$", text, re.M)), 1)
        self.assertIn('parser.add_argument("--staged"', text)


class StagedTrialTests(Fixture):
    """A1/A5: the trial reads only the copy; the front check's tests come from the task tree."""

    def test_the_trial_reads_only_the_copy_and_stamps_its_receipt(self):
        approved = {"host.py": b"approved\n", "config.py": b"approved config\n"}
        folder = self.staged(approved, base={"host.py": b"base\n", "config.py": b"approved config\n"})
        task = self.task_tree({"host.py": b"changed after approval\n", "config.py": b"raise SystemExit\n"})
        self.release("running", {"host.py": b"base\n"})
        seen = {}

        def conflict(tree, installed, checkout, install_root, state_root):
            seen["conflict"] = Path(tree)
            return {"stale": [], "replaced": []}

        def front_turn(value, tree_dir, code, stale, states, settings, stack_again, **kwargs):
            seen["front"] = (Path(tree_dir), Path(code), kwargs["staged"], Path(kwargs["source"]))
            return code, {"passed": True}

        def dry(config, code):
            seen["dry"] = Path(code)
            return {}

        def ensure(value, code, tree_dir, settings, config):
            seen["trial"] = (Path(code), Path(tree_dir))
            return {"passed": True, "code_sha256": "x"}
        args = SimpleNamespace(install_tree=TREE, config="unused", allow_stale_tree=False, staged=str(folder))
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: self.value), \
                patch.object(lifecycle, "task_states", lambda root: {TREE: ("task-c", "open")}), \
                patch.object(lifecycle, "install_conflict", conflict), patch.object(lifecycle, "front_turn", front_turn), \
                patch.object(lifecycle, "config_dry_run", dry), patch.object(lifecycle, "ensure_trial", ensure):
            result = lifecycle.trial(args)
        copy, digest = folder / TREE, lifecycle.staged_tree(self.value, TREE, folder)[1]
        self.assertEqual(seen["conflict"], copy)
        self.assertEqual(seen["front"], (copy, copy / "v3/build-service", digest, task))
        self.assertEqual(seen["dry"], copy / "v3/build-service")
        self.assertEqual(seen["trial"], (copy / "v3/build-service", copy))
        self.assertEqual(result["staged_sha256"], digest)
        self.assertEqual(json.loads(lifecycle.trial_receipt(self.install_root, TREE).read_text())["staged_sha256"], digest)

    def test_a_copy_that_is_not_root_only_refuses_before_the_tree_joins_the_queue(self):
        folder = self.staged({"host.py": b"x\n"})
        (folder / TREE / "v3/build-service/host.py").chmod(0o666)
        args = SimpleNamespace(install_tree=TREE, config="unused", allow_stale_tree=False, staged=str(folder))
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: self.value):
            with self.assertRaisesRegex(PermissionError, "Staged copy refused: .*host.py"):
                lifecycle.trial(args)
        self.assertFalse((self.state / lifecycle.INSTALL_QUEUE).exists())


class StagedInstallTests(Fixture):
    """A1/A4: install reads the copy for the conflict check, the trial, both config imports and the release digest."""

    def install_args(self, folder, config, checkout):
        return SimpleNamespace(install_tree=TREE, config=str(config), staged=str(folder), checkout_root=str(checkout),
                               service_account=USER, instance="development", api_container=None, loop_container=None,
                               bind_address="127.0.0.1", port=8081, public_origin="http://127.0.0.1:8081", allow_stale_tree=False)

    def test_install_reads_the_copy_and_a_tree_changed_after_staging_changes_nothing(self):
        files = {name: b"# approved %s\n" % name.encode() for name in ("host.py", "config.py", "lifecycle.py")}
        files.update({"scheduler-defaults.json": b"{}", "ui-test.Dockerfile": b"FROM a\n", "compiler.Dockerfile": b"FROM b\n"})
        folder = self.staged(files)
        self.task_tree({**files, "host.py": b"# changed after approval\n"})
        self.release("running", files)
        checkout = self.root / "checkout"
        checkout.mkdir()
        config = self.root / "etc/build-service.json"
        config.parent.mkdir()
        value = {**lifecycle.cfg.defaults(checkout), **self.value}
        config.write_text(json.dumps(value))
        loaded, seen = [], {}

        class Stop(Exception):
            pass

        def load_module(name, path):
            loaded.append(Path(path))
            return SimpleNamespace(load=lambda path: {}, validate=lambda value, newer_keys=(): value, DERIVED_KEYS=())

        def boot_pin(value, *unit_root):
            raise Stop(value["service_dir"])
        real_run = subprocess.run

        def run(command, *args, **kwargs):
            return subprocess.CompletedProcess(command, 3) if command[0] == "systemctl" else real_run(command, *args, **kwargs)
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: value), \
                patch.object(lifecycle.cfg, "validate", lambda value, newer_keys=True: value), patch.object(lifecycle.subprocess, "run", run), \
                patch.object(lifecycle, "task_states", lambda root: {}), patch.object(lifecycle, "module", load_module), \
                patch.object(lifecycle, "install_conflict", lambda tree, *a: (seen.setdefault("conflict", Path(tree)), {"stale": [], "replaced": []})[1]), \
                patch.object(lifecycle, "ensure_trial", lambda value, code, tree_dir, *a: (seen.setdefault("trial", (Path(code), Path(tree_dir))), {"passed": True})[1]), \
                patch.object(lifecycle, "config_dry_run", lambda config, code: seen.setdefault("dry", Path(code))), \
                patch.object(lifecycle, "boot_pin", boot_pin):
            with self.assertRaises(Stop) as caught:
                lifecycle.install(self.install_args(folder, config, checkout))
        copy = folder / TREE / "v3/build-service"
        digest = hashlib.sha256()
        for name in sorted(n for n in files if n.endswith(".py")):
            digest.update(name.encode() + b"\0" + files[name])
        for name in ("scheduler-defaults.json", "ui-test.Dockerfile", "compiler.Dockerfile"):
            digest.update(name.encode() + b"\0" + files[name])
        self.assertEqual(caught.exception.args[0], str(self.install_root / "releases" / digest.hexdigest()))
        self.assertEqual(loaded, [copy / "config.py"])
        self.assertEqual(seen, {"conflict": folder / TREE, "trial": (copy, folder / TREE), "dry": copy})

    def test_a_copy_that_is_not_root_only_refuses_before_the_install_starts(self):
        folder = self.staged({"host.py": b"x\n"})
        (folder / TREE / "v3/build-service").chmod(0o777)
        spool = self.state / "coordination/events-spool"
        spool.mkdir()
        checkout = self.root / "checkout"
        checkout.mkdir()
        config = self.root / "build-service.json"
        value = {**lifecycle.cfg.defaults(checkout), **self.value}
        config.write_text(json.dumps(value))
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: value):
            with self.assertRaisesRegex(PermissionError, "Staged copy refused: .*build-service is refused"):
                lifecycle.install(self.install_args(folder, config, checkout))
        self.assertEqual(list(spool.iterdir()), [])

    def test_install_passes_the_copy_to_the_installer(self):
        source = (ROOT / "build-service/lifecycle.py").read_text()
        install = source[source.index("\ndef install(args):"):source.index("\ndef ", source.index("\ndef install(args):") + 5)]
        self.assertIn("staged_installer(source,staged_dir/\"v3/build-service\") if staged", install)
        self.assertIn("installer.install(args.install_tree,staged=str(reviewed))", install)


class StagedInstallerChoiceTests(unittest.TestCase):
    """A4: the running installer when it can install a staged copy, else the copy's own install.py, else a refusal."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, self.root)

    def folder(self, name, body):
        folder = self.root / name
        folder.mkdir()
        (folder / "install.py").write_text(body)
        return folder

    def test_the_running_installer_when_it_takes_staged(self):
        running = self.folder("running", "def install(tree=None, merged=None, staged=None):\n    return 'running'\n")
        copy = self.folder("copy", "raise RuntimeError('the copy is not loaded')\n")
        self.assertEqual(lifecycle.staged_installer(running, copy).install(), "running")

    def test_else_the_staged_copys_own_installer(self):
        running = self.folder("running", "def install(tree=None, merged=None):\n    return 'running'\n")
        copy = self.folder("copy", "def install(tree=None, merged=None, staged=None):\n    return 'copy'\n")
        self.assertEqual(lifecycle.staged_installer(running, copy).install(), "copy")

    def test_neither_refuses(self):
        running = self.folder("running", "def install(tree=None, merged=None):\n    pass\n")
        copy = self.folder("copy", "def install(tree=None):\n    pass\n")
        with self.assertRaisesRegex(RuntimeError, "Neither the running installer nor the staged copy's"):
            lifecycle.staged_installer(running, copy)


@unittest.skipUnless(GIT, "needs /usr/bin/git")
class StagedStackTests(Fixture):
    """A2: the merged copy of a staged copy stays root's; links refuse while copying; git runs fixed."""

    def holder_release(self):
        self.release("p0", {"host.py": LINES})
        self.lineage([{"release": "running", "previous": "p0"}])
        return self.release("running", {"host.py": change(LINES, 2, "holder")})

    def test_a_staged_stack_merges_the_holder_and_stays_root_owned(self):
        folder = self.staged({"host.py": change(LINES, 9, "tree")}, base={"host.py": LINES})
        running = self.holder_release()
        chowns = []
        with patch.object(lifecycle.os, "chown", lambda *a, **k: chowns.append(a)), patch.object(lifecycle.os, "fchown", lambda *a: chowns.append(a)):
            merged = lifecycle.stack(self.value, folder / TREE, running, [self.holder()])
        self.assertEqual(merged, self.install_root / "merged" / TREE)
        self.assertEqual((merged / "host.py").read_bytes(), change(change(LINES, 9, "tree"), 2, "holder"))
        self.assertEqual(chowns, [])
        self.assertEqual(stat.S_IMODE(merged.stat().st_mode), 0o755)
        self.assertEqual(stat.S_IMODE((merged / "host.py").stat().st_mode), 0o644)

    def test_an_unstaged_stack_gives_the_files_then_the_folder_to_the_service_account(self):
        tree = self.task_tree({"host.py": change(LINES, 9, "tree"), "notes.md": b"n\n"}, base={"host.py": LINES})
        running = self.holder_release()
        calls, real_chown, real_fchown = [], os.chown, os.fchown

        def chown(path, uid, gid, *, dir_fd=None, follow_symlinks=True):
            calls.append((path, follow_symlinks))
            real_chown(path, uid, gid, dir_fd=dir_fd, follow_symlinks=follow_symlinks)

        def fchown(fd, uid, gid):
            calls.append(("the folder", None))
            real_fchown(fd, uid, gid)
        account = SimpleNamespace(pw_uid=os.getuid(), pw_gid=os.getgid())
        with patch.object(lifecycle.pwd, "getpwnam", lambda name: account), patch.object(lifecycle.os, "chown", chown), \
                patch.object(lifecycle.os, "fchown", fchown):
            lifecycle.stack(self.value, tree, running, [self.holder()])
        self.assertEqual(calls[-1], ("the folder", None))
        self.assertEqual(sorted(calls[:-1]), [("host.py", False), ("notes.md", False)])

    def test_a_link_in_the_tree_refuses_the_stack_and_is_never_followed(self):
        secret = self.root / "secret"
        secret.write_bytes(b"root only\n")
        tree = self.task_tree({"host.py": change(LINES, 9, "tree")}, base={"host.py": LINES})
        (tree / "v3/build-service/evil.py").symlink_to(secret)
        running = self.holder_release()
        with self.assertRaisesRegex(PermissionError, "Copy refused: .*evil.py is a link"):
            lifecycle.stack(self.value, tree, running, [self.holder()])
        self.assertFalse((self.install_root / "merged" / TREE / "evil.py").exists())

    def test_git_runs_fixed_with_only_its_own_variables_in_a_fresh_folder(self):
        calls, real = [], subprocess.run

        def run(command, **kwargs):
            calls.append((command, kwargs, sorted(os.listdir(kwargs["cwd"]))))
            return real(command, **kwargs)
        folder = self.root / "scratch"
        folder.mkdir()
        with patch.dict(os.environ, {"GIT_DIR": str(self.root / "nowhere"), "GIT_CONFIG_PARAMETERS": "'merge.conflictstyle=diff3'"}), \
                patch.object(lifecycle.subprocess, "run", run):
            merged = lifecycle.merge_file(b"a\nB\nc\nd\ne\n", b"a\nb\nc\nd\ne\n", b"a\nb\nc\nd\nE\n", folder)
            conflict = lifecycle.merge_file(b"a\nX\nc\n", b"a\nb\nc\n", b"a\nY\nc\n", folder)
        self.assertEqual(merged, b"a\nB\nc\nd\nE\n")
        self.assertIsNone(conflict)
        command, kwargs, files = calls[0]
        self.assertEqual(command, ["/usr/bin/git", "merge-file", "-p", "ours", "base", "theirs"])
        self.assertEqual(kwargs["env"], {"PATH": "/usr/bin:/bin", "HOME": "/nonexistent", "GIT_CONFIG_NOSYSTEM": "1",
                                         "GIT_CONFIG_GLOBAL": "/dev/null", "LC_ALL": "C"})
        self.assertEqual(kwargs["env"], lifecycle.GIT_ENV)
        self.assertEqual(Path(kwargs["cwd"]).parent, folder)
        self.assertEqual(files, ["base", "ours", "theirs"])
        self.assertEqual(os.listdir(folder), [])  # each merge's folder is gone afterwards


@unittest.skipUnless(GIT, "needs /usr/bin/git")
class MergeBaseTests(Fixture):
    """A3 (both paths): the tree's base for a holder's file must carry only changes live in the running release's
    ancestry: merge_file(ours = base, base = P's file, theirs = running file) gives the running file back."""

    def refusals(self, base, chain, running, tree_file=None):
        """chain: [(release, file bytes or None)], oldest first; the last one runs."""
        previous = None
        entries = []
        for name, body in chain:
            self.release(name, {} if body is None else {"host.py": body})
            entries.append({"release": name, "previous": previous})
            previous = name
        self.lineage(entries)
        tree = self.task_tree({"host.py": tree_file or base or LINES}, base={} if base is None else {"host.py": base})
        return lifecycle.base_refusals(self.value, tree, self.install_root / "releases" / running, [self.holder()])

    def test_a_base_equal_to_an_installed_release_is_accepted(self):
        self.assertEqual(self.refusals(LINES, [("p0", LINES), ("running", change(LINES, 2, "x"))], "running",
                                       change(LINES, 9, "tree")), [])

    def test_an_out_of_order_commit_is_accepted(self):
        """Night R: X installs x; Y stacks over X with y and commits first; tree Z, cut after Y's commit, has base+y
        and leaves host.py alone. Running is base+x+y; base+y matches through the release before X."""
        rx = change(LINES, 2, "x")
        self.assertEqual(self.refusals(change(LINES, 8, "y"), [("r0", LINES), ("rx", rx), ("running", change(rx, 8, "y"))], "running"), [])

    def test_a_base_taken_from_a_stacked_install_is_accepted(self):
        stacked = change(change(LINES, 2, "x"), 8, "y")
        self.assertEqual(self.refusals(stacked, [("r0", LINES), ("stacked", stacked), ("running", change(stacked, 11, "z"))], "running"), [])

    def test_a_crafted_base_holding_the_trees_new_guard_is_refused(self):
        guard = insert(LINES, 5, b"guard()\n")
        running = change(LINES, 2, "x")
        self.assertEqual(self.refusals(guard, [("p0", LINES), ("running", running)], "running", guard), [self.holder()])
        # Without the rule the stack's own merge would drop the guard the approved tree adds.
        self.assertNotIn(b"guard()", lifecycle.merge_file(guard, guard, running, self.install_root / "merged"))

    def test_a_base_holding_a_committed_fix_never_installed_is_refused(self):
        fix = change(LINES, 6, "fix")
        running = change(LINES, 2, "x")
        tree_file = change(fix, 10, "tree")
        self.assertEqual(self.refusals(fix, [("p0", LINES), ("running", running)], "running", tree_file), [self.holder()])
        self.assertNotIn(b"fix 6", lifecycle.merge_file(tree_file, fix, running, self.install_root / "merged"))

    def test_a_file_missing_from_the_base_counts_as_missing_not_empty(self):
        self.assertEqual(self.refusals(None, [("p0", LINES), ("running", LINES + b"x\n")], "running", b"new\n"), [self.holder()])
        lifecycle.remove_tree(self.state / "coordination/trees")
        lifecycle.remove_tree(self.install_root / "releases")
        (self.install_root / "releases").mkdir()
        self.assertEqual(self.refusals(None, [("p0", None), ("running", LINES)], "running", b"new\n"), [])

    def test_the_ancestry_follows_previous_and_stops_at_a_loop_or_a_bad_name(self):
        self.lineage([{"release": "running", "previous": "a"}, {"release": "a", "previous": "b"}, {"release": "b", "previous": "running"}])
        self.assertEqual(lifecycle.ancestry(self.install_root, "running"), ["running", "a", "b"])
        self.lineage([{"release": "running", "previous": "../x"}])
        self.assertEqual(lifecycle.ancestry(self.install_root, "running"), ["running"])

    def test_the_stack_refuses_with_the_rebase_text_and_never_waits(self):
        guard = insert(LINES, 5, b"guard()\n")
        self.release("p0", {"host.py": LINES})
        self.lineage([{"release": "running", "previous": "p0"}])
        running = self.release("running", {"host.py": change(LINES, 2, "x")})
        tree = self.task_tree({"host.py": guard}, base={"host.py": guard})
        spool = self.state / "coordination/events-spool"
        spool.mkdir()
        with self.assertRaises(lifecycle.StackBase) as caught:
            lifecycle.stack(self.value, tree, running, [self.holder()])
        self.assertNotIsInstance(caught.exception, lifecycle.StackConflict)
        self.assertIn("the task's base for host.py matches no installed broker release, so a merge could undo a change; apply again "
                      "to rebase, or install after task task-x (session Night X) commits", str(caught.exception))
        self.assertFalse((self.install_root / "merged" / TREE).exists())
        self.assertEqual([json.loads(p.read_text())["kind"] for p in spool.iterdir()], ["install_refused"])

    def test_an_unreadable_or_linked_running_file_refuses_as_stackbase(self):
        """Review 12-25: a running release whose file root cannot read without a link gives StackBase and its rebase
        text, never a raw PermissionError."""
        self.release("p0", {"host.py": LINES})
        self.lineage([{"release": "running", "previous": "p0"}])
        running = self.release("running", {})
        (self.root / "elsewhere.py").write_bytes(LINES)
        os.symlink(self.root / "elsewhere.py", running / "host.py")
        tree = self.task_tree({"host.py": change(LINES, 9, "tree")}, base={"host.py": LINES})
        (self.state / "coordination/events-spool").mkdir()
        self.assertEqual(lifecycle.base_refusals(self.value, tree, running, [self.holder()]), [self.holder()])
        with self.assertRaises(lifecycle.StackBase) as caught:
            lifecycle.stack(self.value, tree, running, [self.holder()])
        self.assertIn("apply again to rebase", str(caught.exception))

    def test_a_linked_baseline_tar_is_refused_and_never_read(self):
        """Review 12-25: root opens baseline.tar without following a link, as one plain file."""
        tree = self.task_tree({"host.py": LINES})
        real = self.root / "real-baseline.tar"
        os.replace(tree / "baseline.tar", real)
        os.symlink(real, tree / "baseline.tar")
        with self.assertRaisesRegex(PermissionError, "baseline.tar is a link or not a file"):
            lifecycle.tree_base(tree)
        os.unlink(tree / "baseline.tar")
        os.link(real, tree / "baseline.tar")
        with self.assertRaisesRegex(PermissionError, "more than one link"):
            lifecycle.tree_base(tree)
        os.unlink(real)
        self.assertEqual(lifecycle.tree_base(tree), {"host.py": LINES})
        with patch.object(lifecycle, "BASELINE_LIMIT", (tree / "baseline.tar").stat().st_size - 1):
            with self.assertRaisesRegex(PermissionError, "baseline.tar is over"):
                lifecycle.tree_base(tree)

    def test_the_trial_refuses_before_the_hold_and_leaves_the_queue(self):
        guard = insert(LINES, 5, b"guard()\n")
        self.release("p0", {"host.py": LINES})
        self.lineage([{"release": "running", "previous": "p0"}])
        self.release("running", {"host.py": change(LINES, 2, "x")})
        self.task_tree({"host.py": guard}, base={"host.py": guard})
        tasks = {TREE: ("task-c", "open"), "b": ("task-b", "open")}
        lifecycle.install_turn(self.state, TREE, tasks, 100.0, 900, blocked=True)
        lifecycle.install_turn(self.state, "b", tasks, 101.0, 900, blocked=True)
        args = SimpleNamespace(install_tree=TREE, config="unused", allow_stale_tree=False)
        with patch.object(lifecycle.os, "geteuid", lambda: 0), patch.object(lifecycle.cfg, "load", lambda path: self.value), \
                patch.object(lifecycle, "task_states", lambda root: tasks), \
                patch.object(lifecycle, "install_conflict", lambda *a: {"stale": [self.holder()], "replaced": []}):
            with self.assertRaisesRegex(lifecycle.StackBase, "the task's base for host.py matches no installed broker release"):
                lifecycle.trial(args)
        self.assertEqual([e["tree"] for e in json.loads((self.state / lifecycle.INSTALL_QUEUE).read_text())], ["b"])


class StagedReceiptTests(Fixture):
    """A5: receipts made from a staged copy record its digest, and a staged run reuses only those."""

    def fake_trial(self, calls):
        """ensure_trial's receipt rule: reuse a passing receipt for the same code digest, else run and write one."""
        def run():
            path = lifecycle.trial_receipt(self.install_root, TREE)
            old = json.loads(path.read_text()) if path.is_file() else {}
            if old.get("passed") and old.get("code_sha256") == "code":
                return {**old, "reused": True}
            calls.append("ran")
            result = {"passed": True, "code_sha256": "code", "tree": TREE}
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(result))
            return result
        return run

    def test_a_staged_trial_reuses_only_a_pass_made_from_the_same_copy(self):
        tree_dir = self.install_root / "staged/req-1" / TREE
        path = lifecycle.trial_receipt(self.install_root, TREE)
        path.parent.mkdir(parents=True)
        path.write_text(json.dumps({"passed": True, "code_sha256": "code"}))  # a pass on task-tree bytes, same digest
        calls = []
        lifecycle.staged_trial(self.value, tree_dir, "d1", self.fake_trial(calls))
        self.assertEqual(calls, ["ran"])
        self.assertEqual(json.loads(path.read_text())["staged_sha256"], "d1")
        self.assertTrue(lifecycle.staged_trial(self.value, tree_dir, "d1", self.fake_trial(calls))["reused"])
        self.assertEqual(calls, ["ran"])
        lifecycle.staged_trial(self.value, tree_dir, "d2", self.fake_trial(calls))
        self.assertEqual(calls, ["ran", "ran"])
        # Without a staged copy it is ensure_trial alone, as before.
        self.assertEqual(lifecycle.staged_trial(self.value, tree_dir, None, lambda: {"passed": True}), {"passed": True})

    def test_a_staged_front_check_tests_the_copy_with_the_task_trees_tests_and_reuses_only_its_own_pass(self):
        uses = b'lifecycle = load("build-service/lifecycle.py")\n'
        folder = self.staged({"lifecycle.py": b"x = 2\n"}, base={"lifecycle.py": b"x = 1\n"}, tests={"test_life.py": uses})
        task = self.task_tree({"lifecycle.py": b"x = 9\n"}, tests={"test_life.py": uses, "test_other.py": b"import json\n"})
        copy = folder / TREE
        digest = lifecycle.staged_tree(self.value, TREE, folder)[1]
        settings, ran = lifecycle.install_safety({}), []

        def runner(value, tree, code, names, timeout, scratch):
            ran.append((Path(tree), Path(code), names))
            return "Ran 1 test\nOK\n", True
        check = lambda staged, source=task: lifecycle.front_check(self.value, copy / "v3/build-service", copy, settings, runner=runner,
                                                                  staged=staged, source=source)
        result = check(digest)
        self.assertTrue(result["passed"])
        self.assertEqual(result["staged_sha256"], digest)
        self.assertEqual(ran, [(task, copy / "v3/build-service", ["test_life"])])
        self.assertTrue(check(digest)["reused"])
        self.assertNotIn("reused", check("another copy"))
        self.assertEqual(len(ran), 2)
        with self.assertRaisesRegex(RuntimeError, "the task tree has no tests folder"):
            check(digest, self.root / "gone")
        # Known failures: base members from the copy's baseline.tar, current files from the task tree; a member missing
        # from the staged tar counts as missing, so test_other can hold no known failure.
        self.assertEqual(lifecycle.tree_tests_unchanged(copy, {"test_life", "test_other"}, task), {"test_life"})

    def test_a_staged_stacked_install_needs_a_front_check_pass_made_from_that_copy(self):
        folder = self.staged({"host.py": b"h\n"})
        merged = self.install_root / "merged" / TREE
        merged.mkdir()
        (merged / "host.py").write_bytes(b"merged\n")
        digest = lifecycle.staged_tree(self.value, TREE, folder)[1]
        path = self.install_root / "front-checks" / (TREE + ".json")
        path.parent.mkdir()
        receipt = {"passed": True, "code_sha256": lifecycle.code_digest(merged) + ":x"}
        path.write_text(json.dumps(receipt))
        with self.assertRaisesRegex(RuntimeError, "not made on this staged copy"):
            lifecycle.front_checked(self.value, folder / TREE, merged)
        path.write_text(json.dumps({**receipt, "staged_sha256": digest}))
        self.assertTrue(lifecycle.front_checked(self.value, folder / TREE, merged)["passed"])
        path.write_text(json.dumps(receipt))  # an unstaged install: the code digest alone, as before
        self.assertTrue(lifecycle.front_checked(self.value, self.state / "coordination/trees" / TREE, merged)["passed"])


class FrontCopyTests(Fixture):
    """X6: the front check's scratch is copied through folder handles; a link is refused, never followed."""

    def tree(self):
        top = self.task_tree({"lifecycle.py": b"x\n"}, tests={"test_x.py": b"t\n"})
        (top / "v3/Dockerfile").write_text("FROM x\n")
        (top / "v3/docs").mkdir()
        (top / "v3/docs/a.md").write_text("doc\n")
        return top

    def code(self):
        code = self.root / "code"
        code.mkdir(exist_ok=True)
        (code / "host.py").write_text("host\n")
        return code

    def copy_run(self, tree, code, **value):
        commands, seen = [], {}

        def run(command, **kwargs):
            commands.append(command)
            if command[:2] == ["docker", "run"]:
                scratch = self.root / "scratch"
                seen.update({str(p.relative_to(scratch)): stat.S_IMODE(p.stat().st_mode) for p in [scratch, *scratch.rglob("*")]})
            return subprocess.CompletedProcess(command, 0, "Ran 1 test\nOK\n", "")
        value = {**self.value, "scheduler": {"ui_test_image": "sha256:" + "0" * 64}, "app_uid": 1100, "app_gid": 1100, **value}
        # The test container runs through bounded_run (7ccf1accc); docker's other calls still go through subprocess.run.
        with patch.object(lifecycle.subprocess, "run", run), patch.object(lifecycle, "bounded_run", lambda command, timeout: run(command)):
            lifecycle.run_front_tests(value, tree, code, ["test_x"], 60, self.root / "scratch")
        return seen

    def refuses(self, tree, needle, **value):
        secret = self.root / "secret"
        with self.assertRaisesRegex(PermissionError, "Copy refused: " + needle):
            self.copy_run(tree, self.code(), **value)
        if secret.exists():
            copies = [p for p in (self.root / "scratch").rglob("*") if p.is_file() and not p.is_symlink()]
            self.assertFalse([p for p in copies if p.read_bytes() == secret.read_bytes()])

    def test_links_and_other_entries_are_refused_and_never_followed(self):
        secret = self.root / "secret"
        secret.write_text("root only\n")
        cases = (("a link to a file", lambda t: (t / "v3/docs/leak.md").symlink_to(secret), ".*leak.md is a link"),
                 ("a link for a folder", lambda t: (t / "v3/more").symlink_to(self.root, target_is_directory=True), ".*more is a link"),
                 ("a second hard link", lambda t: os.link(t / "v3/docs/a.md", self.root / "second"), ".*a.md is refused: it has more than one link"),
                 ("a fifo", lambda t: os.mkfifo(t / "v3/docs/pipe"), ".*pipe is a link or not a file or folder"))
        for name, how, needle in cases:
            with self.subTest(name):
                lifecycle.remove_tree(self.state / "coordination/trees")
                lifecycle.remove_tree(self.root / "code")
                (self.root / "second").unlink(missing_ok=True)
                tree = self.tree()
                how(tree)
                self.refuses(tree, needle)

    def test_a_file_swapped_for_a_link_mid_copy_is_refused(self):
        secret = self.root / "secret"
        secret.write_text("root only\n")
        tree = self.tree()
        victim, real_open = tree / "v3/docs/a.md", os.open

        def swap(path, flags, mode=0o777, *, dir_fd=None):
            # Between the entry's lstat and its open, the broker account puts a link in its place.
            if path == "a.md" and flags & os.O_NOFOLLOW and not flags & os.O_CREAT and not victim.is_symlink():
                victim.unlink()
                victim.symlink_to(secret)
            return real_open(path, flags, mode, dir_fd=dir_fd)
        with patch.object(lifecycle.os, "open", swap):
            self.refuses(tree, ".*a.md changed while read")

    def test_files_of_another_account_and_oversize_copies_are_refused(self):
        tree = self.tree()
        self.refuses(tree, ".* is refused: it is owned by uid %d" % os.getuid(), service_uid=os.getuid() + 1)
        for limits, needle in (((4, 1 << 30, 1000), ".* is over 4 bytes"), ((1 << 20, 10, 1000), "more than 10 bytes"),
                               ((1 << 20, 1 << 30, 3), "more than 3 entries")):
            with self.subTest(limits=limits), patch.object(lifecycle, "COPY_LIMITS", limits):
                self.refuses(tree, needle)

    def test_the_skip_rule_destination_and_modes_are_as_before(self):
        tree = self.tree()
        (tree / "v3/target/debug").mkdir(parents=True)
        (tree / "v3/target/debug/big").write_text("artifact")
        (tree / "v3/data").mkdir()
        (tree / "v3/data/admin.db").write_text("private snapshot")
        (tree / "v3/web/target").mkdir(parents=True)
        (tree / "v3/web/target/kept.js").write_text("only the top-level target is skipped")
        (tree / "v3/tests/__pycache__").mkdir()
        (tree / "v3/tests/__pycache__/x.pyc").write_bytes(b"pyc")
        code = self.code()
        (code / "__pycache__").mkdir()
        (code / "__pycache__/host.pyc").write_bytes(b"pyc")
        umask = os.umask(0o077)
        try:
            modes = self.copy_run(tree, code)
        finally:
            os.umask(umask)
        self.assertEqual({k: modes[k] for k in (".", "v3", "v3/docs", "v3/docs/a.md", "v3/web/target/kept.js", "v3/build-service/host.py")},
                         {".": 0o755, "v3": 0o755, "v3/docs": 0o755, "v3/docs/a.md": 0o644, "v3/web/target/kept.js": 0o644,
                          "v3/build-service/host.py": 0o644})
        for gone in ("v3/target", "v3/data", "v3/tests/__pycache__", "v3/build-service/__pycache__", "v3/build-service/lifecycle.py"):
            self.assertNotIn(gone, modes)
        self.assertFalse((self.root / "scratch").exists())  # removed after the run, as before


class RootFake:
    """install.py's Privileges seam: owner and mode by inode (only root could chown for real); everything is root's and
    not writable by group or others unless marked."""

    def __init__(self):
        self.owners, self.modes, self.euid = {}, {}, 0

    def uid(self): return self.euid
    def owner(self, info): return self.owners.get(info.st_ino, 0)
    def mode(self, info): return self.modes.get(info.st_ino, info.st_mode & ~0o022)
    def chown(self, fd, uid, gid): self.owners[os.fstat(fd).st_ino] = uid


class InstallerStagedTests(unittest.TestCase):
    """A4: install.py install(tree, staged=PATH) walks every folder from / as root's and reads only owner-0 files."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lifecycle.remove_tree, self.root)
        self.install_root = self.root / "install"
        (self.install_root / "releases").mkdir(parents=True)
        self.copy = self.install_root / "staged/req-1" / TREE / "v3/build-service"
        self.merged = self.install_root / "merged" / TREE
        for folder in (self.copy, self.merged):
            folder.mkdir(parents=True)
            for name in ("host.py", "install.py", "release.py", "performance.py", *installer.INSTALLED_MODULES):
                (folder / name).write_bytes(b"# approved %s\n" % name.encode())
            (folder / "scheduler-defaults.json").write_text("{}")
        self.fake = RootFake()
        for item in (patch.object(installer, "PRIVILEGES", self.fake), patch.object(installer, "SERVICE", self.install_root / "releases/new"),
                     patch.object(installer, "JOBS", self.root / "jobs"), patch.object(installer, "SOURCE", self.root / "checkout/build-service")):
            item.start()
            self.addCleanup(item.stop)

    def test_a_root_only_staged_copy_or_its_merged_copy_installs(self):
        for place in (self.copy, self.merged):
            with self.subTest(place=place):
                manifest = installer.install(TREE, staged=str(place))
                self.assertEqual((self.install_root / "releases/new/host.py").read_bytes(), b"# approved host.py\n")
                self.assertEqual(manifest["host_sha256"], hashlib.sha256(b"# approved host.py\n").hexdigest())

    def test_a_module_the_tree_deleted_and_unlisted_is_left_out(self):
        """#727: the running installer's own list still names it, so the install that drops it failed after the drain."""
        gone = "docs_index.py"
        (self.copy / gone).unlink()
        kept = tuple(name for name in installer.INSTALLED_MODULES if name != gone)
        (self.copy / "install.py").write_text("INSTALLED_MODULES=%r\n" % (kept,))
        manifest = installer.install(TREE, staged=str(self.copy))
        self.assertEqual(set(kept), set(manifest["modules"]))
        self.assertFalse((self.install_root / "releases/new" / gone).exists())

    def test_a_missing_module_the_tree_still_lists_refuses(self):
        (self.copy / "docs_index.py").unlink()
        (self.copy / "install.py").write_text("INSTALLED_MODULES=%r\n" % (installer.INSTALLED_MODULES,))
        with self.assertRaises(FileNotFoundError):
            installer.install(TREE, staged=str(self.copy))

    def test_a_file_not_owned_by_root_refuses(self):
        self.fake.owners[(self.copy / "release.py").stat().st_ino] = 1000
        with self.assertRaisesRegex(PermissionError, "file ownership changed"):
            installer.install(TREE, staged=str(self.copy))

    def test_a_folder_on_the_way_not_root_only_refuses_naming_it(self):
        for folder, mark in ((self.install_root / "staged", "modes"), (self.copy.parent, "owners")):
            with self.subTest(folder=folder):
                getattr(self.fake, mark)[folder.stat().st_ino] = 0o40775 if mark == "modes" else 1000
                with self.assertRaisesRegex(PermissionError, "staged copy refused: " + re.escape(str(folder)) + " is not root's"):
                    installer.install(TREE, staged=str(self.copy))
                self.fake.owners.clear()
                self.fake.modes.clear()

    def test_a_link_on_the_way_is_not_followed(self):
        os.rename(self.install_root / "staged/req-1", self.install_root / "staged/req-real")
        (self.install_root / "staged/req-1").symlink_to(self.install_root / "staged/req-real", target_is_directory=True)
        with self.assertRaises(OSError):
            installer.install(TREE, staged=str(self.copy))

    def test_only_the_two_staged_places_for_this_tree(self):
        other = self.root / "elsewhere/req-1" / TREE / "v3/build-service"
        for args in ((TREE, {"staged": str(other)}), (None, {"staged": str(self.copy)}), ("d" * 64, {"staged": str(self.copy)}),
                     (TREE, {"staged": str(self.copy), "merged": str(self.merged)})):
            with self.subTest(args=args):
                with self.assertRaises(ValueError):
                    installer.install(args[0], **args[1])


if __name__ == "__main__":
    unittest.main()
