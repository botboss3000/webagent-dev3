"""The Builds page answer: which jobs it carries, the older-releases index, the trimmed resource and Steward
blocks, check names on job rows, and finished jobs' progress reads served before the broker lock."""
import threading
import time
import unittest
import uuid

import test_admin_build as fixtures

host = fixtures.host
DASHBOARD = {"user_id": "admin", "administrator": True, "session_id": host.ADMIN_WORKSPACE,
             "access_fingerprint": "a" * 64}


def job(task, status, created, operation="build_deploy", **extra):
    return {"job_id": str(uuid.uuid4()), "task_id": task, "status": status, "created_at": created,
            "operation": operation, **extra}


class SelectionTests(unittest.TestCase):
    def pick(self, jobs, open_tasks=()):
        ordered = sorted(jobs, key=lambda row: row["created_at"], reverse=True)
        chosen, older = host.dashboard_selection(ordered, set(open_tasks), lambda row: row.get("task_id"))
        return [row["task_id"] + ":" + row["status"] for row in chosen], [row["task_id"] for row in older]

    def test_live_jobs_their_tasks_jobs_and_three_recent_releases(self):
        jobs = [job("live", "running", 100), job("live", "completed", 90, "check"), job("live", "failed", 80, "check"),
                job("r1", "completed", 70), job("r2", "failed", 60), job("chk", "completed", 65, "check"),
                job("r3", "completed", 50), job("r4", "completed", 40), job("r5", "cancelled", 30)]
        chosen, older = self.pick(jobs)
        self.assertEqual(chosen, ["live:running", "live:completed", "live:failed", "r1:completed", "r2:failed", "r3:completed"])
        # A check alone is never a release; older releases go to the index.
        self.assertEqual(older, ["r4", "r5"])

    def test_a_live_tasks_jobs_are_capped_and_its_old_release_is_not_a_recent_one(self):
        jobs = [job("live", "queued", 1000)] + [job("live", "completed", 900 - i, "check") for i in range(15)]
        jobs.append(job("live", "failed", 10))
        chosen, older = self.pick(jobs)
        self.assertEqual(len(chosen), host.DASHBOARD_TASK_JOBS)
        self.assertEqual(older, [])

    def test_a_failed_release_with_a_live_retry_shows_once_on_its_task(self):
        retry = job("fix", "running", 100)
        failed = job("fix", "failed", 90)
        jobs = [retry, failed, job("r1", "completed", 80), job("r2", "completed", 70), job("r3", "completed", 60),
                job("r4", "completed", 50)]
        ordered = sorted(jobs, key=lambda row: row["created_at"], reverse=True)
        chosen, older = host.dashboard_selection(ordered, set(), lambda row: row.get("task_id"))
        ids = [row["job_id"] for row in chosen]
        # Once, with its task (for the card's Before release list), not among the recent releases or the index.
        self.assertEqual(ids.count(failed["job_id"]), 1)
        self.assertEqual([row["task_id"] for row in chosen], ["fix", "fix", "r1", "r2", "r3"])
        self.assertEqual([row["task_id"] for row in older], ["r4"])

    def test_each_open_task_without_a_live_job_brings_its_newest_job(self):
        jobs = [job("open", "completed", 50, "check"), job("open", "failed", 40, "check"), job("closed", "completed", 45, "check")]
        chosen, _ = self.pick(jobs, open_tasks={"open"})
        self.assertEqual(chosen, ["open:completed"])

    def test_older_index_is_bounded(self):
        jobs = [job("r%d" % i, "completed", 1000 - i) for i in range(50)]
        chosen, older = self.pick(jobs)
        self.assertEqual(len(chosen), host.DASHBOARD_RECENT_RELEASES)
        self.assertEqual(len(older), host.DASHBOARD_OLDER_INDEX)


class BlockTests(unittest.TestCase):
    def test_index_row_keeps_identity_times_names_and_the_first_reason_line(self):
        row = host.dashboard_index_row({"job_id": "j", "task_id": "t", "status": "failed", "operation": "ui_deploy",
                                        "created_at": 1, "finished_at": 2, "summary": "S", "session_name": "Chat",
                                        "reason": "\n  UI tests failed twice: a.mjs\nstack line", "log": "LOG TEXT"})
        self.assertEqual(row["reason"], "UI tests failed twice: a.mjs")
        self.assertNotIn("log", row)
        self.assertEqual((row["job_id"], row["session_name"]), ("j", "Chat"))

    def test_resources_leave_phase_rows_out_but_count_them(self):
        value = host.dashboard_resources({"host": {"available": 1}, "reserve": 2, "phases": {"a": {}, "b": {}}, "profiles": {"x": 1}})
        self.assertEqual(value, {"host": {"available": 1}, "reserve": 2, "phase_count": 2})

    def test_steward_keeps_only_the_fields_the_card_shows(self):
        card = {"summary": {"open": 1}, "repeats": {"x": 2},
                "open": [{"id": 1, "rule": "stage_stalled", "title": "T", "key": "k" * 50, "detail": "d" * 100, "opened_at": "x"}],
                "recent_closed": [{"id": 2, "rule": "queued_idle", "cause": "c", "since": "x", "fix_task": "f"}]}
        value = host.dashboard_steward(card)
        self.assertEqual(value["open"], [{"id": 1, "rule": "stage_stalled", "title": "T"}])
        self.assertEqual(value["recent_closed"], [{"id": 2, "rule": "queued_idle", "cause": "c", "fix_task": "f"}])
        self.assertEqual((value["summary"], value["repeats"]), (card["summary"], card["repeats"]))
        self.assertIsNone(host.dashboard_steward(None))


