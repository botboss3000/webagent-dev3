"""Compile ahead on the sidekick (build-service/README.md "Compile ahead", scheduler.sidekick.compile_ahead).

One test or more per rule: off does nothing (no watcher, no adoption, no record); adoption only for an identical
key (one byte of source, the recipe, the dependency key or a stored byte different means the release compiles on the
server); a running build that fails leaves the result unused and nothing adopted; the sidekick rank order (a
release's test half pre-empts compile ahead, compile ahead pre-empts checks and the merged precheck); a pre-empted
compile is retried, a finished one never twice; the script adds only Cargo's messages to the release recipe; the
setting is validated; the sidekick runs the phase in its own ahead target."""
import hashlib
import importlib.util
import json
import tempfile
import time
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import test_queue_merge as qm

host = qm.host
SERVICE = Path(__file__).resolve().parents[1] / "build-service"
executor_module = host.executor_module
Executor = executor_module.Executor


def ahead_on(mode="on"):
    return patch.dict(host.CONFIG["scheduler"], {"sidekick": {"enabled": True, "compile_ahead": mode}})


def elf(text, build_id, strtab):
    """A minimal ELF64 file: loaded .text and build-id note, unloaded .strtab (where the symbol suffixes live)."""
    names = b"\0.text\0.note.gnu.build-id\0.strtab\0.shstrtab\0"
    blobs = [text, build_id, strtab, names]
    offset, layout = 64, []
    for blob in blobs:
        layout.append(offset)
        offset += len(blob)
    shoff = offset
    def header(name, kind, flags, address, at, size):
        return (name.to_bytes(4, "little") + kind.to_bytes(4, "little") + flags.to_bytes(8, "little") + address.to_bytes(8, "little")
                + at.to_bytes(8, "little") + size.to_bytes(8, "little") + bytes(24))
    sections = [bytes(64), header(1, 1, 0x6, 0x1000, layout[0], len(text)), header(7, 7, 0x2, 0x400, layout[1], len(build_id)),
                header(26, 3, 0, 0, layout[2], len(strtab)), header(34, 3, 0, 0, layout[3], len(names))]
    head = (b"\x7fELF\x02\x01\x01" + bytes(9) + bytes(24) + shoff.to_bytes(8, "little") + bytes(10)
            + (64).to_bytes(2, "little") + len(sections).to_bytes(2, "little") + (4).to_bytes(2, "little"))
    return head + b"".join(blobs) + b"".join(sections)


