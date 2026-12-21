"""Record retention (retention.py) on a real SQLite file and a real request folder (12-21, F3)."""
import importlib.util, json, os, sqlite3, tarfile, tempfile, threading, time, types, unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "build-service"
def load(name):
    spec = importlib.util.spec_from_file_location("retention_test_" + name, ROOT / (name + ".py"))
    module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module); return module
retention = load("retention"); ownership = load("ownership")
NOW = 2_000_000_000.0; OLD = NOW - 30 * 86400; NEW = NOW - 86400


class RetentionTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(); root = Path(self.tmp.name)
        self.jobs = root / "build-jobs"; coordination = self.jobs / "coordination"
        self.db = coordination / "ownership.sqlite"; self.journal = coordination / "scheduler-requests"
        self.backup = coordination / "retention-backup"
        self.journal.mkdir(parents=True)
        ownership.Ownership(self.db)  # the real schema
        self.ids = {name: (name[0] * 64) for name in ("open", "done", "failed", "pending", "young")}
        with sqlite3.connect(self.db) as db:
            for name, key in self.ids.items():
                state = "owned" if name == "open" else "complete"
                db.execute("INSERT INTO tasks VALUES(?,?,?,?,?,?,?,?,?,?,?,?)", (key, "o", name, state, 1, 1, 0, OLD, OLD, "[]", "[]", "{}"))
                at = NEW if name == "young" else OLD
                for n in range(3):
                    db.execute("INSERT INTO receipts VALUES(?,?,?)", (f"{name}-{n}", "d", json.dumps({"id": key, "heartbeat": at})))
                    db.execute("INSERT INTO events(task,at,event)VALUES(?,?,?)", (key, at, "{}"))
            db.execute("INSERT INTO receipts VALUES(?,?,?)", ("unreadable", "d", "{}"))
        (self.jobs / "job-failed.json").write_text(json.dumps({"status": "failed", "ownership_id": self.ids["failed"]}))
        for name, key in self.ids.items():
            for n, state in enumerate(("done", "pending" if name == "pending" else "done")):
                path = self.journal / f"{name}-{n}.json"
                path.write_text(json.dumps({"state": state, "task_key": key, "request_id": f"{name}-{n}"}))
                at = NEW if name == "young" else OLD; os.utime(path, (at, at))
    def tearDown(self):self.tmp.cleanup()
    def plan(self):return retention.plan(self.db, self.journal, self.jobs, 14, now=NOW)
    def remaining(self):
        with sqlite3.connect(self.db) as db:
            receipts = {r for (r,) in db.execute("SELECT id FROM receipts")}
            events = {t for (t,) in db.execute("SELECT task FROM events")}
        return receipts, events, {p.name for p in self.journal.glob("*.json")}

    def test_dry_run_counts_every_category_and_deletes_nothing(self):
        before = self.remaining(); result = self.plan()
        self.assertEqual(self.remaining(), before)
        r = result["counts"]["receipts"]
        self.assertEqual((r["kept_open"], r["kept_failed_or_uncertain"], r["kept_pending"], r["kept_recent"], r["kept_unreadable"], r["to_trim"]),
                         (3, 3, 3, 3, 1, 3))
        f = result["counts"]["request_files"]
        self.assertEqual((f["kept_pending"], f["to_trim"]), (2, 2))  # the pending record, its task's done record; done-0/1 trimmed

    def test_only_finished_old_records_go_and_the_first_run_backs_up(self):
        done = retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW)
        receipts, events, files = self.remaining()
        self.assertFalse({r for r in receipts if r.startswith("done-")})
        for name in ("open", "failed", "pending", "young"):
            self.assertTrue({f"{name}-0", f"{name}-1", f"{name}-2"} <= receipts, name)
            self.assertIn(self.ids[name], events)
        self.assertNotIn(self.ids["done"], events)
        self.assertEqual(files, {f"{n}-{i}.json" for n in ("open", "failed", "pending", "young") for i in (0, 1)})
        self.assertEqual((done["receipts"], done["events"], done["request_files"]), (3, 3, 2))
        # First run: a consistent database copy and the removed request files.
        folder = Path(done["backup"])
        with sqlite3.connect(folder / "ownership.sqlite") as db:self.assertEqual(db.execute("SELECT count(*) FROM receipts WHERE id LIKE 'done-%'").fetchone()[0], 3)
        with tarfile.open(folder / "scheduler-requests.tar.gz") as tar:self.assertEqual(sorted(tar.getnames()), ["done-0.json", "done-1.json"])
        self.assertEqual(oct(os.stat(folder / "ownership.sqlite").st_mode & 0o777), "0o600")
        again = retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW)
        self.assertIsNone(again["backup"])

    def test_a_run_stopped_between_batches_leaves_a_consistent_state_and_the_next_run_finishes(self):
        class StopAfter:
            def __init__(self, n):self.n = n
            def is_set(self):self.n -= 1;return self.n < 0
        first = retention.apply(self.plan(), self.db, self.journal, self.backup, batch=1, pause=0, stop=StopAfter(1), now=NOW)
        self.assertTrue(first["stopped"]); self.assertEqual(first["receipts"], 1)
        with sqlite3.connect(self.db) as db:self.assertEqual(db.execute("PRAGMA integrity_check").fetchone()[0], "ok")
        second = retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW)
        self.assertFalse(second["stopped"])
        receipts, _, files = self.remaining()
        self.assertFalse({r for r in receipts if r.startswith("done-")}); self.assertNotIn("done-0.json", files)

    def test_a_record_that_became_pending_after_the_plan_is_not_removed(self):
        result = self.plan()
        (self.journal / "done-0.json").write_text(json.dumps({"state": "pending", "task_key": self.ids["done"], "request_id": "done-0"}))
        retention.apply(result, self.db, self.journal, self.backup, pause=0, now=NOW)
        self.assertIn("done-0.json", self.remaining()[2])

    def test_old_backups_are_removed_after_14_days(self):
        folder = Path(retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW)["backup"])
        retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW + 13 * 86400)
        self.assertTrue(folder.exists())
        retention.apply(self.plan(), self.db, self.journal, self.backup, pause=0, now=NOW + 15 * 86400)
        self.assertFalse(folder.exists())


