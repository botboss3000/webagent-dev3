"""Live preview: one merged copy of the page edits of every open task, for administrators only (docs/live-preview.md).

Two halves in one file. `LivePreview` runs in the broker: it lists the tasks in line order, keeps each administrator's
choices, hands the work to a helper process and publishes `state.json`. `python3 live_preview.py --helper` is that
helper: at the lowest priority it merges the drafts onto the served release and writes the merged pages. The app reads
only the folder `ui-assets/live-preview`. Nothing here touches the queue, claims, audits or a release.
"""
import hashlib
import importlib.util
import json
import os
import queue
import re
import secrets
import shutil
import stat
import subprocess
import sys
import tarfile
import threading
import time
from pathlib import Path

ROOTS = ("v3/web/", "v3/config/web/")
MAX_FILE = 16 * 1024 * 1024
# Changes the app needs no new back end for; any other changed path makes a task's screens depend on one.
NEUTRAL = ("docs/", "tests/", "brand/", "build-service/")
DEBOUNCE_SECONDS, DEBOUNCE_LIMIT_SECONDS = 1.0, 5.0
SWEEP_SECONDS = 30       # drafts and live settings are looked at again this often without a known edit
HEARTBEAT_SECONDS = 15   # state.json is rewritten at least this often, so the app can tell a stopped broker
HELPER_LIMIT_SECONDS = 180
PASS_SECONDS, VIEW_SECONDS = 120, 4 * 3600
KEEP_BUILD_SECONDS = 120  # a page opened from the previous copy may still be loading it


# ---- merging (helper side) ----

def back_end(path):
    """Whether a changed path (without v3/) needs a release of back-end code before the task's screens can work."""
    return not (path.startswith(("web/", "config/web/", *NEUTRAL)) or path.endswith(".md"))


def in_line(paths_of, order, picks):
    """The tasks of `order` that change one file, with each picked task moved ahead of those it was picked over."""
    line = [key for key in order if key in paths_of]
    for pick in picks:
        over = [key for key in line if key in pick["over"]]
        if pick["winner"] in line and over:
            line.remove(pick["winner"])
            line.insert(min(line.index(key) for key in over), pick["winner"])
    return line


def choose(tasks, view):
    """({key: why it is left out}, [version groups]) for one view; every other task is shown."""
    order = [task["key"] for task in tasks]
    by_key = {task["key"]: task for task in tasks}
    if view.get("only"):
        # One task's own view: the release and that task, with the task its draft is stacked on.
        wanted, key = set(), view["only"]
        while key in by_key and key not in wanted:
            wanted.add(key)
            key = by_key[key].get("on")
        return {key: "other" for key in order if key not in wanted}, []
    out = {}
    for task in tasks:
        parent = by_key.get(task.get("on"))
        if task["key"] in view.get("omit", ()):
            out[task["key"]] = "left_out"
        elif (task.get("back_end") or (parent or {}).get("back_end")) and task["key"] not in view.get("include", ()):
            out[task["key"]] = "back_end"
    named = {}
    for task in tasks:
        if task.get("alternative"):
            named.setdefault(task["alternative"]["of"].casefold(), []).append(task)
    groups = []
    for name, members in sorted(named.items()):
        if len(members) < 2:
            continue
        keys = [task["key"] for task in members]
        free = [key for key in keys if key not in out]
        picked = view.get("versions", {}).get(name)
        shown = picked if picked in free else next(iter(free), None)
        for key in free:
            if key != shown:
                out[key] = "version"
        groups.append({"id": group_id("versions", keys), "kind": "versions", "name": members[0]["alternative"]["of"],
                       "members": keys, "shown": shown, "files": []})
    return out, groups


def group_id(kind, keys):
    return hashlib.sha256(json.dumps([kind, sorted(keys)]).encode()).hexdigest()[:12]


