"""Broker record retention: trim the ownership receipts, ownership events and scheduler request records of
finished tasks after scheduler.retention_days (0 = off, the default).

Readers of these records, and why nothing they need is trimmed (12-21 audit):
- ownership receipts: Ownership.mutate/receipt replay a request ID (client retries within minutes); the
  scheduler's acquisition/release/continuation recovery and host.py release/successor/transfer recovery read
  the receipts of OPEN tasks or of PENDING journal records; both are kept.
- ownership events: only Ownership.trim_registry (each task's last activity, for finished-task forgetting).
  Trimming a finished task's old events only lets that task be forgotten sooner, which is the same outcome.
- scheduler-requests/*.json: pending()/JOURNAL_INDEX fence on PENDING records (never trimmed); handle() and the
  recovery paths look a request ID up for retries and recovery of open tasks; journal_path namespaces
  (release-, successor-, failed-image-retry, dependency-cache, ui-test-runtime) are matched by their task_key.
- No app page, buildctl subcommand, artifact prune or docker retention reads receipts, events or request files
  (docker_retention reads only the tasks table, read-only); job receipts build-jobs/*.json are never touched.

Kept: everything of a task that is not complete/abandoned; everything of a task tied to a job whose receipt is
uncertain, failed, interrupted or needs_decision; every pending request record (and its task); every record
younger than the retention age; anything whose task or age cannot be read. Trimmed: the rest.
Run: on the broker's housekeeping thread at most once a day, outside the broker lock, in short batches.
The first run backs up ownership.sqlite (SQLite backup API) and the request files it removes under
coordination/retention-backup/<date>/; backups older than 14 days are removed by later runs.
Dry run (read-only, prints the counts per category):
  WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B build-service/retention.py --days 14
"""
import argparse, contextlib, json, os, sqlite3, tarfile, time
from pathlib import Path

KEEP_JOB_STATES = {"uncertain", "failed", "interrupted", "needs_decision"}
FINISHED = {"complete", "abandoned"}
BACKUP_DAYS = 14


def _time(value):
    """The time a receipt result was written: its task's heartbeat (or created) time, else None."""
    for d in (value, value.get("task") if isinstance(value, dict) else None):
        if isinstance(d, dict):
            for key in ("heartbeat", "created"):
                if isinstance(d.get(key), (int, float)) and not isinstance(d.get(key), bool):return float(d[key])
    return None


def _task(value):
    """The task ID a receipt result belongs to, else None."""
    for d in (value, value.get("task") if isinstance(value, dict) else None):
        if isinstance(d, dict) and isinstance(d.get("id"), str) and len(d["id"]) == 64:return d["id"]
    return None


def plan(db_path, journal, jobs_dir, days, now=None):
    """What a run would keep and trim, read-only. Returns counts per category and the IDs/paths to trim."""
    now = time.time() if now is None else now
    cutoff = now - days * 86400
    if not Path(db_path).is_file():raise FileNotFoundError("No ownership database at %s (set WEBAGENT_BUILD_CONFIG or --state-root)" % db_path)
    with contextlib.closing(sqlite3.connect(Path(db_path).resolve().as_uri() + "?mode=ro", uri=True, timeout=5)) as db:
        states = dict(db.execute("SELECT id,state FROM tasks").fetchall())
        receipts = db.execute("SELECT id,result FROM receipts").fetchall()
        events = db.execute("SELECT seq,task,at FROM events").fetchall()
    held = {t for t, s in states.items() if s not in FINISHED}
    failed = set()
    for p in Path(jobs_dir).glob("*.json"):
        try:j = json.loads(p.read_text())
        except (OSError, ValueError):continue
        if isinstance(j, dict) and j.get("status") in KEEP_JOB_STATES and j.get("ownership_id"):failed.add(j["ownership_id"])
    files, pending = [], set()
    folder = Path(journal)
    for entry in (os.scandir(folder) if folder.is_dir() else []):
        if not entry.name.endswith(".json"):continue
        try:record = json.loads(Path(entry.path).read_text());age = entry.stat().st_mtime
        except (OSError, ValueError):continue
        files.append((entry.path, record, age))
        if record.get("state") == "pending" and isinstance(record.get("task_key"), str):pending.add(record["task_key"])
    counts = {k: {"kept_open": 0, "kept_failed_or_uncertain": 0, "kept_pending": 0, "kept_recent": 0, "kept_unreadable": 0, "to_trim": 0}
              for k in ("receipts", "events", "request_files")}
    trim = {"receipts": [], "events": [], "request_files": []}

    def judge(kind, task, at, ident, is_pending=False):
        """One record's category; trimmed only when every keep rule passes."""
        c = counts[kind]
        if is_pending:c["kept_pending"] += 1
        elif task is None or at is None:c["kept_unreadable"] += 1
        elif task in held:c["kept_open"] += 1
        elif task in failed:c["kept_failed_or_uncertain"] += 1
        elif task in pending:c["kept_pending"] += 1
        elif at >= cutoff:c["kept_recent"] += 1
        else:c["to_trim"] += 1;trim[kind].append(ident)
    for rid, result in receipts:
        try:value = json.loads(result)
        except ValueError:value = None
        judge("receipts", _task(value), _time(value), rid)
    for seq, task, at in events:judge("events", task, at, seq)
    for path, record, age in files:
        judge("request_files", record.get("task_key"), age, path, record.get("state") == "pending")
    return {"days": days, "cutoff": cutoff, "counts": counts, "trim": trim}