class AdoptionTests(unittest.TestCase):
    """Executor.ahead_adopt: the stored result for exactly this release's key, or nothing."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        runner = types.SimpleNamespace(compiler_runtime=lambda *a: {"image": "sha256:" + "7" * 64})
        self.scheduler = {"sidekick": {"enabled": True, "compile_ahead": "on"}}
        self.worker = Executor(runner, None, {"state_root": str(self.root), "scheduler": self.scheduler})
        self.application = self.root / "app"
        self.application.mkdir()
        (self.application / "Cargo.toml").write_text('[features]\ndev-boundaries = []\n')
        self.output = self.root / "output"
        (self.output / "target/release/deps").mkdir(parents=True)
        (self.output / "target/release/webagent-v3").write_bytes(b"server's own older build")
        self.job = {"job_id": "j", "release_mode": "dev", "dependency_cache": {"key": "d" * 64}}
        self.source = "s" * 64

    def tearDown(self):
        self.temp.cleanup()

    def store(self, source=None, extra=None, bodies=None):
        """A stored compile-ahead result, as ahead_store writes it."""
        argv = self.worker.ahead_argv(self.application)
        key = self.worker.ahead_key(source or self.source, argv, "d" * 64)
        folder = self.worker.ahead_store_root() / key
        files = {"release/" + name: (bodies or {}).get(name, ("ahead " + name).encode()) for name in executor_module.BINARIES}
        files["release/deps/webagent_v3-0123.d"] = b"x: /build/src/main.rs\n"
        files.update(extra or {})
        for relative, body in files.items():
            (folder / relative).parent.mkdir(parents=True, exist_ok=True)
            (folder / relative).write_bytes(body)
        receipt = {"key": key, "job_id": "ahead-job", "source_sha256": source or self.source, "argv": argv,
                   "dependency_key": "d" * 64, "compiler_recipe": self.worker.compiler_recipe(),
                   "environment": executor_module.AHEAD_ENVIRONMENT, "sidekick_program_sha256": self.worker.ahead_program_sha256(),
                   "files": {r: hashlib.sha256(b).hexdigest() for r, b in files.items()}, "sidekick_seconds": 63.3}
        (folder / "receipt.json").write_text(json.dumps(receipt))
        return folder, key

    def adopt(self, source=None):
        return self.worker.ahead_adopt(self.job, source or self.source, self.application, self.output, False)

    def test_identical_inputs_are_adopted_and_the_compile_is_skipped(self):
        _, key = self.store()
        log = self.adopt()
        self.assertIn("server compile skipped", log)
        self.assertEqual(b"ahead webagent-v3", (self.output / "target/release/webagent-v3").read_bytes())
        self.assertEqual(b"x: /build/src/main.rs\n", (self.output / "target/release/deps/webagent_v3-0123.d").read_bytes())
        record = self.job["compile_ahead"]
        self.assertEqual(("adopted", "ahead-job", key, 63.3), (record["decision"], record["reused_from"], record["key"],
                                                              record["compile_seconds_saved_estimate"]))
        (row,) = self.job["phase_timings"]
        self.assertEqual(("compile_release", "engine:rust1.90:release", "completed"), (row["phase"], row["recipe"], row["outcome"]))

    def test_one_byte_of_source_different_means_no_adoption(self):
        self.store()
        self.assertIsNone(self.adopt(source="s" * 63 + "t"))
        self.assertEqual(("not_used", "no_result_for_these_inputs"),
                         (self.job["compile_ahead"]["decision"], self.job["compile_ahead"]["reason"]))
        self.assertEqual(b"server's own older build", (self.output / "target/release/webagent-v3").read_bytes())

    def test_a_different_dependency_key_or_recipe_means_no_adoption(self):
        self.store()
        self.job["dependency_cache"] = {"key": "e" * 64}
        self.assertIsNone(self.adopt())
        self.job["dependency_cache"] = {"key": "d" * 64}
        with patch.object(Executor, "compiler_recipe", lambda self: "another-image"):
            self.assertIsNone(self.adopt())
        self.assertEqual("no_result_for_these_inputs", self.job["compile_ahead"]["reason"])

    def test_a_changed_stored_byte_means_no_adoption(self):
        folder, _ = self.store()
        (folder / "release/webagent-v3").write_bytes(b"ahead webagent-v4")
        self.assertIsNone(self.adopt())
        self.assertEqual("stored_bytes_changed", self.job["compile_ahead"]["reason"])
        self.assertEqual(b"server's own older build", (self.output / "target/release/webagent-v3").read_bytes())

    def test_a_receipt_bound_to_other_inputs_is_refused(self):
        folder, _ = self.store()
        receipt = json.loads((folder / "receipt.json").read_text())
        receipt["source_sha256"] = "t" * 64
        (folder / "receipt.json").write_text(json.dumps(receipt))
        self.assertIsNone(self.adopt())
        self.assertEqual("binding_differs", self.job["compile_ahead"]["reason"])

    def test_missing_binaries_mean_no_adoption(self):
        folder, _ = self.store()
        receipt = json.loads((folder / "receipt.json").read_text())
        receipt["files"].pop("release/webagent-mcp")
        (folder / "receipt.json").write_text(json.dumps(receipt))
        self.assertIsNone(self.adopt())
        self.assertEqual("binaries_missing", self.job["compile_ahead"]["reason"])

    def test_off_observe_or_stable_adopts_nothing(self):
        self.store()
        for mode in ("off", "observe"):
            self.scheduler["sidekick"]["compile_ahead"] = mode
            self.assertIsNone(self.adopt())
            self.assertNotIn("compile_ahead", self.job)
        self.scheduler["sidekick"]["compile_ahead"] = "on"
        self.job["release_mode"] = "stable"
        self.assertIsNone(self.adopt())
        self.worker.ahead_observe(self.job, self.source, self.application, self.output, False, 300.0)
        self.assertNotIn("compile_ahead", self.job)
        self.assertEqual(b"server's own older build", (self.output / "target/release/webagent-v3").read_bytes())

    def test_a_truncated_copy_is_caught_by_its_hash_and_everything_touched_is_removed(self):
        """A copy that fails half way leaves no foreign or truncated file under a name Cargo may trust: every file
        this touched is gone, so Cargo finds those outputs missing and rebuilds them, as for any missing output."""
        self.store()
        real = executor_module.shutil.copyfile
        def truncating(source, destination):
            real(source, destination)
            if Path(source).name == "webagent-v3":
                Path(destination).write_bytes(Path(destination).read_bytes()[:5])
        with patch.object(executor_module.shutil, "copyfile", truncating):
            self.assertIsNone(self.adopt())
        self.assertIn("differs from its hash", self.job["compile_ahead"]["reason"])
        release = self.output / "target/release"
        # The truncated copy never reached its name: the server's own file stays as it was.
        self.assertEqual(b"server's own older build", (release / "webagent-v3").read_bytes())
        self.assertEqual([], [p.name for p in release.rglob("*") if ".ahead-" in p.name])
        copied = [name for name in executor_module.BINARIES if name < "webagent-v3"]
        self.assertTrue(copied and not any((release / name).exists() for name in copied))
        self.assertFalse((release / "deps/webagent_v3-0123.d").exists())

    def test_observe_compares_and_never_adopts(self):
        text = b"\x90" * 64
        sidekick, server = elf(text, b"id-sidekick", b"anon.0.llvm.1\0"), elf(text, b"id-server!!", b"anon.0.llvm.22\0")
        other = elf(b"\xcc" * 64, b"id-sidekick", b"anon.0.llvm.1\0")
        self.store(bodies={"webagent-v3": sidekick, "webagent-mcp": other})
        release = self.output / "target/release"
        for name in executor_module.BINARIES:
            (release / name).write_bytes(("ahead " + name).encode())
        (release / "webagent-v3").write_bytes(server)
        (release / "webagent-mcp").write_bytes(elf(b"\x90" * 64, b"id-sidekick", b"anon.0.llvm.1\0"))
        self.scheduler["sidekick"]["compile_ahead"] = "observe"
        self.assertIsNone(self.adopt())
        self.worker.ahead_observe(self.job, self.source, self.application, self.output, False, 301.5)
        record = self.job["compile_ahead"]
        self.assertEqual(("observed", False, 301.5, 63.3, 301.5), (record["decision"], record["identical"], record["server_seconds"],
                                                                   record["sidekick_seconds"], record["would_have_saved"]))
        self.assertEqual("expected_difference", record["binaries"]["webagent-v3"])     # symbols and build-id only
        self.assertEqual("different", record["binaries"]["webagent-mcp"])              # loaded code differs
        self.assertEqual("identical", record["binaries"]["webagent-diagnostics"])
        self.assertEqual(server, (release / "webagent-v3").read_bytes())               # nothing adopted
        (release / "webagent-mcp").write_bytes(other)
        self.worker.ahead_observe(self.job, self.source, self.application, self.output, False, 301.5)
        self.assertIs(True, self.job["compile_ahead"]["identical"])

    def test_the_key_covers_environment_program_and_features(self):
        argv = self.worker.ahead_argv(self.application)
        key = self.worker.ahead_key(self.source, argv, "d" * 64)
        self.assertIn("webagent-v3/dev-boundaries", argv[2])                   # the root's feature set is in the argv
        (self.application / "Cargo.toml").write_text("[features]\n")
        self.assertNotEqual(key, self.worker.ahead_key(self.source, self.worker.ahead_argv(self.application), "d" * 64))
        with patch.dict(executor_module.AHEAD_ENVIRONMENT, {"RUSTFLAGS": "-C target-cpu=native"}):
            self.assertNotEqual(key, self.worker.ahead_key(self.source, argv, "d" * 64))
        with patch.object(Executor, "sidekick_program", staticmethod(lambda: b"another sidekick program")):
            self.assertNotEqual(key, self.worker.ahead_key(self.source, argv, "d" * 64))

    def test_the_environment_in_the_key_is_what_both_machines_set(self):
        environment = executor_module.AHEAD_ENVIRONMENT
        self.assertEqual(executor_module.RUSTFLAGS, environment["RUSTFLAGS"])
        self.assertNotIn("remap-path-prefix", executor_module.RUSTFLAGS)
        self.assertNotIn("target-cpu", executor_module.RUSTFLAGS)
        server = (SERVICE / "executor.py").read_text()
        spec = importlib.util.spec_from_file_location("ahead_sidekick_env", SERVICE / "sidekick.py")
        sidekick = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sidekick)
        remote = (SERVICE / "sidekick.py").read_text()
        self.assertEqual(executor_module.RUSTFLAGS, sidekick.RUSTFLAGS)
        for name in ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_PROFILE_RELEASE_DEBUG", "CARGO_HOME", "CARGO_TARGET_DIR"):
            assignment = '"%s=%s"' % (name, environment[name])
            self.assertIn(assignment, server, name)
            self.assertIn(assignment, remote, name)
        self.assertIn('"CARGO_INCREMENTAL="+incremental', remote)
        self.assertEqual("1", Executor.incremental({"cargo_incremental": True}, "engine:rust1.90:release"))
        self.assertIn('"-w","/build"', server)
        self.assertIn('"-w","/build"', remote)

    def test_the_script_adds_only_cargo_messages_to_the_release_recipe(self):
        argv = self.worker.ahead_argv(self.application)
        self.assertEqual(Executor.live_recipe(False, True, boundaries=True), argv)
        script = executor_module.ahead_script(argv)[2].split("\n")
        original = argv[2].split("\n")
        self.assertEqual(original[0], script[0])
        build = next(line for line in original if line.startswith("cargo build "))
        self.assertIn(build + " --message-format=json-render-diagnostics > /output/ahead-messages.json", script)
        self.assertNotIn("message-format", Executor.live_recipe(False, True, boundaries=True)[2])
        self.assertEqual("foo-ab12.d", Executor.ahead_dep_info("libfoo-ab12.rlib"))
        self.assertEqual("webagent_v3-ab12.d", Executor.ahead_dep_info("webagent_v3-ab12"))
        self.assertEqual("libc-ab12.d", Executor.ahead_dep_info("liblibc-ab12.rmeta"))

    def test_rank_order_on_the_sidekick(self):
        rank = Executor.sidekick_rank
        release, ahead = {"operation": "build_deploy"}, {"operation": "check", "check_task": "compile_ahead"}
        check, precheck = {"operation": "check"}, {"operation": "check", "sidekick_priority": 2}
        self.assertEqual([0, 0.5, 1, 2], [rank(release), rank(ahead), rank(check), rank(precheck)])
        self.assertEqual(-1, rank({}))

    def test_a_pre_empted_compile_is_reported_as_cancelled(self):
        """The release's test half cancels the ahead job's hold: its phase fails and it raises PermissionError."""
        released = []
        self.worker.preempted = {"ahead": "release-1"}
        job = {"job_id": "ahead", "dependency_cache": {"key": "d" * 64}}
        runner = self.worker.runner
        runner.execution_application_blob = lambda blob: blob
        runner.execution_source_digest = runner.execution_compile_digest = lambda path: self.source
        with patch.object(Executor, "sidekick_json", lambda self, s, *w, **k: {"version": 6, "code_sha256": self.ahead_program_sha256()}), \
             patch.object(Executor, "dependencies", lambda self, *a, **k: ""), \
             patch.object(Executor, "sidekick_remote", lambda self, *a: {"settings": {}, "image": "i", "cargo_key": "k"}), \
             patch.object(Executor, "phase", lambda self, *a, **k: (_ for _ in ()).throw(RuntimeError("connection closed"))), \
             patch.object(Executor, "sidekick_release", lambda self, s, j, result: released.append(result)):
            with self.assertRaises(PermissionError):
                self.worker.compile_ahead(job, b"blob", lambda path, blob: path.mkdir(parents=True, exist_ok=True), {}, {})
        self.assertEqual(["cancelled"], released)
        self.assertNotIn("ahead", self.worker.preempted)

    def test_a_new_lock_file_runs_the_download_step_when_the_broker_allows_it(self):
        """12-21: 4fedc77e declined 7d5dfce4 (a release adding a crate, so a new dependency key) with "no verified
        offline dependencies"; the broker now lets the ahead job run the locked download step, as the merged precheck."""
        for allowed in (True, False):
            prepares = []
            job = {"job_id": "ahead", **({"dependency_fetch_allowed": True} if allowed else {})}
            runner = self.worker.runner
            runner.execution_application_blob = lambda blob: blob
            runner.execution_source_digest = runner.execution_compile_digest = lambda path: self.source
            def dependencies(self, job, source, output, prepare=False, timeout=600):
                prepares.append(prepare)
                raise ValueError(executor_module.DEPENDENCY_MISS + ": key")
            with patch.object(Executor, "sidekick_json", lambda self, s, *w, **k: {"version": 6, "code_sha256": self.ahead_program_sha256()}), \
                 patch.object(Executor, "dependencies", dependencies), \
                 patch.object(Executor, "sidekick_release", lambda self, s, j, result: None):
                with self.assertRaises(executor_module.SidekickDeclined):
                    self.worker.compile_ahead(job, b"blob", lambda path, blob: path.mkdir(parents=True, exist_ok=True), {}, {})
            self.assertEqual([allowed], prepares)

    def test_an_old_sidekick_program_declines(self):
        with patch.object(Executor, "sidekick_json", lambda self, s, *w, **k: {"version": 5}), \
             patch.object(Executor, "sidekick_release", lambda self, s, j, result: None):
            with self.assertRaises(executor_module.SidekickDeclined):
                self.worker.compile_ahead({"job_id": "a"}, b"", lambda *a: None, {}, {})


