---
status: planned
summary: dedup_prepare copies the whole input once per model call (parked 2026-12-03, left as is)
---

# Engine: dedup_prepare input clone (parked 2026-12-03)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Only after the long-chat measurements (long-runs-incremental stage 0).

**Measured 2026-12-23: stays parked.** The tester level L0 (`long-runs-incremental.md`) puts this copy at most a few percent of the loop gate's hold time; the waits come from bursts and from the number of saves per step.

`dedup_prepare` in `crates/modules/context/src/retention.rs` clones the run's input into the
projected input it returns, on every model call. The clone is the one the model's input is built
from, so it is not a spare copy; the long-run copy study left it as is
(`work/unified-plan/long-run-read/stages-summary.md` in the control project, section 3, "It
becomes the returned projected input").

- **Build the projected input by changing the borrowed history in place, or by returning only
  the changed items, so the clone is not needed.**
  - Benefit: one whole-history copy fewer per model call on a long chat (counted from the code,
    not timed).
  - Risk that stopped it: the function's result is compared with the stored projection and
    feeds the digest and cache fingerprint, so a shared or partly built input must produce the
    same bytes; the saving is one copy among about eight to nine per call, and it touches
    retained-recall code that sits close to what the model is shown.