class SchedulerHookTests(unittest.TestCase):
    """The housekeeping hook starts at most one daily run and never when retention_days is 0."""
    def setUp(self):
        spec = importlib.util.spec_from_file_location("retention_test_scheduler", ROOT / "scheduler.py")
        self.scheduler = importlib.util.module_from_spec(spec); spec.loader.exec_module(self.scheduler)
    def fake(self, days):
        ran = []
        s = types.SimpleNamespace(retention_days=days, retention_last=0., retention_thread=None, run_retention=lambda: ran.append(1))
        return s, ran
    def test_off_by_default_and_daily_when_on(self):
        hook = self.scheduler.Scheduler.maybe_retention
        off, ran = self.fake(0); self.assertIsNone(hook(off, now=NOW)); self.assertEqual(ran, [])
        on, ran = self.fake(14); thread = hook(on, now=NOW); thread.join(5); self.assertEqual(ran, [1])
        self.assertIsNone(hook(on, now=NOW + 3600))  # once a day
        thread = hook(on, now=NOW + 86400 + 1); thread.join(5); self.assertEqual(ran, [1, 1])


if __name__ == "__main__":unittest.main()


class FirstInstallTests(unittest.TestCase):
    """12-21: release cc2b8b55 crashed at every start: the running installer's file list did not copy the new
    retention.py, and scheduler.py imported it at load time."""
    def test_the_scheduler_loads_without_the_module_and_retention_waits(self):
        import importlib.util, shutil, tempfile
        root = Path(__file__).resolve().parents[1] / "build-service"
        folder = Path(tempfile.mkdtemp()); self.addCleanup(shutil.rmtree, folder)
        for path in root.glob("*.py"):
            if path.name != "retention.py": shutil.copy(path, folder / path.name)
        for path in root.glob("*.json"): shutil.copy(path, folder / path.name)
        spec = importlib.util.spec_from_file_location("scheduler_first_install", folder / "scheduler.py")
        module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
        self.assertIsNone(module.retention)
        fake = types.SimpleNamespace(retention_days=7, retention_last=0, retention_thread=None)
        self.assertIsNone(module.Scheduler.maybe_retention(fake, now=10**9))
    def test_the_installer_copies_the_module(self):
        install = (Path(__file__).resolve().parents[1] / "build-service/install.py").read_text()
        self.assertIn('"retention.py"', install)
