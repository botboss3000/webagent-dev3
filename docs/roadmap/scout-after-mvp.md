---
status: roadmap
summary: Scout after the MVP (2026-12-19) - text-model stand-in, automatic Scout above a size limit, live limits and confidence bar, smaller plain-text picks, whole build logs, draft reads by broker_id, section cache by sha256, focus on background calls
---

# Scout: after the MVP (2026-12-19)

**Review 2026-12-20 (session "Roadmapper").** Packages: `work/roadmap-prs/scout-live-settings/` in the control project, `scout-section-cache/`, `scout-line-level-picks/`, `scout-text-model-fallback/`; verdicts on the rest in `scout-other-items/STATUS.md`. Draft reads: the broker half shipped in `eb235054`, but the review found the engine reads the whole text at the wrong level of the broker's reply, so a focused draft read is not narrowed (package `scout-draft-focus-read/`). Background calls are refused by design.

Scout (`docs/scout.md`) shipped with `focus` on `file_read`, `file_search`, `web_read`,
`shell` and `build_work` job logs, `locate` on `file_edit`, and measurements on the
Performance tracker. None of the items below is built.

- **A text model standing in for the decision model.** When an agent has no Scout model and
  no Decision default, step 2 is skipped and the Helper (text) answers. A System default text
  model could answer step 2's one choice question instead, so agents without a decision model
  still get the cheap pick.
- **Automatic Scout above a size limit.** Scout runs only when the call carries `focus`. Run
  it without `focus` when a result is over a size limit, using the run's latest user message
  or task as the focus; needs the measurements first to pick the limit.
- **Limits and the confidence bar as live settings.** `MIN_CONFIDENCE` (0.5), chunk and window
  sizes, the 20 s and 60 s limits and the Helper's 120,000 characters are constants in
  `crates/modules/engine/src/tools/scout.rs` and `runtime/scout.rs`; move them into the live
  engine config. A 0.60 pick once returned almost a whole document before the innermost-section
  fix, so the bar may need raising once measurements show where wrong picks sit.
- **Smaller picks in plain text.** Plain output is offered in 60-line chunks, so a one-line
  error comes back with the 59 lines after it. A second, line-level pass inside the chosen
  chunk (or chunks that end at the line matching the focus words) would keep only what matters.
- **Whole build logs.** A focused `build_work` log read hands Scout only the last 1 MiB,
  because the engine reads at most 2 MiB of a broker reply
  (`crates/modules/engine/src/tools/transport.rs`). A streamed or file-based hand-over would
  let Scout see the whole log.
- **Draft reads.** A `file_read` with `broker_id` (a private draft) is served by the broker,
  which does not add the whole text, so Scout returns the normal page for it.
- **Caching sections by file hash.** A second focused read of an unchanged file rebuilds its
  sections and asks the model again; caching the sections (and recent picks) by the file's
  `sha256` would save the repeat.
- **Background calls.** A background call with `focus` or `locate` is refused; Scout narrows
  only foreground results.