def combine(release, tasks, view, merge):
    """Merge the tasks' page edits onto the release, file by file.

    release: {path: bytes}; tasks in line order: {key, changes: {path: (base, draft)}, ...}, None meaning no such file;
    merge(base, draft, current) returns the joined bytes, or None when both changed the same lines.
    Returns ({path: bytes}, {key: why left out}, [groups], {key: [paths that no longer fit the release]}).
    The first in line wins a clash; the loser's version of that one file is left out, its other files stay."""
    out, groups = choose(tasks, view)
    shown = {task["key"]: task["changes"] for task in tasks if task["key"] not in out}
    order = [task["key"] for task in tasks if task["key"] in shown]
    files, clashes, misfits = dict(release), {}, {}

    def step(current, change):
        base, draft = change
        if current == base or current == draft:
            return True, draft
        if None in (base, draft, current):
            return False, current
        joined = merge(base, draft, current)
        return (True, joined) if joined is not None else (False, current)

    for path in sorted({path for changes in shown.values() for path in changes}):
        paths_of = {key: changes[path] for key, changes in shown.items() if path in changes}
        line = in_line(paths_of, order, view.get("picks", ()))
        start = current = release.get(path)
        applied, pairs = [], []
        for key in line:
            fits, joined = step(current, paths_of[key])
            if fits:
                current = joined
                applied.append(key)
                continue
            if not step(start, paths_of[key])[0]:
                misfits.setdefault(key, []).append(path)
                continue
            alone = [other for other in applied if not step(step(start, paths_of[other])[1], paths_of[key])[0]]
            pairs += [(other, key) for other in alone or applied]
        for members in joined_sets(pairs):
            ordered = [key for key in line if key in members]
            clashes.setdefault(frozenset(members), (ordered[0], []))[1].append(path)
        if current is None:
            files.pop(path, None)
        else:
            files[path] = current
    for members, (first, paths) in clashes.items():
        keys = [key for key in order if key in members]
        groups.append({"id": group_id("conflict", keys), "kind": "conflict", "members": keys, "shown": first, "files": paths})
    return files, out, groups, misfits


def joined_sets(pairs):
    """The connected sets of a list of pairs."""
    sets = []
    for pair in pairs:
        touching = [found for found in sets if found & set(pair)]
        sets = [found for found in sets if found not in touching] + [set(pair).union(*touching)]
    return sets


