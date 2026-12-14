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

## Guest limits

The settings below are in `config/access/policy.json` and on Administrator → User policy
(descriptors in `config/access/policy.settings.json`). The admission limits are enforced for app
and widget guests alike (`docs/guest-accounts.md`, "Admission"); retention and the creation log
are **Planned (guest limits plan steps 4–6)** and nothing reads them yet. Design:
`work/guest-limits/design.md`.

Per tier (`owner_limits`, capped by every tier ranked above it like the others; the administrator
level has none):

| Setting | Free | Plus | Meaning |
| --- | --- | --- | --- |
| `new_guests_per_agent_per_day` (0–1,000,000) | 10 | 200 | New guests one of the owner's agents admits per day; the owner may set a lower number per agent. Enforced. |
| `visitor_daily_turns` | 30 | 100 | Enforced (above). |
| `guest_retention_days` (1–3650) | 30 | 365 | Planned: days a guest's chats with the owner's agents are kept after last use, and how long the guest stays signed in. |

An agent's daily cap is the lower of its owner's `new_guests_per_agent_per_day` and the agent's own
**New guests per day** (Agents → Identity → Website chat widget, `config.new_guests_per_day`,
1–100,000), which counts its app visitors as well as its widget guests. On an administrator's agent
(`shared_default` included) there is no tier ceiling and the agent's own setting decides, even above
the default. With neither, `request_limits.default_guests_per_agent_per_day` (500, not in the
shipped policy file) applies. At the cap visitors see "This agent is busy, try later".

`public_visitors` is now on for Free (each agent's Member access still allows or denies visitors).
The tier only sets amounts.

App protection (`request_limits`, each 1–100,000; app-wide, so one busy agent's own allowance is
never used up by it):

| Setting | Default | Meaning |
| --- | --- | --- |
| `guests_per_address_per_day` | 20 | New guests one client address group may create per day, app and widgets together. Enforced. |
| `guests_per_browser_per_day` | 5 | New guests one browser id may create per day (raise during testing). Enforced. |
| `app_guests_per_day` | 500 | New guests per day on administrators' agents (the onboarding agent included). Enforced. |
| `guest_log_days` | 90 | Planned: days the guest creation log keeps its detail, then daily counts only. |
| `default_guest_retention_days` | 30 | Planned: retention for a guest with no chat, or an owner whose plan sets none. |

These replace the former widget-only `widget_guests_per_address_per_day` (merged into
`guests_per_address_per_day`) and `widget_guests_per_agent_per_day` (now
`default_guests_per_agent_per_day`). Guests no longer count toward `new_accounts_per_day`.

Index: docs/index.md — update this doc's row there whenever you change it.
