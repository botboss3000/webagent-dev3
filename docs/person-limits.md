# Per-person message limits with an agent

Who may send how many messages to one agent, and who pays for a visitor's use.

## Levels (set by the agent's operator)

Each capability level (Visitor, Member, custom levels; Agents → Identity → Member access) may set
`daily_turns` (rolling 24 hours) and `monthly_turns` (rolling 30 days) with this agent
(`crates/modules/access/src/capabilities.rs`). They are checked when a message is admitted
(`src/api/agent_members.rs` `enforce_turn_limits`, called from
`crates/modules/chat/host/api/message_admission.rs`); a refusal raises one owner alert a day.
Operators are never limited. `GET /agents/{id}/allowance` shows the caller what is left.

## Ceilings from the owner's plan (2026-12-11)

The agent owner's tier may cap what any level allows in 24 hours
(`owner_limits` in `config/access/policy.json`, `OwnerLimits` in
`crates/modules/access/src/lib.rs`):

- `visitor_daily_turns`: the Visitor level, which includes website widget guests.
- `member_daily_turns`: Member and every custom level.

The effective 24-hour limit is the lower of the level's own and the ceiling; a level with no limit
of its own gets the ceiling. Absent means no ceiling. A tier's value is capped by every tier ranked
above it, like the other owner limits. Administrator-owned agents have no owner ceilings.

## Who pays for a guest

A guest account (app guest or widget guest) on someone else's agent is that owner's visitor. When
the owner's plan sets `visitor_daily_turns`, that ceiling replaces the guest account tier's own
`daily_turns` (`crates/modules/engine/src/usage_ledger.rs` `refusal_on`); the owner's other limits
(people per agent, runs at once, compute) still apply. Without a visitor ceiling, for example on
an administrator's agent, the guest's own account limit stays. Registered members always keep
their own account limits as well.

Index: docs/index.md — update this doc's row there whenever you change it.
