---
status: planned
summary: Broker failure_excerpt is empty for a filtered check that runs with --nocapture (parked 2026-12-20)
---

# Broker: empty failure_excerpt with --nocapture (parked 2026-12-20)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Grouped with the other small broker fixes.

`test_failure_report` in `build-service/executor.py` builds `failure_excerpt` only from the
blocks libtest prints as `---- <name> stdout ----`. With `--nocapture` libtest prints a test's
output live, so no such block exists: the failing names are still found (from `... FAILED` lines
and the `failures:` list) but the excerpt, which also feeds the failure reason and the failed-test
output `buildctl` prints, comes back empty. Seen on filtered checks that pass `--nocapture`.

- **When no stdout block exists, keep the panic lines and the lines around them from the
  output.**
  - Benefit: a filtered check run for diagnosis shows why a test failed in the receipt instead
    of only its name.
  - Risk that stopped it: the excerpt is bounded (8,000 characters) and read by the failure
    reason and the board notices; and `build-service/` changes need a broker install, so it waits for a
    broker-code task.

Still open after broker task `broker-excerpt-gate` (12-22): that task made a failed combined check's
log excerpt keep the first compiler error (`failure_log_excerpt` in `executor.py`), a different function;
`test_failure_report` was not changed.
