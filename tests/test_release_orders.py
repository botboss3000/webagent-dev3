"""Release orders (build-service/README.md "Release when live", "Release when passed"; coordinator-approved 12-23):
#428 an install-release order sends the task's ordinary finish --if-checked once its broker install is live, exactly
once, and otherwise ends with one board note and the true reason; #427 a check the broker itself requeued keeps its
release-when-passed across a shutdown, and every other end names its real cause; #420 finish --if-checked weighs red
and green checks per kind."""
import json
import tempfile
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm
from test_then_release import ThenReleaseTests

host = qm.host


class Board:
    def __init__(self):
        self.posts = []

    def push(self, *args, **kwargs):
        return None

    def call(self, message):
        self.posts.append(message)
        return {}


class _Base(unittest.TestCase):
    _evidence = ThenReleaseTests._evidence
    setUp = ThenReleaseTests.setUp
    tearDown = ThenReleaseTests.tearDown
    call = ThenReleaseTests.call
    begin = ThenReleaseTests.begin
    write = ThenReleaseTests.write
    digest = ThenReleaseTests.digest
    releases = ThenReleaseTests.releases
    pending = ThenReleaseTests.pending


class InstallReleaseOrderTests(_Base):
    setUp = ThenReleaseTests.setUp
    tearDown = ThenReleaseTests.tearDown
    call = ThenReleaseTests.call
    begin = ThenReleaseTests.begin
    write = ThenReleaseTests.write
    digest = ThenReleaseTests.digest
    releases = ThenReleaseTests.releases

    def ordered(self, label, **order):
        """A task with a passed check=test on its draft and a release-when-live order."""
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        digest = self.digest(item)
        job_id = str(uuid.uuid4())
        self.broker.jobs[job_id] = {"job_id": job_id, "operation": "check", "status": "completed", "inputs_sha256": digest,
                                    "check_task": "test", "rust_tests": {"status": "passed"}, "task_id": item["task_id"],
                                    "created_at": time.time(), "ownership_id": item["key"], "request_key": "check-" + job_id}
        self.broker._save(self.broker.jobs[job_id])
        item["last_check_job_id"] = job_id
        self.broker.pool = qm.Recorder()
        self.board = self.broker.scheduler.board = Board()
        self.root = Path(tempfile.mkdtemp())
        config = patch.dict(host.CONFIG, {"install_root": str(self.root), "service_dir": str(self.root / "rel-new")})
        config.start()
        self.addCleanup(config.stop)
        self.label = label
        reply = self.call("build_work", {"action": "install_release_order", "task_id": item["task_id"], "tree_hash": item["key"],
                                         **order})
        self.assertEqual("pending", reply["install_release"])
        return item

    def installed(self, item, release="rel-new", at=None):
        """The lineage entry lifecycle.py install writes for this tree."""
        entry = {"release": release, "at": at or time.time(), "tree": item["key"], "files": {}, "previous": "rel-old"}
        (self.root / "install-lineage.json").write_text(json.dumps([{"release": "rel-old", "at": 1, "tree": "x" * 64}, entry]))

    def confirm(self, item, release="rel-new", install_request="req1"):
        self.call("build_work", {"action": "install_release_order", "task_id": item["task_id"], "tree_hash": item["key"],
                                 "install_request": "req1"})
        return self.call("build_work", {"action": "install_release_confirm", "task_id": item["task_id"], "tree": item["key"],
                                        "release": release, "install_request": install_request})

    def settle(self, item):
        """The settle time passed since the broker first saw the install live (no confirmation)."""
        item["install_release"]["live_seen_at"] -= host.INSTALL_RELEASE_SETTLE_SECONDS + 1

    def restart(self):
        """A broker restart over the same state: the old instance stops, a new one reads the saved records."""
        self.broker._save_work()
        old = self.broker
        old.request_shutdown()
        old.shutdown()
        self.broker = host.Broker(old.state, self.runner)
        self.broker.scheduler.mode = "enforce"
        self.broker.pool = qm.Recorder()
        self.board = self.broker.scheduler.board = Board()
        return next(i for i in self.broker.work.values() if i.get("task_id") == self.label)

    def notes(self, item):
        return [p["text"] for p in self.board.posts if p.get("to_task") == item["task_id"]]

    def ended(self, item, reason, editable=True):
        self.assertNotIn("install_release", item)
        self.assertIn(reason, item["install_release_ended"]["outcome"])
        self.assertEqual([], self.releases(item))
        self.assertEqual(1, len(self.notes(item)), self.notes(item))
        self.assertIn(reason, self.notes(item)[0])
        if editable:
            self.write(item, "README.md", "editable again\n")  # the draft is unfrozen

    def test_install_success_sends_exactly_one_finish(self):
        item = self.ordered("order-success")
        with self.assertRaisesRegex(ValueError, "release-when-live is pending"):
            self.write(item, "README.md", "drift\n")
        self.broker._install_release_pass()
        self.assertEqual([], self.releases(item))  # not installed yet: nothing
        self.installed(item)
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": item["task_id"]}))
        self.broker._install_release_pass()
        self.assertEqual([], self.releases(item))  # the helper's health test still runs
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        self.broker._install_release_pass()
        self.assertEqual([], self.releases(item))  # live, unconfirmed: checked again after the settle time
        self.settle(item)
        seen = []
        handle = self.broker.handle
        self.broker.handle = lambda request: seen.append(request) or handle(request)
        self.broker._install_release_pass()
        self.broker._install_release_pass()
        released = self.releases(item)
        self.assertEqual(1, len(released))
        self.assertEqual("install-release-" + item["key"], seen[0]["id"])
        self.assertIs(True, seen[0]["arguments"]["if_checked"])
        order = item["install_release"]
        self.assertEqual(("done", released[0]["job_id"]), (order["state"], order["release_job"]))
        self.assertEqual("closed", item["status"])

    def test_restart_at_pending_and_at_submitting_gives_the_same_job(self):
        item = self.ordered("order-restart")
        self.installed(item)
        self.confirm(item)
        # pending survives a restart: it is simply evaluated again.
        self.broker._install_release_pass()
        job = item["install_release"]["release_job"]
        # A restart after the finish went out but before done was saved: the same request id resends, same job.
        item["install_release"]["state"] = "submitting"
        self.broker._install_release_pass()
        self.assertEqual(1, len(self.releases(item)))
        self.assertEqual(("done", job), (item["install_release"]["state"], item["install_release"]["release_job"]))

    def test_refused_install_withdraws_it(self):
        item = self.ordered("order-withdrawn")
        reply = self.call("build_work", {"action": "install_release_withdraw", "task_id": item["task_id"],
                                         "reason": "the broker_install request was refused"})
        self.assertIs(True, reply["withdrawn"])
        self.ended(item, "the broker_install request was refused")

    def test_withdrawing_an_older_install_request_leaves_a_newer_ones_order(self):
        item = self.ordered("order-two-requests")
        item["install_release"]["install_request"] = "r2"
        drop = lambda request: self.call("build_work", {"action": "install_release_withdraw", "task_id": item["task_id"], "install_request": request})
        self.assertIs(False, drop("r1")["withdrawn"])
        self.assertIn("another install request", drop("r1")["error"])
        self.assertEqual("pending", item["install_release"]["state"])
        self.assertIs(True, drop("r2")["withdrawn"])

    def test_a_withdrawn_install_leaves_the_install_queue_with_or_without_an_order(self):
        """#407: a waiting install holds a place in the install queue; withdrawn, it must not hold the front."""
        item = self.ordered("order-queue-place")
        life = self.broker._lifecycle()
        path = Path(self.broker.state) / life.INSTALL_QUEUE
        drop = lambda **more: self.call("build_work", {"action": "install_release_withdraw", "task_id": item["task_id"], **more})
        left = lambda: [e["tree"] for e in json.loads(path.read_text())]
        line = [{"tree": item["key"]}, {"tree": "b" * 64}]
        item["install_release"]["install_request"] = "r2"
        life.write_install_queue(path, line)
        drop(install_request="r1", install_tree=item["key"])  # another request's order is pending: the place is its
        self.assertEqual([item["key"], "b" * 64], left())
        drop(install_request="r2", install_tree="b" * 64)  # never another task's tree
        self.assertEqual([item["key"], "b" * 64], left())
        drop(install_request="r2")  # the task has another install (no install_tree): its place stays
        self.assertEqual([item["key"], "b" * 64], left())
        drop(install_request="r2", install_tree=item["key"])
        self.assertEqual(["b" * 64], left())
        life.write_install_queue(path, line)
        self.assertIs(False, drop(install_request="r3", install_tree=item["key"])["withdrawn"])  # no pending order any more
        self.assertEqual(["b" * 64], left())

    def test_refused_finish_ends_it_without_retry(self):
        item = self.ordered("order-finish-refused")
        for job in self.broker.jobs.values():
            if job.get("operation") == "check":
                job["rust_tests"] = {"status": "failed"}
        self.installed(item)
        self.confirm(item)
        self.broker._install_release_pass()
        self.ended(item, "finish refused")
        self.broker._install_release_pass()
        self.assertEqual(1, len(self.notes(item)))

    def test_undo_right_after_success_ends_it(self):
        item = self.ordered("order-undone")
        self.installed(item)
        (self.broker.state / "coordination").mkdir(exist_ok=True)
        (self.broker.state / "coordination/broker-rollback.json").write_text(json.dumps({"release": "rel-new", "why": "x", "requested_at": time.time()}))
        self.broker._install_release_pass()
        self.ended(item, "the install was undone")

    def test_restored_install_ends_it(self):
        item = self.ordered("order-restored")
        self.installed(item, release="rel-other")  # the helper restored the previous release: not running
        self.broker._install_release_pass()
        self.ended(item, "the install was undone")

    def test_tree_changed_ends_it(self):
        item = self.ordered("order-tree")
        item["install_release"]["inputs_sha256"] = "0" * 64
        self.installed(item)
        self.broker._install_release_pass()
        self.ended(item, "tree changed")

    def test_takeover_ends_it(self):
        item = self.ordered("order-takeover")
        item["ownership_epoch"] = (item.get("ownership_epoch") or 0) + 1
        self.installed(item)
        self.broker._install_release_pass()
        self.ended(item, "changed owner", editable=False)  # the fake epoch bump fences this chat's own writes

    def test_abandon_ends_it(self):
        item = self.ordered("order-abandon")
        self.call("build_work", {"action": "abandon", "task_id": item["task_id"]})
        self.assertNotIn("install_release", item)
        self.assertIn("the task was abandoned", item["install_release_ended"]["outcome"])
        self.assertEqual(1, len(self.notes(item)))

    def test_deadline_ends_it(self):
        item = self.ordered("order-deadline")
        item["install_release"]["deadline"] = time.time() - 1
        item["install_release"]["at"] -= 10 ** 6
        self.broker._install_release_pass()
        self.ended(item, "deadline")

    def test_install_refused_event_ends_it(self):
        item = self.ordered("order-event")
        if self.broker.events is None:
            self.skipTest("no event log in this fixture")
        self.broker.events.record("install_refused", detail={"tree": item["key"], "reason": "install queue"})
        self.broker._install_release_pass()
        self.ended(item, "install queue")

    def gated(self, label):
        """An ordered, installed task whose only check is a passed python_test gate."""
        item = self.ordered(label)
        check = self.broker.jobs[item["last_check_job_id"]]
        del check["rust_tests"]
        check.update(check_task="python_test", python_test_result={"status": "passed"}, python_gate_files=["test_a", "test_b"])
        self.installed(item)
        self.broker._install_release_pass()
        item["install_release"]["live_seen_at"] -= host.INSTALL_RELEASE_SETTLE_SECONDS + 1
        return item

    def test_a_passed_broker_gate_releases_a_broker_only_task(self):
        """#618: the order was accepted, the install went live, and only then the finish was refused."""
        item = self.gated("order-gate")
        plan = self.broker._release_plan
        def host_plan(*args):
            return {**plan(*args), "operation": "host_service_deploy", "host_only": True, "ui_only": False,
                    "plugin_only": False, "index_only": False, "refusal": None}
        with patch.object(self.broker, "host_source_only", return_value=True), patch.object(self.broker, "_release_plan", host_plan), \
                patch.object(host, "broker_gate_tests", return_value=["test_a", "test_b"]):
            self.broker._install_release_pass()
        jobs = self.releases(item)
        self.assertEqual(1, len(jobs), item.get("install_release_ended"))
        self.assertEqual("python_test", jobs[0]["check_evidence"]["check_task"])

    def order(self, item):
        return self.call("build_work", {"action": "install_release_order", "task_id": item["task_id"], "tree_hash": item["key"]})

    def checked(self, label, extra=None, **check):
        """A task with a changed broker file, not installed, and at most one check on its draft."""
        item = self.begin(label)
        self.write(item, "build-service/host.py", "changed\n")
        if extra:
            self.write(item, extra, "x\n")
        self.broker.pool = qm.Recorder()
        self.board = self.broker.scheduler.board = Board()
        if check:
            job_id = str(uuid.uuid4())
            self.broker.jobs[job_id] = {"job_id": job_id, "operation": "check", "status": "completed", "inputs_sha256": self.digest(item),
                                        "task_id": item["task_id"], "created_at": time.time(), "ownership_id": item["key"],
                                        "request_key": "check-" + job_id, "check_task": "python_test", **check}
            item["last_check_job_id"] = job_id
        return item

    GATE = {"python_test_selection": ["gate"], "python_gate_files": ["test_a"], "python_test_result": {"status": "passed"}}

    def test_an_order_without_a_usable_check_lets_the_release_run_its_tests(self):
        """User, 12-31: released by itself "unless it cant". Only a check that failed on these inputs refuses the order."""
        part = {**self.GATE, "python_gate_files": [], "python_test_selection": ["tests/test_b.py"]}
        cases = (("order-no-check", {}, "no check job"), ("order-part", part, "did not run 1 gate file"),
                 ("order-fmt", {"check_task": "fmt"}, "fmt check is not release evidence"),
                 ("order-red", {**self.GATE, "status": "failed"}, "failed on these inputs"))
        with patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            for label, check, why in cases:
                with self.subTest(label):
                    item = self.checked(label, **check)
                    if label != "order-red":
                        self.assertRegex(self.order(item)["note"], "runs its tests itself.*" + why)
                        self.assertEqual("pending", item["install_release"]["state"])
                        continue
                    with self.assertRaisesRegex(ValueError, "nothing was ordered.*" + why):
                        self.order(item)
                    self.assertNotIn("install_release", item)
                    self.write(item, "build-service/host.py", "still editable\n")

    def test_a_passed_gate_is_enough_for_an_order_before_the_install(self):
        item = self.checked("order-gate-before", **self.GATE)
        with patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            self.assertEqual("pending", self.order(item)["install_release"])

    def live(self, item):
        """The task's install is live and settled."""
        self.root = Path(tempfile.mkdtemp())
        config = patch.dict(host.CONFIG, {"install_root": str(self.root), "service_dir": str(self.root / "rel-new")})
        config.start()
        self.addCleanup(config.stop)
        self.installed(item)
        self.broker._install_release_pass()
        self.settle(item)

    def test_an_order_waits_for_its_running_gate_but_not_for_ever(self):
        item = self.checked("order-gate-running", status="running", python_test_selection=["gate"])
        with patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            reply = self.order(item)
        self.assertEqual(item["last_check_job_id"], reply["waits_for_check"])
        self.assertIn("is still running", reply["note"])
        self.live(item)
        self.broker._install_release_pass()
        self.assertEqual(("pending", []), (item["install_release"]["state"], self.notes(item)))
        item["install_release"]["check_wait_since"] -= host.INSTALL_RELEASE_CHECK_SECONDS + 1
        sent = []
        def handle(request):
            sent.append(request)
            if "if_checked" in request["arguments"]:
                raise ValueError(host.NO_EVIDENCE + "check is running. Next: wait")
            return {"job_id": "released-1"}
        self.broker.handle = handle
        self.broker._install_release_pass()
        self.assertEqual(("done", "released-1"), (item["install_release"]["state"], item["install_release"]["release_job"]))
        self.assertEqual([True, None], [r["arguments"].get("if_checked") for r in sent])
        self.assertEqual(sent[0]["arguments"]["expected_inputs_sha256"], sent[1]["arguments"]["expected_inputs_sha256"])

    def test_an_order_on_a_passed_gate_does_not_wait_for_another_check(self):
        item = self.checked("order-passed-and-running", **self.GATE)
        gate = self.broker.jobs[item["last_check_job_id"]]
        self.broker.jobs["other"] = {**gate, "job_id": "other", "check_task": "check", "status": "running", "created_at": time.time() + 1}
        with patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            self.assertNotIn("waits_for_check", self.order(item))
        self.live(item)
        with patch.object(self.broker, "_install_release_submit") as sent:
            self.broker._install_release_pass()
        sent.assert_called_once()

    def test_a_running_check_that_can_never_count_does_not_carry_an_order(self):
        """The audit of #813: the kind of a running check says nothing about what the task changes."""
        running = {"status": "running"}
        ui = {**running, "check_task": "ui_test"}
        cases = (("order-run-part", {**running, "python_test_selection": ["tests/test_b.py"]}, None, "did not run 1 gate file"),
                 ("order-run-app", {**running, "python_test_selection": ["gate"]}, "web/x.css", "only for a release of nothing but"),
                 ("order-run-ui-named", {**ui, "ui_test_selection": ["v3/web/a.browser.test.mjs"]}, None, "partial or probe"),
                 ("order-run-ui-rust", ui, "src/order.rs", "does not cover the Rust files"),
                 ("order-run-fmt", {**running, "check_task": "fmt"}, None, "fmt check is not release evidence"))
        for label, check, extra, why in cases:
            with self.subTest(label), patch.object(host, "broker_gate_tests", return_value=["test_a"]):
                item = self.checked(label, extra=extra, **check)
                reply = self.order(item)
                self.assertNotIn("waits_for_check", reply)
                self.assertRegex(reply["note"], "runs its tests itself.*" + why)

    def test_a_running_check_of_another_kind_does_not_hide_a_failed_one(self):
        item = self.checked("order-red-and-running", **{**self.GATE, "status": "failed"})
        failed = self.broker.jobs[item["last_check_job_id"]]
        self.broker.jobs["other"] = {**failed, "job_id": "other", "check_task": "test", "status": "running", "created_at": time.time() + 1}
        with patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            with self.assertRaisesRegex(ValueError, "nothing was ordered.*" + failed["job_id"][:8] + ".*failed on these inputs"):
                self.order(item)
            # The same gate run again may still turn it green.
            self.broker.jobs["other"].update(check_task="python_test")
            self.assertEqual("other", self.order(item)["waits_for_check"])

    def test_running_checks_that_count_once_they_pass_carry_an_order(self):
        for label, check in (("order-run-test", {"check_task": "test"}), ("order-run-check", {"check_task": "check"}),
                             ("order-run-ui", {"check_task": "ui_test"}),
                             ("order-run-combined", {"check_task": "combined", "core_part_required": True,
                                                     "check_parts": ["compile:default", "compile:core"]})):
            with self.subTest(label), patch.object(host, "broker_gate_tests", return_value=["test_a"]):
                item = self.checked(label, status="queued", **check)
                self.assertEqual(item["last_check_job_id"], self.order(item)["waits_for_check"])

    def test_a_gate_without_any_test_to_run_counts_like_the_releases_own(self):
        """#813: the release of these files runs no broker test either."""
        for label, gate, accepted in (("order-none", [], True), ("order-some", ["test_a"], False)):
            with self.subTest(label), patch.object(host, "broker_gate_tests", return_value=gate):
                item = self.checked(label, python_test_selection=["gate"], python_gate_files=[],
                                    python_test_result={"status": "not_applicable"})
                if accepted:
                    self.assertEqual("pending", self.order(item)["install_release"])
                else:
                    self.assertIn("runs its tests itself", self.order(item)["note"])

    def test_a_new_broker_file_counts_as_broker_only_before_its_install(self):
        self.assertFalse(self.broker.in_host_scope("v3/build-service/brand_new.py"))
        self.assertTrue(self.broker.in_host_scope("v3/build-service/brand_new.py", True))
        for name in ("deploy.py", "production.py", "local_models_relay.py"):
            self.assertFalse(self.broker.in_host_scope("v3/build-service/" + name, True), name)

    def test_a_release_since_the_order_is_merged_in_before_the_broker_files_are_judged(self):
        """The ordered draft keeps its old base, so judged alone it would seem to undo the other release."""
        item = self.gated("order-gate-moved")
        live = host.release.entries(self.broker._current_release_blob(), host.context_digest)
        name = next(n for n in sorted(live) if n.startswith("v3/") and not n.endswith("README.md"))
        live[name] = (live[name][0], b"released by another task\n")
        blob, seen = host.release.archive(live, host.context_digest), []
        def judge(changed, candidate, trusted, to_install=False):
            seen.append((list(changed), host.release.entries(candidate, host.context_digest)[name][1]))
            return False
        with patch.object(self.broker, "_current_release_blob", return_value=blob), \
                patch.object(self.broker, "host_source_only", side_effect=judge), \
                patch.object(host, "broker_gate_tests", return_value=["test_a"]):
            self.broker._install_release_pass()
        self.assertEqual(b"released by another task\n", seen[0][1])
        self.assertNotIn(name, seen[0][0])

    def test_a_broker_gate_is_no_evidence_for_anything_else(self):
        # The release still goes, without the gate as evidence: it runs its tests itself (user, 12-31).
        for label, host_only, gate, why in (("order-gate-app", False, ["test_a"], "only for a release of nothing but"),
                                            ("order-gate-part", True, ["test_a", "test_c"], "did not run 1 gate file"),
                                            ("order-gate-plan", True, ["test_a"], "finish was sent without if_checked")):
            with self.subTest(label):
                item = self.gated(label)
                with patch.object(self.broker, "host_source_only", return_value=host_only), \
                        patch.object(host, "broker_gate_tests", return_value=gate):
                    if label == "order-gate-plan":  # installed files at the check, an app build by the time it is planned
                        plan = self.broker._release_plan
                        patcher = patch.object(self.broker, "_release_plan", lambda *a: {**plan(*a), "operation": "build_deploy",
                                                                                         "host_only": False, "refusal": None})
                        patcher.start(); self.addCleanup(patcher.stop)
                    self.broker._install_release_pass()
                job, = self.releases(item)
                self.assertFalse(job.get("check_evidence"))
                self.assertIn(why, job["evidence_choice"]["reason"])

    def test_another_release_does_not_rewrite_an_ordered_draft(self):
        """#611: a re-merge changed the frozen draft's digest, which ended its order."""
        item = self.ordered("order-remerge")
        tree = Path(item["workspace_path"]).parent
        fingerprint = self.broker._draft_fingerprint(tree)
        self.assertFalse(self.broker._remerge_still_open(item, tree, fingerprint))
        item.pop("install_release")
        self.assertTrue(self.broker._remerge_still_open(item, tree, fingerprint))

    def test_another_release_does_not_rewrite_a_draft_whose_install_is_under_way(self):
        """#790 (12-27): a release was merged into revert-repeat's draft while its approved install drained the queue; the
        install was then refused because the task's files had changed after approval."""
        item = self.begin("install-remerge")
        self.write(item, "README.md", "install\n")
        tree = Path(item["workspace_path"]).parent
        fingerprint = self.broker._draft_fingerprint(tree)
        def rewritten():
            return self.broker._remerge_still_open(item, tree, fingerprint)
        self.assertTrue(rewritten())
        now = time.time()
        for label, state in (("holds", {"drained": False, "held": True, "since": now}), ("drains", {"drained": True, "since": now})):
            for task, frozen in ((item["task_id"], True), ("another-task", False)):
                with self.subTest(label, task=task), \
                        patch.object(self.broker, "_maintenance", return_value={**state, "task_id": task}):
                    self.assertEqual(not frozen, rewritten())
        queue = self.broker.state / self.broker._lifecycle().INSTALL_QUEUE
        queue.parent.mkdir(parents=True, exist_ok=True)
        for tree_key, frozen in ((item["key"], True), ("f" * 64, False)):
            with self.subTest("waits in the install queue", tree=tree_key):
                queue.write_text(json.dumps([{"tree": "0" * 64}, {"tree": tree_key}]))
                self.assertEqual(not frozen, rewritten())
        queue.unlink()
        for owner, frozen in ((item["task_id"], True), ("another-task", False)):
            with self.subTest("is live and uncommitted", owner=owner), \
                    patch.object(self.broker, "_install_owner_times", return_value=((owner, now),)):
                self.assertEqual(not frozen, rewritten())
        item["install_asked_at"] = now - 60
        self.assertFalse(rewritten())
        item["install_asked_at"] = now - host.INSTALL_ASKED_SECONDS - 1
        self.assertTrue(rewritten())

    def test_the_users_words_go_to_the_audit_with_the_order(self):
        item = self.ordered("order-words", request_texts=["ship the order"])
        self.assertEqual(["ship the order"], item["user_requests"])
        self.assertEqual(1, item["install_release"]["request_texts"])

    def test_session_gone_after_the_request_still_releases_once_across_a_restart(self):
        """The real case: no confirmation ever arrives; the install goes live; the broker restarts in between."""
        item = self.ordered("order-gone")
        self.installed(item)
        self.broker._install_release_pass()  # live seen, settle wait starts
        self.assertEqual([], self.releases(item))
        item = self.restart()
        item["install_release"]["live_seen_at"] -= host.INSTALL_RELEASE_SETTLE_SECONDS + 1
        self.broker._install_release_pass()
        self.broker._install_release_pass()
        self.assertEqual(1, len(self.releases(item)), item.get("install_release_ended") or item.get("install_release"))
        self.assertEqual("done", item["install_release"]["state"])

    def test_an_old_revert_record_of_the_same_tree_does_not_end_a_new_order(self):
        item = self.ordered("order-old-revert")
        (self.broker.state / "coordination").mkdir(exist_ok=True)
        (self.broker.state / "coordination/broker-rollback.done.json").write_text(json.dumps(
            {"request": {"release": "rel-new", "tree": item["key"], "requested_at": time.time() - 3600}, "reverted": True}))
        self.installed(item)
        self.confirm(item)
        self.broker._install_release_pass()
        self.assertEqual(1, len(self.releases(item)))

    def test_the_deadline_counts_from_the_installs_start_and_the_note_says_finish_by_hand(self):
        item = self.ordered("order-late-start")
        item["install_release"]["deadline"] = time.time() - 1
        item["install_release"]["at"] -= 10 ** 6  # ordered long ago...
        if self.broker.events is not None:
            # ...but this tree's install only just started: the deadline counts from there.
            self.broker.events.record("install_requested", detail={"tree": item["key"]}, at=time.time())
            self.broker._install_release_pass()
            self.assertEqual("pending", item["install_release"]["state"])
        with patch.object(self.broker, "_install_release_started", lambda order: 0):
            self.broker._install_release_pass()
        self.ended(item, "may still go live")
        self.assertIn("send finish by hand", self.notes(item)[0])

    def test_a_hand_finish_between_crash_and_resend_is_named(self):
        item = self.ordered("order-by-hand")
        result = self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": self.digest(item),
                                          "if_checked": True})
        item["install_release"]["state"] = "submitting"
        self.broker._install_release_pass()
        self.assertIn("finished by hand (job " + result["job_id"][:8], item["install_release_ended"]["outcome"])
        self.assertEqual(1, len(self.releases(item)))

    def test_withdraw_is_an_operator_action(self):
        item = self.ordered("order-withdraw-auth")
        self.trusted.pop("local_caller")
        with self.assertRaisesRegex(PermissionError, "operator action"):
            self.call("build_work", {"action": "install_release_withdraw", "task_id": item["task_id"]})

    def test_a_confirmation_skips_only_the_settle_wait(self):
        """(b) drained and a changed tree still hold the release back after a confirmation."""
        item = self.ordered("order-confirm-checks")
        self.installed(item)
        self.assertIs(True, self.confirm(item)["confirmed"])
        self.broker.maintenance_file.write_text(json.dumps({"drained": True, "task_id": item["task_id"]}))
        self.broker._install_release_pass()
        self.assertEqual(("pending", []), (item["install_release"]["state"], self.releases(item)))
        self.broker.maintenance_file.write_text(json.dumps({"drained": False, "task_id": None}))
        item["install_release"]["inputs_sha256"] = "0" * 64
        self.broker._install_release_pass()
        self.ended(item, "tree changed")

    def test_a_confirmation_for_another_install_request_is_ignored(self):
        """(c) no end, no effect: the order goes on (and releases after its own settle check)."""
        item = self.ordered("order-confirm-other")
        self.installed(item)
        self.assertIs(False, self.confirm(item, install_request="other")["confirmed"])
        self.assertNotIn("confirmed_release", item["install_release"])
        self.broker._install_release_pass()
        self.assertEqual(("pending", []), (item["install_release"]["state"], self.releases(item)))
        self.settle(item)
        self.broker._install_release_pass()
        self.assertEqual(1, len(self.releases(item)))

    def test_shutdown_stops_and_joins_the_install_watch(self):
        """The install-watch pass writes task records: none may run after shutdown (server check 12-23)."""
        item = self.ordered("order-watch-stop")
        self.installed(item)
        with self.broker.lock:
            self.broker._start_next()  # starts install-watch: a lineage file exists
        watcher = self.broker._install_watcher
        self.assertTrue(watcher.is_alive())
        self.broker.shutdown()
        self.assertFalse(watcher.is_alive())

    def test_no_order_changes_nothing(self):
        item = self.begin("order-none")
        self.broker.scheduler.board = board = Board()
        self.broker._install_release_pass()
        self.assertEqual(("open", []), (item["status"], board.posts))
        self.assertNotIn("install_release", item)

    def test_only_a_local_operator_with_the_tasks_tree(self):
        item = self.begin("order-refusals")
        with self.assertRaisesRegex(ValueError, "not this task's tree"):
            self.call("build_work", {"action": "install_release_order", "task_id": item["task_id"], "tree_hash": "f" * 64})
        self.trusted.pop("local_caller")
        with self.assertRaisesRegex(PermissionError, "operator action"):
            self.call("build_work", {"action": "install_release_order", "task_id": item["task_id"], "tree_hash": item["key"]})