class SidekickStub:
    def __init__(self):
        self.busy, self.claims, self.released, self.compiles, self.outcome = False, [], [], [], None

    def sidekick(self, job, state=None):
        return {"host": "nuc"}

    def sidekick_state(self):
        return {}

    def sidekick_claim(self, job, settings, state):
        self.claims.append((job["job_id"], Executor.sidekick_rank(job)))
        if self.busy:
            raise executor_module.SidekickDeclined("sidekick busy: another job holds it")
        state["held"] = True

    def sidekick_release(self, settings, job, result):
        self.released.append(result)

    def compile_ahead(self, job, blob, extract, settings, state):
        self.compiles.append((job, host.release.entries(blob, host.context_digest)))
        if self.outcome is not None:
            raise self.outcome
        return "k" * 64, "compiled ahead\n"


class HostTests(unittest.TestCase):
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued

    def stub(self):
        self.runner.executor = SidekickStub()
        return self.runner.executor

    def building(self, claim="passed"):
        job_id = qm.uuid.uuid4().hex[:8] + "-0000-4000-8000-" + "0" * 12
        candidate = qm.fixtures.context(extra={**qm.CRATES, "v3/crates/b/src/lib.rs": "pub fn b() { 2; }\n"})
        folder = self.state / job_id
        folder.mkdir(parents=True)
        (folder / "candidate.tar").write_bytes(candidate)
        job = {"job_id": job_id, "operation": "build_deploy", "status": "running", "created_at": 0, "isolated": True,
               "inputs_sha256": host.context_digest(candidate)[0], **({"sidekick": {"decision": claim}} if claim else {})}
        self.broker.jobs[job_id] = job
        self.broker.active_jobs.add(job_id)
        return job

    def tick(self, mode="on"):
        runs = []
        with ahead_on(mode), patch.object(host.Broker, "_ahead_run", lambda broker, *args: runs.append(args)):
            identity = self.broker._ahead_tick()
        for args in runs:
            with ahead_on(mode):
                self.broker._ahead_run(*args)
        return identity

    def jobs(self):
        return [j for j in self.broker.jobs.values() if j.get("check_task") == "compile_ahead"]

    def test_off_free_slot_or_the_builds_own_test_half_does_nothing(self):
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed"})
        build = self.building(claim=None)
        self.assertIsNone(self.tick(mode="off"))                # the setting off
        self.assertIsNone(self.tick())                          # the build has not claimed the sidekick yet
        build["sidekick"] = {"decision": "started"}
        self.assertIsNone(self.tick())                          # its test half holds the sidekick
        self.broker.active_jobs.discard(build["job_id"])
        self.assertIsNone(self.tick())                          # no build holds the slot
        self.assertEqual(([], []), (sidekick.claims, self.jobs()))

    def test_compiles_the_next_release_on_top_of_the_running_build_at_its_own_rank(self):
        sidekick = self.stub()
        a = self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        build = self.building()
        self.assertIsNotNone(self.tick())
        (job,) = self.jobs()
        self.assertEqual([(job["job_id"], 0.5)], sidekick.claims)
        compiled = sidekick.compiles[0][1]
        self.assertEqual(b"pub fn b() { 2; }\n", compiled["v3/crates/b/src/lib.rs"][1])      # the running build's change
        self.assertEqual(b"changed a", compiled["v3/crates/a/src/lib.rs"][1])                  # the next release's own
        self.assertEqual(([a["job_id"]], build["job_id"]), (job["compile_ahead"]["members"], job["compile_ahead"]["base_job"]))
        self.assertEqual("completed", job["status"])
        self.assertEqual(set(), self.broker.scheduler.job_scopes(job))                          # never execution:rust-build
        self.assertEqual(("queued", "waiting"), (a["status"], a["phase"]))                      # nobody else changes
        self.assertIsNone(self.tick())                                                          # never compiled twice
        self.assertEqual(1, len(sidekick.compiles))

    def test_a_release_that_conflicts_with_the_running_build_compiles_on_published_source(self):
        """Release 6 (decf94bb, 12-21): stacking on the running build refused a shared Cargo.toml edit and nothing
        was compiled. The release can only start if that build fails, and then on published source: compile that,
        byte for byte what the release itself merges then."""
        sidekick = self.stub()
        a = self.queued({"v3/crates/b/src/lib.rs": "pub fn b() { 3; }\n"})    # the running build changes this line too
        build = self.building()
        self.assertIsNotNone(self.tick())
        (job,) = self.jobs()
        self.assertEqual("completed", job["status"])
        self.assertIsNone(job["compile_ahead"]["base_job"])
        self.assertIn("source conflict: crates/b/src/lib.rs", job["compile_ahead"]["stacking_conflict"])
        published = self.broker._current_release_blob()
        expected, _, _ = self.broker._merge_candidate([a], published, self.broker._checkout_live())
        self.assertEqual(host.release.entries(expected, host.context_digest), sidekick.compiles[0][1])
        self.assertEqual(b"pub fn b() { 3; }\n", sidekick.compiles[0][1]["v3/crates/b/src/lib.rs"][1])
        self.assertIsNone(self.tick())                                                          # never compiled twice
        self.assertEqual(1, len(sidekick.compiles))
        self.assertEqual(("running", "queued"), (build["status"], a["status"]))

    def test_a_pre_empted_or_busy_compile_is_retried(self):
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building()
        sidekick.busy = True
        self.tick()
        self.assertEqual([], self.jobs())                                    # never recorded
        sidekick.busy = False
        sidekick.outcome = PermissionError("pre-empted by release r")
        self.tick()
        (job,) = self.jobs()
        self.assertEqual("cancelled", job["status"])
        sidekick.outcome = None
        self.tick()                                                         # tried again, on the warm ahead target
        self.assertEqual(["cancelled", "completed"], sorted(j["status"] for j in self.jobs()))

    def test_a_stopped_compile_releases_its_phase_records(self):
        # Night R: compile ahead runs the dependency phase here and a starting release stops it routinely; its leftover
        # recovery_required row would block every admission (issue 325).
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building()
        seen = []
        sidekick.outcome = PermissionError("pre-empted by release r")
        with patch.object(self.broker.resources, "reconcile_stopped", lambda job: seen.append(job["status"]) or []):
            self.tick()
        self.assertEqual(["cancelled"], seen)

    def test_a_running_build_that_fails_leaves_nothing_adopted(self):
        """The result was keyed on the failed build's candidate plus the release; the release now starts on published
        source, so its own key differs and ahead_adopt finds nothing (AdoptionTests); here: no new compile starts
        for a build that no longer runs, and a compile whose build ended while claiming is cancelled unrecorded."""
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        build = self.building()
        runs = []
        with ahead_on(), patch.object(host.Broker, "_ahead_run", lambda broker, *args: runs.append(args)):
            self.broker._ahead_tick()
        build.update(status="failed")
        self.broker.active_jobs.discard(build["job_id"])
        with ahead_on():
            self.broker._ahead_run(*runs[0])
        self.assertEqual([], self.jobs())
        self.assertEqual(["cancelled"], sidekick.released)
        self.assertIsNone(self.tick())

    def test_observe_compiles_ahead_too(self):
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building()
        self.assertIsNotNone(self.tick(mode="observe"))
        self.assertEqual(1, len(sidekick.compiles))

    def test_a_stable_release_is_never_compiled_ahead(self):
        sidekick = self.stub()
        stable = self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        stable["release_mode"] = "stable"
        self.building()
        self.assertIsNone(self.tick())
        self.assertEqual(([], []), (sidekick.claims, self.jobs()))

    def test_a_failed_compile_is_recorded_and_never_repeated(self):
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building()
        sidekick.outcome = RuntimeError("error: could not compile `a`")
        self.tick()
        (job,) = self.jobs()
        self.assertEqual("failed", job["status"])
        self.assertIn("compiles on the server as usual", job["reason"])
        self.tick()
        self.assertEqual(1, len(sidekick.compiles))


