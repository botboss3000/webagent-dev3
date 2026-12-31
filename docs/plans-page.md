---
status: living
summary: The Plans page and the landing page's pricing - where words, limits and prices come from, how Plus and top-ups are bought, what is only mock data (the Pro plan), and what Pro needs to become real
covers: web/pages/plans/page.js, web/components/plan-cards/plan-data.js, web/components/plan-credit/plan-credit.js, config/web/plans.json, config/web/plans-mock.json, crates/modules/access/app/src/plans.rs
---

# Plans page and pricing

**Plans** in the sidebar (`#/plans`) and Pricing on the landing page show the same plans with the same
components, words and limits, so they cannot differ.

| What | Where it comes from |
| --- | --- |
| Limits of Free, Plus and any level between them and Administrator | `GET /api/v3/plans` (`crates/modules/access/app/src/plans.rs`), from the live `config/access/policy.json`. Public: the same answer for everyone, nothing about an account. A level is capped by those above it, and people at once by an agent's share of the server's runs |
| Words, prices, model use included, top-up amounts, the slider's stops | `config/web/plans.json`. A level with no entry there is not shown |
| **Mock data:** the Pro plan | `config/web/plans-mock.json` |
| Buying Plus or credit | the billing service's one-time link, as in the Plan row of Manage account |

Code: `web/pages/plans/` (the page), `web/landing/pricing.js` (the landing page), and in `web/components/`:
`plan-cards` (slider, cards, every limit; `plan-data.js` joins the three sources), `plan-credit` (top-ups),
`silk-lines`, `chat-bubbles` and `canvas-stage` (the drawings). The landing page shows the slider and the cards;
the top-ups and the table of every limit are on the Plans page only, because Pricing fits one screen.

The paid plans on the landing page link to `/app#/plans`. A visitor who is not signed in sees the same page there, and its
buttons open the sidebar's sign-in form.

The slider counts people a month per agent, because the app limits those (`agent_users`). It limits no number of
chats. The card whose plan covers the number is highlighted; a tap on another card moves the slider to its
nearest number.

## Prices

Plus is $20 a month, billed monthly only, with $15 of model use included a month. Top-ups are $5, $20 or another amount
from $5 to $500; they pay for model use only and never expire. The billing service sells these and the app does not read
its prices, so change `plans.json` whenever its settings change. A plan gets the Monthly and Yearly switch only when
its price has a `year`.

Upgrade to Plus and the top-ups work once the billing service offers them, and the payer comes back to the Plan row of Manage
account ([billing.md](billing.md#what-people-see)). The page buys Plus by the offer whose `kind` is `plus`, and an amount by the
offer whose `code` is `credit_` and the dollars (`credit_20`). **Other** buys `credit_other`: the buyer types the amount on the
payment page. An amount in `plans.json` without such an offer has a button that stays off. With no offers at all these
buttons are off and the page says that plans cannot be bought on this server; while buying is paused for the account it says that.
What the person owes stands above the top-ups, with the words that the next purchase pays it first. While billing is in test
mode and something is for sale, the page says so above the cards. The reason of a refused purchase is scrolled into view.

## What is mock data

Nothing in `config/web/plans-mock.json` is enforced, sold or read by the server. Pro carries the tag "Proposed", and its
button on the Plans page only says "Not on sale yet", whatever the billing service offers.
`plan-data.js` drops the mock Pro as soon as the server answers a level with the id `pro`.

### Building Pro

1. Set its words, price and `models_cents` in `config/web/plans.json`, and delete the mock file.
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
7. Billing service: offers whose `kind` is `pro`. Monthly and yearly need an offer each, and the page must pass
   the chosen period; today it buys the first offer that matches.
