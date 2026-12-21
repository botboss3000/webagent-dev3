---
status: planned
summary: Runtime limits (steps, run time, attempts, retries) set per user account tier, with administrator accounts unlimited.
---
# Per-user-tier runtime limits

Planned, not built.

Today runtime limits are set per agent and per capability level on the agent's abilities
page (Runtime). There are deliberately no admin-wide step, attempt or run-time limits.

Direction: let the server owner set runtime limits per user account tier (for example free,
plus), applied on top of the agent's level settings with the stricter value winning.
Administrator accounts are unlimited by tier. Reuse `RuntimeLimits::meet` from
`crates/modules/access/src/runtime.rs` to combine the tier with the level.
