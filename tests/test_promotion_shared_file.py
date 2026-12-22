"""12-22: a release rebased onto another release's inputs promoted a docs paragraph a second time
(docs/capacity.md), the live committer committed it, and the release could then never close."""
import io, json, subprocess, tarfile, tempfile, threading, time, types, unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures

host = fixtures.host
release = host.release

PARA = b"**Run queue ceiling.** one paragraph\nwith two lines.\n"
MD = b"# Capacity\n\nintro\n\nmiddle\n\n## End\nlast\n"
RS = b"fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n"


class MergeTests(unittest.TestCase):
    def check(self, base, first, second_own):
        # The first release inserts; the second was rebased on it and also has its own change.
        ours = first(base)
        theirs = second_own(first(base))
        merged = release.merge3(base, ours, theirs)
        self.assertEqual(merged, theirs)
        return merged

    def test_markdown_insertion_merges_once(self):
        merged = self.check(MD, lambda b: b.replace(b"middle\n", b"middle\n\n" + PARA),
                            lambda b: b.replace(b"last\n", b"last, changed\n"))
        self.assertEqual(merged.count(b"Run queue ceiling"), 1)

    def test_rust_insertion_merges_once(self):
        fn = b"fn c() {\n    three();\n}\n\n"
        merged = self.check(RS, lambda b: b.replace(b"fn b()", fn + b"fn b()"),
                            lambda b: b.replace(b"two();", b"two(2);"))
        self.assertEqual(merged.count(b"fn c()"), 1)

    def test_one_line_insertion_merges_once(self):
        merged = self.check(MD, lambda b: b.replace(b"intro\n", b"intro\nadded line\n"),
                            lambda b: b.replace(b"last\n", b"last!\n"))
        self.assertEqual(merged.count(b"added line"), 1)

    def test_the_shape_that_doubled(self):
        # The old hunk merge inserted this twice: with the other side's nearby change, difflib aligned the same
        # paragraph and blank line differently, so the two insertions did not compare equal (as in docs/capacity.md).
        para = b"**Ceiling.** caps\nruns.\n"
        base = b"l0\n\nl2\n"
        first = b"l0\n" + para + b"\n\nl2\n"
        second = b"changed\n" + para + b"\n\nl2\n"
        merged = release.merge3(base, first, second)
        # Adjacent changes: the real merge refuses (promotion then stops on that file) rather than guess; never doubles.
        self.assertIsNone(merged)
        # Apart by a line, as in the real file, it merges once.
        base, first = b"l0\nl1\n\nl3\n", b"l0\nl1\n" + para + b"\n\nl3\n"
        second = first.replace(b"l0", b"changed")
        self.assertEqual(release.merge3(base, first, second), second)

    def test_binary_input_refuses(self):
        self.assertIsNone(release.merge3(b"a\nb\n", b"a\x00x\nb\n", b"a\nb\x00y\n"))

    def test_conflicts_still_refuse(self):
        self.assertIsNone(release.merge3(b"a\nb\nc\n", b"A\nb\nc\n", b"X\nb\nc\n"))


def archive(files):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as out:
        for name, body in files.items():
            info = tarfile.TarInfo(name); info.size = len(body); info.mode = 0o644
            out.addfile(info, io.BytesIO(body))
    return buffer.getvalue()


class PromotionTests(unittest.TestCase):
    def test_a_rebased_second_release_promotes_the_insertion_once(self):
        """The checkout already holds the first release; the second is promoted against the stale base."""
        validate = lambda blob: None
        manifest = {"v3/live-files.json": json.dumps({"version": 1, "files": ["docs/*.md"]}).encode()}
        for name, base, first in (("v3/docs/capacity.md", MD, MD.replace(b"middle\n", b"middle\n\n" + PARA)),
                                  ("v3/crates/x/src/lib.rs", RS, RS.replace(b"fn b()", b"fn c() {}\n\nfn b()")),
                                  ("v3/docs/one.md", MD, MD.replace(b"intro\n", b"intro\nadded line\n"))):
            second = first.replace(b"last\n", b"last, own\n").replace(b"two();", b"two(2);")
            with tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / name.removeprefix("v3/")
                path.parent.mkdir(parents=True)
                path.write_bytes(first)
                stale = release.archive({**{k: (0o644, v) for k, v in manifest.items()}, name: (0o644, base)}, validate)
                after = release.archive({**{k: (0o644, v) for k, v in manifest.items()}, name: (0o644, second)}, validate)
                release.promote_checkout(folder, stale, after, [name], validate, standalone=True, base_blob=stale)
                self.assertEqual(path.read_bytes(), second, name)


