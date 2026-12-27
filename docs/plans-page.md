---
status: living
summary: The Plans page and the landing page's pricing - where words, limits and prices come from, what is only mock data (the Pro plan and top-up credit), and what each needs to become real
covers: web/pages/plans/page.js, web/components/plan-cards/plan-data.js, config/web/plans.json, config/web/plans-mock.json, crates/modules/access/app/src/plans.rs
---

# Plans page and pricing

**Plans** in the sidebar (`#/plans`) and Pricing on the landing page show the same plans with the same
components, words and limits, so they cannot differ.

| What | Where it comes from |
| --- | --- |
| Limits of Free, Plus and any level between them and Administrator | `GET /api/v3/plans` (`crates/modules/access/app/src/plans.rs`), from the live `config/access/policy.json`. Public: the same answer for everyone, nothing about an account. A level is capped by those above it, and people at once by an agent's share of the server's runs |
| Words, example prices, the slider's stops | `config/web/plans.json`. A level with no entry there is not shown |
| **Mock data:** the Pro plan and the top-ups | `config/web/plans-mock.json` |
| Buying Plus | the billing service's one-time link, as in the Plan row of Manage account |

Code: `web/pages/plans/` (the page), `web/landing/pricing.js` (the landing page), and in `web/components/`:
`plan-cards` (slider, cards, every limit; `plan-data.js` joins the three sources), `plan-credit` (top-ups),
`silk-lines`, `chat-bubbles` and `canvas-stage` (the drawings). The landing page shows the slider and the cards;
the top-ups and the table of every limit are on the Plans page only, because Pricing fits one screen.

The slider counts people a month per agent, because the app limits those (`agent_users`). It limits no number of
chats. The card whose plan covers the number is highlighted; a tap on another card moves the slider to its
nearest number.

## What is mock data

Nothing in `config/web/plans-mock.json` is enforced, sold or read by the server. Both parts carry the tag
"Proposed", and their buttons on the Plans page only say "Not on sale yet", whatever the billing service offers.
Prices of Plus are examples as well (`plans.json`): set them before the page is announced.

`plan-data.js` drops the mock Pro as soon as the server answers a level with the id `pro`, and everything mock
once the file is gone. So each part can be built and removed on its own.

### Building Pro

1. Set its words and price in `config/web/plans.json`, and delete `plan` from the mock file.
2. Add `pro` above `plus` to `tier_order`, `tiers`, `tier_names` and `storage.tiers` in `config/access/policy.json`
   (Administrator, User policies can insert a level). The mock's `limits` are the proposal; every one is at or above
   Plus, because an upper level caps the ones below it.
3. Runs at once: `check_ceiling` refuses a level above the server's `scheduler.max_active_runs`, now 10. The proposed
   25 on all agents and 20 on one agent need about 40, after measuring (`docs/capacity.md`).
4. Storage: the policy is refused while Administrator's own limit (20 GB) is below Pro's 100 GB. Raise it or remove it.
5. The table says that Pro goes ahead of Plus when the server is busy. `queue_level` (`run_limits.rs`) gives every level
   above Free one place today.
6. `plan_name` in `workflow.rs`, the purchase button in `plan-panel.js` and the notice `plus_ended` in `billing.rs` name
   only Plus.
7. Billing service: offers whose `what` starts with `pro`. Monthly and yearly need an offer each, and the page must pass
   the chosen period; today it buys the first offer that matches.

### Building top-ups

The proposal is one prepaid balance per account, used only past the plan's own amounts. It never charges by itself
unless the person turns on refills.

| | Free | Plus | Pro |
| --- | --- | --- | --- |
| Each person past the plan's limit, for 30 days | 50¢ | 10¢ | 5¢ |
| Model use included a month | $2 | $20 | $60 |
| Model use past that, and messages past Free's daily limit | the model's own price | same | same |

The app already has the billing service's half of model credit: `credit_cents` and `allowance_cents` in the plan summary,
offers whose `what` starts with `credit`, notices for low and empty credit, and `set_catalog_access`, which pauses the
app's own models (`crates/modules/access/src/billing.rs`, `web/components/plan-panel/`). New work:

1. **Extra people:** `agent_admission` (`crates/modules/storage/host/src/requester_quota.rs`) refuses a new person at
   `agent_users`. With credit it charges once per person and 30 days instead, safely when two people arrive at once.
2. **Free's other limits hold extra people back:** 10 new visitors per agent a day (`new_guests_per_agent_per_day`) and 3 people
   at once. Lift the first while there is credit.
3. **Messages:** let turns past `daily_turns` and `visitor_daily_turns` through while credit pays (`refusal_on` in
   `usage_ledger.rs`, `message_counts.rs`).
4. **Billing service:** an offer per amount, the included model use per plan, refills, and a message from the app that a person
   was charged.
5. Models that people connect with their own key cost the app nothing, so they should not use credit.
6. Give `mountPlanCredit` real rates and an `action` that opens the offer (`web/pages/plans/page.js`), and delete `credit` from the
   mock file.

Credit does not change the number of agents, storage, automations, code hosts or the website widget: Free's widget still
stops after its trial.
