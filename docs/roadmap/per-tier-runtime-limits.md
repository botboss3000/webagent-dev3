---
status: planned
summary: Runtime limits by the agent owner's plan (scheduled 2026-12-23) - Free 100 steps / 30 min, Plus 500 / 4 h, guest-owned 40 / 10 min, administrators unlimited
---

# Runtime limits by plan

Planned, not built. Decided with the user on 2026-12-23.

Today runtime limits are set per agent and per capability level on the agent's abilities page (Runtime). There are
deliberately no admin-wide step, attempt or run-time limits.

Planned:
- Limits follow the plan of the agent's **owner**, applied on top of the agent's level settings; the stricter value of
  plan and agent wins. Combine them with `RuntimeLimits::meet` (`crates/modules/access/src/runtime.rs`).
- Free: 100 steps and 30 minutes per run. Plus: 500 steps and 4 hours. Agents owned by a guest: 40 steps and
  10 minutes. Administrators: unlimited.
- A run that reaches a limit pauses with a message saying which limit and how to continue.
- These figures are estimates: check them against real run lengths before shipping, and report any that would stop
  ordinary runs.
