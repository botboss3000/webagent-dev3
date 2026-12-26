---
status: deferred
summary: Refunds the app makes itself after an owner or operator approves, with a limit per order and a daily total; deferred 2026-12-26, refunds are made in the shop instead
---

# Refunds approved and made in WebAgent

**Deferred 2026-12-26** (user decision). For now the owner or an operator makes refunds in the shop itself, and the agent
only passes on the request and looks up the order. What would bring this back: refunds by hand becoming a burden for
owners, or a second use for limits on what a tool may do.

## Direction, as designed

- **Three separate checks**, all needed: the owner's fixed rule, the tool guard (did this person ask for it), and room left
  in the total. A customer's request is never the owner's permission.
- **Choices for a refund tool:** Off, Always ask the business, or Up to a limit per order and then ask. They hold in every
  mode. Kept in a record of their own, not in `tool_permissions`, whose readers refuse unknown fields.
- **Limits:** per order, counting everything already refunded in the shop, plus one total for the last 24 hours. No limit
  per person for visitors: a cleared browser is a new person.
- **Automatic refunds** only for a signed-in member whose verified email equals the order's email. The app compares them,
  not the model. Everyone else waits for approval.
- **Approval outside the chat:** a "Waiting for you" page for the owner and operators, showing facts the app read, with the
  agent's reason marked as unchecked. The approval is bound to exactly what was shown and checked again before the refund.
  A request is a stored row, not a paused reply; it waits 7 days and never approves itself.
- **Never twice:** reserve the amount in `app.db` before sending, allow one open refund per order, and never resend by
  itself. An unknown result keeps the amount reserved and is looked up in the shop. WooCommerce takes no repeat-protection
  key; Shopify remembers one for 24 hours. The customer cannot settle an unknown refund.
- **Money** in whole smallest units with the order's currency; original payment method only; no automatic restock.

## Other uses of the same limits

Refunds came first, but a limit fits other tools too: messages per day, size of a price change or discount, number of
recipients. Today a saved approval or an automation can only require exact values, not "up to".

## Known costs

- A WooCommerce key that can refund can also change the whole shop; keys have no narrower right.
- The deciding person today is always someone in the chat, so an owner's decision needs its own route, page and notices.
- Outside services (MCP) and browser tools stay outside such limits.
