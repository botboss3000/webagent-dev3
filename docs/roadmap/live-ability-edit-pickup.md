---
status: planned
summary: Cheaper pickup of live ability file edits (2026-11-27) - about 10-13% of loop processor time; watcher-change gate or pickup at publish undecided
---

# Cheaper pickup of live ability file edits (2026-11-27)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Built after small-model guidance phase 1.

**Review 2026-12-20 (session "Roadmapper").** The abilities folder watch this file treats as future work exists since 2026-11-23 (commit `654d7c53`). The review found three costs that still ignore it (skill-body hashing in `live_version`, the drift walk every 5 s, per-call copies of skill text); the 10-13 % figure has not been re-measured. Package: `work/roadmap-prs/live-ability-edit-pickup/` in the control project.

Not built and not decided. Picking up checkout edits to ability JSON and Markdown
without a release costs an estimated 10-13 % of the agent loop's processor time
per run (11-27 profile): repeated skill-body hashing (`live_version`) and file
`stat`s on every step. It still lags: drift is rechecked every 5 s, and presence
takes about 3 s. A same-size rewrite that keeps the modification time is never
seen. A `core: true` tool skips the ability gate, so its checkout removal is not
refused at execution while the live-edit check rejects that edit.

- Preferred: redo the file work only when the abilities folder watcher's change
  count or the release path changes. With the watch off, read as today. Never
  cache schemas or permission decisions. Permissions, settings, agent
  assignments and module and MCP tools stay checked on every step.
  - Benefit: up to the estimated 10-13 % of loop processor time per run above.
  - Risk that stopped it: a missed change would run a step on stale guidance,
    such as old permission or approval wording, a withdrawn skill still shown or
    a new tool's skill missing. With the watch off, or after a same-size rewrite
    that keeps the modification time, nothing would notice.
- Alternative: pick up ability edits only at a release or plugin_deploy. It is
  simpler, but Ability configuration page saves would then need a publish to apply.
  - Benefit: the same saving, with no change detection to get wrong.
  - Risk that stopped it: edits saved in the app (Ability configuration page) would not
    apply until a publish, which changes what owners see after saving.
- Before building, add tests showing each of these is seen on the next step: an
  edit, a delete, a rename-over, a watcher failure or overflow, and a release
  switch.