class CommitterHoldTests(unittest.TestCase):
    def test_the_committer_leaves_a_file_an_uncommitted_release_holds(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            git = lambda *a: subprocess.run(["git", "-C", folder, "-c", "user.name=t", "-c", "user.email=t@example.test", *a],
                                            check=True, capture_output=True, text=True).stdout
            git("init", "-q"); (root / "docs").mkdir(); (root / "docs/capacity.md").write_text("a\n"); (root / "docs/other.md").write_text("b\n")
            git("add", "-A"); git("commit", "-q", "-m", "base")
            def command(argv, timeout=None, private_raw=False, **_):
                return subprocess.run([argv[0], "-c", "user.name=t", "-c", "user.email=t@example.test", *argv[1:]],
                                      check=True, capture_output=True, text=True).stdout
            runner = types.SimpleNamespace(command=command, git_lock=threading.Lock())
            (root / "docs/capacity.md").write_text("a\npromoted\n"); (root / "docs/other.md").write_text("b\nedited\n")
            with patch.dict(host.CONFIG, {"checkout_root": folder}):
                host.Runner.commit_live(runner, ("v3/docs/*.md",), now=time.time() + 60, held=frozenset({"docs/capacity.md"}))
            self.assertEqual(git("show", "--name-only", "--format=", "HEAD").split(), ["docs/other.md"])
            self.assertIn("docs/capacity.md", git("status", "--porcelain"))

    def test_held_paths_are_open_tasks_uncommitted_releases(self):
        jobs = {"a": {"job_id": "a", "isolated": True, "status": "completed", "ownership_id": "o1", "changed_paths": ["v3/docs/x.md"]},
                "b": {"job_id": "b", "isolated": True, "status": "completed", "ownership_id": "o2", "changed_paths": ["v3/docs/y.md"],
                      "rebuild_closeout": {"commit": "abc"}},
                "c": {"job_id": "c", "isolated": True, "status": "failed", "ownership_id": "o1", "changed_paths": ["v3/docs/z.md"]},
                "d": {"job_id": "d", "isolated": True, "status": "completed", "ownership_id": "o3", "changed_paths": ["v3/docs/w.md"]}}
        work = {"o1": {"status": "open"}, "o2": {"status": "open"}, "o3": {"status": "closed"}}
        fake = types.SimpleNamespace(jobs=jobs, work=work)
        self.assertEqual(host.Broker._uncommitted_release_paths(fake), frozenset({"docs/x.md"}))


class CloseoutTests(unittest.TestCase):
    def setup(self, folder, base, candidate, head, actual):
        root = Path(folder) / "checkout"; (root / "docs").mkdir(parents=True)
        git = lambda *a: subprocess.run(["git", "-C", str(root), "-c", "user.name=t", "-c", "user.email=t@example.test", *a],
                                        check=True, capture_output=True, text=True).stdout
        git("init", "-q"); (root / "docs/capacity.md").write_bytes(head); git("add", "-A"); git("commit", "-q", "-m", "head")
        (root / "docs/capacity.md").write_bytes(actual)
        state = Path(folder) / "jobs"; (state / "j").mkdir(parents=True)
        (state / "j/publication-base.tar").write_bytes(archive({"v3/docs/capacity.md": base}))
        (state / "j/candidate.tar").write_bytes(archive({"v3/docs/capacity.md": candidate}))
        entries = lambda blob: {m.name: (0o644, tarfile.open(fileobj=io.BytesIO(blob)).extractfile(m).read())
                                for m in tarfile.open(fileobj=io.BytesIO(blob)).getmembers()}
        return types.SimpleNamespace(state=state, scheduler_entries=entries, runner=types.SimpleNamespace(source=str(root)))

    def explained(self, base, candidate, head, actual):
        with tempfile.TemporaryDirectory() as folder, patch.dict(host.CONFIG, {"service_home": folder}):
            fake = self.setup(folder, base, candidate, head, actual)
            return host.Broker._shared_change_explained(fake, {"job_id": "j"}, "v3/docs/capacity.md", actual)

    def test_a_shared_file_changed_by_a_committed_release_closes(self):
        own = MD.replace(b"last\n", b"last, mine\n")
        other = MD.replace(b"intro\n", b"intro\n" + PARA)
        both = other.replace(b"last\n", b"last, mine\n")
        self.assertTrue(self.explained(MD, own, other, both))

    def test_an_unexplained_edit_is_still_refused(self):
        own = MD.replace(b"last\n", b"last, mine\n")
        stray = own.replace(b"intro\n", b"intro, edited by hand\n")
        self.assertFalse(self.explained(MD, own, MD, stray))

    def test_a_doubled_change_is_refused(self):
        own = MD.replace(b"middle\n", b"middle\n" + PARA)
        doubled = MD.replace(b"middle\n", b"middle\n" + PARA + PARA)
        self.assertFalse(self.explained(MD, own, MD, doubled))


if __name__ == "__main__":
    unittest.main()
