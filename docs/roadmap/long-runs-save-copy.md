---
status: planned
summary: Long runs - drop the per-save whole-run copy by using the held copy as proof (option (a), parked 2026-12-03); would change the write-counter proof (N2)
---

# Long runs: drop the per-save whole-run copy (option (a), parked 2026-12-03)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Only after the long-chat measurements (long-runs-incremental stage 0).

**Measured 2026-12-23: stays parked.** The tester level L0 (`long-runs-incremental.md`) puts this copy at most a few percent of the loop gate's hold time; the waits come from bursts and from the number of saves per step.

Every run save builds `persisted = finished_record(run)` (`crates/modules/engine/src/repository.rs`,
in the save, near "let mut persisted"): a copy of the whole run record, which on a long chat
includes the whole input history. It happens on every save, 4-5 times per model call and about
twice per tool call (counted from the code, not timed; `work/unified-plan/long-run-read/stages-summary.md`
in the control project, section 3). It was kept by decision (b): the context cache and the
caller each need their own copy. Option (a) is the other branch of that decision. The wider
storage change is in "Long runs: read only the new part of a run" (`long-runs-incremental.md`).

- **Option (a): use the copy the loop already holds as the proof of what was saved, instead of
  building a second whole-run copy each save.**
  - Benefit: one whole-history copy fewer on each of those saves.
  - Risk that stopped it: the save's write counter proof (N2, which lets a save skip re-reading
    rows) and the cache's kept copy both rest on the copy being independent of the caller's; the
    held copy can change after the save returns, so a shared copy could record bytes that are
    not what was written. It needs its own review of those proofs and a tester level; the
    release that kept decision (b) measured nothing for option (a).
