---
status: deferred
summary: Scheduler P2 (deferred 2026-12-23, replaced by run queue levels) - visit the just-accepted account first
---

# Scheduler: visit the just-accepted account first (P2, parked 2026-12-03)

**Deferred 2026-12-23** (roadmap triage with the user). Postponed and replaced: the run queue levels (shipped: `docs/capacity.md` 2.2, Queue order by plan) change the same admission order first. What would bring it back: accepted-to-claimed above about 2 s after the queue levels ship.

Spec: `work/unified-plan/claim-delay/note.md` in the control project (section 3, "P2"). The
agent loop's pass (`crates/modules/engine/src/runtime/scheduler.rs`) walks every owned account
before it claims any run, so a run accepted mid-pass waits for the rest of the pass and one
whole walk of the next. An accepted message wakes the owning loop (`notify_account`), but the
pass does not read which accounts were named: `named_since` in `crates/modules/engine/src/wake.rs`
exists and the scheduler does not call it.

- **At the start of a pass, visit the accounts named since the last pass first, run the claim
  section for their candidates with the same `queue_levels`, `level_order` and
  `claim_run_within`, then walk the rest.**
  - Benefit: accepted-to-claimed becomes about one account visit and one claim instead of up to
    a pass and more.
  - Risk that stopped it: it changes the fair-admission order (C5), so a hinted run could start
    ahead of other requesters' queued runs. The guard in the spec is to use the fast path only
    when the previous pass left no refused or waiting candidate; it needs a test with two
    requesters under contention and its own review.
- Order in the spec: pass counters first, then P1 (skip the gate for accounts with nothing to
  do); P2 only if accepted-to-claimed is still above about 2 s after P1.
