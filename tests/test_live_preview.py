"""Live preview (docs/live-preview.md): merging every task's page edits, each administrator's choices, the helper process,
a task's own view, versions of one thing, and withdrawing a queued release without losing its place."""
import json
import os
import tempfile
import time
import unittest
from pathlib import Path

import test_admin_build as fixtures
import test_keep_place as places

host = fixtures.host
live = host.sibling("live_preview")
release = host.release


def merge(base, draft, current):
    found = release.merge_lines((0o644, base), (0o644, draft), (0o644, current))
    return None if found is None else found[1]


TEN = b"".join(b"line %d\n" % n for n in range(10))
A, B, C = "v3/web/a.js", "v3/web/b.js", "v3/web/c.js"


def edit(line, text, base=TEN):
    lines = base.splitlines(True)
    lines[line] = text + b"\n"
    return b"".join(lines)


def task(key, changes, **extra):
    return {"key": key, "changes": {p: (TEN, new) if not isinstance(new, tuple) else new for p, new in changes.items()}, **extra}


class CombineTests(unittest.TestCase):
    def combine(self, tasks, **view):
        return live.combine({A: TEN, B: TEN}, tasks, view, merge)

    def test_edits_to_different_parts_of_a_file_new_files_and_deletes_join(self):
        files, out, groups, misfits = self.combine([
            task("one", {A: edit(0, b"one"), C: (None, b"new")}), task("two", {A: edit(9, b"two")}),
            task("three", {B: (TEN, None)})])
        self.assertEqual(files, {A: edit(9, b"two", edit(0, b"one")), C: b"new"})
        self.assertEqual((out, groups, misfits), ({}, [], {}))

    def test_the_first_in_line_wins_a_clash_and_the_loser_keeps_its_other_files(self):
        tasks = [task("one", {A: edit(3, b"one")}), task("two", {A: edit(3, b"two"), B: edit(1, b"two")})]
        files, out, groups, _ = self.combine(tasks)
        self.assertEqual(files, {A: edit(3, b"one"), B: edit(1, b"two")})
        self.assertEqual([(g["kind"], g["members"], g["shown"], g["files"]) for g in groups], [("conflict", ["one", "two"], "one", [A])])
        picked, _, after, _ = self.combine(tasks, picks=[{"winner": "two", "over": ["one"]}])
        self.assertEqual(picked[A], edit(3, b"two"))
        self.assertEqual((after[0]["shown"], after[0]["id"], after[0]["members"]), ("two", groups[0]["id"], ["one", "two"]))

    def test_only_the_tasks_that_clash_form_a_group(self):
        _, _, groups, _ = self.combine([task("one", {A: edit(0, b"one")}), task("two", {A: edit(5, b"two")}),
                                        task("three", {A: edit(5, b"three")})])
        self.assertEqual([g["members"] for g in groups], [["two", "three"]])

    def test_a_draft_that_no_longer_fits_the_release_is_named_and_makes_no_group(self):
        files, _, groups, misfits = live.combine({A: edit(3, b"released")}, [task("one", {A: edit(3, b"one")})], {}, merge)
        self.assertEqual((files[A], groups, misfits), (edit(3, b"released"), [], {"one": [A]}))

    def test_unchecked_and_back_end_tasks_are_left_out_until_checked(self):
        tasks = [task("one", {A: edit(0, b"one")}), task("two", {A: edit(9, b"two")}, back_end=["v3/src/x.rs"]),
                 task("top", {B: edit(1, b"top")}, on="two")]
        files, out, _, _ = self.combine(tasks, omit=["one"])
        self.assertEqual((files, out), ({A: TEN, B: TEN}, {"one": "left_out", "two": "back_end", "top": "back_end"}))
        self.assertEqual(self.combine(tasks, include=["two"])[1], {"top": "back_end"})

    def test_versions_form_one_group_without_a_clash_and_show_one(self):
        tasks = [task("one", {A: edit(0, b"one")}, alternative={"of": "Chat header", "version": "A"}),
                 task("two", {B: edit(9, b"two")}, alternative={"of": "chat header", "version": "B"})]
        files, out, groups, _ = self.combine(tasks)
        self.assertEqual((files, out), ({A: edit(0, b"one"), B: TEN}, {"two": "version"}))
        self.assertEqual((groups[0]["kind"], groups[0]["shown"], groups[0]["members"]), ("versions", "one", ["one", "two"]))
        self.assertEqual(self.combine(tasks, versions={"chat header": "two"})[0], {A: TEN, B: edit(9, b"two")})
        self.assertEqual(self.combine(tasks, omit=["one"])[2][0]["shown"], "two")
        self.assertEqual(self.combine(tasks[:1])[2], [])

    def test_a_tasks_own_view_holds_it_and_the_task_it_is_stacked_on(self):
        tasks = [task("one", {A: edit(0, b"one")}), task("two", {A: edit(5, b"two")}, back_end=["v3/src/x.rs"]),
                 task("top", {B: edit(1, b"top")}, on="two")]
        files, _, _, _ = self.combine(tasks, only="top")
        self.assertEqual(files, {A: edit(5, b"two"), B: edit(1, b"top")})

    def test_which_paths_need_a_back_end(self):
        self.assertEqual([p for p in ("web/a.js", "config/web/x.json", "docs/a.md", "tests/test_a.py", "abilities/x/skills/x.skill.md",
                                      "src/a.rs", "abilities/x/tools/y.tool.json", "config/system/a.json") if live.back_end(p)],
                         ["src/a.rs", "abilities/x/tools/y.tool.json", "config/system/a.json"])