class Helper:
    """Reads the drafts, merges them for each view and writes the merged pages. Holds what it read between requests."""

    def __init__(self, release_module, assets, checkout):
        self.release, self.assets, self.checkout = release_module, Path(assets), Path(checkout)
        self.out = self.assets / "live-preview" / "views"
        self.trees, self.bases, self.served, self.built = {}, {}, (None, {}), {}
        self.texts = {}  # one object per distinct content: a draft, its base and the release mostly hold the same files

    def one(self, data):
        return self.texts.setdefault(data, data)

    # ---- reading ----
    def folder(self, top, kept):
        """{path: bytes} of the page files under a source folder, reading again only files whose stat changed."""
        def gone(error):
            raise error  # a draft being swapped must never look like one that deleted its pages
        found, stats = {}, {}
        for root in ROOTS:
            start = Path(top) / root.removeprefix("v3/")
            if root != ROOTS[0] and not start.is_dir():
                continue
            for folder, _, names in os.walk(start, onerror=gone):
                for name in names:
                    path = os.path.join(folder, name)
                    info = os.lstat(path)
                    if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_FILE:
                        continue
                    key = (info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)
                    known = "v3/" + os.path.relpath(path, top)
                    if kept and kept[1].get(known) == key:
                        found[known] = kept[0][known]
                    else:
                        with open(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), "rb") as stream:
                            found[known] = self.one(stream.read())
                    stats[known] = key
        return found, stats

    def baseline(self, path, others):
        """What the draft started from: its page files and the given other files, from baseline.tar."""
        info = os.stat(path)
        key = (info.st_ino, info.st_size, info.st_mtime_ns)
        kept = self.bases.get(path)
        if kept and kept[0] == key and others <= kept[2]:
            return kept[1]
        files = {}
        with tarfile.open(path) as archive:
            for member in archive:
                if member.isreg() and (member.name.startswith(ROOTS) or member.name in others):
                    files[member.name] = self.one(archive.extractfile(member).read())
        self.bases[path] = (key, files, set(others))
        return files

    def release_files(self):
        """(release ID, its page files without cache stamps). Page settings come from the checkout, as the app reads them."""
        root = (self.assets / "current").resolve(strict=True)
        if self.served[0] != root.name:
            web, files = root / "v3/web", {}
            plain = self.release.web_unstamper(web)
            for path in web.rglob("*"):
                if path.is_file() and not path.is_symlink():
                    name = path.relative_to(web).as_posix()
                    files["v3/web/" + name] = self.one(plain(name, path.read_bytes()))
            self.served = (root.name, files)
        settings, folder = {}, self.checkout / "config/web"
        for path in folder.rglob("*"):
            if path.is_file() and not path.is_symlink():
                settings["v3/config/web/" + path.relative_to(folder).as_posix()] = path.read_bytes()
        return root.name, {**self.served[1], **settings}

    def draft(self, task):
        """The task with its page changes against its own base, and whether its other changes need a back end."""
        tree = Path(task["tree"])
        whole = os.stat(tree.parent).st_ino
        files, stats = self.folder(tree, self.trees.get(task["key"]))
        self.trees[task["key"]] = (files, stats)
        others = {"v3/" + path for path in task["others"] if back_end(path)}
        base = self.baseline(str(tree.parent / "baseline.tar"), others)
        changes = {path: (base.get(path), files.get(path)) for path in {*files, *base}
                   if path.startswith(ROOTS) and base.get(path) != files.get(path)}
        # An applied path that equals its base again (released meanwhile, or undone) needs nothing.
        needs = [path for path in sorted(others) if self.plain_file(tree.parent / path) != base.get(path)]
        if os.stat(tree.parent).st_ino != whole:
            raise OSError("draft replaced while it was read")
        return {**task, "changes": changes, "back_end": needs}

    @staticmethod
    def plain_file(path):
        try:
            return path.read_bytes() if path.is_file() and not path.is_symlink() else None
        except OSError:
            return None

    # ---- writing ----
    def write(self, view, release_id, files, release):
        """The view's merged pages as a new folder, or its current one when nothing changed. Returns the folder's name."""
        pages = self.release.stamp_web_assets({p: (0o644, data) for p, data in files.items() if p.startswith("v3/web/")})
        # Page settings are read live by the app, so only those a task changed are written.
        pages.update({p: (0o644, data) for p, data in files.items() if p.startswith("v3/config/web/") and release.get(p) != data})
        digests = {name.removeprefix("v3/"): hashlib.sha256(data).digest() for name, (_, data) in pages.items()}
        name, before = self.built.get(view, (None, {}))
        folder = self.out / view
        if name and before == digests and (folder / name).is_dir():
            return name
        fresh = "%x" % time.time_ns()
        temporary = folder / (fresh + ".new")
        try:
            for path, digest in digests.items():
                target = temporary / path
                target.parent.mkdir(parents=True, exist_ok=True)
                if name and before.get(path) == digest:
                    try:
                        os.link(folder / name / path, target)
                        continue
                    except OSError:
                        pass
                target.write_bytes(pages["v3/" + path][1])
                target.chmod(0o644)
            for made in (self.out, folder, temporary, *(p for p in temporary.rglob("*") if p.is_dir())):
                made.chmod(0o755)  # the app reads as another user, whatever this process's umask is
            os.rename(temporary, folder / fresh)
        except BaseException:
            shutil.rmtree(temporary, ignore_errors=True)
            raise
        self.built[view] = (fresh, digests)
        return fresh

    def tidy(self, views):
        """Remove views nobody uses and copies older than the newest, once pages opened from them had time to load."""
        now = time.time()
        # The app serves what state.json names. This helper may be new, or its last copy failed: that one stays too.
        try:
            served = json.loads((self.out.parent / "state.json").read_text())["views"]
        except (OSError, ValueError, KeyError):
            served = {}
        for folder in self.out.iterdir() if self.out.is_dir() else ():
            kept = {self.built.get(folder.name, (None,))[0], (served.get(folder.name) or {}).get("build")} if folder.name in views else ()
            for copy in list(folder.iterdir()):
                if copy.name not in kept and now - copy.stat().st_mtime > KEEP_BUILD_SECONDS:
                    shutil.rmtree(copy, ignore_errors=True)
            if folder.name not in views:
                self.built.pop(folder.name, None)
                try:
                    folder.rmdir()
                except OSError:
                    pass

    def build(self, plan):
        """Answer one request of the broker: every view's merged copy, and what each task contributes."""
        release_id, release = self.release_files()
        tasks, rows = [], {}
        for task in plan["tasks"]:
            try:
                tasks.append(self.draft(task))
            except (OSError, tarfile.TarError) as error:
                # A draft being moved onto a new release is gone for a moment: the next look finds it again.
                rows[task["key"]] = {"error": "its draft could not be read (" + type(error).__name__ + ")"}
        for kept, keys in ((self.trees, {t["key"] for t in plan["tasks"]}),
                           (self.bases, {str(Path(t["tree"]).parent / "baseline.tar") for t in plan["tasks"]})):
            for key in set(kept) - keys:
                del kept[key]
        for task in tasks:
            rows[task["key"]] = {"files": sorted(p.removeprefix("v3/") for p in task["changes"]),
                                 "back_end": [p.removeprefix("v3/") for p in task["back_end"]][:20]}
        tasks = [task for task in tasks if task["changes"]]
        merged, views = {}, {}

        def merge(base, draft, current):
            key = tuple(hashlib.sha256(text).digest() for text in (base, draft, current))
            if key not in merged:
                found = self.release.merge_lines(*((0o644, text) for text in (base, draft, current)))
                merged[key] = None if found is None else found[1]
            return merged[key]

        try:
            for name, view in plan["views"].items():
                files, out, groups, misfits = combine(release, tasks, view, merge)
                views[name] = {"build": self.write(name, release_id, files, release), "left_out": out, "groups": groups,
                               "misfits": misfits}
        finally:
            # Also after a copy that failed (a full disk): old copies go, and so do contents nothing holds any more.
            self.tidy(set(plan["views"]))
            held = [files for files, _ in self.trees.values()] + [kept[1] for kept in self.bases.values()] + [self.served[1]]
            self.texts = {data: data for files in held for data in files.values()}
        return {"release": release_id, "tasks": rows, "views": views}


