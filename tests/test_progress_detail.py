"""progress_detail: the step-level `detail` block of a v3_build_progress read (Builds page card, buildctl)."""
import importlib.util
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[1] / "build-service/host.py"
spec = importlib.util.spec_from_file_location("progress_detail_host", PATH)
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)
CLIENT = Path(__file__).resolve().parents[1] / "build-service/buildctl.py"
client_spec = importlib.util.spec_from_file_location("progress_detail_buildctl", CLIENT)
client = importlib.util.module_from_spec(client_spec)
client_spec.loader.exec_module(client)

T = 1_800_000_000.0


def completed_release(offset=0.0, compile_seconds=300.0):
    """A finished build_deploy: dependency steps, a compile beside sidekick tests, packaging and deploy."""
    t = T + offset
    return {"job_id": "done-%d" % offset, "operation": "build_deploy", "status": "completed",
            "created_at": t - 50, "started_at": t, "finished_at": t + 900, "admission_wait_seconds": 50,
            "phase_timings": [
                {"phase": "dependency", "recipe": "cargo-dependencies:rust1.90:fetch-v1", "seconds": 100, "outcome": "completed"},
                {"phase": "compile_test", "recipe": "engine:rust1.90:compile_test", "seconds": 150, "started_at": t + 110,
                 "where": "sidekick", "outcome": "completed"},
                {"phase": "test", "recipe": "engine:rust1.90:test", "seconds": 200, "started_at": t + 260, "where": "sidekick",
                 "outcome": "completed"},
                {"phase": "compile_release", "recipe": "engine:rust1.90:release", "seconds": compile_seconds, "outcome": "completed"},
                {"phase": "image_build_api", "recipe": "host:v1:image_build_api", "seconds": 60, "started_at": t + 700,
                 "outcome": "completed"},
                {"phase": "stopping_api", "recipe": "host:v1:stopping_api", "seconds": 10, "started_at": t + 800,
                 "outcome": "completed"}],
            "execution_history": [
                {"phase": "dependency", "recipe": "cargo-dependencies:rust1.90:fetch-v1", "started_at": t + 5, "elapsed_seconds": 100},
                {"phase": "compile_release", "recipe": "engine:rust1.90:release", "started_at": t + 110,
                 "elapsed_seconds": compile_seconds, "target": "api"}],
            "phase_history": [{"at": t, "phase": "building_api"}, {"at": t + 780, "phase": "waiting_publication"},
                              {"at": t + 800, "phase": "stopping_api"}, {"at": t + 900, "phase": "finished"}]}


