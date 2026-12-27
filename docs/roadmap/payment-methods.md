---
status: planned
summary: Payment methods besides Stripe. Not built now; what the billing design must keep open so one can be added as a new provider.
---

# Other payment methods (roadmap)

Status: roadmap, not scheduled (2026-12-26, session "webagent-server-95").
Category: feature, billing.

## What is wanted

People can pay for Plus and credit in more ways than the first one built (Stripe). Which methods
is not decided.

## What the billing design keeps open

- Records and messages between the app and the billing service name no payment company and no
  cards. An offer carries a code and a label; a payment carries its provider's name as data.
- Nothing assumes automatic renewal. Plus paid once gives one month; another purchase queues
  after it. The billing service's provider interface already has this case
  (`Bought::PlusOneOff`).
- What an owner may use (tier, "catalog models allowed", allowance, credit, debt) is decided from
  billing's own records, never from a provider's subscription status.

## What a second provider touches

| Touched | Not touched |
| --- | --- |
| A new file for the provider: payment links, checking its messages, reading payments and refunds | Prices, markup, allowance, credit, debt, refund rules |
| Its own settings and secret files | Usage recording and the owner's catalog switch |
| Its own confirmation path and public route | The messages between app and billing |
| Choosing the provider for an offer | The Plan panel, except one more button |

## Unknowns

- Which methods, and in which countries.
- How refunds and disputes work for methods without a chargeback process.
- Whether a method without automatic renewal needs a reminder before Plus ends.

## Before building

Billing with the first provider is live, and its tests include a pretend one-off provider.
