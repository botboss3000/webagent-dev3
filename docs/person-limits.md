---
status: spec
summary: Who can use an agent (Registered or Visitors) and per-person message limits: operator levels, owner plan ceilings, the people-at-once queue, who pays for guests, guest limits and retention (enforced) and the creation log settings
covers: crates/modules/access/src/membership.rs, config/access/policy.json, config/access/policy.settings.json, crates/modules/access/src/capabilities.rs, crates/modules/access/src/lib.rs, crates/modules/access/src/run_limits.rs, crates/modules/access/app/src/message_counts.rs, crates/modules/access/app/src/guest_rules.rs, crates/modules/storage/host/src/requester_quota.rs, crates/modules/engine/src/usage_ledger.rs, web/chat/core/composer-progress.js, web/pages/agent/members/*
---

# Per-person message limits with an agent

Who may use one agent, how many messages they may send it, and who pays for a visitor's use.

## Who can use an agent

Agents → Members & Access → Who can use this agent has two choices, stored as
`member_access.visitor_access` (`crates/modules/access/src/membership.rs`). A new agent is Registered.

| | People with an account | People without an account |
| --- | --- | --- |
| **Registered** (`false`) | Member | Refused everywhere: app link, website widget, outside agents, joining a shared conversation |
| **Visitors** (`true`) | Member | Visitor |

- **The person's own entry counts first.** Owners and Operators give a person another level, remove
  or block them under People. A blocked person stays out under both choices. A guest raised above
  Visitor keeps the agent under Registered. Removing an entry gives back what the choice gives.
- **Registered also stops earlier guests.** A guest whose stored entry is Visitor is refused at the
  next request: returning to a widget, an open widget connection, its streams, and an outside
  agent's connection. Nothing is deleted; choosing Visitors again lets them back in.
  A reply in progress is stopped, not finished: when the model call under way returns, its answer
  is dropped, no tool it asked for runs and no further call is made. A message waiting in line is
  refused when its turn comes and reaches no model. It goes back in line only once its hold has
  run out (the run lease, 90 seconds), so after Visitors is chosen again it is answered with that
  delay, not at once. Refused for `scheduler.refused_run_expiry_seconds` without a break, it ends
  (`docs/recovery-policy.md`).
- **Share a WebAgent link** (`share_link`, off by default) decides whether visitors may use the
  app's own link; without it they reach the agent through its website widget only. It matters only
  under Visitors. The app's own agent (`shared_default`) needs no link. An owner's plan without
  `public_visitors` closes the link, not the choice: such an owner may choose Visitors for a widget,
  and turning the link on is refused (409).
- **The widget has no switch of its own.** It takes visitors when the agent does
  (`docs/chat-widget.md`).
- **The built-in Designer, Build Auditor and Broker Steward are private by their ids** (`membership::private`; [the two build agents](build-audit-modes.md#a-built-in-agent)), whatever is stored: only
  people added to it get in (`docs/designer-agent.md`).
- **Older records.** `app_login_members` in a stored record is ignored when read and dropped at the
  next save. There are no requests for access any more.

## Levels (set by the agent's operator)

Each capability level (Visitor, Member, custom levels; Agents → Members & Access → Access & Limits, one row per level) may set
`daily_turns` (rolling 24 hours), `weekly_turns` (rolling 7 days) and `monthly_turns` (rolling 30 days) with
this agent (`crates/modules/access/src/capabilities.rs`; the windows are `run_limits::turn_windows`). They are checked when a message is admitted
(`crates/modules/access/app/src/message_counts.rs` `enforce_turn_limits`, called from
`crates/modules/chat/host/api/message_admission.rs`); a refusal raises one owner alert a day.
Operators are never limited. `GET /agents/{id}/allowance` shows the caller what is left.

**The People table** on the same page shows each person beside the limits of their level: messages in the last
30 days, the limit they are closest to ("30 of 400 in 7 days", red once reached), runs at once, chats, last
message, and tokens for the last 30 days. `GET /agents/{id}/members` adds these as `usage` to each member it
lists; what the models cost (`cost_micros`, `costs: true`) is only for the owner and administrators.

## Ceilings from the owner's plan (2026-12-11)

The agent owner's tier may cap what any level allows in 24 hours
(`owner_limits` in `config/access/policy.json`, `OwnerLimits` in
`crates/modules/access/src/lib.rs`):

- `visitor_daily_turns`: the Visitor level, which includes website widget guests.
- `member_daily_turns`: Member and every custom level.

The effective 24-hour limit is the lower of the level's own and the ceiling; a level with no limit
of its own gets the ceiling. **The Visitor level of a paying owner's agent** is the exception: there
`visitor_daily_turns` is only where it starts, and the level's own number counts, higher or lower
(`run_limits::turn_windows`; paying is `owner_catalog.paying`, `docs/billing.md`). A higher number stays
saved when the owner stops paying and is capped again. No owner is paying unless billing is
connected and charging. `visitor_messages` in `GET /models/agents/{id}/identity` holds the
number that counts `now` and, for the owner and app administrators only, `paying`. Absent means no ceiling. A tier's value is capped by every tier ranked
above it, like the other owner limits. Administrator-owned agents have no owner ceilings.

## Model calls a day

The tier's `daily_turns` counts the model calls a person causes per UTC day, on every agent
(`crates/modules/engine/src/usage_ledger.rs`). Over it a message is refused and a run pauses until the next day.

**Charged calls are left out** (`paid_call`): a call to a catalog model that is charged to the agent's
owner is neither refused nor counted, whoever caused it. Each call is judged by its own model, so a run
that moves to an own model is checked and counted again. With a charged chat model, a summary that an
uncharged model writes is counted but not refused at the limit. Admission looks at the run's first model, after
it was chosen. Calls to own and Local models, calls on administrators' agents, and every call while
billing charges nobody (it is not set up, or connected but not charging yet) count as before.

## People at once: a queue, not a refusal (2026-12-14)

An agent's **people at once** is the lower of its owner's tier `owner_limits.agent_users_at_once`
and the agent's own `member_access.max_users_at_once` (Agents → Members & Access → Access & Limits;
`AgentLimits::users_at_once` in `crates/modules/access/src/authority.rs`). People are counted by
their held run slots on the agent (`requester_run_slots` in `app.db`: runs queued, running or
waiting for a tool or approval), leaving out the owner and administrators. A run of an outside
agent (`docs/outside-agents.md`) that waits for an approval gives its slot back until the person
decides, so open questions never fill anyone's runs at once. A visitor of an outside agent counts
here, but takes and needs none of the agent's places for people in 30 days
(`owner_limits.agent_users`, `member_access.max_users`). Operators and
administrators are never limited.

- **Admission never refuses for it.** A message from a person past the limit is admitted like any
  other and its run is saved `queued` (`src/storage/requester_quota.rs` `agent_admission`). Only a
  limit of 0 (an agent that serves nobody, for example a missing owner tier) still refuses, as a
  full agent ("This agent can't take on new people right now").
- **The line is served in arrival order.** When the agent loop tries to start the run
  (`requester_claim_ready_within`), the person starts only while fewer than the limit of the
  agent's other people joined the line before them, each by their earliest held slot there. A
  person already being served stays ahead while any of their runs is held, so their next message
  is not queued behind newcomers (their level's runs at once still applies). A refused start is
  tried again when a run ends anywhere (the loop scheduler's slot-release wake), the same path the
  Free tier's `run_limits.free_max_wait_seconds` hold-back uses.
- **Nothing expires.** A waiting run keeps its slot (the left-behind sweep only frees slots of runs
  that are no longer going) and the line lives in `app.db`, so restarts and deploys keep it and
  its order. Real failures still end a run with their own notices; waiting is not a failure.
- **What people see.** The chat's progress note (app and website widget) shows
  "Waiting for the agent - your reply will start soon" while the run is queued
  (`web/chat/core/composer-progress.js`). A person whose run waits in this line instead sees their
  place, counting down as people ahead finish: "You are next in line", "You are 3rd in line", and past
  20 "More than 20 people are ahead of you" (each "- your reply will start soon"). The chat asks for it
  only while it shows a queued run (`GET /api/v3/sessions/{id}?line=1`, answer `line_place`; one access
  read and one indexed count, `StorageStore::people_line_place`), from the same count the loop uses to
  start runs (`people_ahead`), so the two never disagree. It is a count of the caller's own place only:
  never who else waits, never shown to anyone else, and capped at 21 so it cannot measure the owner's
  traffic precisely. Someone being served, the owner and administrators see no place.
- **What the owner sees.** Members & Access → Access & Limits says under People at once that at the
  limit replies wait in line. The Dashboard's People at
  once counts people with a run going or waiting. The owner alert at 80 % and 100 % stays (once a
  day per level): at 100 % it says that anyone else now waits in line.

## Who pays for a guest

A guest account (app guest or widget guest) on someone else's agent is that owner's visitor. When
the owner's plan sets `visitor_daily_turns`, that ceiling replaces the guest account tier's own
`daily_turns` (`crates/modules/engine/src/usage_ledger.rs` `refusal_on`); the owner's other limits
(people per agent, runs at once, compute) still apply. Without a visitor ceiling, for example on
an administrator's agent, the guest's own account limit stays. Registered members always keep
their own account limits as well.

What visitors load in the browser inside the app counts against the agent's owner in the same way, in megabytes a day
([browser-visitors.md](browser-visitors.md), "Limits").

## Guest limits

The settings below are in `config/access/policy.json` and on Administrator → User policy
(descriptors in `config/access/policy.settings.json`). The admission limits are enforced for app
and widget guests alike (`docs/guest-accounts.md`, "Admission"), and retention by the minute guest
retention pass (`docs/guest-accounts.md`, "Retention"); every new-guest attempt is recorded in the
guest creation log (`docs/guest-accounts.md`, "Creation log"), which the daily caps count. Design:
`work/guest-limits/design.md`.

Per tier (`owner_limits`, capped by every tier ranked above it like the others; the administrator
level has none):

| Setting | Free | Plus | Meaning |
| --- | --- | --- | --- |
| `new_guests_per_agent_per_day` (0–1,000,000) | 10 | 200 | New guests one of the owner's agents admits per day; the owner may set a lower number per agent. Enforced. |
| `visitor_daily_turns` | 30 | 100 | Enforced (above); a start a paying owner may raise, a ceiling for everyone else. |
| `guest_retention_days` (1–3650) | 30 | 365 | Days a guest's chats with the owner's agents are kept after last use, and how long the guest stays signed in (renewed with use). Enforced. |
| `auto_plus` (true/false) | unset | unset | Whether the owner's agents may move chats up to Auto-plus (`docs/auto-plus.md`). Read since Auto-plus Release A; no shipped plan sets it yet, so only administrators' agents count (an administrator needs no key). `false` on a tier excludes the tiers below; `true` grants only its own tier. Planned: `true` on Plus with Auto-plus B2. |

An agent's daily cap is the lower of its owner's `new_guests_per_agent_per_day` and the agent's own
**New guests per day** (Agents → Members & Access → Access & Limits, stored with the widget settings as `config.new_guests_per_day`,
1–100,000), which counts its app visitors as well as its widget guests. On an administrator's agent
(`shared_default` included) there is no tier ceiling and the agent's own setting decides, even above
the default. With neither, `request_limits.default_guests_per_agent_per_day` (500, not in the
shipped policy file) applies. At the cap visitors see "This agent is busy, try later". Its
managers (only they get `new_guests` in `GET /models/agents/{id}/identity`; it holds counts and
limits, never addresses or browser ids) see under Agents → Members & Access → Access & Limits, while visitors can use the agent
and the website settings can be read: in the New guests per day row, the guests it admitted in the
last 24 hours (`last_24_hours`, from the guest creation log, so restarts and deploys keep it) and
the day's cap, marked when it is the plan's limit (`plan_limit`, the tier ceiling, null on an
administrator's agent) or the app's default (no `own_limit`); in the Visitor level's row, messages
per visitor per 24 hours (`visitor_messages.now`, "Ceilings from the owner's plan" above) and the
days its guest chats are kept (`retention_days` and `archive_days`, see "Retention" in
`docs/guest-accounts.md`). Visitors themselves are allowed or refused by "Who can use this agent" on the same page.

`public_visitors` is now on for Free; it covers the open app link only ("Who can use an agent" above).
The tier only sets amounts.

App protection (`request_limits`, each 1–100,000; app-wide, so one busy agent's own allowance is
never used up by it):

| Setting | Default | Meaning |
| --- | --- | --- |
| `guests_per_address_per_day` | 20 | New guests one client address group may create per day, app and widgets together. Enforced. |
| `guests_per_browser_per_day` | 5 | New guests one browser id may create per day (raise during testing). Enforced. |
| `app_guests_per_day` | 500 | New guests per day on administrators' agents (the onboarding agent included). Enforced. |
| `guest_log_days` | 90 | Days the guest creation log keeps each entry's detail, then daily counts only. Enforced. |
| `guest_log_count_days` | 730 | Days those daily counts are kept (not in the shipped policy file). Enforced. |
| `default_guest_retention_days` | 30 | Retention of guest chats with administrators' agents or under a plan that sets none, and of a guest with no chat (from its creation); also their sign-in length. Enforced. |
| `guest_expiry_dry_run` | false | On: the retention pass only reports (API log, audit) what it would delete. Boolean. |

Sign-ups at agents with accounts of their own count apart from the app's: `client_accounts.new_accounts_per_group_per_day`
(default 200) in the same policy file, for each such agent's accounts separately ([accounts-sign-in.md](accounts-sign-in.md)).
New people with a pass of a client's website count in neither: `client_pass.new_people_per_day` (500) is theirs, for each
website connection ([website-sign-in.md](website-sign-in.md)). The limits
per address above cover the guests and sign-ups of every agent, but not people who come with such a pass.

A guest who comes by a link to a shared chat counts in all of these. The three request limits of shared chats
(`per_address_per_minute.invitation`, `per_user_per_minute.people_send`, `per_user_per_minute.help`) are in
[shared-conversations.md](shared-conversations.md), "Settings"; what to do with them before going back to an older
version is under "Going back to an older version" there.

`widget_resume_days` is gone: widget resume tokens follow the agent's guest retention. These
replace the former widget-only `widget_guests_per_address_per_day` (merged into
`guests_per_address_per_day`) and `widget_guests_per_agent_per_day` (now
`default_guests_per_agent_per_day`). Guests no longer count toward `new_accounts_per_day`.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
