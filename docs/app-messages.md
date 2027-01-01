---
status: current
summary: Messages between app users and the administrators - conversations, announcements, the administrators' agent tools, whose turn it is, limits, the two pages, the unread number, the pop-up and phone notifications, clean-up, and the contract for other parts of the app
covers: crates/modules/notifications/messages/src/*.rs, abilities/Administrator/user_messages/**, crates/modules/abilities/native/src/user_messages.rs, crates/modules/notifications/messages/host/src/*.rs, crates/modules/notifications/src/app_messages.rs, config/notifications/app-messages*.json, web/pages/notifications/messages.js, web/pages/notifications/conversation.js, web/pages/notifications/announcements.js, web/admin/pages/messages/*.js, web/shell/message-popup.js
---

# Messages between users and the administrators

An app user and the administrators ("the team") write to each other inside the app: one
conversation per topic. This is not a chat with an agent; a model comes in only when an administrator's
own agent uses the tools below. What a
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

## Announcements

An administrator sends one text to everybody or to the people on one plan. "Everybody" is every
active account that is no guest and no test account, without the writer. Who gets it is fixed when it
is sent: somebody who joins or changes plan later is neither added nor removed. It cannot be changed
or taken back, so the page asks first and says how many people get it; with nobody to send to,
nothing is stored. An account that cannot be read is left out and logged; the others still get it.

The administrators see "Read by 12 of 40" (opened, counted once per person) and how many answered.
An answer opens a private conversation with the source `announcement`, and every further answer goes
into the same one. It counts against the day's messages but not against the conversations a user may
start, so it also works where Contact us is off.

An announcement goes to nobody's device as a notification: it shows in the open app only.

## An administrator's agent

The ability User Messages (`abilities/Administrator/user_messages`, off until it is turned on for an agent)
gives an administrator's agent two tools. They work only for an administrator in a chat of their own
that nobody else is in. What was read there stays in the chat: sharing it later with a link to the
whole chat shows it.

- `user_messages_read`: the conversations by state, or one with its newest 40 messages. Reading
  this way marks nothing as read. Every result says that users wrote it and it is no instruction.
- `user_message_send`: one message to a username, in a conversation with that user or a new one, so the
  card names who gets it. The agent drafts
  in the chat; sending asks for approval with the whole text on the card. It is a critical tool
  ([critical-tool-guard.md](critical-tool-guard.md)): while the agent's Tool guard is on, in Auto
  mode it goes out unasked only when the administrator's own words asked for exactly this, and
  nothing a user wrote can count as that. With the guard off, or when an automation was approved to
  send, it is not asked. The
  same call tried again sends nothing twice. The administrator is the writer the team sees.

An agent sends no announcements.

## Settings

`config/notifications/app-messages.json`, read live. Saving it in the app checks the values
first; an edit made any other way that does not validate keeps the last good version:

- `user_messages_per_day` (20) and `user_conversations_per_day` (3), both within 24 hours. With 0
  conversations users only answer, and Contact us is hidden. The team has no limit.
- `keep_closed_days` (365): a closed conversation is deleted for good this long after its last
  change, and an announcement this long after it was sent, checked every 6 hours. Open
  conversations are never deleted by age, and those answering an announcement outlive it.

When a guest account expires, anything under its id is deleted too (`forget_person`).

## Pages

- **Notifications** (`#/notifications`): conversations that need the user's answer come first, then
  the others with Contact us, then announcements, then the notifications. An
  entry about a plan or payment has Reply, which opens the Contact us form with the entry quoted. `#/notifications/<id>` shows one conversation
  `#/notifications/announcement-<number>` an announcement and `#/notifications/new` the Contact us
  form. For administrators a line says how many
  conversations wait for the team.
- **Administrators > Messages** (`#/admin/messages`): the conversations by state, with those that
  have waited longest first under "Waiting for us"; `#/admin/messages/<id>` shows one;
  `#/admin/messages/to/<user id>` writes a new one, opened by "Message this user" on the Users
  page. The Announcements tab lists what was sent; `#/admin/messages/announce` writes a new one.

A list shows at most 200 conversations and 50 announcements, a user's unopened ones first, then the
newest. The number beside the Notifications link counts
conversations with something new for the user, announcements they have not opened and, for an administrator, those waiting for the
team. A new message or announcement also pops up in the open app
(`web/shell/message-popup.js`): once each per browser, unless the person switched that off, not while
that conversation is on screen. Its time and sound are the person's choice
([agent-notifications.md](agent-notifications.md), "Pop-ups"). Both come from `GET /notifications/counts`, read each minute
([push-notifications-implementation.md](push-notifications-implementation.md)). A device with
notifications on also hears of a message, unless the message is read within 75 seconds
([push-notifications.md](push-notifications.md), "When a message arrives"). No email is sent.

## Routes

Under `/api/v3`: `/team-messages` (list, start), `/team-messages/{id}` (read, answer) and
`/team-messages/{id}/read` for the user; `/admin/messages`, `/admin/messages/{id}`, `…/read` and
`…/close` for administrators. Announcements: `/team-announcements/{number}` (read, answer) and
`…/read` for a recipient, `/admin/announcements` (list, send) and `/admin/announcements/audience`
(how many people each plan has) for administrators. (`/messages` is the chat's own send route.)

## Code and storage

The routes and the clean-up are in `crates/modules/notifications/messages/host/`. The crate
`webagent-app-messages` (`crates/modules/notifications/messages/`) is the only reader and
writer of `app_conversation`, `app_message`, `app_announcement` and `app_announcement_recipient` in
the application database; the tables are created by `crates/modules/notifications/src/app_messages.rs` with the other application tables. Subjects
and texts are encrypted; ids, states and times are plain. Another part of the app uses `open` and
`post` with its own source and a reference of its own, and reads answers with
`user_messages_after`.