class BrokerCase(places.Base):
    """The real broker with a served release folder; the preview is looked at by hand (tick) unless a test starts it."""
    admin = {"administrator": True}

    def setUp(self):
        super().setUp()
        self.assets = Path(self.broker.state) / "ui-assets"
        web = self.assets / "releases/r1/v3/web"
        (web / "shell").mkdir(parents=True)
        (web / "index.html").write_text('<script src="/web/a.js?v=0123456789ab"></script>')
        (web / "shell/version.js").write_text("export const WEB_ASSET_VERSION = '0123456789ab';\n")
        (web / "a.js").write_bytes(TEN)
        os.symlink("releases/r1", self.assets / "current")
        self.checkout = Path(self.broker.state) / "checkout"
        (self.checkout / "config/web").mkdir(parents=True)
        (self.checkout / "config/web/look.json").write_text("{}\n")
        fake = places.patch.object(host, "ASSET_ROOT", self.assets)
        fake.start(); self.addCleanup(fake.stop)
        fake = places.patch.object(self.broker.runner, "source", self.checkout, create=True)
        fake.start(); self.addCleanup(fake.stop)

    def preview(self, action, **args):
        return self.broker.handle({"id": "x", "name": "v3_build_preview", "arguments": {"action": action, **args},
                                   "trusted": {**{k: v for k, v in self.trusted.items() if k != "local_caller"}, "administrator": True}, "workspace": self.workspace})

    def draft(self, label, files):
        """An open task whose draft changes these files against a base of the served release."""
        if self.broker_item(label) is None:
            self.begin(label)
        item = self.broker_item(label)
        tree = Path(item["workspace_path"])
        base = {"v3/web/index.html": (0o644, b'<script src="/web/a.js?v=dev"></script>'), "v3/web/a.js": (0o644, TEN),
                "v3/web/shell/version.js": (0o644, b"export const WEB_ASSET_VERSION = 'dev';\n"), "v3/config/web/look.json": (0o644, b"{}\n")}
        import io, tarfile
        with tarfile.open(tree.parent / "baseline.tar", "w") as archive:
            for name, (mode, data) in base.items():
                info = tarfile.TarInfo(name); info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
                path = tree.parent / name
                path.parent.mkdir(parents=True, exist_ok=True); path.write_bytes(data)
        for name, data in files.items():
            (tree / name).parent.mkdir(parents=True, exist_ok=True); (tree / name).write_bytes(data)
        with self.broker.lock:
            item["applies"]["edit-%d" % len(item["applies"])] = {"status": "success", "paths": sorted(files)}
            self.broker._save_work()
        return item

    def settle(self, preview, seconds=20):
        """Look until the helper's copy holds every change."""
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            preview.tick()
            if preview.first is None and preview.sent is None:
                return json.loads((self.assets / "live-preview/state.json").read_text())
            time.sleep(0.05)
        raise AssertionError("no copy: " + str(preview.error))

    def quiet(self):
        """The preview without its own thread."""
        preview = self.broker.live_preview()
        preview.start = lambda: None
        self.addCleanup(preview.stop)
        return preview


