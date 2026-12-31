"""Overlap brief and wake (build-service/README.md "Overlap brief and wake", broker task task-overlap-brief):
which other open tasks meet a task's work, and the waking note when one of them releases."""
import time
import unittest
from types import SimpleNamespace

import test_admin_build as fixtures

host = fixtures.host
ownership = host.scheduler_module.ownership


def other(task, paths, purpose=None):
    return {"task": task, "session": "s-" + task, "paths": paths, **({"purpose": purpose} if purpose else {})}


GRAPH = ({"crates/modules/a": "module:backend:a", "crates/modules/b": "module:backend:b",
          "crates/modules/c": "module:backend:c"},
         {"crates/modules/a": {"crates/modules/b"}, "crates/modules/b": set(), "crates/modules/c": set()})


class TaskOverlapTests(unittest.TestCase):
    def test_same_file(self):
        found = ownership.task_overlaps({"web/app.js"}, [other("t1", ["web/app.js"], "fix the menu")])
        self.assertEqual(found[0]["task"], "t1")
        self.assertEqual(found[0]["reasons"], ["same file: web/app.js"])
        self.assertEqual(found[0]["purpose"], "fix the menu")

    def test_import(self):
        texts = {"web/pages/a.js": "import { menu } from '../shared/menu.js';\n"}
        found = ownership.task_overlaps({"web/pages/a.js"}, [other("t1", ["web/shared/menu.js"])], read=texts.get)
        self.assertEqual(found[0]["reasons"], ["web/pages/a.js imports web/shared/menu.js"])
        # The other side's import counts too.
        found = ownership.task_overlaps({"web/shared/menu.js"}, [other("t1", ["web/pages/a.js"])], read=texts.get)
        self.assertEqual(found[0]["reasons"], ["web/pages/a.js imports web/shared/menu.js"])

    def test_cargo_dependency(self):
        found = ownership.task_overlaps({"crates/modules/a/src/lib.rs"}, [other("t1", ["crates/modules/b/src/x.rs"])], GRAPH)
        self.assertEqual(found[0]["reasons"], ["crate crates/modules/a depends on crates/modules/b"])
        found = ownership.task_overlaps({"crates/modules/b/src/x.rs"}, [other("t1", ["crates/modules/a/src/lib.rs"])], GRAPH)
        self.assertEqual(found[0]["reasons"], ["crate crates/modules/a depends on crates/modules/b"])

    def test_none(self):
        self.assertEqual(ownership.task_overlaps({"crates/modules/a/src/lib.rs"},
                                                 [other("t1", ["crates/modules/c/src/x.rs"]), other("t2", ["web/x.js"])],
                                                 GRAPH, read=lambda p: None), [])
        # Docs merge as text and never overlap.
        self.assertEqual(ownership.task_overlaps({"docs/a.md"}, [other("t1", ["docs/a.md"])]), [])

    def test_bounded(self):
        many = [other(f"t{n}", [f"web/{m}.js" for m in range(9)]) for n in range(8)]
        found = ownership.task_overlaps({f"web/{m}.js" for m in range(9)}, many)
        self.assertEqual(len(found), ownership.OVERLAP_TASKS)
        self.assertLessEqual(len(found[0]["reasons"]), ownership.OVERLAP_LINES)
        self.assertIn("(+5 more)", found[0]["reasons"][0])


class FakeStore:
    def __init__(self, rows):
        self.rows = rows

    def get(self, key):
        if key not in self.rows:
            raise ValueError("Logical task not found")
        return self.rows[key]


def row(state, paths=(), evidence=None):
    return {"state": state, "scopes": ["path:" + p for p in paths], "requested": [], "evidence": evidence or {}}


