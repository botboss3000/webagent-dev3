---
status: roadmap
summary: The skill-guidance read at the top of a run step retries with two 500 ms sleeps while holding the loop gate (parked 2026-12-20, not changed)
---

# Run step: skill-guidance retries sleep under the loop gate (parked 2026-12-20)

In `execute_run_inner` (`crates/modules/engine/src/runtime/run.rs`, the "A release elsewhere can
change skills mid-read" loop) a failed `own_skill_guidance` read is retried up to twice, with a
500 ms sleep before each retry. The sleep runs inside the gate hold taken at the top of the step,
so every other run step, claim and account visit of that loop process waits up to 1 s more.
Found by the gate hold study of 12-20 (`work/unified-plan` in the control project,
`gate-hold-study.md`); left unchanged by broker task gate-step-turn on purpose.

- **Release the gate for the wait, or retry without sleeping under it.**
  - Benefit: up to 1 s less gate time per failed read, for every holder queued behind it. How
    often the read fails is not counted; the `skill_read` part of the step hold counters
    (`docs/logging.md`, "Step hold counters") shows its time.
  - Risk that stopped it: releasing the gate mid-preparation means the run must be read again
    and every check repeated after the wait, as at the other places that release it; that is a
    change to the step's order of checks, which the priority-lane task was not allowed to make.