class ThenReleaseShutdownTests(_Base):
    """#427: shutdown keeps the release-when-passed of a check the broker requeued; other ends name their cause."""
    setUp = ThenReleaseTests.setUp
    tearDown = ThenReleaseTests.tearDown
    call = ThenReleaseTests.call
    begin = ThenReleaseTests.begin
    write = ThenReleaseTests.write
    digest = ThenReleaseTests.digest
    pending = ThenReleaseTests.pending
    releases = ThenReleaseTests.releases

    def test_a_preempted_check_keeps_it_across_a_shutdown_and_releases_on_pass(self):
        item, job = self.pending("shutdown-preempted", status="queued", phase="queued_check",
                                 preemptions=[{"by": "r" * 8, "phase": "compile"}], phase_history=[{"phase": "compile"}])
        self.broker.request_shutdown()
        self.assertNotIn("revoked", job)
        self.assertIs(True, job["shutdown_requeue"])
        self.broker.stopping = False
        job["status"] = "completed"
        self.broker._then_release_pass()
        self.assertEqual(1, len(self.releases(item)))

    def test_a_preempted_check_is_queued_again_after_a_restart_and_releases_on_pass(self):
        item, job = self.pending("restart-preempted", status="queued", phase="queued_check", request_key="check-restart",
                                 preemptions=[{"by": "r" * 8, "phase": "compile"}], phase_history=[{"phase": "compile"}])
        self.broker._save(job)
        self.broker._save_work()
        old = self.broker
        old.request_shutdown()
        old.shutdown()
        # The startup requeue only (no queue run): the check must come back queued, not be started here.
        with patch.object(host.Broker, "_remove_job_containers", lambda self, job_id: True), \
                patch.object(host.Broker, "_start_next", lambda self, *a, **k: None):
            self.broker = host.Broker(old.state, self.runner)
        self.broker.pool = qm.Recorder()
        job = self.broker.jobs[job["job_id"]]
        item = next(i for i in self.broker.work.values() if i.get("task_id") == "restart-preempted")
        self.assertEqual(("queued", True), (job["status"], job.get("requeued_after_restart")))
        self.assertFalse(job.get("revoked"))
        self.assertEqual(job["job_id"], item["then_release"]["check"])
        job.update(status="completed", lease_until=time.time() + 600)
        self.broker._then_release_pass()
        self.assertEqual(1, len([j for j in self.broker.jobs.values() if j.get("task_id") == "restart-preempted"
                                 and j.get("operation") != "check"]))

    def test_owner_cancel_and_revoked_end_with_the_true_reason_and_one_note(self):
        board = self.broker.scheduler.board = Board()
        item, job = self.pending("shutdown-cancel", status="running")
        self.call("build_work", {"action": "check_release_cancel", "task_id": item["task_id"]})
        self.assertEqual(1, len([p for p in board.posts if p["to_task"] == item["task_id"]]))
        self.assertIn("cancelled by the task's owner", board.posts[-1]["text"])
        item, job = self.pending("shutdown-revoked", status="running", revoked=True, revoke_reason="revoked: build permission changed")
        self.broker._then_release_pass()
        self.assertIn("build permission changed", job["then_release_outcome"])
        self.assertEqual(1, len([p for p in board.posts if p["to_task"] == item["task_id"]]))