class WakeTests(unittest.TestCase):
    def broker(self, rows, work, jobs):
        notes, self.quiet = [], []
        broker = SimpleNamespace(work=work, jobs=jobs, runner=SimpleNamespace(source="/nonexistent"),
                                 scheduler=SimpleNamespace(store=FakeStore(rows), session=lambda key: "s-" + key),
                                 _save=lambda job: None,
                                 _post_note=lambda task, text, passive=False: (notes.append((task, text)), self.quiet.append(passive)))
        for name in ("_task_paths", "overlap_brief", "overlap_wake_notes"):
            setattr(broker, name, getattr(host.Broker, name).__get__(broker))
        broker._overlap_since = 0
        return broker, notes

    def setup(self, released_state, finished_at):
        rows = {"ka": row(released_state, evidence={"deployment": {"commit": "c" * 40}}),
                "kb": row("owned", ["web/app.js"]), "kc": row("owned", ["web/other.js"])}
        work = {"ka": {"key": "ka", "task_id": "task-a", "status": "closed"},
                "kb": {"key": "kb", "task_id": "task-b", "status": "open", "purpose": "fix menu"},
                "kc": {"key": "kc", "task_id": "task-c", "status": "open"}}
        jobs = {"j1": {"job_id": "j1" * 8, "status": "completed", "ownership_id": "ka", "task_id": "task-a",
                       "operation": "ui_deploy", "changed_paths": ["v3/web/app.js"], "finished_at": finished_at}}
        return self.broker(rows, work, jobs)

    def test_wake_on_release(self):
        broker, notes = self.setup("complete", time.time() - 60)
        broker.overlap_wake_notes()
        self.assertEqual([task for task, _ in notes], ["task-b"])
        self.assertIn("commit " + "c" * 12, notes[0][1])
        self.assertIn("web/app.js", notes[0][1])
        broker.overlap_wake_notes()  # once per release
        self.assertEqual(len(notes), 1)

    def test_only_a_release_that_meets_the_own_code_wakes(self):
        # User, 12-31: a wake is for changing the draft; a crate that only depends on a landed one waits for the next check.
        for reasons, quiet in ((["crate a depends on b"], True), (["crate a depends on b", "same crate a"], False),
                               (["same file: web/app.js"], False), (["web/x.js imports web/app.js"], False)):
            broker, notes = self.setup("complete", time.time() - 60)
            broker.overlap_brief = lambda *a, **k: [{"task": "task-b", "reasons": reasons}]
            broker.overlap_wake_notes()
            self.assertEqual((len(notes), self.quiet), (1, [quiet]), reasons)

    def test_no_wake_before_release(self):
        broker, notes = self.setup("validating", time.time() - 60)
        broker.overlap_wake_notes()
        self.assertEqual(notes, [])
        # A release whose claims stay held still wakes after 30 minutes.
        broker.jobs["j1"]["finished_at"] = time.time() - 1900
        broker.overlap_wake_notes()
        self.assertEqual([task for task, _ in notes], ["task-b"])

    def test_no_burst_and_no_wake_for_later_tasks(self):
        broker, notes = self.setup("complete", time.time() - 60)
        broker._overlap_since = time.time()  # the release finished before this broker started
        broker.overlap_wake_notes()
        self.assertEqual(notes, [])
        broker, notes = self.setup("complete", time.time() - 60)
        broker.work["kb"]["created_at"] = time.time()  # begun after the release, on the new source
        broker.overlap_wake_notes()
        self.assertEqual(notes, [])

    def test_wake_reaches_every_overlapping_task(self):
        broker, notes = self.setup("complete", time.time() - 60)
        for n in range(7):
            broker.scheduler.store.rows[f"k{n}"] = row("owned", ["web/app.js"])
            broker.work[f"k{n}"] = {"key": f"k{n}", "task_id": f"task-{n}", "status": "open"}
        broker.overlap_wake_notes()
        self.assertEqual(len(notes), 8)

    def test_closed_tasks_not_counted(self):
        broker, notes = self.setup("complete", time.time() - 60)
        broker.work["kb"]["status"] = "closed"
        broker.overlap_wake_notes()
        self.assertEqual(notes, [])


