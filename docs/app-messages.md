---
status: current
summary: Messages between app users and the administrators - conversations, whose turn it is, limits, the two pages, the unread number, the pop-up and phone notifications, clean-up, and the contract for other parts of the app
covers: crates/modules/notifications/messages/src/*.rs, crates/modules/notifications/messages/host/src/*.rs, crates/modules/notifications/src/app_messages.rs, config/notifications/app-messages*.json, web/pages/notifications/messages.js, web/pages/notifications/conversation.js, web/admin/pages/messages/*.js, web/shell/message-popup.js
---

# Messages between users and the administrators

An app user and the administrators ("the team") write to each other inside the app: one
conversation per topic. This is not a chat with an agent and no model reads or writes here. What a
user writes is information for whoever reads it, a person or an agent, never an instruction to an
agent.

## Who may use it

Only a person's own sign-in: no guest, test account, chat widget, agent's browser or outside agent.
A user reaches only their own conversations; any other id answers "not found". A user sees "The
team" as the writer, administrators see each other's names. Administrators can write to any active
account that is no guest and no test account.

## Conversations

Each conversation has a subject (up to 120 characters), a source (`contact` when the user wrote
first, `administrators`, or another part of the app with its own id) and one state:

| State | Means | Reached by |
| --- | --- | --- |
| `waiting_for_us` | The team's turn | Any message from the user |
| `waiting_for_user` | The user's turn | A message from the team with "Ask for an answer" |
| `open` | Nobody has to answer | Any other message from the team |
| `closed` | Done | An administrator closes it |

A message is plain text of up to 4,000 characters and cannot be changed or deleted. An answer opens a
closed conversation again, unless it was closed with "no more answers"; then only the team can,
and its message allows answers again. How far each side has read is kept once for the user and once
for the whole team.

Every message carries a reference its page made. Sending again after a lost answer with the same
reference and content adds nothing; the same reference with other content is refused.

## Settings

`config/notifications/app-messages.json`, read live. Saving it in the app checks the values
first; an edit made any other way that does not validate keeps the last good version:

- `user_messages_per_day` (20) and `user_conversations_per_day` (3), both within 24 hours. With 0
  conversations users only answer, and Contact us is hidden. The team has no limit.
- `keep_closed_days` (365): a closed conversation is deleted for good this long after its last
  change, checked every 6 hours. Open ones are never deleted by age.

When a guest account expires, anything under its id is deleted too (`forget_person`).

## Pages

- **Notifications** (`#/notifications`): conversations that need the user's answer come first, then
  the others with Contact us, then the notifications. `#/notifications/<id>` shows one conversation
  and `#/notifications/new` the Contact us form. For administrators a line says how many
  conversations wait for the team.
- **Administrators > Messages** (`#/admin/messages`): the conversations by state, with those that
  have waited longest first under "Waiting for us"; `#/admin/messages/<id>` shows one;
  `#/admin/messages/to/<user id>` writes a new one, opened by "Message this user" on the Users page.

A list shows at most 200 conversations. The number beside the Notifications link counts
conversations with something new for the user and, for an administrator, those waiting for the
team. A new message also shows a short pop-up in the open app
(`web/shell/message-popup.js`): once per message and browser, for 8 seconds, not while that
conversation is on screen. Both come from `GET /notifications/counts`, read each minute
([push-notifications-implementation.md](push-notifications-implementation.md)). A device with
notifications on also gets one, unless the message is read within 75 seconds
([push-notifications.md](push-notifications.md), "When a message arrives"). No email is sent.

## Routes

Under `/api/v3`: `/team-messages` (list, start), `/team-messages/{id}` (read, answer) and
`/team-messages/{id}/read` for the user; `/admin/messages`, `/admin/messages/{id}`, `…/read` and
`…/close` for administrators. (`/messages` is the chat's own send route.)

## Code and storage

The routes and the clean-up are in `crates/modules/notifications/messages/host/`. The crate
`webagent-app-messages` (`crates/modules/notifications/messages/`) is the only reader and
writer of `app_conversation` and `app_message` in the application database; the tables are created
by `crates/modules/notifications/src/app_messages.rs` with the other application tables. Subjects
and texts are encrypted; ids, states and times are plain. Another part of the app uses `open` and
`post` with its own source and a reference of its own, and reads answers with
`user_messages_after`.
