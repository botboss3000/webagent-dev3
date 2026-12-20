---
status: roadmap
summary: Two broker Python tests fail on published source (found 2026-12-20); both look like stale expectations, not broker bugs
---

# Two failing broker tests (found 2026-12-20)

Found while testing broker tasks `check-lease-at-start` and `check-shutdown-requeue`. Both fail
identically on published source (commit 275ab70) without those changes, so neither release
touched them. A `host_service_deploy` runs only the broker tests that import a changed module
(`broker_gate_tests`), and a failure shared with published source does not fail it, so neither
test currently blocks a release. Each needs its own small broker task.

- **`tests/test_admin_build.py` `BuildTests.test_admin_inspection_text_export_attestation_and_release_exclusion`**
  - Fails: `"text bound" does not match "source read refused: src/binary.rs is binary (contains
    NUL bytes); only text files are read"` (the assertion near line 1544).
  - Cause: commit eb235054 (2026-12-20, "too-large refusals name their bound") gave a file with
    NUL bytes its own refusal in `host.py` source read (`is binary`), checked before the 1 MiB
    `text bound`. The fixture writes `b"binary\0guard"`, so the new message is correct and the
    test's expectation is stale.
  - Fix: assert `is binary` for that file, and add a separate over-1 MiB text file if the
    `text bound` refusal should stay covered.
- **`tests/test_scheduler_broker.py` `SchedulerBrokerTests.test_checks_on_same_engine_are_queued_without_occupying_workers`**
  - Fails: `'running' != 'queued'` at line 529. A second `check` of the same task, sent through
    `v3_cargo_task` while the first compiles, starts running instead of waiting in the queue.
  - Not yet known whether the test or the broker is wrong. Checks now share a counted pool
    (`scheduler.max_rust_checks`, default 4; `execution_eligible` in `scheduler.py`) and same-task
    checks of the same kind supersede or run side by side (`_take_check_place`), so the test's
    "one at a time on the same engine" premise may predate that. Read `execution_eligible` and the
    checks' component scopes before deciding; if two compiles of one task on the shared target are
    meant to be serialized, this is a broker bug, not a test fix.