class HandlerTests(unittest.TestCase):
    """begin and apply through the broker's own handler (fixtures.BuildTests' broker)."""
    setUp = fixtures.BuildTests.setUp
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def begin(self, task, **extra):
        return self.call("v3_build_work", {"action": "begin", "task_id": task, "summary": "S " + task,
                                           "mode": "isolated", **extra})

    def edit(self, task, begun, request, path="ui/main-panel/shared/page.css"):
        prepared = self.call("v3_source_prepare", {"task_id": task, "files": [{"path": path, "content": request + "\n"}],
                                                   "expected_inputs_sha256": begun["workspace_inputs_sha256"]})
        return self.call("v3_source_apply_prepared", {"task_id": task, "request_id": request,
                                                      "prepared_id": prepared["prepared_id"],
                                                      "expected_inputs_sha256": begun["workspace_inputs_sha256"]})

    def item(self, task):
        return next(i for i in self.broker.work.values() if i["task_id"] == task)

    def test_purpose_stored_updated_refused_and_cleared(self):
        self.begin("task-one", purpose="fix the menu")
        self.assertEqual(self.item("task-one")["purpose"], "fix the menu")
        self.begin("task-one", purpose="fix the menu and the footer")
        self.assertEqual(self.item("task-one")["purpose"], "fix the menu and the footer")
        for bad in ("", "x" * 4001):
            with self.assertRaisesRegex(ValueError, "purpose takes 1 to 4000"):
                self.begin("task-two", purpose=bad)
        with self.assertRaisesRegex(ValueError, "unsupported work argument: purpose"):
            self.call("v3_build_work", {"action": "preflight", "task_id": "task-one", "purpose": "x"})
        self.call("v3_build_work", {"action": "abandon", "task_id": "task-one"})
        self.assertNotIn("purpose", self.item("task-one"))

    def test_in_app_begin_takes_purpose(self):
        self.call("build_work", {"action": "begin", "task_id": "task-app", "summary": "S", "purpose": "the user's words"})
        self.assertEqual(self.item("task-app")["purpose"], "the user's words")
        with self.assertRaisesRegex(ValueError, "unsupported build_work argument for action status: purpose"):
            self.call("build_work", {"action": "status", "task_id": "task-app", "purpose": "x"})

    def test_brief_on_begin_and_first_apply_only(self):
        one = self.begin("task-one", purpose="fix the menu")
        self.assertNotIn("overlaps", self.edit("task-one", one, "one-apply-1"))
        two = self.begin("task-two", paths=["ui/main-panel/shared/page.css"])
        self.assertEqual(two["overlaps"][0]["task"], "task-one")
        self.assertEqual(two["overlaps"][0]["purpose"], "fix the menu")
        self.assertNotIn("overlaps", self.begin("task-three", paths=["ui/main-panel/other/page.css"]))
        first = self.edit("task-two", two, "two-apply-1")
        self.assertEqual(first["overlaps"][0]["reasons"], ["same file: ui/main-panel/shared/page.css"])
        again = self.edit("task-two", self.begin("task-two", paths=["ui/main-panel/shared/page.css"]),
                          "two-apply-2", path="ui/main-panel/shared/more.css")
        self.assertNotIn("overlaps", again)

    def test_open_docs_issues_are_named_on_begin_first_apply_and_preflight(self):
        rows = [{"entry": n, "page": "docs/a.md", "task": "", "detail": "wrong limit"} for n in range(1, 8)]
        with unittest.mock.patch.object(self.broker.audit, "docs_issues", return_value=rows) as found:
            begun = self.begin("task-docs", paths=["ui/main-panel/shared/page.css"])
            self.assertEqual((len(begun["docs_issues"]["issues"]), begun["docs_issues"]["more"]), (5, 2))
            self.assertIn("only if your change touches that part", begun["docs_issues"]["advice"])
            self.assertIn("docs_issues", self.edit("task-docs", begun, "docs-apply-1"))
            self.assertIn("docs_issues", self.call("v3_build_work", {"action": "preflight", "task_id": "task-docs"}))
            found.side_effect = OSError("no page")
            self.assertNotIn("docs_issues", self.begin("task-more", paths=["ui/main-panel/shared/page.css"]))


if __name__ == "__main__":
    unittest.main()
