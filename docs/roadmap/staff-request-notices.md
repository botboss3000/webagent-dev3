---
status: planned
summary: Notices to an agent's owner and operators when a customer's request waits for staff, for example a refund - in the app, on their devices and later by email; opens push notifications beyond administrators
---

# Notices for requests that wait for staff

Help requests from chats reach staff in the app and on their devices (`docs/push-notifications.md`, "When somebody asks
for a person"). Refund requests are built as help requests (`shop_refund_request`, [shop.md](../shop.md)); email is not built. Planned on 2026-12-26 with the shop tools: a customer asks an agent for a refund, the agent passes
the request to staff, and the owner or an operator makes the refund in the shop itself (Shopify, WooCommerce). Refunds
approved and made by the app are deferred: `docs/roadmap-deferred/owner-approved-refunds.md`.

## What exists

- A help request alerts the agent's owner and active Operators: one alert each in the app and a push, cleared when somebody
  takes it or it ends, with one reminder and an end after the open days. No chat text.
- Agent owners and Operators can turn push on whatever the `audience` in `config/notifications/push.json`, unless it is `off`.
- A message to staff (`staff_message_send`) is stored, but nobody is told about it.
- The app has a mail sender (`crates/modules/notifications/src/mail/`), but no message about a waiting request. On the
  development server no mail server is set (`smtp.host` in the mail settings is empty), so it sends nothing yet.

## Decided (user, 2026-12-26)

- The agent's owner and its operators are told in the app, on their devices and by email. Email follows once a mail
  service is chosen.
- Push notifications open to all agent owners and operators, not only administrators.
- Push notifications open to every app user, also members for their own chats (decided 2026-12-30, in force).
- A request waits 7 days, with one reminder after a day. The person who asked is told when it closes.

## To build

1. ~~**Refund requests** on the same path as help requests~~: done, broker task shop-refund.
2. **Push:** several waiting requests grouped into one notification.
3. **Email:** a new fixed message with the agent, the kind of request and a link. No chat text.

## Open

- Which mail server and sender address to use.
- Whether each person can turn the email off, and whether an owner can choose which operators are told.