def helper_main(arguments):
    """Read one request per line, answer one line each; ends when the broker closes the pipe or dies."""
    os.nice(19)
    spec = importlib.util.spec_from_file_location("live_preview_release", Path(__file__).with_name("release.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    helper = Helper(module, *arguments)
    for line in sys.stdin.buffer:
        started, plan = time.monotonic(), json.loads(line)
        try:
            reply = {"ok": True, **helper.build(plan)}
        except Exception as error:  # noqa: BLE001 - one failed copy keeps the last good one and says why
            reply = {"ok": False, "error": type(error).__name__ + ": " + str(error)[:200]}
        reply.update(id=plan["id"], seconds=round(time.monotonic() - started, 3))
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()


# ---- broker side ----

def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


SESSION = re.compile(r"[0-9a-f]{64}")


def hashed(value):
    """How a pass is kept: never as itself."""
    return hashlib.sha256(value.encode()).hexdigest()


def view_of(user_id):
    return "admin-" + digest(user_id)[:16]


def task_view(key):
    return "task-" + key[:24]


class LivePreview:
    """The broker's half: who has the preview on, what goes into it, the helper process and state.json."""

    def __init__(self, broker, assets, rows, log=print, record=lambda *_: None, command=None):
        self.broker, self.assets, self.rows, self.log, self.record = broker, Path(assets), rows, log, record
        self.folder = self.assets / "live-preview"
        self.path = broker.work_dir / "live-preview.json"
        self.command = command or [sys.executable, "-I", "-B", str(Path(__file__).resolve()), "--helper", str(self.assets),
                                   str(broker.runner.source)]
        self.lock, self.wake, self.stopping = threading.RLock(), threading.Event(), False
        self.process, self.replies, self.sent = None, None, None
        self.result, self.done, self.seen, self.first, self.last = None, None, None, None, None
        self.failures, self.retry_at, self.error, self.built_at = 0, 0, None, None
        self.published, self.thread, self.passes, self.numbers, self.latest = (None, 0), None, {}, 0, []
        try:
            saved = json.loads(self.path.read_text())
        except (OSError, ValueError):
            saved = {}
        self.admins, self.views = dict(saved.get("admins") or {}), dict(saved.get("views") or {})
        try:
            # After a restart the last good copy goes on being served until the first new one is ready.
            self.carried = json.loads((self.folder / "state.json").read_text())["views"]
        except (OSError, ValueError, KeyError):
            self.carried = {}

    def save(self):
        temporary = self.path.with_suffix(".new")
        temporary.write_text(json.dumps({"admins": self.admins, "views": self.views}, sort_keys=True))
        os.replace(temporary, self.path)

    # ---- requests ----
    def admin(self, user_id):
        return self.admins.setdefault(user_id, {"on": False, "omit": [], "include": [], "picks": [], "versions": {}})

    def switch(self, user_id, on):
        with self.lock:
            self.admin(user_id)["on"] = on
            self.save()
        self.publish(time.time())  # off counts at once, also while the helper is busy or broken
        self.start()
        return self.view(user_id)

    def leave_out(self, user_id, key, out):
        """Uncheck or check one task for this administrator; checking one that needs a back end includes it anyway."""
        with self.lock:
            chosen = self.admin(user_id)
            for name in ("omit", "include"):
                chosen[name] = [other for other in chosen[name] if other != key]
            chosen["omit" if out else "include"].append(key)
            self.save()
        self.wake.set()
        return self.view(user_id)

    def pick(self, user_id, group, key):
        """Show this task's version in a conflict or version group, until a task of the group is released or abandoned."""
        with self.lock:
            view = ((self.result or {}).get("views") or {}).get(view_of(user_id)) or {}
            found = next((row for row in view.get("groups", ()) if row["id"] == group), None)
            if found is None or key not in found["members"]:
                raise ValueError("this group changed meanwhile; look at the Live preview list again")
            chosen, others = self.admin(user_id), [other for other in found["members"] if other != key]
            if found["kind"] == "versions":
                chosen["versions"][found["name"].casefold()] = {"winner": key, "over": others}
            else:
                chosen["picks"] = [pick for pick in chosen["picks"] if not (
                    pick["winner"] in found["members"] and set(pick["over"]) & set(found["members"]))]
                chosen["picks"].append({"winner": key, "over": others})
            self.save()
        self.wake.set()
        return self.view(user_id)

    def new_pass(self, key, now=None):
        """A pass for one task's own view: works once, within PASS_SECONDS, kept in memory only."""
        now = time.time() if now is None else now
        value = secrets.token_urlsafe(32)
        with self.lock:
            self.passes = {name: row for name, row in self.passes.items() if row["until"] > now}
            self.passes[hashed(value)] = {"key": key, "until": now + PASS_SECONDS}
        return {"pass": value, "expires_in": PASS_SECONDS}

    def redeem(self, value, session, now=None):
        """Use a pass up: the browser sign-in `session` (its SHA-256) now sees that task's own view."""
        now = time.time() if now is None else now
        with self.lock:
            row = self.passes.pop(hashed(value), None)
        if row is None or row["until"] <= now:
            raise ValueError("this preview link was used or has expired; ask for a new one")
        return self.open_view(row["key"], session, now)

    def open_view(self, key, session, now=None):
        """Show the browser sign-in `session` the release and this one task, instead of whatever it saw before."""
        now = time.time() if now is None else now
        row = next((row for row in self.rows() if row["key"] == key), None)
        if row is None:
            raise ValueError("this task has no draft to preview")
        if not SESSION.fullmatch(session):
            raise ValueError("session must be the SHA-256 of the browser's sign-in, in lower-case hex")
        with self.lock:
            self.views[session] = {"key": key, "until": now + VIEW_SECONDS}
            self.save()
        self.start()
        return {"view": task_view(key), "task_id": row["task_id"], "expires_in": VIEW_SECONDS}

    def close_view(self, session):
        """The browser sign-in goes back to what its account sees."""
        with self.lock:
            closed = self.views.pop(session, None) is not None
            if closed:
                self.save()
        if closed:
            self.publish(time.time())
        return {"closed": closed}

    def view(self, user_id):
        """What the Builds page shows this administrator."""
        rows = self.rows()
        with self.lock:
            chosen, result = self.admin(user_id), self.result or {}
            view = (result.get("views") or {}).get(view_of(user_id)) if chosen["on"] else None
            tasks = []
            for row in rows:
                known = (result.get("tasks") or {}).get(row["key"], {}) if view else {}
                if view and not known.get("files") and not known.get("error"):
                    continue  # no page edits (yet)
                why = (view or {}).get("left_out", {}).get(row["key"])
                tasks.append({**{name: value for name, value in row.items() if name not in ("tree", "token", "others", "on")},
                              **known, "shown": bool(view) and why is None and not known.get("error"), "left_out": why,
                              "misfits": [p.removeprefix("v3/") for p in (view or {}).get("misfits", {}).get(row["key"], ())]})
            return {"on": chosen["on"], "tasks": tasks, "groups": self.named(view, rows), "built_at": self.built_at if view else None,
                    "behind_since": self.behind() if chosen["on"] else None, "error": self.error if chosen["on"] else None,
                    "now": time.time()}

    @staticmethod
    def named(view, rows):
        """A view's groups with the tasks' names and versions beside their keys."""
        by_key = {row["key"]: row for row in rows}
        return [{**group, "files": [path.removeprefix("v3/") for path in group["files"]],
                 "members": [{"key": key, "task_id": by_key[key]["task_id"], "state": by_key[key]["state"],
                              "version": (by_key[key].get("alternative") or {}).get("version"), "shown": key == group["shown"]}
                             for key in group["members"] if key in by_key]}
                for group in (view or {}).get("groups", ())]

    @staticmethod
    def unfit(view, rows):
        """The files of a view that show the release because their draft no longer fits it, per task."""
        by_key = {row["key"]: row["task_id"] for row in rows}
        return [{"task_id": by_key[key], "files": [path.removeprefix("v3/") for path in paths]}
                for key, paths in view["misfits"].items() if key in by_key]

    # ---- the work ----
    def active(self, now):
        return any(row["on"] for row in self.admins.values()) or any(row["until"] > now for row in self.views.values())

    def forget(self, rows, now):
        """Drop choices about tasks that are gone (released or abandoned) and views that ended."""
        here, before = {row["key"] for row in rows}, digest([self.admins, self.views])
        for chosen in self.admins.values():
            for name in ("omit", "include"):
                chosen[name] = [key for key in chosen[name] if key in here]
            stands = lambda pick: here.issuperset([pick["winner"], *pick["over"]])
            chosen["picks"] = [pick for pick in chosen["picks"] if stands(pick)]
            chosen["versions"] = {name: pick for name, pick in chosen["versions"].items() if stands(pick)}
        self.views = {name: row for name, row in self.views.items() if row["until"] > now and row["key"] in here}
        if digest([self.admins, self.views]) != before:
            self.save()

    def plan(self, now):
        """What the helper has to build now: the tasks in line order and every view somebody looks at."""
        rows = self.rows()
        with self.lock:
            self.latest = rows
            self.forget(rows, now)
            views = {view_of(user): {"omit": row["omit"], "include": row["include"], "picks": row["picks"],
                                     "versions": {name: pick["winner"] for name, pick in row["versions"].items()}}
                     for user, row in self.admins.items() if row["on"]}
            views.update({task_view(row["key"]): {"only": row["key"]} for row in self.views.values()})
        wanted = ("key", "tree", "token", "others", "alternative", "on")
        return {"tasks": [{name: row.get(name) for name in wanted} for row in rows], "views": views,
                "release": os.path.basename(os.path.realpath(self.assets / "current"))}

    def behind(self):
        """Since when the published copy misses something, or None."""
        return self.first

    def tick(self, now=None):
        """One look: take the helper's answer, notice changes, hand over new work, publish. Returns seconds to wait."""
        now = time.time() if now is None else now
        with self.lock:
            if not self.active(now):
                self.halt()
                self.first = self.last = self.seen = self.done = self.error = self.result = None
                self.failures, self.retry_at, self.carried = 0, 0, {}
                self.publish(now)
                return 60
        self.take(now)
        plan = self.plan(now)
        with self.lock:
            mark = digest(plan)
            if mark != self.seen:
                self.seen, self.last = mark, now
                self.first = None if mark == self.done else self.first or now
            due = (now - self.last >= DEBOUNCE_SECONDS or now - self.first >= DEBOUNCE_LIMIT_SECONDS or self.result is None
                   ) if self.first is not None else now - (self.built_at or 0) >= SWEEP_SECONDS
            if self.sent is None and due and now >= self.retry_at:
                self.send(plan, mark, now)
            self.publish(now)
        return 1

    def send(self, plan, mark, now):
        try:
            if self.process is None or self.process.poll() is not None:
                quiet = ["ionice", "-c", "3"] if shutil.which("ionice") else []
                self.process = subprocess.Popen([*quiet, *self.command], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                                stderr=subprocess.DEVNULL)
                self.replies = queue.Queue()
                threading.Thread(target=self.read, args=(self.process, self.replies), name="live-preview-replies", daemon=True).start()
            self.numbers += 1
            self.process.stdin.write(json.dumps({"id": self.numbers, **plan}).encode() + b"\n")
            self.process.stdin.flush()
            self.sent = (self.numbers, mark, now)
        except BrokenPipeError:
            self.failed("the helper process ended", now)  # it started, but was gone before it read the request
        except OSError as error:
            self.failed("it could not be started (" + type(error).__name__ + ")", now)

    def read(self, process, replies):
        for line in process.stdout:
            replies.put(line)
            self.wake.set()
        replies.put(None)
        self.wake.set()

    def take(self, now):
        """Take the helper's answer to the last request, or notice that it died or hangs."""
        with self.lock:
            if self.sent is None:
                return
            number, mark, at = self.sent
            try:
                line = self.replies.get_nowait()
            except queue.Empty:
                if now - at > HELPER_LIMIT_SECONDS:
                    self.failed("one copy took over %d s" % HELPER_LIMIT_SECONDS, now)
                return
            reply = json.loads(line) if line else {"ok": False, "error": "the helper process ended"}
            if line and reply.get("id") != number:
                return
            if not reply["ok"]:
                self.failed(reply["error"], now)
                return
            self.sent, self.failures, self.error = None, 0, None
            self.result, self.built_at, self.done = reply, now, mark
            if self.seen == mark:
                self.first = None
            self.record("live_preview.build", reply["seconds"], 0, 0)

    def failed(self, why, now):
        """Keep the last good copy, end the helper and try again later, each time a little later."""
        self.halt()
        self.failures += 1
        self.retry_at, self.first = now + min(60, 5 * 2 ** (self.failures - 1)), self.first or now
        if self.error != why:
            self.log("live preview helper: " + why)
        self.error = why

    def halt(self):
        process, self.process, self.sent = self.process, None, None
        if process is not None:
            process.kill()
            process.wait()
            for pipe in (process.stdin, process.stdout):
                try:
                    pipe.close()
                except OSError:
                    pass

    def publish(self, now):
        """Write state.json, the one file the app reads to know who sees which copy."""
        with self.lock:
            shown = {} if not self.active(now) else self.carried if self.result is None else {
                name: {"build": view["build"], "groups": self.named(view, self.latest),
                       "misfits": self.unfit(view, self.latest)} for name, view in self.result["views"].items()}
            value = {"schema": 1, "built_at": self.built_at, "behind_since": self.behind(), "views": shown,
                     "admins": {user: view_of(user) for user, row in self.admins.items() if row["on"]},
                     "sessions": {session: {"view": task_view(row["key"]), "until": round(row["until"])}
                                  for session, row in self.views.items() if row["until"] > now}}
            mark = digest({**value, "built_at": None})
            if self.published[0] == mark and (now - self.published[1] < HEARTBEAT_SECONDS or not self.active(now)):
                return
            try:
                self.folder.mkdir(exist_ok=True)
                self.folder.chmod(0o755)
                temporary = self.folder / "state.new"
                temporary.write_text(json.dumps({**value, "checked_at": round(now)}, sort_keys=True))
                temporary.chmod(0o644)
                os.replace(temporary, self.folder / "state.json")
                self.published = (mark, now)
            except OSError as error:
                self.log("live preview state not written: " + type(error).__name__)

    # ---- the thread ----
    def start(self):
        """Look now, and keep looking while somebody has the preview on."""
        with self.lock:
            self.wake.set()
            if self.stopping or (self.thread is not None and self.thread.is_alive()):
                return
            self.thread = threading.Thread(target=self.watch, name="live-preview", daemon=True)
            self.thread.start()

    def watch(self):
        while not self.stopping:
            self.wake.clear()
            try:
                wait = self.tick()
            except Exception as error:  # noqa: BLE001 - a view only; the broker goes on
                self.log("live preview: " + type(error).__name__ + ": " + str(error)[:200])
                wait = 10
            self.wake.wait(wait)
            if not self.stopping and wait == 1:
                time.sleep(0.2)  # several wakes in a row are one look

    def stop(self):
        self.stopping = True
        self.wake.set()
        if self.thread is not None and self.thread is not threading.current_thread():
            self.thread.join(5)
        with self.lock:
            self.halt()


ALTERNATIVE = re.compile(r"[^\x00-\x1f]{1,80}")


def alternative(of, version):
    """The checked label of a task that is one of several versions ("version B of the chat header"), or None."""
    if of is None and version is None:
        return None
    if not all(isinstance(text, str) and ALTERNATIVE.fullmatch(text.strip()) for text in (of, version)) or len(version.strip()) > 20:
        raise ValueError("alternative_of (what the versions are of, 1-80 characters, the same text on each version's task) and "
                         "version (this task's version, e.g. B, 1-20 characters) go together")
    return {"of": " ".join(of.split()), "version": version.strip()}


if __name__ == "__main__" and sys.argv[1:2] == ["--helper"]:
    helper_main(sys.argv[2:])