def _backup(db_path, paths, backup_root, now):
    """First run only: a consistent copy of the database and an archive of the request files to be removed."""
    folder = Path(backup_root) / time.strftime("%Y%m%d-%H%M%S", time.localtime(now))
    folder.mkdir(parents=True, mode=0o700, exist_ok=False)
    with contextlib.closing(sqlite3.connect(db_path, timeout=5)) as src, contextlib.closing(sqlite3.connect(folder / "ownership.sqlite")) as dst:
        src.backup(dst)
    os.chmod(folder / "ownership.sqlite", 0o600)
    with tarfile.open(folder / "scheduler-requests.tar.gz", "w:gz") as tar:
        for p in paths:tar.add(p, arcname=Path(p).name)
    os.chmod(folder / "scheduler-requests.tar.gz", 0o600)
    return folder


def _prune_backups(backup_root, now):
    """Remove backups made more than BACKUP_DAYS ago, aged by the date in their folder name."""
    for folder in (Path(backup_root).iterdir() if Path(backup_root).is_dir() else []):
        try:made = time.mktime(time.strptime(folder.name, "%Y%m%d-%H%M%S"))
        except ValueError:continue
        if folder.is_dir() and not folder.is_symlink() and made < now - BACKUP_DAYS * 86400:
            for p in folder.iterdir():p.unlink()
            folder.rmdir()


def apply(result, db_path, journal, backup_root, batch=2000, files_batch=1000, pause=0.5, stop=None, now=None, forget=None):
    """Trim what plan() listed, in short transactions; a stop between batches leaves a consistent state and the
    next run continues. Returns the numbers removed and the backup folder of a first run."""
    now = time.time() if now is None else now
    root = Path(backup_root);root.mkdir(parents=True, mode=0o700, exist_ok=True)
    marker = root / "first-run-done";backup = None
    if not marker.exists():
        backup = _backup(db_path, result["trim"]["request_files"], root, now);marker.write_text(str(backup))
    _prune_backups(root, now)
    done = {"receipts": 0, "events": 0, "request_files": 0}
    stopped = lambda: stop is not None and stop.is_set()
    for kind, sql in (("receipts", "DELETE FROM receipts WHERE id=?"), ("events", "DELETE FROM events WHERE seq=?")):
        ids = result["trim"][kind]
        for start in range(0, len(ids), batch):
            if stopped():return {**done, "stopped": True, "backup": str(backup) if backup else None}
            with contextlib.closing(sqlite3.connect(db_path, timeout=5)) as db:
                db.execute("PRAGMA busy_timeout=5000");db.execute("BEGIN IMMEDIATE")
                db.executemany(sql, [(i,) for i in ids[start:start + batch]]);db.commit()
            done[kind] += len(ids[start:start + batch]);time.sleep(pause)
    paths = result["trim"]["request_files"]
    for start in range(0, len(paths), files_batch):
        if stopped():return {**done, "stopped": True, "backup": str(backup) if backup else None}
        for p in paths[start:start + files_batch]:
            # Only a record still unchanged and not pending is removed (it may have been rewritten since plan()).
            try:
                if json.loads(Path(p).read_text()).get("state") == "pending":continue
                os.unlink(p);done["request_files"] += 1
                if forget:forget(p)
            except (OSError, ValueError):continue
        fd = os.open(journal, os.O_RDONLY | os.O_DIRECTORY)
        try:os.fsync(fd)
        finally:os.close(fd)
        time.sleep(pause)
    return {**done, "stopped": False, "backup": str(backup) if backup else None}


def main():
    """Read-only dry run on the live data: the counts per category, nothing deleted."""
    parser = argparse.ArgumentParser(description="Broker record retention dry run (read-only)")
    parser.add_argument("--days", type=int, default=14)
    parser.add_argument("--state-root", default=None, help="build-jobs folder (default: from the broker config)")
    args = parser.parse_args()
    root = args.state_root
    if root is None:
        import importlib.util
        spec = importlib.util.spec_from_file_location("retention_config", Path(__file__).with_name("config.py"))
        cfg = importlib.util.module_from_spec(spec);spec.loader.exec_module(cfg);root = cfg.load()["state_root"]
    root = Path(root);coordination = root / "coordination"
    result = plan(coordination / "ownership.sqlite", coordination / "scheduler-requests", root, args.days)
    print(json.dumps({"days": args.days, "counts": result["counts"]}, indent=1))


if __name__ == "__main__":
    main()
