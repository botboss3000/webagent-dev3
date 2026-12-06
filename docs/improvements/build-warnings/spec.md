# Build warnings cleanup

**Status:** open · **Category:** code quality (no build fails today)

Covers task-list items s15.1, s15.2, s15.3 from session "Agent output
optimization" (2026-12-06).

## Why it matters

The root test build emits 324+ warnings. In clippy job `2978fa14` the one real
error (`never_loop` in `src/storage/mod.rs`, fixed in release `1d57eb3c`) was
pushed out of the truncated log by this noise and took several cycles to find.
The broker now names the first real error line, but the noise still hides new
problems from humans and costs log space.

## Items

### A. `crates/modules/access/src/authority.rs` (s15.1)
- Unused parameters: `agent_id` near line 1002 and `agent` near line 1035
  (line 980's `agent_id` was renamed `_agent_id` in `1d57eb3c`).
- Clippy style warnings: collapsible `if`, manual `contains`, needless borrows.
- Decide per parameter: if the caller contract needs it, prefix `_`; if no
  caller needs it, remove it and update callers. Do **not** add a new check
  that changes what the function accepts (access-control behaviour change).

### B. `src/storage/mod.rs` (s15.2)
- Unused imports: `TaskGate`, `SqliteConnectOptions`, `Context`.
- Empty lines after doc comments; other clippy findings in that file.
- Per the codebase_admin rules, root `src/` code that belongs to a module
  should be flagged to the user for a possible move; do not move unasked.

### C. 324 unused `axum::Json` warnings (s15.3)
- "unused `axum::Json` that must be used" across `src/api/*` tests,
  `src/runtime_tests/*`, and module host APIs, e.g.
  `crates/modules/files/host/api/storage_cleanup.rs:210,222`,
  `crates/modules/files/host/api/uploads.rs:649`, `src/api/embed.rs`,
  `src/api/admission_tests.rs`,
  `crates/modules/chat/host/api/chat_controls.rs`.
- Likely pattern: handler calls in tests whose `Json` result is discarded.
  Fix by asserting on the result (preferred: makes the test stronger) or
  `let _ =` where the result truly does not matter. Check first whether one
  shared helper or macro produces most of them; fix it once there.

## How to find the current list

Run `build_work check=clippy` on a draft that touches the file (clippy reports
only changed Rust files, including old warnings), or `check=crate` for the
owning package. Reading the job with `build_work status job_id=...` gives the
failure line; warnings are in the log.

## Plan

One broker task per item (A, B, C), each small:
1. Edit; `check=crate`; `check=clippy`; `check=fmt`.
2. `check=test test_filter=<module>` for touched modules.
3. `check=check feature_profile=default`; then `finish`.
C is the largest: split by crate if one release would exceed ~40 files.

## Acceptance

Clippy on each touched file reports no warnings from the listed categories;
the root test build's warning count drops (record before/after counts from the
log line "N warnings emitted").

## Release lane

Normal app release (`build_work finish`). No broker install.

## Pitfalls

- Never loosen access or delete a check to silence a warning.
- Do not add `#[allow(...)]` blanket attributes to hide them.
- Tests that change from discard to assert may reveal real failures: fix the
  product bug, not the assertion.

Back to [improvements](../README.md) · [documentation index](../../index.md).