class PreviewTests(BrokerCase):
    def page(self, state, view, path):
        file = self.assets / "live-preview/views" / view / state["views"][view]["build"] / path
        return file.read_bytes() if file.exists() else None

    def test_an_administrator_gets_a_stamped_merged_copy_and_nobody_else_is_named(self):
        preview = self.quiet()
        self.draft("page-one", {"web/a.js": edit(0, b"one"), "config/web/look.json": b'{"x":1}\n'})
        self.draft("page-two", {"web/a.js": edit(9, b"two")})
        self.assertFalse(self.preview("view")["on"])
        self.assertTrue(self.preview("switch", on=True)["on"])
        state = self.settle(preview)
        view = state["admins"][self.trusted["user_id"]]
        both = edit(9, b"two", edit(0, b"one"))
        self.assertEqual(self.page(state, view, "web/a.js"), both)
        self.assertEqual(self.page(state, view, "config/web/look.json"), b'{"x":1}\n')
        # The page names the file by its new content, so a browser never answers from the release's cached copy.
        self.assertIn(b"/web/a.js?v=" + release._stamp(both).encode(), self.page(state, view, "web/index.html"))
        self.assertEqual(list(state["admins"]), [self.trusted["user_id"]])
        folder = self.assets / "live-preview/views" / view / state["views"][view]["build"]
        self.assertEqual({p.stat().st_mode & 0o777 for p in folder.rglob("*")}, {0o755, 0o644})
        shown = self.preview("view")
        self.assertEqual({row["task_id"]: (row["shown"], row["files"]) for row in shown["tasks"]},
                         {"page-one": (True, ["config/web/look.json", "web/a.js"]), "page-two": (True, ["web/a.js"])})
        self.assertNotIn("tree", shown["tasks"][0])
        self.preview("switch", on=False)
        off = json.loads((self.assets / "live-preview/state.json").read_text())
        self.assertEqual((off["admins"], off["views"]), ({}, {}))
        preview.tick()
        self.assertIsNone(preview.process)  # paused while nobody has it on

    def test_choices_hold_until_a_task_of_the_group_ends(self):
        preview = self.quiet()
        first = self.draft("clash-one", {"web/a.js": edit(3, b"one")})
        second = self.draft("clash-two", {"web/a.js": edit(3, b"two")})
        self.preview("switch", on=True)
        state = self.settle(preview)
        view = state["admins"][self.trusted["user_id"]]
        group = state["views"][view]["groups"][0]
        self.assertEqual([(m["task_id"], m["shown"]) for m in group["members"]], [("clash-one", True), ("clash-two", False)])
        self.preview("pick", group=group["id"], task=second["key"])
        self.assertEqual(self.page(self.settle(preview), view, "web/a.js"), edit(3, b"two"))
        with self.assertRaisesRegex(ValueError, "changed meanwhile"):
            self.preview("pick", group="0" * 12, task=second["key"])
        self.preview("leave_out", task=second["key"], out=True)
        self.assertEqual(self.page(self.settle(preview), view, "web/a.js"), edit(3, b"one"))
        self.preview("leave_out", task=second["key"], out=False)
        self.assertEqual(self.page(self.settle(preview), view, "web/a.js"), edit(3, b"two"))
        with self.broker.lock:
            self.broker.mark_abandoned(second)
        state = self.settle(preview)
        self.assertEqual((self.page(state, view, "web/a.js"), state["views"][view]["groups"]), (edit(3, b"one"), []))
        chosen = preview.admins[self.trusted["user_id"]]
        self.assertEqual((chosen["picks"], chosen["include"], chosen["omit"]), ([], [], []))

    def test_a_pass_works_once_and_shows_only_its_task(self):
        preview = self.quiet()
        mine = self.draft("own-view", {"web/a.js": edit(0, b"mine")})
        self.draft("other-view", {"web/a.js": edit(9, b"other")})
        value = self.preview("pass", task_id="own-view")["pass"]
        self.assertNotIn(value, json.dumps(preview.passes))
        session = live.hashed("a browser sign-in")
        opened = self.preview("redeem", session=session, **{"pass": value})
        self.assertEqual(opened["task_id"], "own-view")
        with self.assertRaisesRegex(ValueError, "used or has expired"):
            self.preview("redeem", session=session, **{"pass": value})
        late = preview.new_pass(mine["key"], now=time.time() - live.PASS_SECONDS - 1)["pass"]
        with self.assertRaisesRegex(ValueError, "used or has expired"):
            self.preview("redeem", session=session, **{"pass": late})
        state = self.settle(preview)
        view = state["sessions"][session]["view"]
        self.assertEqual(view, opened["view"])
        self.assertEqual(self.page(state, view, "web/a.js"), edit(0, b"mine"))
        self.assertEqual(state["admins"], {})
        with self.assertRaisesRegex(ValueError, "not an open task"):
            self.preview("pass", task_id="nobody-here")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            preview.open_view(mine["key"], "a browser sign-in")
        self.assertTrue(self.preview("close", session=session)["closed"])
        after = json.loads((self.assets / "live-preview/state.json").read_text())
        self.assertEqual((after["sessions"], after["views"]), ({}, {}))

    def test_a_tasks_own_view_names_the_files_that_no_longer_fit_the_release(self):
        preview = self.quiet()
        (self.assets / "releases/r1/v3/web/a.js").write_bytes(edit(3, b"released"))
        mine = self.draft("stale-view", {"web/a.js": edit(3, b"mine"), "web/new.js": b"new\n"})
        session = live.hashed("a browser sign-in")
        view = preview.open_view(mine["key"], session)["view"]
        state = self.settle(preview)
        self.assertEqual(state["views"][view]["misfits"], [{"task_id": "stale-view", "files": ["web/a.js"]}])
        self.assertEqual(self.page(state, view, "web/a.js"), edit(3, b"released"))
        self.assertEqual(self.page(state, view, "web/new.js"), b"new\n")

    def test_only_administrators_and_a_failed_copy_keeps_the_last_good_one(self):
        with self.assertRaises(PermissionError):
            self.call("v3_build_preview", {"action": "view"})
        with self.assertRaisesRegex(ValueError, "live preview takes one of"):
            self.preview("switch", on="yes")
        preview = self.quiet()
        self.draft("page-fault", {"web/a.js": edit(0, b"one")})
        self.preview("switch", on=True)
        state = self.settle(preview)
        self.draft("page-fault", {"web/a.js": edit(0, b"next")})
        preview.halt()
        preview.command = ["/bin/false"]
        until = time.monotonic() + 10
        while preview.error is None and time.monotonic() < until:
            preview.tick(); time.sleep(0.05)
        after = json.loads((self.assets / "live-preview/state.json").read_text())
        self.assertEqual(after["views"], state["views"])
        self.assertIsNotNone(self.preview("view")["behind_since"])
        self.assertEqual("the helper process ended", self.preview("view")["error"])
        # A new broker goes on serving that copy until its first own one.
        again = live.LivePreview(self.broker, self.assets, self.broker._preview_rows)
        again.publish(time.time())
        self.assertEqual(json.loads((self.assets / "live-preview/state.json").read_text())["views"], state["views"])

    def test_a_helper_that_dies_before_its_request_is_reported_as_ended(self):
        preview = self.quiet()
        self.draft("page-early", {"web/a.js": edit(0, b"one")})
        self.preview("switch", on=True)
        preview.command = ["/bin/false"]
        real = live.subprocess

        def ended(*args, **options):
            process = real.Popen(*args, **options)
            process.wait()  # gone before the request is written: the order that came up by chance
            return process

        # The broker loads its own copy of the module, so the one to change is the preview's, not `live`.
        slow = places.types.SimpleNamespace(**{**vars(real), "Popen": ended})
        with places.patch.dict(preview.send.__globals__, {"subprocess": slow}):
            preview.tick()
        self.assertEqual("the helper process ended", self.preview("view")["error"])

    def test_a_new_helper_that_fails_keeps_the_served_copy_and_leaves_no_half_one(self):
        preview = self.quiet()
        self.draft("page-full", {"web/a.js": edit(0, b"one")})
        self.preview("switch", on=True)
        state = self.settle(preview)
        preview.halt()
        view = state["admins"][self.trusted["user_id"]]
        copies = self.assets / "live-preview/views" / view
        served = copies / state["views"][view]["build"]
        unnamed = copies / "older"
        unnamed.mkdir()
        for folder in (served, unnamed):
            os.utime(folder, (time.time() - 600,) * 2)
        self.draft("page-full", {"web/a.js": edit(0, b"next")})
        helper = live.Helper(release, self.assets, self.checkout)  # as after a restart: it made no copy yet
        plan = preview.plan(time.time())
        with places.patch.object(Path, "write_bytes", side_effect=OSError("No space left on device")), self.assertRaises(OSError):
            helper.build(plan)
        self.assertEqual([served], list(copies.iterdir()))
        # The next one works; the copy before stays while the state file still names it.
        made = helper.build(plan)["views"][view]["build"]
        self.assertEqual({served.name, made}, {folder.name for folder in copies.iterdir()})
        same = (helper.trees[plan["tasks"][0]["key"]][0]["v3/web/shell/version.js"], helper.served[1]["v3/web/shell/version.js"])
        self.assertIs(*same)  # equal files are held once

    def test_versions_are_labelled_at_begin(self):
        begin = lambda label, **extra: self.call("v3_build_work", {"action": "begin", "task_id": label, "summary": "S",
                                                                   "mode": "isolated", **extra})
        begin("version-a", alternative_of="chat header", version="A")
        self.assertEqual(self.broker_item("version-a")["alternative"], {"of": "chat header", "version": "A"})
        with self.assertRaisesRegex(ValueError, "go together"):
            begin("version-b", version="B")

    def test_the_preview_never_holds_the_broker_awake_or_changes_a_task(self):
        preview = self.quiet()
        item = self.draft("page-calm", {"web/a.js": edit(0, b"one")})
        before = json.dumps(self.broker.work, sort_keys=True), json.dumps(self.broker.jobs, sort_keys=True)
        self.preview("switch", on=True); self.settle(preview)
        self.assertEqual(before, (json.dumps(self.broker.work, sort_keys=True), json.dumps(self.broker.jobs, sort_keys=True)))
        self.assertIn("v3_build_preview.view", host.PASSIVE_REQUESTS)