class EvidencePerKindTests(_Base):
    """#420: a red check blocks only when newer than the newest pass of its own kind."""
    setUp = ThenReleaseTests.setUp
    tearDown = ThenReleaseTests.tearDown
    call = ThenReleaseTests.call
    begin = ThenReleaseTests.begin
    write = ThenReleaseTests.write
    digest = ThenReleaseTests.digest

    def finish(self, label, *checks):
        item = self.begin(label)
        self.write(item, "README.md", label + "\n")
        digest = self.digest(item)
        now = time.time()
        for age, job_id, kind, extra in checks:
            self.broker.jobs[job_id] = {"job_id": job_id, "operation": "check", "status": "completed", "inputs_sha256": digest,
                                        "check_task": kind, "task_id": item["task_id"], "created_at": now - age,
                                        "ownership_id": item["key"], **extra}
        item["last_check_job_id"] = min(checks)[1]
        self.broker.pool = qm.Recorder()
        return lambda: self.call("build_work", {"action": "finish", "task_id": item["task_id"], "expected_inputs_sha256": digest,
                                                "if_checked": True})

    RED, GREEN = {"rust_tests": {"status": "failed"}}, {"rust_tests": {"status": "passed"}}

    def test_an_old_fail_and_a_new_pass_release_naming_the_check(self):
        result = self.finish("kind-old-red", (30, "old-red1", "test", self.RED), (5, "new-pass", "test", self.GREEN))()
        job = self.broker.jobs[result["job_id"]]
        self.assertEqual("new-pass", job["evidence_choice"]["job_id"])
        self.assertEqual(["old-red1"], job["evidence_choice"]["outweighed_failed"])

    def test_an_old_pass_and_a_new_fail_are_refused(self):
        with self.assertRaisesRegex(ValueError, "new-red1 .*failed on these inputs"):
            self.finish("kind-new-red", (30, "old-pass", "test", self.GREEN), (5, "new-red1", "test", self.RED))()

    def test_kinds_are_separate(self):
        compiled = {"feature_profile": "default", "tests_compiled": True}
        with self.assertRaisesRegex(ValueError, "old-red2 .*failed on these inputs"):
            self.finish("kind-separate", (30, "old-red2", "test", self.RED), (5, "new-comp", "check", compiled))()

    def test_cancelled_and_stale_checks_count_as_neither(self):
        result = self.finish("kind-stopped", (30, "the-pass", "test", self.GREEN),
                             (10, "cancel-1", "test", {**self.RED, "status": "cancelled"}),
                             (5, "stale-01", "test", {**self.RED, "status": "stale"}))()
        self.assertEqual("the-pass", self.broker.jobs[result["job_id"]]["evidence_choice"]["job_id"])

    def test_a_partial_ui_test_pass_never_outweighs_a_red_one(self):
        with self.assertRaisesRegex(ValueError, "ui-red01 .*failed on these inputs"):
            self.finish("kind-ui-partial", (30, "ui-red01", "ui_test", {"ui_test_result": {"status": "failed"}}),
                        (5, "ui-part1", "ui_test", {"ui_test_result": {"status": "passed", "partial": True}}))()


