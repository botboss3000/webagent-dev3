---
status: roadmap
summary: Run lookup and caching gaps (2026-12-18) - 200-run window can miss a live run, immutable cached UI files, resume busy guard without a session
---

# Run lookup and caching: parked gaps (2026-12-18)

Left by the run-lookup/caching work (GitHub PR #3, commit `c5b315ed3`). None is built.

- **Global active-runs window can miss a live run.** Tool approval lookup by approval id
  (`tool_approval.rs`, `src/api/user.rs`, `src/api/embed.rs`), global shutoff, crash recovery,
  the background orphan check and admin/status views still read the global `active_runs` window
  of the 200 oldest unfinished runs. An account with more than 200 stale stopped or paused runs
  can hide a live run from them.
  - Options: index runs by approval id, or expire/close stale stopped runs.
- **Stamped UI files cached as immutable.** Browsers that cached stamped UI files as immutable
  before live UI editing was switched on keep them until the next stamp change.
- **Resume busy guard without a session.** Resume's busy guard uses the run's `session_id`; a run
  with no `session_id` now checks nothing.