class BrokerFixture(unittest.TestCase):
    """A broker from test_admin_build's fixture, read as the Builds page (ADMIN_WORKSPACE)."""
    def setUp(self):
        self.fixture = fixtures.BuildTests()
        self.fixture.setUp()
        self.broker = self.fixture.broker
        self.trusted = {**DASHBOARD, "lease_until": time.time() + 60}

    def tearDown(self):
        self.fixture.tearDown()

    def call(self, name, args=None):
        return self.fixture.call(name, args, trusted=self.trusted, workspace=self.trusted["session_id"])


class BrokerTests(BrokerFixture):
    def test_check_rows_name_their_kind_and_finished_rows_carry_no_log(self):
        check = job("t", "completed", time.time() - 50, "check", check_task="check", feature_profile="live",
                    test_filter="storage::", phase="finished", user_id="codex-local", workspace=self.fixture.workspace,
                    log="compile output", access_fingerprint="f" * 64)
        live = job("t", "running", time.time() - 10, phase="building_api", user_id="codex-local",
                   workspace=self.fixture.workspace, log="live output", access_fingerprint="f" * 64)
        self.broker.jobs[check["job_id"]] = check
        self.broker.jobs[live["job_id"]] = live
        self.broker._dashboard_cache = None
        rows = {row["job_id"]: row for row in self.call("v3_build_dashboard")["jobs"]}
        self.assertEqual((rows[check["job_id"]]["check_task"], rows[check["job_id"]]["feature_profile"],
                          rows[check["job_id"]]["test_filter"]), ("check", "live", True))
        self.assertNotIn("log", rows[check["job_id"]])
        self.assertIn("live output", rows[live["job_id"]]["log"])
        self.assertNotIn("check_task", rows[live["job_id"]])

    def test_a_combined_check_row_carries_its_parts_for_the_card(self):
        # README "Combined checks": one item per part on the card, without an extra read per check.
        parts = [{"part": "dependencies", "status": "passed", "seconds": 12},
                 {"part": "test:storage", "status": "failed", "seconds": 122, "failing_tests": ["t%d" % i for i in range(8)],
                  "reason": "panicked at storage\nmore"},
                 {"part": "compile:live", "status": "passed", "seconds": 107, "where": "sidekick", "tests_compiled": True}]
        check = job("t", "failed", time.time() - 50, "check", check_task="combined", check_parts=[p["part"] for p in parts],
                    check_parts_result=parts, combined_test_build={"status": "passed", "seconds": 450, "covers_default": True},
                    phase="finished", user_id="codex-local", workspace=self.fixture.workspace, access_fingerprint="f" * 64)
        live = job("t", "running", time.time() - 10, phase="building_api", user_id="codex-local",
                   workspace=self.fixture.workspace, access_fingerprint="f" * 64)   # a check shows beside its task's live job
        self.broker.jobs[check["job_id"]] = check
        self.broker.jobs[live["job_id"]] = live
        self.broker._dashboard_cache = None
        row = {r["job_id"]: r for r in self.call("v3_build_dashboard")["jobs"]}[check["job_id"]]
        self.assertEqual(("combined", ["dependencies", "test:storage", "compile:live"]), (row["check_task"], row["check_parts"]))
        self.assertEqual(5, len(row["check_parts_result"][1]["failing_tests"]))
        self.assertEqual("panicked at storage", row["check_parts_result"][1]["reason"])
        self.assertEqual(450, row["combined_test_build"]["seconds"])
        self.assertEqual(8, len(check["check_parts_result"][1]["failing_tests"]))   # the job record is untouched

    def test_a_finished_jobs_progress_is_answered_without_the_broker_lock(self):
        done = self.fixture.build()["job_id"]
        self.assertEqual("completed", self.fixture.wait({"job_id": done})["status"])
        first = self.call("v3_build_progress", {"job_id": done})
        answers = []
        # With the broker lock held elsewhere, the page's next read of the finished job still answers.
        with self.broker.lock:
            reader = threading.Thread(target=lambda: answers.append(self.call("v3_build_progress", {"job_id": done})))
            reader.start()
            reader.join(5)
        self.assertEqual(answers, [first])
        # After FINAL_PROGRESS_SECONDS it is read again under the lock.
        key = done
        stamp, value = self.broker._final_progress[key]
        self.broker._final_progress[key] = (stamp - host.FINAL_PROGRESS_SECONDS - 1, value)
        with self.broker.lock:
            reader = threading.Thread(target=lambda: answers.append(self.call("v3_build_progress", {"job_id": done})))
            reader.start()
            reader.join(0.3)
            self.assertTrue(reader.is_alive())
        reader.join(5)
        self.assertEqual(len(answers), 2)

    def test_an_owners_read_and_a_live_jobs_read_are_never_kept(self):
        done = self.fixture.build()["job_id"]
        self.fixture.wait({"job_id": done})
        self.fixture.call("v3_build_progress", {"job_id": done})  # the owner's own read
        self.assertNotIn(done, getattr(self.broker, "_final_progress", {}))
        live = job("t", "running", time.time(), phase="building_api", user_id="codex-local",
                   workspace=self.fixture.workspace, access_fingerprint="f" * 64)
        self.broker.jobs[live["job_id"]] = live
        self.call("v3_build_progress", {"job_id": live["job_id"]})
        self.assertNotIn(live["job_id"], getattr(self.broker, "_final_progress", {}))