class AgreementTests(unittest.TestCase):
    def test_the_watcher_and_the_adoption_step_read_the_same_switch(self):
        """Both read the configuration loaded at broker start: a live edit of the installed file changes neither
        until a restart, so the sidekick never compiles ahead for a broker that would not look for the result."""
        with tempfile.TemporaryDirectory() as state:
            worker = Executor(types.SimpleNamespace(compiler_runtime=lambda *a: {"image": "sha256:" + "7" * 64}), None, host.CONFIG)
            broker = types.SimpleNamespace(_merge_settings=lambda: {"sidekick": {"enabled": True, "compile_ahead": "on"}})
            for side in ({"enabled": True, "compile_ahead": "off"}, {"enabled": True, "compile_ahead": "observe"},
                         {"enabled": True, "compile_ahead": "on"}, {"enabled": False, "compile_ahead": "on"}, {}):
                with patch.dict(host.CONFIG["scheduler"], {"sidekick": side}):
                    self.assertEqual(worker.ahead_mode() != "off", host.Broker._ahead_on(broker), side)
                    self.assertEqual(worker.ahead_mode() != "off", host.Broker._ahead_on(broker, {"sidekick": {"enabled": True, "compile_ahead": "on"}}), side)


class SettingTests(unittest.TestCase):
    def test_default_off_and_validated(self):
        spec = importlib.util.spec_from_file_location("ahead_config", SERVICE / "config.py")
        config = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(config)
        defaults = config.scheduler_defaults()
        self.assertEqual("off", defaults["sidekick"]["compile_ahead"])
        for wrong in ("yes", True, False, None, "ON"):
            with self.assertRaises(ValueError):
                config.validate({**config.defaults(), "scheduler": {**defaults, "sidekick": {**defaults["sidekick"], "compile_ahead": wrong}}})
        for mode in ("off", "observe", "on"):
            try:
                config.validate({**config.defaults(), "scheduler": {**defaults, "sidekick": {**defaults["sidekick"], "compile_ahead": mode}}})
            except Exception as error:  # later host checks (service accounts) may refuse in a sandbox, never for this key
                self.assertNotIn("compile_ahead", str(error))
                self.assertNotEqual("Invalid scheduler policy", str(error))  # the key is registered at all
                self.assertNotIn("Invalid scheduler policy: unknown", str(error))  # (12-21: unknown keys are named)

    def test_sidekick_runs_the_phase_in_its_own_ahead_target(self):
        spec = importlib.util.spec_from_file_location("ahead_sidekick", SERVICE / "sidekick.py")
        sidekick = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sidekick)
        self.assertGreaterEqual(sidekick.VERSION, executor_module.AHEAD_SIDEKICK_VERSION)
        self.assertIn("compile_release", sidekick.PHASES)
        self.assertEqual(sidekick.OUTPUT / "ahead", sidekick.AHEAD)
        self.assertIn('{"replay":REPLAY,"ahead":AHEAD}.get(request.get("output"),OUTPUT)', (SERVICE / "sidekick.py").read_text())


