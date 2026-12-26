---
status: planned
summary: Notices to an agent's owner and operators when a customer's request waits for staff, for example a refund - in the app, on their devices and later by email; opens push notifications beyond administrators
---

# Notices for requests that wait for staff

Nothing here is built. Planned on 2026-12-26 with the shop tools: a customer asks an agent for a refund, the agent passes
the request to staff, and the owner or an operator makes the refund in the shop itself (Shopify, WooCommerce). Refunds
approved and made by the app are deferred: `docs/roadmap-deferred/owner-approved-refunds.md`.

## What exists

- Push notifications (`docs/push-notifications.md`) reach only people who can open the chat, so an owner or operator
  outside it is never told ("Known limit" there).
- The live setting `audience` in `config/notifications/push.json` is `administrators`, so other agent owners and
  operators cannot turn push on.
- A message to staff (`staff_message_send`) is stored, but nobody is told about it.
- The app has a mail sender (`crates/modules/notifications/src/mail/`), but no message about a waiting request. On the
  development server no mail server is set (`smtp.host` in the mail settings is empty), so it sends nothing yet.

## Decided (user, 2026-12-26)

- The agent's owner and its operators are told in the app, on their devices and by email. Email follows once a mail
  service is chosen.
- Push notifications open to all agent owners and operators, not only administrators.
- A request waits 7 days, with one reminder after a day. The person who asked is told when it closes.

## To build

1. **One notice path** for help requests and refund requests: the planned help alerts of shared conversations tell the
   same people, so both use the same code.
2. **In the app:** one notice per request, cleared for everyone when one person has taken it, linking to the staff list.
3. **Push:** a new event checked against ownership or the operator role instead of chat access. It shows no chat text.
   Several waiting requests are grouped.
4. **Audience:** a value for agent owners and operators, or `everyone`. Members and visitors are not covered by the
   decision above.
5. **Email:** a new fixed message with the agent, the kind of request and a link. No chat text.
6. **Reminder** after a day, and nothing more once the request is taken or closed.

## Open

- Which mail server and sender address to use.
- Whether each person can turn the email off, and whether an owner can choose which operators are told.
- Whether push notifications also open to members for their own chats.
