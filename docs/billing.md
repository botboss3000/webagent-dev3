---
status: living
covers: crates/modules/access/src/billing_link.rs, crates/modules/access/src/billing.rs, crates/modules/access/app/src/billing.rs, crates/modules/accounts/src/account_tiers.rs
summary: What the app keeps about the private billing service - who pays, when catalog models may start or pause, tier changes and the account index; the connection itself is planned
---

# Billing: the app's side

A separate private program does the billing: prices, balances, payments and the payment company. The
app decides who may start a model call and tells that program about accounts. This page describes the
app's side. It names no prices and no payment company.

**What is built.** The tables, the rules and the numbered tier changes below are live. The app has
**no connection** yet: nothing fills the billing tables, a `socket_path` in
`config/access/billing.json` does nothing, `GET /api/v3/billing` always answers that billing is not
configured, and `POST /api/v3/billing/link` answers 503. So every installation is in the first case
below, and every owner has what their plan gives.

**Planned**, in later releases: the connection, its messages and the pause's third sign, then the
administrator's billing routes.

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
the state became `check_needed` (`check_needed_at`). Planned: the oldest billable call billing has not
confirmed; one older than `clock_floor` counts from there. Running calls, tools, approvals, own and
local models go on. The pause is the last rule, so an owner whose plan or balance has no catalog models
is not told that they come back by themselves.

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
| `billing_catalog_access` | Billing's switch per account: allowed, or `no_balance` / `used_up` |
| `tier_changes` | Numbered changes waiting for billing. The number always rises; a row is written only once billing was connected before, and goes after 400 days (`prune_feed`) |
| `account_tiers` | Accounts above Free with their grants and `since` (empty: not known) |

`billing_link::schema` creates them at each start of the API and the loop, before the first access read.
Only the Accounts crate can write in an account's transaction, so the writes of the last two
are in `crates/modules/accounts/src/account_tiers.rs`.

`reconcile_account_tiers` brings `account_tiers` in line with the account records in one transaction
(administrators made at installation and test accounts are not in it otherwise). One unreadable account
stops it with nothing changed, because an account missing from the list would count as Free. Planned: it runs
before the app first sends the list; nothing calls it yet.

## Tests

- `crates/modules/access/src/billing_link_tests.rs`: rule order, the pause, the payer, tier changes,
  the account index, and that without billing every owner keeps the answer of their plan.
- `crates/modules/models/src/catalog_switch_tests.rs`: the Designer's own models, choices during a pause.
- `src/runtime_tests/live_access_statements_tests.rs`: no additional statement, billing off or on.
- `src/access_moved_tests/plus_tier.rs`: two grants together, the administrator's switch, the routes.