if __name__ == "__main__":
    unittest.main()


class UnreadEntryTests(unittest.TestCase):
    """AHEAD_UNREAD: the ahead key leaves out the context entries the Rust build never reads (12-21: b5956cd3 lost its
    finished ahead result to group E's build-service/host.py alone); ahead_store refuses a result whose build read any."""

    TREE = {"v3/Cargo.toml": "[workspace]\n", "v3/Cargo.lock": "", "v3/Dockerfile": "FROM x\n", "v3/src/main.rs": "fn main() {}\n", "v3/crates/a/src/lib.rs": "pub fn a() {}\n",
            "v3/config/system/c.json": "{}\n", "v3/build-service/host.py": "x = 1\n", "v3/tests/test_a.py": "",
            "v3/docs/a.md": "a\n", "v3/README.md": "r\n", "v3/ui/a.js": "a\n", "v3/web/a.js": "a\n", "v3/tools/a.py": "a\n", "v3/brand/a.json": "a\n"}

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        for name, text in self.TREE.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text)

    def tearDown(self):
        self.temp.cleanup()

    def digests(self):
        return host.Runner.execution_compile_digest(self.root), host.Runner.execution_source_digest(self.root)

    def test_every_unread_entry_is_a_context_entry(self):
        self.assertLessEqual(set(executor_module.AHEAD_UNREAD), set(host.CONTEXT))   # a typo would leave nothing out

    def test_a_change_under_an_unread_entry_keeps_the_compile_digest(self):
        compiled, full = self.digests()
        for entry in executor_module.AHEAD_UNREAD:
            name = next(n for n in self.TREE if n == entry or n.startswith(entry + "/"))
            (self.root / name).write_text("changed\n")
        (self.root / "v3/docs/new.md").write_text("new\n")
        self.assertEqual(compiled, self.digests()[0])
        self.assertNotEqual(full, self.digests()[1])

    def test_a_change_the_rust_build_reads_changes_the_compile_digest(self):
        for name in ("v3/crates/a/src/lib.rs", "v3/config/system/c.json", "v3/Cargo.toml"):
            before = self.digests()[0]
            (self.root / name).write_text("changed " + name + "\n")
            self.assertNotEqual(before, self.digests()[0], name)

    def test_a_new_context_entry_stays_in_the_compile_digest(self):
        """A deny list: a folder added to CONTEXT later (one Rust might read) is in the key unless named in AHEAD_UNREAD."""
        (self.root / "v3/assets").mkdir()
        (self.root / "v3/assets/a.bin").write_text("one\n")
        with patch.object(host, "CONTEXT", host.CONTEXT + ("v3/assets",)), \
             patch.object(host, "TASK_CONTEXT", host.TASK_CONTEXT + ("v3/assets",)):
            before = self.digests()[0]
            (self.root / "v3/assets/a.bin").write_text("two\n")
            self.assertNotEqual(before, self.digests()[0])


