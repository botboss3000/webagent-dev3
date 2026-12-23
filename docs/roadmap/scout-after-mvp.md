---
status: planned
summary: Scout after the MVP, scheduled 2026-12-23 in this order - live limits and confidence bar, section cache by sha256, line-level plain-text picks, text-model stand-in
---

# Scout: after the MVP (scheduled 2026-12-23)

Scout (`docs/scout.md`) shipped with `focus` on `file_read`, `file_search`, `web_read`, `shell` and `build_work` job
logs, `locate` on `file_edit`, and measurements on the Performance tracker. Focused draft reads by `broker_id` were
fixed by broker task `scout-draft-focus-read` (2026-12-22). None of the items below is built. Build order: live
settings, then the section cache, then line-level picks, then the text-model stand-in. Postponed items:
`docs/roadmap-deferred/scout-after-mvp.md`.

- **A text model standing in for the decision model.** When an agent has no Scout model and
  no Decision default, step 2 is skipped and the Helper (text) answers. A System default text
  model could answer step 2's one choice question instead, so agents without a decision model
  still get the cheap pick.
- **Limits and the confidence bar as live settings.** `MIN_CONFIDENCE` (0.5), chunk and window
  sizes, the 20 s and 60 s limits and the Helper's 120,000 characters are constants in
  `crates/modules/engine/src/tools/scout.rs` and `runtime/scout.rs`; move them into the live
  engine config. A 0.60 pick once returned almost a whole document before the innermost-section
  fix, so the bar may need raising once measurements show where wrong picks sit.
- **Smaller picks in plain text.** Plain output is offered in 60-line chunks, so a one-line
  error comes back with the 59 lines after it. A second, line-level pass inside the chosen
  chunk (or chunks that end at the line matching the focus words) would keep only what matters.
- **Caching sections by file hash.** A second focused read of an unchanged file rebuilds its
  sections and asks the model again; caching the sections (and recent picks) by the file's
  `sha256` would save the repeat.
