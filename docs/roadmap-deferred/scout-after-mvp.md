---
status: deferred
summary: Scout items postponed 2026-12-23 - automatic Scout above a size limit, whole build logs; background calls stay refused
---

# Scout: postponed items

**Deferred 2026-12-23** (roadmap triage with the user). These have no ready build package; the scheduled Scout items
shipped (live settings, pick memory, line-level picks, text stand-in: `docs/scout.md`). Background calls stay refused by design (not pursued). What would bring them back:
Scout measurements showing large unfocused results, or build-log reads cut at 1 MiB missing the cause of a failure.

- **Automatic Scout above a size limit.** Scout runs only when the call carries `focus`. Run
  it without `focus` when a result is over a size limit, using the run's latest user message
  or task as the focus; needs the measurements first to pick the limit.
- **Whole build logs.** A focused `build_work` log read hands Scout only the last 1 MiB,
  because the engine reads at most 2 MiB of a broker reply
  (`crates/modules/engine/src/tools/transport.rs`). A streamed or file-based hand-over would
  let Scout see the whole log.
- **Background calls.** A background call with `focus` or `locate` is refused; Scout narrows
  only foreground results.