class UnreadReadTests(unittest.TestCase):
    """Executor.ahead_unread_read: every way the ahead build reads a file, checked against AHEAD_UNREAD."""

    REGISTRY = "registry+https://github.com/rust-lang/crates.io-index#zstd-sys@2.0.15"

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.output = Path(self.temp.name)
        (self.output / "ahead/target/release/deps").mkdir(parents=True)
        self.worker = Executor(types.SimpleNamespace(), None, {"state_root": str(self.output), "scheduler": {}})
        self.messages, self.infos = [], []
        # Today's tree (measured 12-21): the root and catalog build scripts, a third-party script naming no path.
        self.script("path+file:///build#0.1.0", "webagent-v3-fc3e", ["src/diagnostics_plugin", "abilities/Administrator/git_control/remote"])
        self.script("path+file:///build/crates/modules/abilities/catalog#webagent-native-catalog@0.1.0", "webagent-native-catalog-a030",
                    ["../../../../abilities/Administrator/git_control/remote/reads.rs"])
        self.script(self.REGISTRY, "zstd-sys-12d2", [])
        self.artifact("path+file:///build/crates/a#0.1.0", "/build/crates/a/Cargo.toml", "/build/crates/a/src/lib.rs")
        self.info("webagent_v3-1.d", "/output/target/release/deps/webagent_v3-1.d: /build/src/main.rs /build/config/system/c.json "
                                     "/output/cargo/registry/src/x/lib.rs\n\n/build/src/main.rs:\n# env-dep:CARGO_PKG_NAME=webagent-v3\n")

    def tearDown(self):
        self.temp.cleanup()

    def script(self, package, folder, watched):
        self.messages.append({"reason": "build-script-executed", "package_id": package,
                              "out_dir": "/output/target/release/build/" + folder + "/out"})
        path = self.output / "ahead/target/release/build" / folder / "output"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join("cargo:rerun-if-changed=" + w + "\n" for w in watched) + "cargo:rustc-cfg=x\n")

    def artifact(self, package, manifest, source):
        self.messages.append({"reason": "compiler-artifact", "package_id": package, "manifest_path": manifest,
                              "target": {"src_path": source}, "fresh": True})

    def info(self, name, text):
        (self.output / "ahead/target/release/deps" / name).write_text(text)
        self.infos.append(name)

    def read(self):
        (self.output / "ahead/ahead-messages.json").write_text("\n".join(json.dumps(m) for m in self.messages) + "\nnot json\n")
        with patch.object(Executor, "sidekick_fetch", lambda self, *a: None):
            return self.worker.ahead_unread_read({}, {"job_id": "a"}, self.output, self.infos)

    def test_todays_build_reads_nothing_left_out(self):
        self.assertIsNone(self.read())

    def test_an_include_under_an_unread_entry_is_found(self):
        self.info("webagent_webapp-2.d", "/output/target/release/deps/webagent_webapp-2.d: /build/crates/w/src/lib.rs "
                                         "/build/crates/w/src/../../../web/app.js\n")
        self.assertEqual("/build/web/app.js", self.read())

    def test_a_build_script_path_under_an_unread_entry_is_found(self):
        self.script("path+file:///build/crates/b#0.1.0", "b-1", ["../../tools/bridge.py"])
        self.assertEqual("/build/tools/bridge.py", self.read())

    def test_a_workspace_build_script_naming_no_path_watches_its_whole_package(self):
        self.script("path+file:///build#0.1.0", "webagent-v3-0000", [])          # the root: holds every unread entry
        self.assertEqual("/build", self.read())

    def test_a_build_script_watching_a_folder_that_holds_an_unread_entry_is_found(self):
        self.script("path+file:///build/crates/b#0.1.0", "b-1", ["../.."])
        self.assertEqual("/build", self.read())

    def test_a_workspace_member_under_an_unread_entry_is_found(self):
        self.artifact("path+file:///build/tools/x#0.1.0", "/build/tools/x/Cargo.toml", "/build/tools/x/src/main.rs")
        self.assertEqual("/build/tools/x/Cargo.toml", self.read())

    def test_an_unrecognised_build_script_output_is_refused(self):
        self.messages.append({"reason": "build-script-executed", "package_id": "path+file:///build/crates/c#0.1.0",
                              "out_dir": "/elsewhere/out"})
        self.assertIn("build script output", self.read())

    def test_a_result_whose_build_read_one_is_not_stored(self):
        self.info("webagent_webapp-2.d", "x: /build/docs/a.md\n")
        prefix = "/output/target/release/"
        (self.output / "ahead/ahead-files.txt").write_text("".join(prefix + b + "\n" for b in executor_module.BINARIES))
        (self.output / "ahead/ahead-units.txt").write_text(prefix + "deps/webagent_webapp-2\n")
        for name in executor_module.BINARIES:
            (self.output / "ahead/target/release" / name).write_bytes(b"binary")
        job = {"job_id": "a", "compile_ahead": {}}
        with self.assertRaises(executor_module.SidekickDeclined) as raised:
            with patch.object(Executor, "ahead_unread_read", lambda self, s, j, o, infos: "/build/docs/a.md"), \
                 patch.object(Executor, "sidekick_fetch", lambda self, *a: None):
                self.worker.ahead_store(job, {}, self.output, "k" * 64, "s" * 64, ["sh"], "d" * 64, 1.0)
        self.assertIn("/build/docs/a.md", str(raised.exception))
        self.assertEqual("/build/docs/a.md", job["compile_ahead"]["unread_read"])
        self.assertFalse(self.worker.ahead_store_root().exists() and any(self.worker.ahead_store_root().iterdir()))