class WithdrawTests(places.Base):
    def withdraw(self, label, request="take-back"):
        return self.call("build_work", {"action": "withdraw", "task_id": label, "request_id": request})

    def setUp(self):
        super().setUp()
        self.broker._start_next = lambda *_: None  # the queue stands still: only its order is looked at

    def test_a_withdrawn_release_opens_its_task_and_takes_its_old_place_again(self):
        _, ahead = self.release("line-ahead")
        item, job = self.release("line-mine")
        _, behind = self.release("line-behind")
        reply = self.withdraw("line-mine")
        self.assertEqual((reply["status"], reply["withdrawn_job_id"], reply["place_kept_minutes"]), ("open", job["job_id"], 240))
        self.assertEqual(self.withdraw("line-mine")["withdrawn_job_id"], job["job_id"])  # a repeat changes nothing
        self.assertEqual([ahead["job_id"], behind["job_id"]], self.order())
        self.write(item, "README.md", "edited\n")
        again = self.finish(item)
        self.assertEqual([ahead["job_id"], again["job_id"], behind["job_id"]], self.order())
        self.assertEqual({"from": job["job_id"], "tries": 0}, again["kept_place"])

    def test_after_four_hours_it_queues_normally(self):
        item, job = self.release("line-late")
        self.withdraw("line-late")
        job["finished_at"] = time.time() - 4 * 3600 - 1
        self.assertEqual({}, self.broker._kept_place("line-late", "build_deploy"))

    def test_a_started_or_missing_release_is_refused_with_the_way_on(self):
        item, job = self.release("line-started")
        job["status"] = "running"
        with self.assertRaisesRegex(ValueError, "cancel it and reopen"):
            self.withdraw("line-started")
        job["status"] = "queued"
        self.assertNotIn("withdrawn", job)
        self.begin("line-none")
        with self.assertRaisesRegex(ValueError, "no release"):
            self.withdraw("line-none")


if __name__ == "__main__":
    unittest.main()
