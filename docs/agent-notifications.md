---
status: current
summary: The Notifications page - what agents did and the app's own entries together, filters, the person's choices for each type and agent, how an entry about an agent is made, kept and removed, its routes, quiet hours, reminders, the buttons of phone notifications and approving there, the pop-ups and lists in the open app with their sounds and answers, and the unread numbers
covers: crates/modules/notifications/src/agent_news.rs, crates/modules/notifications/src/choices.rs, crates/modules/notifications/push/src/news.rs, crates/modules/notifications/push/src/news_routes.rs, crates/modules/notifications/push/src/counts.rs, web/pages/notifications/notifications-page.js, web/pages/notifications/news.js, web/pages/notifications/choices.js, web/pages/notifications/kinds.js, web/shell/notification-count.js, web/shell/message-popup.js, web/shell/pops, web/push/worker.js, web/components/notice-stack
---

# Notifications about agents and the app

The Notifications page keeps what a person's agents did next to what the app itself has to say, and
holds the person's choices: which types they want, where, and from which agents. Notifications on
devices are described in [push-notifications.md](push-notifications.md).

## Types and choices

`choices::TYPES` is the one list of types. Each has three places: the page, a pop-up in
the open app, and the phone (every device with notifications on).

| Type | From | Page | Pop-up | Phone |
|---|---|---|---|---|
| `needs` needs you (an approval or a question) | an agent | on | on | on |
| `help` somebody in a chat asks for a person | an agent | on | on | on |
| `failed` failed, paused by a limit or missing credit, or stopped with work left | an agent | on | on | on |
| `finished` a run that lasted `finished_after_seconds`, or a background update | an agent | on | on | on |
| `resumed` continued by itself after a wait | an agent | on | off | off |
| `scheduled` reminders and scheduled tasks | an agent | on | on | on |
| `message` messages from the team | the app | always | on | on |
| `announce` announcements | the app | always | on | never |
| `model` model problems | the app | on | on | on |
| `security` account security, devices and saved website sign-ins | the app | always | on | never |
| `billing` | the app | on | on | never |
| `storage` | the app | on | off | never |

"On" and "off" are where a new person starts; "always" and "never" cannot be changed. An agent can be
switched off altogether, and for the types that come from an agent it can differ from the general
choice. A new agent, own or shared, starts on. Only what differs is stored (`notification_choices` in
`app.db`, one row for each person), so a changed start value reaches everybody who never chose.

What is off on the page never pops up. Each type can have a sound of its own; otherwise it has the
agent's common sound, and without one the app's. The app's sound and how long pop-ups stay belong to the
same choices.

A device gets something only when the person's choice and the device's own switch both allow it. Switching
a type or agent off stops new entries about agents; the ones there already stay. The app's own entries of
a type that is off are kept but not shown or counted, and are back when it is switched on again. A
request for help of an agent that is off, or with that type off, is left out of "People Asking For Help"
and of the number too; the chat itself still shows that it waits.

## Quiet hours

A person can set hours, off at first and 22:00 to 07:00 when switched on, in which nothing pops up, makes a
sound or goes to a device. The entry waits on the page; nothing is sent afterwards. They count in the
time zone of the account's profile, in UTC without one, and may pass midnight. What waits for an
answer (`needs`, `help`) comes through unless the person switches that off too, and so does a reminder
they asked for. Messages about the device itself are not held back. The sender drops a job with the word
`quiet`, and `GET /notifications/fresh` leaves such entries out.

## Remind me later