class RemergeMovesQueuedCheckTests(unittest.TestCase):
    """#451: a queued, unstarted check (and its release-when-passed) follows a clean re-merge; otherwise it ends now."""
    from test_then_release import CombinedCarryTests as _carry
    _base = _carry._base
    setUp = _carry.setUp
    tearDown = _carry.tearDown
    call = _carry.call
    begin = _carry.begin
    write = _carry.write
    publish = _carry.publish
    notes = _carry.notes
    stored = _carry.stored
    digest = _carry.digest

    def queued_check(self, item):
        job_id = str(uuid.uuid4())
        job = {"job_id": job_id, "request_key": "check-" + job_id, "operation": "check", "status": "queued",
               "phase": "queued_check", "check_task": "test", "task_id": item["task_id"], "inputs_sha256": self.digest(item),
               "ownership_id": item["key"], "user_id": item["user_id"], "workspace": item["workspace"], "created_at": time.time(),
               "then_release": {"requested_at": time.time(), "local": True, "ownership_epoch": item.get("ownership_epoch")}}
        self.broker.jobs[job_id] = job
        self.broker.check_runs[job_id] = (job, item, None, b"", job["inputs_sha256"], "test", 600, None)
        item["then_release"] = {"check": job_id, "at": time.time()}
        return job

    def test_a_clean_merge_moves_the_check_and_its_release_order(self):
        open_draft = self.begin("move-clean-open")
        released = self.begin("move-clean-ui")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.queued_check(open_draft)
        before = job["inputs_sha256"]
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        after = self.digest(open_draft)
        self.assertNotEqual(before, after)
        self.assertEqual(("queued", after), (job["status"], job["inputs_sha256"]))
        self.assertEqual(before, job["moved_inputs"][-1]["from"])
        self.assertNotIn(job["job_id"], self.broker.check_runs)  # rebuilt from the merged draft at its turn
        self.assertEqual(job["job_id"], open_draft["then_release"]["check"])

    def test_a_conflict_ends_the_check_now_with_the_reason(self):
        open_draft = self.begin("move-conflict-open")
        released = self.begin("move-conflict-rel")
        self.write(open_draft, "docs/r.md", "X\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "Y\nb\nc\nd\ne\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual("cancelled", job["status"])
        self.assertIn("changed the same lines", job["reason"])
        self.assertNotIn("then_release", open_draft)
        self.assertIn("changed the same lines", job["then_release_outcome"])

    def test_owner_bytes_changed_during_the_merge_end_the_check(self):
        open_draft = self.begin("move-owner-open")
        released = self.begin("move-owner-rel")
        self.write(open_draft, "docs/r.md", "A\nb\nc\nd\ne\n")
        self.write(released, "docs/r.md", "a\nb\nc\nd\nE\n")
        job = self.queued_check(open_draft)
        rel, _ = self.publish(released)
        rel["changed_paths"] = ["v3/docs/r.md"]
        stamps = iter(range(100))
        with patch.object(self.broker, "_draft_fingerprint", lambda tree: next(stamps)):
            self.broker._remerge_open_drafts(rel, released, self.runner.blob)
        self.assertEqual("cancelled", job["status"])
        self.assertIn("the draft changed while", job["reason"])
        self.assertNotIn("then_release", open_draft)


class FinishConflictCauseTests(_Base):
    """#490: a release order whose finish meets a merge conflict ends with the real cause, files and next step."""
    CONFLICT = {"task_id": "x", "status": "conflict", "promoted": False,
                "synchronization": {"status": "conflict", "conflicts": [{"path": "v3/docs/r.md"}, {"path": "v3/web/a.js"}],
                                    "guidance": "Live source and this task changed the same lines of the listed files."}}

    def test_then_release_conflict_note_names_cause_files_and_next_step(self):
        board = self.broker.scheduler.board = Board()
        item, job = self.pending("conflict-cause")
        self.broker.handle = lambda request: dict(self.CONFLICT)
        self.broker._then_release_pass()
        self.assertNotIn("then_release", item)  # ended: its frozen draft could not be rebased while it waited
        text = [p["text"] for p in board.posts if p["to_task"] == item["task_id"]]
        self.assertEqual(1, len(text))
        for part in ("status conflict", "docs/r.md, web/a.js", "keep_draft", "take_live", "revert", "rebase conflict-cause"):
            self.assertIn(part, text[0])
        self.assertIn("status conflict", job["then_release_outcome"])

    def test_install_order_conflict_ends_with_the_full_note(self):
        orders = InstallReleaseOrderTests("test_no_order_changes_nothing")
        orders.__dict__.update(self.__dict__)
        item = orders.ordered("conflict-install")
        orders.installed(item)
        orders.confirm(item)
        self.broker.handle = lambda request: dict(self.CONFLICT) if request["arguments"].get("action") == "finish" else \
            host.Broker.handle(self.broker, request)
        self.broker._install_release_pass()
        self.assertIn("conflicting files: docs/r.md, web/a.js", item["install_release_ended"]["outcome"])
        self.assertIn("keep_draft", orders.notes(item)[0])


if __name__ == "__main__":
    unittest.main()


class QueuedReleaseConflictTests(RemergeMovesQueuedCheckTests):
    """#523: a release that goes live tells each other task's queued release that no longer merges onto it."""
    test_a_clean_merge_moves_the_check_and_its_release_order = None
    test_a_conflict_ends_the_check_now_with_the_reason = None
    test_owner_bytes_changed_during_the_merge_end_the_check = None

    def queued_release(self, item):
        host = qm.host
        tree = Path(item["workspace_path"]).parent
        job_id = str(uuid.uuid4())
        folder = self.broker.state / job_id
        folder.mkdir(parents=True)
        (folder / "base.tar").write_bytes((tree / "baseline.tar").read_bytes())
        (folder / "task.tar").write_bytes(host.release.snapshot(tree, host.TASK_CONTEXT, host.context_digest))
        job = {"job_id": job_id, "operation": "build_deploy", "status": "queued", "isolated": True,
               "task_id": item["task_id"], "created_at": time.time()}
        self.broker.jobs[job_id] = job
        self.stored(item).update(status="closed", job_id=job_id)
        return job

    def land(self, released, mine, theirs):
        queued = self.begin("queued-" + released)
        landing = self.begin("landed-" + released)
        self.write(queued, "docs/r.md", mine)
        self.write(landing, "docs/r.md", theirs)
        job = self.queued_release(queued)
        rel, _ = self.publish(landing)
        rel["changed_paths"] = ["v3/docs/r.md"]
        host, held = qm.host, []
        original = host.release.candidate

        def merge(*args, **kwargs):
            held.append(self.broker.lock._lock._is_owned())
            return original(*args, **kwargs)
        with patch.object(host.release, "candidate", side_effect=merge):
            self.broker._remerge_open_drafts(rel, landing, self.runner.blob)
        return queued, job, held

    def test_a_queued_release_that_no_longer_merges_gets_the_note(self):
        queued, job, held = self.land("conflictrel", "X\nb\nc\nd\ne\n", "Y\nb\nc\nd\ne\n")
        notes = [t for t in self.notes(queued) if "queued release" in t]
        self.assertEqual(1, len(notes))
        for part in ("landed-conflictrel", "docs/r.md lines", "keep_draft", "take_live", "revert", job["job_id"][:8]):
            self.assertIn(part, notes[0])
        self.assertEqual("queued", job["status"])  # no cancel, queue untouched
        self.assertTrue(held)
        self.assertFalse(any(held))  # every merge ran outside the broker lock

    def test_a_queued_release_that_still_merges_gets_none(self):
        queued, job, held = self.land("cleanrel", "A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\n")
        self.assertFalse([t for t in self.notes(queued) if "queued release" in t])
        self.assertEqual("queued", job["status"])
        self.assertFalse(any(held))