class RebuildTests(BrokerFixture):
    """The page answer is rebuilt only when something it shows changed (or it is DASHBOARD_MAX_AGE old)."""

    def add(self, status="running", **extra):
        row = job("t", status, time.time() - 10, phase="building_api", user_id="codex-local",
                  workspace=self.fixture.workspace, access_fingerprint="f" * 64, **extra)
        self.broker.jobs[row["job_id"]] = row
        self.broker._save(row)
        return row

    def age(self, seconds):
        stamp, value, changes = self.broker._dashboard_cache
        self.broker._dashboard_cache = (stamp - seconds, value, changes)

    def test_a_state_change_shows_on_the_next_read_after_the_floor(self):
        row = self.add()
        first = {r["job_id"]: r for r in self.call("v3_build_dashboard")["jobs"]}
        self.assertEqual(first[row["job_id"]]["status"], "running")
        row.update(status="failed", phase="finished", finished_at=time.time(), reason="compile failed")
        self.broker._save(row)
        self.age(host.READ_CACHE_SECONDS + 0.1)
        second = {r["job_id"]: r for r in self.call("v3_build_dashboard")["jobs"]}
        self.assertEqual(second[row["job_id"]]["status"], "failed")

    def test_without_a_change_the_shared_copy_is_reused_until_max_age(self):
        self.add()
        self.call("v3_build_dashboard")
        built = self.broker._dashboard_cache[0]
        self.age(host.READ_CACHE_SECONDS + 1)
        answer = self.call("v3_build_dashboard")
        self.assertEqual(self.broker._dashboard_cache[0], built - host.READ_CACHE_SECONDS - 1)  # not rebuilt
        # The reused copy carries this answer's server clock, not the build's.
        self.assertLess(abs(answer["now"] - time.time()), 2)
        self.age(host.DASHBOARD_MAX_AGE)
        self.call("v3_build_dashboard")
        self.assertGreater(self.broker._dashboard_cache[0], built - 1)  # rebuilt after max age

    def test_progress_inside_a_step_does_not_count_as_a_change(self):
        row = self.add()
        self.call("v3_build_dashboard")
        changes = self.broker._dashboard_changes
        row["execution_observation"] = {"state": "executing", "events": [{"cursor": 1, "text": "Compiling x"}]}
        self.broker._save(row)
        self.assertEqual(self.broker._dashboard_changes, changes)
        row.update(phase="building_loop", phase_history=[{"phase": "building_loop", "at": time.time()}])
        self.broker._save(row)
        self.assertEqual(self.broker._dashboard_changes, changes + 1)

    def test_the_drift_report_is_reused_while_the_release_is_the_same(self):
        calls = []
        original = self.broker._sync_report
        self.broker._sync_report = lambda *args, **kwargs: calls.append(1) or original(*args, **kwargs)
        self.add()
        self.call("v3_build_dashboard")
        self.age(host.DASHBOARD_MAX_AGE)
        self.call("v3_build_dashboard")
        self.assertEqual(len(calls), 1)
        stamp, release, value = self.broker._dashboard_sync_kept
        self.broker._dashboard_sync_kept = (stamp, "another-release", value)
        self.age(host.DASHBOARD_MAX_AGE)
        self.call("v3_build_dashboard")
        self.assertEqual(len(calls), 2)

    def test_finished_rows_skip_the_log_scrub_and_tasks_carry_their_last_activity(self):
        done = self.add("completed", log="SECRET-LOOKING LOG " * 50, finished_at=time.time())
        seen = []
        original = self.broker._view
        self.broker._view = lambda job, *args, **kwargs: seen.append((job["job_id"], job.get("log"))) or original(job, *args, **kwargs)
        self.broker.work["k-open"] = {"key": "k-open", "task_id": "open-task", "status": "open", "mode": "isolated",
                                      "last_activity_at": 1234.5}
        self.call("v3_build_dashboard")
        self.assertIn((done["job_id"], ""), seen)
        tasks = (self.call("v3_build_dashboard")["scheduler"] or {}).get("tasks", [])
        for row in tasks:
            if row.get("label") == "open-task":
                self.assertEqual(row["last_activity_at"], 1234.5)


if __name__ == "__main__":
    unittest.main()