A notification can be put away for 1 minute to 7 days: with the clock on its card (in 1 hour, or
tomorrow at 8:00 by the browser's clock) or with a button on a device (1 hour). Its time lets it through
quiet hours, because the person chose it.

- **An entry about an agent** counts as read until then (`agent_news.remind_at`). When it is due,
  `news::remind` makes it unread and new again, so that it pops up, and queues one `push.reminder` job for
  the person's devices. Nothing comes when the person can no longer see the chat, or when an approval or
  question was answered meanwhile.
- **A request for a person** stays listed and counted, because somebody still waits. When it is due
  (`help_alerts.remind_at`, one for each person), the same task marks it as back (`back_at`): it pops up and
  goes to the devices again, with the checks of every such notification, so nothing comes once somebody
  joined or the request ended.
- **The app's own entry** is read until `user_notices.remind_at` and unread from then on; no task is needed.
  It pops up in the open app and does not go to devices again. Messages and announcements have no
  clock: they stay unread until they are opened.

## Buttons on a device

A notification carries the names of at most two buttons; their words and what each does are fixed in
`web/push/worker.js`. An iPhone or iPad shows none, and a tap on the notification itself always opens
the chat or page.

| About | Buttons |
|---|---|
| An approval | Review (opens the chat), Deny; or Approve, Deny (below) |
| A question with one or two short options that fits whole (150 characters) | the options, under the question |
| Another question | Answer (opens the chat) |
| Finished | See the result, Remind me in 1 hour |
| Failed, or could not do it, in the person's own chat | Try again, Remind me in 1 hour |
| The same in somebody else's or a helper's chat, or paused | See what happened, Remind me in 1 hour |
| A reminder or scheduled task | Open the chat, Remind me in 1 hour |
| The usage limit | See my limits (`#/plans`) |
| Somebody asks for a person | Join the chat, Remind me in 1 hour |
| A model problem | See the agents (`#/notifications`) |
| A message | Read it |

Deny, Approve, an option, **Try again** and the reminder are sent by the worker with the browser's own sign-in,
through the routes the app uses. "Try again" is sent in the chat as an ordinary message with these words, so the
agent goes on from what is there. When that fails, the notification comes back and says why; nothing is sent twice.

**Approve** is there only when the person switched on "Approve from the lock screen" (off at
first), because whoever holds the unlocked or locked phone can then press it. It is offered only to the
chat's owner for what they asked for themselves, and only when the text can show all that would be done:
at most 150 characters, no hidden characters, and nothing a card in the app would have to explain first, such
as a possible repeat or a guard's remark (`decide::whole_approval`). The approval route checks the setting
and the text again for an approval that says it comes from a notification (`from: "phone"`) and answers
403 "Open the app to approve this" otherwise. That protects against an old notification, not against
the person's own signed-in browser, which may approve in the app anyway. Deny needs no setting.

**Together.** What one agent finished shares one notification on a device, and so does what failed, as long
as the person keeps that type on the page (otherwise each chat has its own, without a reminder button): while
earlier ones of the last day are unread, the newest says how many there are and opens the page.

**Read elsewhere.** When everything a notification stood for was read on the page or answered on a device,
it closes; an approval or a request for a person stays until it is decided or over. That happens on this device
about 2 seconds later, and on others with their next notification or when the app is opened there.

## An entry about an agent

1. Saving a run stages at most one event for each person it concerns
   ([push-notifications.md](push-notifications.md), "Staging"), whoever has devices. The relay adds
   a row to `agent_news` (`app.db`) in the transaction that queues the jobs for devices.
2. `webagent_push::news` takes the row and decides with the sender's own functions
   (`chat_facts`, `still_true`, `decide::completed`), so the page and the phone agree on what a run
   means. It drops a row for a guest, a test or suspended account, a chat the person cannot see or
   that is left out of the chat list, an event that is no longer true or already answered, a run that
   is not news, and a type or agent that is off.
3. Otherwise it stores the type and, sealed in one value, the chat's title, the text (at most 400
   characters) and the severity. Plain columns hold ids, the type and times.

Unlike a notification on a device an entry does not wait for the person to look away. If they were
looking at the chat at least 3 seconds after the event, it is stored, or marked at the next read, as
read. A row the database was too busy for is tried again after 30 seconds, at most 30 times.

An entry is kept 30 days, at most 500 for each person, and deleted with the chat, the agent and either
account. Each read of the list checks again that the person may see the chat; entries about a chat
they lost are deleted instead of shown.

## Routes

Only a person's own sign-in, as for `GET /staff-requests`; each answers about the caller alone.