class ProgressDetailTest(unittest.TestCase):
    def plans(self):
        return host.step_baselines([completed_release(i * 1000.0, 280.0 + i) for i in range(5)])

    def test_finished_release_lists_each_step_once_with_ranges_and_overlap_letters(self):
        detail = host.progress_detail(completed_release(), {}, self.plans(), T + 2000)
        names = [s["name"] for s in detail["steps"]]
        self.assertEqual(names, ["dependency fetch", "test build", "optimized compile", "tests", "API image build",
                                 "wait for the publication slot", "deploy: stopping api"])
        rows = {s["name"]: s for s in detail["steps"]}
        self.assertEqual(rows["test build"]["where"], "sidekick")
        self.assertEqual(rows["optimized compile"]["normal"], [282, 284])
        # The compile ran beside the sidekick's test build and tests: one number, three letters.
        self.assertEqual([rows[n]["id"] for n in ("test build", "optimized compile", "tests")], ["2a", "2b", "2c"])
        self.assertEqual(rows["dependency fetch"]["id"], "1")
        self.assertEqual(detail["totals"]["queue_seconds"], 50)
        self.assertEqual(detail["totals"]["slowest"][0], {"name": "optimized compile", "seconds": 300})
        self.assertIsNone(detail["waiting"])

    def test_a_python_test_check_shows_its_own_stage_not_the_rust_ones(self):
        """#833: every kind of check shared one history, so a passed Python check listed Rust stages as TBD."""
        def check(kind, number, phases, steps=()):
            at = number * 1000
            return {"job_id": f"{kind}{number}", "operation": "check", "check_task": kind, "status": "completed", "started_at": at,
                    "created_at": at, "finished_at": at + 300, "execution_history": [
                        {"phase": p, "started_at": at + 5, "elapsed_seconds": 200} for p in steps],
                    "phase_history": [{"phase": "checking_source", "at": at}, *({"phase": p, "at": at + 10} for p in phases),
                                      {"phase": "finished", "at": at + 300}]}
        jobs = [check("test", n, (), ("dependency", "compile_test", "test")) for n in range(6)]
        jobs += [check("python_test", n, ("broker_tests",)) for n in range(10, 16)]
        baselines = host.stage_baselines(jobs)
        shown = host.job_progress(jobs[-1], baselines, 10 ** 6)
        self.assertEqual("check/python_test", shown["class"])
        self.assertEqual([("broker tests", 290, [290, 290])], [(s["stage"], s["seconds"], s["normal"]) for s in shown["finished_stages"]])
        self.assertEqual([], shown["upcoming_stages"])
        running = {**jobs[-1], "status": "running", "finished_at": None, "phase_history": jobs[-1]["phase_history"][:1]}
        self.assertEqual(["broker tests"], [s["stage"] for s in host.job_progress(running, baselines, 15005)["upcoming_stages"]])
        self.assertEqual("check", host.job_progress(jobs[0], baselines, 10 ** 6)["class"])
        self.assertEqual(("check/python_test", "check/test"), (host.step_class(jobs[-1]), host.step_class(jobs[0])))

    def test_running_step_reports_last_output_line_tests_and_upcoming_steps(self):
        job = {"job_id": "run", "operation": "build_deploy", "status": "running", "created_at": T - 10, "started_at": T,
               "phase_timings": [{"phase": "dependency", "recipe": "cargo-dependencies:rust1.90:fetch-v1", "seconds": 100,
                                  "outcome": "completed", "started_at": T}],
               "active_phases": [{"phase": "compile_release", "recipe": "engine:rust1.90:release", "started_at": T + 110}],
               "execution_observation": {"phase": "compile_release", "recipe": "engine:rust1.90:release", "state": "executing",
                                         "started_at": T + 110, "last_output_at": T + 190, "target": "api",
                                         "events": [{"phase": "compile_release", "text": "   Compiling webagent-chat v0.1.0\n  |\n"}],
                                         "test_progress": {"availability": "unavailable", "completed": 0}}}
        # The handler passes job_progress's class, which counts the running compile before its timing exists.
        cls = host.job_progress(job, {}, T + 200)["class"]
        detail = host.progress_detail(job, {}, self.plans(), T + 200, clean=lambda text: text.replace("chat", "CLEAN"), cls=cls)
        running = next(s for s in detail["steps"] if s["state"] == "running")
        self.assertEqual((running["name"], running["seconds"], running["idle_seconds"]), ("optimized compile", 90, 10))
        self.assertEqual(running["last_line"], "Compiling webagent-CLEAN v0.1.0")
        self.assertNotIn("tests", running)
        upcoming = [s["name"] for s in detail["steps"] if s["state"] == "upcoming"]
        self.assertIn("tests", upcoming)
        self.assertNotIn("dependency fetch", upcoming)

    def test_resource_wait_is_a_waiting_row_naming_the_holder_and_its_session(self):
        job = {"job_id": "chk", "operation": "check", "check_task": "test", "feature_profile": "default", "status": "running",
               "created_at": T, "started_at": T + 5,
               "phase_timings": [{"phase": "dependency", "recipe": "cargo-dependencies:rust1.90:offline-v1", "seconds": 90,
                                  "started_at": T + 5, "outcome": "completed"}],
               "resource_waiting": {"state": "waiting", "resource": "engine-check", "reason": "component_busy", "phase": "test",
                                    "since": T + 100, "owners": [{"job_id": "other-job", "task_id": "other-task", "phase": "test"}]}}
        detail = host.progress_detail(job, {}, {}, T + 800, session_of=lambda task: "Other chat" if task == "other-task" else None)
        self.assertEqual(detail["waiting"]["kind"], "resource")
        self.assertEqual(detail["waiting"]["seconds"], 700)
        self.assertEqual(detail["waiting"]["behind"], {"job_id": "other-job", "task_id": "other-task", "session": "Other chat",
                                                       "phase": "test"})
        waiting = [s for s in detail["steps"] if s["state"] == "waiting"]
        self.assertEqual([(s["name"], s["waited_seconds"]) for s in waiting], [("tests", 700)])
        self.assertFalse(any(s["state"] == "running" for s in detail["steps"]))
        self.assertEqual(detail["check"], {"kind": "test", "profile": "default", "threads": detail["check"]["threads"],
                                           "where": "server", "counts_as_evidence": True})
        self.assertIsInstance(detail["check"]["threads"], int)

    def test_a_publication_wait_names_the_release_that_holds_the_step(self):
        job = {"job_id": "docs", "operation": "plugin_deploy", "status": "running", "phase": "waiting_publication", "created_at": T,
               "started_at": T + 5, "publication_wait": {"state": "waiting", "resource": "deploy_lock", "since": T + 100,
                                                         "owner": {"job_id": "holder", "thread_id": 1, "since": T + 90}}}
        holder = {"job_id": "holder", "task_id": "other-task", "status": "completed", "phase": "finished"}
        detail = host.progress_detail(job, {"holder": holder}, {}, T + 800, session_of=lambda task: "Other chat")
        self.assertEqual(detail["waiting"]["behind"], {"job_id": "holder", "task_id": "other-task", "session": "Other chat",
                                                       "phase": "finished"})
        self.assertEqual(host.publication_holder(job, {"holder": holder}), "job holder (task other-task, completed, still closing out)")
        job["publication_wait"]["state"] = "acquired"
        self.assertIsNone(host.publication_holder(job, {"holder": holder}))

    def test_failed_release_names_its_step_first_error_and_broker_fault_retries(self):
        job = completed_release()
        job.update(status="failed", reason="release compile failed\nerror[E0425]: cannot find value",
                   step_retries=[{"step": "preparing_plugins", "attempt": 1, "fault": "docker daemon unavailable"}])
        job["phase_timings"][3]["outcome"] = "failed"
        detail = host.progress_detail(job, {}, {}, T + 2000)
        self.assertEqual(detail["failure"]["step"], "optimized compile")
        self.assertIn("error[E0425]", detail["failure"]["first_error"])
        self.assertIn("preparing_plugins attempt 1", detail["failure"]["broker_fault_retried"])

    def test_merged_build_lists_members_and_the_check_that_admitted_each(self):
        member = {"job_id": "member-1", "task_id": "task-a", "status": "running", "phase": "batched_waiting",
                  "merge": {"group": "group-1", "size": 2},
                  "check_evidence": {"status": "passed", "check_task": "test", "job_id": "check-1234567"}}
        other = {"job_id": "member-2", "task_id": "task-b", "status": "running", "merge": {"group": "group-1"}}
        group = {"job_id": "group-1", "operation": "build_deploy", "status": "running", "merge_members": ["member-1", "member-2"]}
        jobs = {j["job_id"]: j for j in (member, other, group)}
        detail = host.progress_detail(member, jobs, {}, T)
        self.assertEqual(detail["merge"]["role"], "member")
        self.assertEqual([m["route"] for m in detail["merge"]["members"]], ["finish --if-checked: test job check-12", "unchecked"])
        self.assertEqual(host.progress_detail(group, jobs, {}, T)["merge"]["role"], "group")


