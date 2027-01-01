---
status: living
covers: crates/modules/access/src/billing_link.rs, crates/modules/access/src/billing_store.rs, crates/modules/access/src/billing.rs, crates/modules/access/src/billing/*, crates/modules/access/app/src/billing/*, crates/modules/accounts/src/account_tiers.rs, config/access/billing.json, config/access/billing.settings.json, web/components/plan-panel/*, web/admin/billing-money.js, web/admin/pages/model-catalog/billing.js, web/admin/pages/users/billing.js
summary: The app's side of the private billing program - who pays, when catalog models may start or pause, tier changes, the connection and its faults, what owners see, and the administrator's pages
---

# Billing: the app's side

A separate private program does the billing: prices, balances, payments and the payment company. The
app decides who may start a model call and tells that program about accounts. This page describes the
app's side. It names no prices and no payment company.

**Off by default.** `socket_path` in `config/access/billing.json` is null in every copy of the app. Then
there is no connection, nothing is billable, nothing pauses, and every owner has what their plan
gives. The administrator's pages say that billing isn't set up ([below](#the-administrators-pages)).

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
| 5 | The tier's `owner_limits.catalog_models` | `NoBalance` while calls are billable (billing keeps no row for somebody who never had a plan or credit, and either opens catalog models), else `NotIncluded` |
| 6 | Allowed so far, but paused | `BillingAway` |

- `LiveAccess::owner_catalog` holds `included` (rules 1 to 5), `allowed` (all six), the reason, and
  whether the call is billable, charged and paying. **Calls ask `allowed`, choices ask `included`**, so an
  outage takes no model away from an agent. `Repository::owner_catalog(owner)` is the same answer
  without an agent or a person.
- The answer is worked out at every read, from rows read together with the caller's account in one
  statement; nothing is cached. A row that is missing or cannot be read is an error, never "allowed".
- It is not part of what a run's context is compared by (`context_fingerprint`): a balance that ends
  takes no running skill or tool away.
- This answer is about the payer only. Whether one model is closed to them whatever they pay is asked first:
  [Models for administrators only](#models-for-administrators-only).
- Which calls are covered, what stands in for a refused model and what people read:
  [model-assignment.md](model-assignment.md#the-owners-catalog-switch). The payer reads the reason; a run that
  was refused waits and continues by itself.
- A catalog model that `allowed` refuses is shown inactive on Models pages with the reason
  `catalog credit used up` ([model-health.md](model-health.md)): no probe starts, it has no Check
  now or Clear button, and no health record or notice is written. The payer reads what opens it instead
  ([below](#what-people-see)).

## Models for administrators only

`OwnerCatalog::closes` says whether a catalog model is closed to a payer who is not an administrator,
whatever they pay. `CatalogBlocked::of_entry` asks it before the balance, for every candidate of a call:
the model, its backups and aliases, and the message review's list. The refusal is `AdminsOnly`.

- **Marked:** `administrators_only` on the catalog entry, set in the Model Catalog and live once published.
  The published entry counts, not the one a run started with. A Local entry cannot be marked: Local
  models are never charged and stay outside all of this.
- **Bridge models:** closed as soon as billing charges, whatever the entry says, and still closed after
  billing is switched off again (`Link::bridges_closed`: a call is billable, or charging began once).
  Before the first start of charging they serve owners as always. No page and no request can open one.
- A closed model is not for sale: it needs no price at the start of charging and is not among the owners' prices.
- **Publishing** (`check_publication`): only while calls are billable, a publication or rollback that opens a
  model without a price to owners is refused with 409 and the model's name: a new one, one with another
  upstream model, or one that was for administrators only. When billing cannot be asked it answers 503. Removing a
  model, replacing a key and marking one for administrators only never ask billing.
- **Never for sale** (`Entry::unsellable`), at any price: a model that makes images, because there is no price per
  picture, and one whose provider reports a reply's input only at its end, because a stopped reply would then
  be charged by an estimate. That leaves Anthropic's API and TypeSafe (it answers in one piece) for owners.
  While calls are billable, a publication or rollback with another one open to owners is refused with 409, the name and
  the reason, and so is the start of charging (400, `open_models`). For administrators only they can be published.
- **Models pages** show an owner's row of a closed model as inactive, "Not available for this account", with no
  Check now or Clear ([model-health.md](model-health.md)).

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

| Table (plain columns; in `app.db`, the three marked "accounts" in the accounts' own file, [account-databases.md](account-databases.md)) | Holds |
| --- | --- |
| `billing_link` | The one row above and what is for sale (`offers`, asked by `can_buy`) |
| `billing_purchases_blocked` | The accounts whose last plan summary says that buying is paused; `can_buy` is false for them |
| `billing_catalog_access` | Billing's switch per account: allowed, or `no_balance` / `used_up` |
| `tier_changes` (accounts) | Numbered changes waiting for billing. A greeting drops those that waited 400 days |
| `tier_change_counter` (accounts) | One row: the last change number, which always rises, and whether changes are kept. Billing's first greeting switches keeping on before it stores the connection, so that no change is missed |
| `billing_applied` | References of notices and alerts already stored, so that a repeat adds no second one. Kept 400 days |
| `account_tiers` (accounts) | Accounts above Free with their grants and `since` (empty: not known) |

`billing_link::schema` creates them at each start of the API and the loop, before the first access read.
The tier index, the tier changes and their counter belong to the account records: they are written in the account's
transaction, and only by `crates/modules/accounts/src/account_tiers.rs`.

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
- Logs name the type and the error code of a message, never its content, a link or a reason. An administrator's
  change is one line: the type, who did it, the account or held payment it is about, and the result. Billing keeps the lasting record.

What a model call depends on is always read from the app's own databases (`app.db` and the accounts' own file), so a slow, stuck or missing billing program holds up
no call. The records stay in `catalog_calls` until they are confirmed ([model-usage.md](model-usage.md)).

| Fault | What happens |
| --- | --- |
| No connection, another account behind the socket, or another protocol | Buy buttons go; calls go on and stay billable; alert after 10 minutes, pause after 60 |
| Connected, but nothing is confirmed | The same minutes, from the oldest unconfirmed call; buy buttons stay |
| Billing lost its position, or is a new installation | It starts at the oldest kept call; the floor starts now |
| One account cannot be read when the API starts | No connection for anybody, with an alert at once; then as without a connection |
| `app.db` or the accounts' own file locked | Within one file nothing is half written; the message or greeting is repeated. A paid grant's deadline in `app.db` can stay too early after that, never too late: when it passes, the app looks at the account and sets the right one |

## What people see

All routes refuse guests, widgets, outside links and agent browsers; only the view-only sign-in of a
draft check ([live-preview.md](live-preview.md)) may read `GET /api/v3/billing`. A refusal is `error` (a code) with
`message` (what the person reads).

| Route | Answer |
| --- | --- |
| `GET /api/v3/billing` | `configured`, `connected`, `test_mode`, `offers` (code, kind, label with the price; empty for a person who may not buy) and `summary`, the last one billing sent for the caller (kept in their own database). Without billing nothing is read |
| `POST /api/v3/billing/link` | `{"offer": code}` or `{"details": true}` gives a one-time `url` for the caller. 409 with billing's code and its sentence (`link_refused` in `messages.rs`), 429, 503 without a connection, 504 `result_unknown` when the answer never came. Never repeated by the server, never logged |
| `GET /api/v3/billing/rates` | The final prices of the published catalog models. One question for all who ask at once, kept for a minute or until prices are saved |

**The Plan panel** (`web/components/plan-panel/`) shows the tier, the allowance, credit, what is owed, and
"Renews", "Plan ends" or "Payment failed". In Manage account it has a button for each offer and for the billing
details; on an agent's Dashboard only its owner sees the figures, with a link to Manage account. Without an
allowance there is no allowance row. "Keeping chats ready between messages" (`ready_cents`) is what the calls that keep a
chat's cache warm ([compaction.md](compaction.md)) cost the owner in the last 30 days. It is part of the figures
above it, never extra; it shows only above zero, and a summary kept from before billing sent it has none. While billing is not configured nothing about money is shown. Without a
connection the last figures stay and nothing can be bought.

**A payment and the way back.** Add credit in a chat, and the links on the Model page and the Dashboard, open
`/app?tab=account&billing=buy`: the Plan row opens by itself. Before the payment page opens, the tab keeps the figures
and the open chat in `sessionStorage` for an hour (`payment.js`). Billing's own settings hold the return addresses:

| Returns to | The Plan row says |
| --- | --- |
| `/app?tab=account&billing=done` | "Confirming your payment", without buy buttons, until the figures show the purchase: then the new balance and a link back to the chat. After a minute that it takes longer than usual; it is read again for ten minutes |
| `/app?tab=account` after an offer | That the payment was not completed, unless the figures show it |
| `/app?tab=account` after the billing details | Nothing; the row is open |

`tab=profile`, the page's former name, opens the same page. The mark `billing` leaves the address once it is read.
While the last Plus payment failed and its bill is open, billing refuses another Plus (`plan_unpaid`). The panel then says to
open Billing details and pay that bill.
A payment another browser made says only that the figures change once it is confirmed.

**The Model page of an agent** shows its owner the final price of each catalog model (`/billing/rates`), and beside those they
cannot use what opens them (`catalog_switch::label`; `catalog_label` in `GET /models/catalog`, `locked_platform_models` in
`GET /models/me/catalog`). An agent without a model shows a first step above the empty list (`first-step.js`).

**What the provider asks for a catalog model** reaches administrators only, because beside the owner's price it would tell the
markup: [model-usage.md](model-usage.md#who-sees-what-a-call-cost).

When the included usage ends, billing sends one of two notices: that credit is being used now, or that catalog
models are paused. Notifications of billing (`billing_…`) and its alerts to administrators use the fixed sentences in
`messages.rs`; the event list in `config/notifications/admin-alerts.json` does not govern them.

## What administrators do

Every route below `/api/v3/admin/billing` is for administrators in person: the sign-in layer and the handler both check it. Billing is told the
signed-in person's account (`by`), and checks again that this account is an administrator. The app never repeats a change by itself.

| Route | What it does |
| --- | --- |
| `GET ""` | Billing's own status (`service`, or null with `service_error`), and what the app knows, which is there without billing too: `configured`, `connected`, `situation` (`never_connected`, `off`, `on`), `state`, `charging_since`, `bridges_closed`, `prices_revision`, `lost_at`, `clock_start`, `paused`, `unread_calls` (null unless on) and `waiting_changes` |
| `GET /prices`, `PUT /prices` | The costs and markups, all pages of one revision; a save of changed ones with `revision`, `markup_bp` (optional), `entries` and `confirm_large_change` |
| `POST /start` | Starts charging, with the page's `prices_revision`. The server names the models that must have a price: the published catalog models that are open to owners, so without Local ones and [those for administrators only](#models-for-administrators-only) (`open_to_owners`), 200 at most. Refused while one of them is [never for sale](#models-for-administrators-only) |
| `GET /gift-allowances?users=a,b`, `PUT /gift-allowances/{user}` | The monthly amounts of gifted plans, 200 accounts at most; one new amount, `monthly_cents` |
| `POST /adjustments` | A correction: `reason`, `user`, `what`, `amount_cents` and a `reference` made by the page, so that trying again counts once. The account must exist, as for the two rows around this one |
| `POST /held-payments/{held_id}` | A payment that waits for a decision: `reason`, `decision` (`assign` or `refunded`), `user`, `credit_cents`. The account must exist |
| `POST /purchase-block/{user}/clear` | Lets an account buy again; `reason` |

A success is billing's own answer. A refusal has `error` and `message`:

| Status | When |
| --- | --- |
| 400 | The app refuses a `field`: one it does not know (such as `by`), an account that does not exist, too many models or accounts. Nothing was sent |
| 409 | Billing refuses for good: its code, with `field`, `revision`, `models` or `available_cents` |
| 503 | No connection, or billing cannot now (`unavailable`, `not_ready`). Nothing was changed |
| 504 `result_unknown` | Sent, but no answer came. The person decides whether to try again |

- A change runs in a task of its own, so a page that is closed leaves nothing half done. An unanswered start of charging
  still ends the connection, and the new greeting tells whether billing charges.
- Billing alone checks amounts, prices and reasons. A `reason` goes to billing and is kept nowhere in the app.
- Saving prices drops the kept answer behind `GET /billing/rates`, also when billing's answer is lost or comes late, because the prices may
  have been saved.

### The administrator's pages

`GET /admin/access/accounts` carries `billing` beside the accounts: billing's own catalog value per account
(`catalog_access`) and the accounts whose buying is blocked (`purchases_blocked`), both from `app.db`.

- **Model Catalog**, the Billing card (`web/admin/pages/model-catalog/billing.js`): billing's state, unread usage, models used
  without a price, the general markup, **Start charging**, and the payments that wait for a decision.
  An opened model has **Administrators only**, which belongs to the catalog's draft and applies after the page's Save, and its price
  with a Save of its own, sent straight to billing. The page shows what owners pay with what is typed, rounded up as
  billing charges it. There is no list of published prices in the app to fill in from. An unusually large change is billing's finding (409 `confirm_large_change`):
  the page asks, then sends the same again confirmed.
- **Users** (`web/admin/pages/users/billing.js`): the monthly amount under the level an administrator gave, $0 until one is
  entered, and **Catalog & billing** for each user: the administrator's switch beside billing's value, a correction, and a
  blocked purchase. After a lost answer (a 504, a broken connection, another server's
  error page) the form of a correction stays locked and **Try again** sends the same `reference`, also after a 503 in between. It
  opens again when billing made the correction, or refuses it with `not_enough` or `no_allowance_period`: billing looks
  for the reference before it gives those two.
- Without billing both pages say that it isn't set up and ask for no amount. The administrator's switch and
  Administrators only work all the same.

## Tests

- `crates/modules/access/src/billing_link_tests.rs`: rule order, the pause, the payer, tier changes,
  the account index, and that without billing every owner keeps the answer of their plan.
- `crates/modules/access/src/billing_store_tests.rs`, `billing/messages_tests.rs`: what is stored, and each
  message's checks.
- `src/access_moved_tests/billing/`: the connection against a pretend billing program on a real socket
  (`pretend.rs`). `examples_tests.rs` plays every example of the contract
  (`crates/modules/access/tests/billing-protocol-examples.json`, the same file as in the billing repository);
  `admin_tests.rs` has the administrator's routes: who is refused, what leaves the app, lost answers;
  `connection_tests.rs` has long lists, outages, faults, the clock, links and prices.
- `crates/modules/models/src/catalog_switch_tests.rs`: the Designer's own models, choices during a pause.
- `src/runtime_tests/live_access_statements_tests.rs`: no additional statement without billing; one more only while
  it charges and the call is allowed.
- `web/components/plan-panel/plan-panel.browser.test.mjs`: every state of the Plan panel, the way to the payment page and
  back, the Dashboard, and that guests and members get none; on a phone and a computer.
- `web/pages/agent/agent-models/owner-catalog.browser.test.mjs`: prices, locked catalog models and the first step.
- `web/admin/pages/model-catalog/billing.browser.test.mjs`, `web/admin/pages/users/users-billing.browser.test.mjs`: the administrator's pages,
  with and without billing, on a phone and a computer, light and dark.
- `src/access_moved_tests/plus_tier.rs`: two grants together, the administrator's switch, the routes.
