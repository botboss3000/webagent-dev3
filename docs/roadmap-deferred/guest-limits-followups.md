---
status: deferred
summary: Guest limits follow-ups postponed 2026-12-23 - owner-only guest counts and an explicit new-guest default for administrators' agents
---

# Guest limits: postponed follow-ups

**Deferred 2026-12-23** (roadmap triage with the user). The other follow-ups are scheduled in
`docs/roadmap/guest-limits-followups.md`. What would bring these back: an operator who should not see the owner's
guest counts, or the built-in 500 fallback causing a wrong cap.

- **Explicit new-guest default for administrators' agents.** `shared_default` has no tier ceiling,
  so its new-guest cap is the agent's own setting, or else the built-in fallback
  `request_limits.default_guests_per_agent_per_day` (500). The design did not set a per-agent figure
  for administrators, so the 500 is implicit and not in the shipped policy file.
  - Direction: set an explicit default for administrators' agents in the shipped policy file, so the
    cap does not depend on the fallback. Lean 300 (the figure raised in review), but the number is
    unconfirmed in the design docs.
  - Waits for: the user choosing the number (300 or 500); the app-wide `app_guests_per_day` (500)
    stays as the separate cap across all administrators' agents.
- **Operator visibility of guest counts on Members and access.** The counts (cap and its source, guests
  admitted in 24 hours, retention) are sent when `rights.can_manage` is true (`crates/modules/agents/host/api.rs`),
  and `can_manage` is true for every active operator (`crates/modules/access/src/repository.rs`). So
  operators see them, not only the owner, although `docs/person-limits.md` says "managers".
  - Direction: owner-only. The cap's plan ceiling and the owner's own number are the owner's account
    data, and an operator needs only the busy message. Operators keep the agent's own settings and
    who can use it; the counts move to the owner and administrators.
  - Waits for: the user confirming owner-only. Until then the code and doc stay as they are.
