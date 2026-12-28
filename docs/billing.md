---
status: living
covers: crates/modules/access/src/billing_link.rs, crates/modules/access/src/billing_store.rs, crates/modules/access/src/billing.rs, crates/modules/access/src/billing/*, crates/modules/access/app/src/billing/*, crates/modules/accounts/src/account_tiers.rs, config/access/billing.json, config/access/billing.settings.json, web/components/plan-panel/*
summary: The app's side of the private billing program - who pays, when catalog models may start or pause, tier changes, the connection and its faults, and what owners see
---

# Billing: the app's side

A separate private program does the billing: prices, balances, payments and the payment company. The
app decides who may start a model call and tells that program about accounts. This page describes the
app's side. It names no prices and no payment company.

**Off by default.** `socket_path` in `config/access/billing.json` is null in every copy of the app. Then
there is no connection, nothing is billable, nothing pauses, and every owner has what their plan
gives. **Planned**, in a later release: the administrator's billing routes, with the button that
starts charging.

## Three cases

`billing_link` is one row in `app.db`; `Link` in `crates/modules/access/src/billing_link.rs` reads it.

| Case | Row | What holds |
| --- | --- | --- |
| Never connected | `first_connected_at` empty, whatever else is set | Plan defaults. Nothing is billable, nothing pauses |
| Switched off | connected before, `switched_on` 0 | Plan defaults, but Free has no catalog models. Nothing is billable, nothing pauses |
| On | connected before, `switched_on` 1, reachable or not | Billing's switch per owner counts. In state `waiting` as switched off; in `charging` and `check_needed` calls are billable and can pause |

- **Billable:** on, and the state is `charging` or `check_needed`. The same for every owner.
- **Charged:** billable, and the payer is not an administrator. Administrators' agents are never charged.
- **Paying:** charged, and a paid plan is running or billing's switch for the payer is on. A paying owner may
  raise the Visitor level's daily messages above the plan's number ([person-limits.md](person-limits.md)).

## Who pays

`payer(agent, owner, requester)`: the agent's owner, whoever chats. The one exception is the built-in
Designer (`shared_designer`): there the person it works for pays. A guest cannot, and the owner does
not pay instead: the call is refused. `LiveAccess::payer_id` holds the answer beside `agent_owner_id`,
which every rights check keeps using.

On the Designer, once calls are billable, only administrators may use models its owner connected
(`LiveAccess::own_models_closed`), because such a call would run at the owner's cost. Each candidate is checked where it is pinned and again where its credential is read, so a
backup or a plan made earlier is refused as well. A message review of the Designer that names no
person is refused (`review_scope`, `crates/modules/manager/src/runtime.rs`).

## May a catalog call start

`owner_catalog` answers for the payer, in this order. The first rule that applies decides, except the last:

| # | Rule | When refused |
| --- | --- | --- |
| 1 | An administrator always may | |
| 2 | The administrator's own setting for the account (`catalog_models`) | `NotIncluded` |
| 3 | Billing on and a row in `billing_catalog_access`: that | `NoBalance`, `UsedUp` |
| 4 | Free (or lower) while billing is switched off or `waiting` | `NotIncluded` |
| 5 | The tier's `owner_limits.catalog_models` | `NotIncluded` |
| 6 | Allowed so far, but paused | `BillingAway` |

- `LiveAccess::owner_catalog` holds `included` (rules 1 to 5), `allowed` (all six), the reason, and
  whether the call is billable, charged and paying. **Calls ask `allowed`, choices ask `included`**, so an
  outage takes no model away from an agent. `Repository::owner_catalog(owner)` is the same answer
  without an agent or a person.
- The answer is worked out at every read, from rows read together with the caller's account in one
  statement; nothing is cached. A row that is missing or cannot be read is an error, never "allowed".
- It is not part of what a run's context is compared by (`context_fingerprint`): a balance that ends
  takes no running skill or tool away.
- Which calls are covered, what stands in for a refused model and what people read:
  [model-assignment.md](model-assignment.md#the-owners-catalog-switch). The payer reads the reason; a run that
  was refused waits and continues by itself.

## The pause

Catalog calls pause once billing has made no progress for `pause_after` minutes (60), for everybody
except administrators. The time counts from the earliest sign: the connection was lost (`lost_at`), or
the state became `check_needed` (`check_needed_at`), or the oldest billable call that billing has not
confirmed ended. One older than `clock_floor` counts from there: the floor is set when billing
connects for the first time, is switched on again, is replaced, or no longer finds its position, so that old calls pause nobody at
once. Running calls, tools, approvals, own and
local models go on. The pause is the last rule, so an owner whose plan or balance has no catalog models
is not told that they come back by themselves.

After `alert_after` minutes (10) administrators get one alert. The next one comes only after billing had
caught up in between.

## Tier changes

An account's tier comes from the administrator's choice, which may end, and from a paid grant;
the higher one in force counts. `write_tier_sources` (`crates/modules/access/src/repository.rs`) is the one writer:

1. Grants that have ended are removed first. Each different end is a change of its own whose `since` is that end,
   so a grant that ended while the app was down is reported with its true time, and only once.
2. Then the caller's change is made. If what billing hears differs, that is a change with `since` now.
3. If nothing ended, no stored source differs and the caller named no revision, nothing is written: no
   account version, no audit line.

What billing hears (`reported`): the higher tier in force, its source (`grant`, `paid`, `both`, `none`)
and the ends still in force. Everything not above Free is `free` with `none`.

| Table (`app.db`, plain columns) | Holds |
| --- | --- |
| `billing_link` | The one row above, the last change number and what is for sale (`offers`, asked by `can_buy`) |
| `billing_purchases_blocked` | The accounts whose last plan summary says that buying is paused; `can_buy` is false for them |
| `billing_catalog_access` | Billing's switch per account: allowed, or `no_balance` / `used_up` |
| `tier_changes` | Numbered changes waiting for billing. The number always rises; a row is written only once billing was connected before, and goes after 400 days (`prune_feed`) |
| `billing_applied` | References of notices and alerts already stored, so that a repeat adds no second one. Kept 400 days |
| `account_tiers` | Accounts above Free with their grants and `since` (empty: not known) |

`billing_link::schema` creates them at each start of the API and the loop, before the first access read.
Only the Accounts crate can write in an account's transaction, so the writes of `tier_changes` and `account_tiers`
are in `crates/modules/accounts/src/account_tiers.rs`.

`reconcile_account_tiers` brings `account_tiers` in line with the account records in one transaction
(administrators made at installation and test accounts are not in it otherwise). One unreadable account
stops it with nothing changed, because an account missing from the list would count as Free. It runs
before the first greeting of a process; when it fails there is no connection and administrators get an alert.
**One unreadable account therefore stops the connection for everybody** until it is repaired, and while billing
charges, catalog models pause after 60 minutes for all but administrators.

## The connection

`crates/modules/access/app/src/billing/`, in the API process only (Unix server builds). Billing owns a
Unix socket and listens, the app connects. Lines, messages and their checks are in
`crates/modules/access/src/billing/`, what is stored in `billing_store.rs` beside it.

- **Settings** (`config/access/billing.json`) are looked at every second; the connection follows
  without a restart. The peer's account must be `service_uid`. A file that is missing or cannot be read
  changes nothing: only a readable file whose `socket_path` is null switches billing off. The
  copy packed into a release is never used, because it says null.
- **Greeting:** `hello` names the protocol (2), the last call billing confirmed and the newest change. The
  answer is stored before anything uses it. Another version of the protocol: an alert, and a new try each
  minute.
- **Order of sending:** first the stored tier changes, lowest number first, then the complete account list, then
  each new change (looked for every 5 seconds). A refused change is dropped, and the list is sent again.
- **Late changes:** billing judges a call by what it knows when it reads it. Calls it reads before a tier change
  arrives are judged by the old tier: normally those of up to 5 seconds, up to 60 when the change had to be sent
  again.
- **Start of charging:** without a usable answer to `start_charging` the app ends the connection and greets again,
  because only the greeting tells whether billing charges now.
- **Calls:** the app only says that there are new ones (`usage_ready`, every 5 seconds at most; once a minute
  while some stay unread). Billing reads them in pages from `catalog_calls` and confirms with
  its next position, which the app stores before it answers.
- **Billing's messages** are handled one at a time, in order, and answered only once stored. A storage
  fault answers `unavailable`, and billing sends the same again; a repeat changes nothing.
- **One writer** sends whole lines (65,536 bytes at most), so a page that is closed cannot leave half a line.
  At most 32 requests are open at once; links and administrators' requests use only a part of them, so changes
  and usage always find a place. When 128 lines wait to be written, billing asks without reading, and the
  connection ends.
- **End:** the message being handled is finished, every waiting request learns that its result is unknown,
  what is for sale is cleared, and `lost_at` is set. The next try comes after 1 second, then after twice
  as long each time, up to a minute.
- Logs name the type and the error code of a message, never its content, a link or a reason.

What a model call depends on is always read from `app.db`, so a slow, stuck or missing billing program holds up
no call. The records stay in `catalog_calls` until they are confirmed ([model-usage.md](model-usage.md)).

| Fault | What happens |
| --- | --- |
| No connection, another account behind the socket, or another protocol | Buy buttons go; calls go on and stay billable; alert after 10 minutes, pause after 60 |
| Connected, but nothing is confirmed | The same minutes, from the oldest unconfirmed call; buy buttons stay |
| Billing lost its position, or is a new installation | It starts at the oldest kept call; the floor starts now |
| One account cannot be read when the API starts | No connection for anybody, with an alert at once; then as without a connection |
| `app.db` locked | Nothing is half written; the message or greeting is repeated |

## What people see

All routes refuse guests, widgets, outside links and agent browsers. A refusal is `error` (a code) with
`message` (what the person reads).

| Route | Answer |
| --- | --- |
| `GET /api/v3/billing` | `configured`, `connected`, `test_mode`, `offers` (code, kind, label with the price; empty for a person who may not buy) and `summary`, the last one billing sent for the caller (kept in their own database). Without billing nothing is read |
| `POST /api/v3/billing/link` | `{"offer": code}` or `{"details": true}` gives a one-time `url` for the caller. 409 with billing's code, 429, 503 without a connection, 504 `result_unknown` when the answer never came. Never repeated by the server, never logged |
| `GET /api/v3/billing/rates` | The final prices of the published catalog models. One question for all who ask at once, kept for a minute |

The Plan panel (Manage account, and an agent's Dashboard without buttons) shows tier, allowance, credit, what is
owed and the renewal. Notifications of billing (`billing_…`) and its alerts to administrators use the fixed sentences in
`messages.rs`; the event list in `config/notifications/admin-alerts.json` does not govern them.

## Tests

- `crates/modules/access/src/billing_link_tests.rs`: rule order, the pause, the payer, tier changes,
  the account index, and that without billing every owner keeps the answer of their plan.
- `crates/modules/access/src/billing_store_tests.rs`, `billing/messages_tests.rs`: what is stored, and each
  message's checks.
- `src/access_moved_tests/billing/`: the connection against a pretend billing program on a real socket
  (`pretend.rs`). `examples_tests.rs` plays every example of the contract
  (`crates/modules/access/tests/billing-protocol-examples.json`, the same file as in the billing repository);
  `connection_tests.rs` has long lists, outages, faults, the clock, links and prices.
- `crates/modules/models/src/catalog_switch_tests.rs`: the Designer's own models, choices during a pause.
- `src/runtime_tests/live_access_statements_tests.rs`: no additional statement without billing; one more only while
  it charges and the call is allowed.
- `web/pages/account/account-page.browser.test.mjs`: the Plan panel, on a phone and a computer.
- `src/access_moved_tests/plus_tier.rs`: two grants together, the administrator's switch, the routes.
