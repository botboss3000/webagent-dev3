---
status: planned
summary: Run queue levels (scheduled 2026-12-23) - queued runs start in the order Administrator, Plus, Free, guest-owned, set in the access policy
---

# Run queue levels

Planned, not built. Decided with the user on 2026-12-23. Replaces the parked scheduler change
`docs/roadmap-deferred/scheduler-hinted-account-first.md`.

**Today.** Queued runs fall into two groups: a paid owner's agent's runs, and Free runs past their longest wait
(`free_max_wait_seconds`, 120), go first; everything else follows. The group is read from `first_at` on the run slot
table (`crates/modules/storage/host/src/requester_quota.rs`) by `first_in_line`
(`crates/modules/engine/src/runtime/scheduler.rs`).

**Planned.**
- Levels in this order: Administrator, Plus, Free, guest-owned, by the plan of the agent's owner. The order is set in
  the access policy (`config/access/policy.json`).
- `free_max_wait_seconds` stays: a Free run that has waited that long moves ahead as today.
- No slots held empty: `plus_reserved_runs` stays 0.
