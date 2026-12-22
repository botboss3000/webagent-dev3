---
status: roadmap
summary: Run lookup and caching gaps (2026-12-18) - 200-run window can miss a live run, immutable cached UI files, resume busy guard without a session
---

# Run lookup and caching: parked gaps (2026-12-18)

**Review 2026-12-20 (session "Roadmapper").** Review findings, with packages in `work/roadmap-prs/run-lookup-active-window/` in the control project and `ui-immutable-cache/`: (1) the 200-run window also feeds the background orphan check and the admission count (`max_unresolved_runs`), so it can do more than hide a run from a lookup; the package reads runs by status instead. (2) Stamped UI files: release files are stamped by content since `6b5bbe4f` and the checkout uses a placeholder stamp, so live editing is not affected; draft previews still are. (3) The resume busy guard bullet did not hold up in the review (every run is created with a session); see `resume-busy-guard-no-session/STATUS.md` before building anything for it.

Left by the run-lookup/caching work (GitHub PR #3, commit `c5b315ed3`). None is built.

- **Global active-runs window can miss a live run.** Tool approval lookup by approval id
  (`tool_approval.rs`, `src/api/user.rs`, `src/api/embed.rs`), global shutoff, crash recovery,
  the background orphan check and admin/status views still read the global `active_runs` window
  of the 200 oldest unfinished runs. An account with more than 200 stale stopped or paused runs
  can hide a live run from them.
  - Options: index runs by approval id, or expire/close stale stopped runs.
- **Stamped UI files cached as immutable.** Fixed: live editing uses placeholder stamps since
  `6b5bbe4f`, and starting a draft UI preview now clears the browser cache as stopping one does
  (broker task `ui-preview-cache-clear`).
- **Resume busy guard without a session.** Resume's busy guard uses the run's `session_id`; a run
  with no `session_id` now checks nothing.