| Route | Does |
|---|---|
| `GET /notifications/agents` | `{"entries": [{"id", "type", "agent": {"id", "name"}, "session_id", "title", "text", "severity", "created_at", "read_at"}], "next", "unread"}`, newest first, 50 at a time. `before=<next>` gives older ones; `agent`, `type` and `unread=1` filter |
| `POST /notifications/agents/read` | Marks `{"id"}`, `{"event"}`, `{"agent"}` or, with `{}`, all as read: `{"marked"}` |
| `POST /notifications/agents/later` | One of `{"id"}` (an agent's entry), `{"notice"}` (the app's own), `{"chat"}` (the request for a person in it) or `{"event"}` (as a device knows either of an agent's) with `"minutes"` from 1 to 10080: puts it away, `{"remind_at"}`; 404 when it is gone |
| `GET /notifications/fresh` | What came since the marks `agents`, `notices`, `help` and `back`, already without what the person does not want as a pop-up or quiet hours keep back: `{"agents", "notices", "help", "back", "entries", "app", "asked"}`, the first four being the next marks; what was put away and is due since `back` counts as new. Without marks it answers only the marks |
| `GET /notifications/choices` | `{"revision", "types", "agents", "stay", "sound", "quiet", "lock_approve", "known", "defaults", "time_zone", "quiet_now"}`: what the person changed, every type with what it starts as, the shipped sound and times, the time zone quiet hours count in and whether they hold now |
| `PUT /notifications/choices` | Saves `{"revision", "types", "agents", "stay", "sound", "quiet": {"on", "from": "22:00", "to", "urgent"} or null, "lock_approve"}` as a whole; 409 when the revision is not the current one, 400 for anything unknown or not changeable. At most 500 agents |

`GET /notices` lists the app's own entries without the types kept off the page. An entry about a model
names the agents it affects ([model-health.md](model-health.md)).

## The page

`#/notifications` starts with "People Asking For Help (count)" while somebody waits for the reader as
staff (`GET /staff-requests`, read again every minute): the person, the agent, the reason and **Open
chat**, which asks whether to join. Such an entry goes by itself when somebody joins or the request ends.
Then come the messages with the team and the announcements ([app-messages.md](app-messages.md)).

**Your notifications** holds the agents' entries and the app's own by time, with filters: All, App or
Agents; the type; the agent. An agent's list also holds the model problems that affect it. **Open chat**
opens the chat and marks the entry read; **Show older** adds the next 50. An inactive model has
**Check now**, which posts to `POST /api/v3/notices/check`. An entry this browser caused, such as turning
notifications on, shows as read and is not counted here only (`web/push/caused.js`, the newest 20).
Administrators also have the security alerts and **Make a new notification key**, which says that devices
get nothing until the app is opened on them again and that a stolen key stays usable until then.

**Notification settings** (`#/notifications/settings`) has how long pop-ups stay, the app's
sound and this device's volume, quiet hours, approving on a phone notification, a switch for each type and place with its sound, and the agents with a
switch each. An agent's own page (`#/notifications/settings/<agent id>`) has what differs
for it, and **Use the general choices** takes that back. **Notifications** in an agent's menu in the side
menu (right-click or long press) opens it. A change is saved at once; when the choices were changed
elsewhere meanwhile, the page makes the change again on the newer ones.

## Pop-ups

While the page is on screen, `web/shell/pops/pops.js` asks `GET /notifications/fresh` every 10 seconds.
What the app says appears at the top left, what agents did at the top right; on a phone both share one
stack at the top. Nothing pops up about a chat that is on screen. Messages and announcements come from
`notification-count.js` with its read each minute ([app-messages.md](app-messages.md)).

- **Stay.** What waits for an answer (`needs`, `help`) stays until it is closed, everything else 8
  seconds; the person can change both, from 3 to 600 seconds or until closed. The time stops while the
  pointer or the keyboard is on the stack and while an answer is being written.
- **Stack** (`web/components/notice-stack`). Three cards show; the others stand behind the last one. Small
  arrows with a count on the right edge, the wheel or a drag move through them. **Close all** stands at
  the bottom. A card swiped sideways by touch, touchpad or mouse is closed. Closing does not mark as read.
- **Together.** Finished, failed, continued and scheduled work of one agent shares one card with a
  count; a newer word about the same chat or model replaces the older card.
- **Look.** A card about an agent wears that agent's chat look (`look.js`); the app's cards wear the app's.
- **Answers** (`answers.js`). An approval has Approve and Deny with what would be done; one that must be
  read first has only Deny and a way to the chat. A question has up to four choices or a reply field, and
  a request for help a reply, which joins the chat and sends it. One chat's work that failed has **Try
  again**, unless the chat is paused or went on since, or the person may not write in it. They use the
  chat's own routes and rights. An answer that fails says why and keeps its buttons.
- **Later.** The clock on a card puts it away ("Remind me later", above).
- **Sound** (`sound.js`). Made in the browser: one sound for all that came together, in one tab, at this
  device's volume. A browser stays silent until the first tap or click in the app.

## The bell and the chat button

The bell at the left of the page's header opens the app's newest notifications. The chat button opens
and closes the chat; held down or right-clicked, it opens the agents' newest and the people who ask for a
person. Both lists show 8 and have **Mark all read**, **See all** and **Settings**
(`web/shell/pops/corner.js`).

## The unread numbers

`web/shell/notification-count.js` shows on every page, beside the Notifications link, how many entries
are unread (the app's and the agents'), plus how many people ask for help, plus the conversations that
wait for the reader and the announcements they have not opened, at most "99+". Unread administrator
alerts are a dot beside it, not part of the number, because there can be hundreds. While the number is
not zero the button that opens the side menu on a phone carries a dot too. It is read from
`GET /notifications/counts` every minute while the app is on screen, when it comes back on screen, and
after something was marked read; a failed read keeps the last number. The same read puts
the agents' part, with the people who ask for help, on the chat button, and the rest on the bell.