class AheadTickHoldTests(unittest.TestCase):
    """5c patch 1 (12-23): _ahead_tick reads install-lineage.json and the sidekick state before the broker lock, so a
    slow disk can no longer hold every request behind it (66-86 s on 12-23 10:19), and the tick's time is recorded
    per step with the lock wait apart from the hold."""
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued
    stub = HostTests.stub
    building = HostTests.building
    tick = HostTests.tick

    def test_no_file_is_read_while_the_lock_is_held(self):
        sidekick = self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building(claim=None)
        lock = self.broker.lock
        held_reads = []
        lifecycle = self.broker._lifecycle()
        real_lineage = lifecycle.read_lineage
        def lineage(root):
            held_reads.append(("lineage", lock.holder_ident == host.threading.get_ident()))
            return real_lineage(root)
        def state():
            held_reads.append(("state", lock.holder_ident == host.threading.get_ident()))
            return {}
        sidekick.sidekick_state = state
        with patch.object(lifecycle, "read_lineage", lineage):
            self.tick()
        self.assertIn(("lineage", False), held_reads)
        self.assertIn(("state", False), held_reads)
        self.assertNotIn(True, [held for _, held in held_reads])

    def test_the_tick_records_its_lock_wait_apart_from_its_hold(self):
        self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building()
        host._PERF["steps"].clear()  # it keeps only the last 300, so a position in it does not
        self.tick()
        self.assertEqual([], [s for s in host._PERF["steps"] if s["step"].startswith("ahead_tick")],
                         "short steps are left out: idle ticks would fill the 300 kept")
        host._PERF["steps"].clear()  # it keeps only the last 300, so a position in it does not
        with patch.dict(host.PERF_FLOOR_SECONDS, clear=True):
            self.tick()
        steps = [s["step"] for s in host._PERF["steps"]]
        self.assertEqual(["ahead_tick.reads", "ahead_tick.lock_wait", "ahead_tick.held"], steps[:3])

    def test_an_early_return_inside_the_hold_is_still_timed(self):
        self.stub()
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        self.building(claim="started")                    # its test half holds the sidekick: returns inside the hold
        host._PERF["steps"].clear()  # it keeps only the last 300, so a position in it does not
        with ahead_on():
            self.broker._ahead_watching = True
            self.broker.stopping = False
            calls = []
            original = host.Broker._ahead_tick
            def once(broker):
                calls.append(1)
                broker._ahead_watching = False
                return original(broker)
            with patch.object(host.Broker, "_ahead_tick", once), patch.dict(host.PERF_FLOOR_SECONDS, clear=True):
                self.broker._ahead_watch()
        steps = [s["step"] for s in host._PERF["steps"]]
        self.assertEqual(["ahead_tick.reads", "ahead_tick.lock_wait", "ahead_tick.rest"], steps)
        self.assertIsNone(getattr(host._PERF_LOCAL, "active", None))


