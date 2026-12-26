---
status: planned
summary: Notices to an agent's owner and operators when a request waits for their approval, for example a refund - in the app, by email and on their devices; opens push notifications beyond administrators
---

# Notices for requests an agent's owner or operator must approve

Nothing here is built. The user chose the notices on 2026-12-26 for a planned feature: when a customer asks an agent
for something that spends the owner's money, such as a refund, the agent's owner or an operator approves it, not the
customer. The approval itself is still being designed; this file covers only how the approvers hear about it.

## What exists

- Push notifications (`docs/push-notifications.md`) reach only the person whose chat it is: an approval notice goes to
  someone who can open the chat, so an owner or operator outside the chat is never told ("Known limit" there).
- The live setting `audience` in `config/notifications/push.json` is `administrators`, so other agent owners and
  operators cannot turn push on.
- The app has a mail sender (`crates/modules/notifications/src/mail/`), but no message about a waiting request. On the
  development server no mail server is set (`smtp.host` in the mail settings is empty), so it sends nothing yet.
- Owners have an in-app notice path (`owner_alerts`, `crates/modules/access/app/src/owner_dashboard.rs`), with no
  notice about a waiting request.

## Decided (user, 2026-12-26)

- The agent's owner and its operators are told in three ways: a notice in the app, an email and a notification on
  their devices.
- Push notifications open to all agent owners and operators, not only administrators.
- A request waits 7 days, with one reminder after a day. It never approves itself, and the person who asked is told
  when it is approved, denied or closed.

## To build

1. **A place to decide**, outside the chat: the waiting requests of all agents a person owns or operates. The notices
   link there, never to a chat the approver may not open. Part of the approval feature; the notices need it first.
2. **In the app:** one notice per waiting request, cleared for everyone when one approver has decided.
3. **Email:** a new fixed message with the agent, the kind of request, the amount and a link. No chat text.
4. **Push:** a new event for the approvers, checked against ownership or the operator role instead of chat access.
   It shows no chat text and has no approve button. Several waiting requests are grouped.
5. **Audience:** a value for agent owners and operators, or `everyone`. Members and visitors are not covered by the
   decision above.
6. **Reminder** after a day, and nothing more once the request is decided or closed.

## Open

- Which mail server and sender address to use.
- Whether each person can turn the email off, and whether an owner can choose which operators are told.
- Whether push notifications also open to members for their own chats.