class BuildctlDetailTest(unittest.TestCase):
    def test_status_line_names_the_wait_and_never_shows_it_as_work(self):
        progress = {"status": "running", "running_stages": [{"id": "1", "stage": "dependencies", "seconds": 4}],
                    "stage": "dependencies", "stage_id": "1", "stage_seconds": 4, "verdict": "waiting for engine-check",
                    "detail": {"waiting": {"kind": "resource", "label": "Waiting for engine-check (component busy)", "seconds": 700,
                                           "behind": {"job_id": "92ff693a-x", "task_id": "queue-hold-alert", "session": "Queue hold"}},
                               "steps": []}}
        line = client.status_line(progress)
        self.assertIn("WAITING, not working: Waiting for engine-check (component busy) 11.7m", line)
        self.assertIn('behind job 92ff693a (queue-hold-alert, session "Queue hold")', line)

    def test_status_line_and_table_show_running_steps_with_last_output(self):
        steps = [{"id": "1", "name": "dependency fetch", "state": "done", "seconds": 100, "where": "server", "normal": [60, 120]},
                 {"id": "2a", "name": "optimized compile", "state": "running", "seconds": 90, "where": "server", "idle_seconds": 10,
                  "last_line": "Compiling webagent-chat v0.1.0"},
                 {"name": "tests", "state": "upcoming", "normal": [200, 260]}]
        progress = {"status": "running", "running_stages": [], "finished_stages": [], "detail": {"waiting": None, "steps": steps}}
        self.assertIn("now: optimized compile", client.status_line(progress))
        self.assertIn("last output 10s ago, Compiling webagent-chat v0.1.0", client.status_line(progress))
        table = client.step_table(progress)
        self.assertIn("| 2a | optimized compile ⏳ | server |", table)
        self.assertIn("|  | tests  |  | TBD (3.3-4.3m) |", table)
        self.assertEqual(client.step_table({"detail": {}}), "")


if __name__ == "__main__":
    unittest.main()
