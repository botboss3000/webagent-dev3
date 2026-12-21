"""Seed eligibility from what an execution compiled (12-21). Real case: from 05:54 every Rust release seeded from the same
release cf01e9e6, because each newer execution's candidate.tar had been rewritten by its publication rebase onto broker
and test changes that landed meanwhile (c803ec53: 18 tests/ and build-service/ files; 6ab94190: build_work.tool.json),
so "previous_execution_source_differs_from_candidate" refused them while their source folders still equalled the
inputs they compiled (verified.json); the job folder holding candidate.tar is also pruned after two hours. Compile
times grew 180 -> 379 s as the seed fell 7 -> 80 Rust inputs behind."""
import json
import unittest
import uuid

import test_scheduler_executor as tse

module = tse.module
fixtures = tse.fixtures

# The files 12-21 publication rebases merged into c803ec53's candidate after its compile (none is compiled).
REBASED = {"v3/tests/test_queue_merge.py": "group B test", "v3/tests/test_scheduler_broker.py": "group B test",
           "v3/build-service/scheduler-defaults.json": "{\"group\": \"B\"}"}


class CompiledInputsSeedTests(unittest.TestCase):
    setUp = tse.CacheTests.setUp
    tearDown = tse.CacheTests.tearDown
    candidate = tse.CacheTests.candidate
    output = tse.CacheTests.output
    previous_cargo_cache = tse.CacheTests.previous_cargo_cache
    changed_seed = tse.CacheTests.changed_seed

    def completed(self, record="compiled-inputs"):
        """A completed execution (same inputs as this job) recording what it compiled, as an engine now does."""
        previous, blob, job, _, _ = self.changed_seed({})
        self.worker.runner.execution_source_blob = fixtures.host.Runner.execution_source_blob
        execution = self.root / "execution" / previous
        digest = fixtures.host.Runner.execution_source_digest(execution / "source")
        if record == "compiled-inputs":
            (execution / "output/compiled-inputs.json").write_text(json.dumps({"inputs_sha256": digest}))
        elif record == "verified":
            (execution / "verified.json").write_text(json.dumps({"inputs_sha256": digest, "artifacts": {}}))
        return previous, blob, job, execution

    def rebase_at_publication(self, previous):
        """What the publication rebase does: candidate.tar becomes the merged candidate."""
        (self.root / previous / "candidate.tar").write_bytes(self.candidate(REBASED))

    def test_a_candidate_rewritten_by_the_publication_rebase_still_seeds(self):
        for record in ("compiled-inputs", "verified"):
            self.job = {"job_id": str(uuid.uuid4())}
            previous, blob, job, _ = self.completed(record)
            self.rebase_at_publication(previous)
            self.assertTrue(self.worker.seed_cargo_cache(self.job, blob, job / "output"), record)
            self.assertEqual(previous, self.job["cargo_cache_seed"]["job_id"])
            self.assertNotIn("previous_execution_source_differs_from_candidate",
                             [r["reason"] for r in self.job.get("cargo_cache_rejections", [])])

    def test_a_pruned_job_folder_does_not_stop_the_seed(self):
        """cf01e9e6 12-21: its job folder (candidate.tar) was pruned while its execution kept target and record."""
        previous, blob, job, _ = self.completed("verified")
        (self.root / previous / "candidate.tar").unlink()
        self.assertTrue(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        self.assertEqual(previous, self.job["cargo_cache_seed"]["job_id"])

    def test_a_source_folder_that_changed_after_the_compile_never_seeds(self):
        previous, blob, job, execution = self.completed()
        (execution / "source/v3/config/embedded.json").write_text("changed after the compile")
        self.assertFalse(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        self.assertIn({"job_id": previous, "reason": "previous_execution_source_differs_from_compiled_inputs"},
                      self.job["cargo_cache_rejections"])

    def test_without_a_record_the_candidate_rule_still_applies(self):
        previous, blob, job, _, _ = self.changed_seed({})
        self.worker.runner.execution_source_blob = fixtures.host.Runner.execution_source_blob
        self.rebase_at_publication(previous)
        self.assertFalse(self.worker.seed_cargo_cache(self.job, blob, job / "output"))
        self.assertIn({"job_id": previous, "reason": "previous_execution_source_differs_from_candidate"},
                      self.job["cargo_cache_rejections"])

    def test_the_record_is_read_compiled_inputs_first_and_must_be_a_digest(self):
        execution = self.root / "e"
        (execution / "output").mkdir(parents=True)
        self.assertIsNone(module.Executor.compiled_inputs_sha256(execution))
        (execution / "verified.json").write_text(json.dumps({"inputs_sha256": "a" * 64}))
        self.assertEqual("a" * 64, module.Executor.compiled_inputs_sha256(execution))
        (execution / "output/compiled-inputs.json").write_text(json.dumps({"inputs_sha256": "b" * 64}))
        self.assertEqual("b" * 64, module.Executor.compiled_inputs_sha256(execution))
        (execution / "output/compiled-inputs.json").write_text(json.dumps({"inputs_sha256": "not a digest"}))
        self.assertEqual("a" * 64, module.Executor.compiled_inputs_sha256(execution))

    def test_the_engine_writes_the_record_before_it_compiles(self):
        source = (tse.Path(tse.__file__).parents[1] / "build-service/executor.py").read_text()
        engine = source[source.index("    def _engine(") if "    def _engine(" in source else source.index("    def engine("):]
        self.assertLess(engine.index('output/"compiled-inputs.json"'), engine.index('"compile_release","engine"'))


if __name__ == "__main__":
    unittest.main()