class QueueTickWaitTests(unittest.TestCase):
    """5c patch 1: queue_tick records the time it waited for the lock (queue_tick.lock_wait) apart from what it did
    while holding it; on 12-23 queue_tick.queued_test showed 33 s that was a wait, not a hold."""
    setUp = qm.QueueMergeTests.setUp
    tearDown = qm.QueueMergeTests.tearDown
    queued = qm.QueueMergeTests.queued

    def test_a_tick_that_waited_for_the_lock_records_the_wait_as_lock_wait(self):
        self.queued({"v3/crates/a/src/lib.rs": "changed a"})
        entered, release = host.threading.Event(), host.threading.Event()
        def holder():
            with self.broker.lock:
                entered.set()
                release.wait(5)
        thread = host.threading.Thread(target=holder)
        thread.start()
        self.assertTrue(entered.wait(5))
        host.threading.Timer(0.4, release.set).start()
        host._PERF["steps"].clear()  # it keeps only the last 300, so a position in it does not
        with patch.object(host.Broker, "_start_next", lambda broker: None):
            self.assertTrue(self.broker.queue_tick())
        thread.join(5)
        steps = {s["step"]: s["seconds"] for s in host._PERF["steps"]}
        self.assertGreaterEqual(steps["queue_tick.lock_wait"], 0.3)
        self.assertLess(steps["queue_tick.queued_test"], 0.3)
