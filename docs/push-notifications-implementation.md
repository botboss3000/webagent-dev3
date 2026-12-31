---
status: current
summary: Push notification implementation - code map, sender and its checks, routes, ended devices, service worker and page side; releases 1 to 3
covers: crates/modules/notifications/src/push/*, crates/modules/notifications/push/src/*, crates/modules/notifications/src/outbox.rs, crates/modules/chat/host-storage/src/help_alerts.rs, crates/modules/accounts/src/push_device_mail.rs, web/push/*.js, web/pages/account/push-devices.js, web/pages/notifications/notifications-page.js, web/shell/notification-count.js, web/shell/open-chat.js
---

# Push notifications: implementation

The code, the sender, the routes, ended devices and the browser side of push notifications.
Settings, data, event rules and texts are in [push-notifications.md](push-notifications.md).

## Code

- `crates/modules/notifications/src/push/` (`webagent_notifications::push`): `settings.rs`;
  `store.rs`, the only writer of `push_device` (the accounts crate uses `end_sign_in`);
  `events.rs` (which saved run gives which event, pure); `stage.rs` (staging it with the run);
  `help.rs` (requests for staff: staging, the relay's step, clearing, the reminder);
  `jobs.rs`, the only writer of `push_job` (queueing, taking, the last messages, the hourly
  clean-up, the wake signal); `model.rs` (model-problem jobs); `message.rs` (messages with the team); `presence.rs` (who looks at
  which chat, in memory);
  `decide.rs` (what a completed run means, the waiting rules and every text, pure).
- `crates/modules/notifications/src/outbox.rs`: `stage_run` stages the push event first, and
  the relay's `commit` turns `push.*` rows into jobs instead of event-list rows.
- `crates/modules/chat/host-storage/src/help_alerts.rs`: who is staff, whom a request alerts,
  whether it still waits, and the hourly pass (started by `help_alerts_service` in
  `src/access_jobs.rs`).
- Engine (`crates/modules/engine/src/runtime`): `failure.rs` `begin_limit_wait` and
  `retry_answered` (the limit markers), `run.rs` (the daily limit's pause; `model_flag` in the
  closing status), `balance_wait.rs` (the mark of a run that waits for its payer's balance). Root
  `src/api/chat.rs` (a person's Resume clears `limit_wait` and the balance mark), the chat
  snapshot (`looking`) and the approval route (a decision counts as a look) in
  `crates/modules/chat/host/api/`; automation admission copies `reminder` into the run's
  `module_binding` (`crates/modules/extensions/host/modules.rs`).
- `crates/modules/accounts/src/push_device_mail.rs`: the new-device mail, made before the
  turn-on transaction (account and address key read first) and queued inside it.
- `crates/modules/notifications/push` (crate `webagent-push`): `keys.rs` (server key and
  tokens), `crypto.rs` (message encryption), `address.rs` (push-address rules),
  `send.rs` (the outgoing request), `routes.rs`, `staff_requests.rs` (the list of waiting requests), `counts.rs` (the side menu's counts), `device_name.rs`, `sender.rs` (one task per
  push service and the hourly clean-up). It builds its own routers and starts its own tasks;
  the root only merges the routers (`src/api/mod.rs`) and calls `webagent_push::start` beside
  the mail service (`src/app.rs`), so the root compiles none of it.
- `webagent_push::app_address` is the one function that builds the address a notification
  opens: a chat (`/app?session_id=<chat>&from=push`) or a page of the app
  (`/app?from=push#/notifications/<conversation>`).
- In the browser: `web/push/worker.js` (the service worker), `web/push/device.js` (the page
  side), `web/push/caused.js` (Notifications page entries this browser caused),
  `web/pages/account/push-devices.js` (the Manage account section), `web/shell/open-chat.js`
  (opening one chat from anywhere) and `web/push/looking.js` (whether the person looks at the
  chat now). Tests beside each.


## The sender

`webagent_push::sender`: one task per push service (Google, Mozilla, Apple, Microsoft), up to
four sends at once, each with its own wake signal (`jobs::wake` reaches all) and a look at the
queue at least every minute. A job is taken by moving its `due_at` a minute ahead, Needs you
first, and claimed just before the post by one more statement on the value set and the
attempts read, so two senders never post it twice. After 30 attempts it is dropped.

Checks, fresh for every send, in this order (each failing one drops the job with its word
unless said otherwise):

| # | Check | If not |
|---|---|---|
| 1 | The device is on and the person's, the account is active and not a guest or test account, the audience includes them, the public address is set | `device` / `audience` |
| 2 | Not expired | `late` |
| 3 | The account generation equals the device's | the device ends `account_changed` |
| 4 | The sign-in record exists, or simply ran out | the device ends `revoked` |
| 5 | Subscribed with the current server key | `key` |
| 6 | The person sees the chat as its owner or somebody in it, staff who joined included, and its owner is unchanged | `no_access` |
| — | The chat is not left out of the chat list (`designer_hidden`, UNLISTED) | `unlisted` |
| 7 | The event is still true (the run gives the same key now; continued: still running, no new wait) | `handled` |
| 8 | The person has not written in the chat since (not for Needs you) | `answered` |
| 9 | The person has not dismissed this run's mark | `dismissed` |
| 10 | For a completed run, the rules below | dropped, or looked at again |
| 11 | The waiting rules below | later, or `seen` |
| 12 | The switch for the final kind is on | `off` |
| 13 | At most 30 an hour per device, 60 Needs you; the 30th adds "More news is in the app." Every sent notification counts; approvals, decisions and completed runs that ask a question count as Needs you (the sender marks such a completed run `urgent` before sending, `jobs::set_needs_you`) | `limit` |

Checks 1 to 5 are one function over facts read fresh for the send (`sender::gate`), and check 6
over the access read is `sender::may_see`; each refusal has its own test (`sender::tests`).

A database or account that cannot be reached is not a refusal: the job is looked at again in
30 seconds. Only a refusal of access itself (`webagent_app_chat_access::is_refusal`) drops a job;
a grouped job whose chat cannot be read stays waiting, and a needs-you place whose run cannot be
read counts as still open, so neither the sender nor the page closes its notification. One
sender handles one group (device and kind of a continued or limit job) at a time; a job of a
group being handled stays leased and is taken into that group.

**A completed run** (`decide::completed`), in this order: a helper chat (sub-agent or one that
reports to another) is dropped; so is a run started only by "a helper waits for your approval"
notices; while the status is still being asked for, up to 75 seconds, it waits; a question
(an open form from this run, the model's flag `needs_input`, or without a model answer a last
line ending in "?") goes under Needs you; "could not do it" (flag `failed`) and "stopped with
work left" (`incomplete`) under Failed or stopped; the model's own `waiting` drops it; another
agent's run is dropped; a reminder or scheduled task (`module_binding.automation_id`, with
`reminder`) notifies at any length under its own switch, in the place `auto:{task}`; a finished
run notifies when the person's run lasted `finished_after_seconds`, or a background update came
that long after the person's own last message; otherwise `short`. "The model's flag" is
`closing.model_flag` (the Run status model's answer, kept before code may replace it), else
`closing.flag` when it is neither a fallback nor a code flag.

**Looking** (`decide::wait`, `presence`): the chat page sends `looking=<device id or 1>` with
its refresh while it is visible, focused, on screen and touched within 3 minutes; deciding an
approval counts too. Looks are kept in the API's memory for 30
minutes, at most 8 devices per person (the oldest look is dropped first; the device id comes
from the page) and 20,000 people and chats in all. A look at least 3 seconds after the event is "seen": the notification is dropped,
except that an approval or decision still open gets one reminder 15 minutes after the event
(5 minutes later if the person is looking just then). A look in the 30 seconds before the event
delays it to event + 20 seconds; activity on another of the person's devices within 2 minutes
to event + 5 minutes (Needs you: + 1 minute); a finished background update to event + 2 minutes
and 10 minutes after the last one at that place, and an earlier one is dropped when a later one
waits (`series`); continued and limit notifications to event + 2 minutes.

**Grouping.** Continued and limit jobs of one device go out together, whatever their own due
time: each is checked again, chats the person has seen since are left out, and one notification
without sound names them. It replaces the earlier one of its kind (same tag), so it also names
the chats that one named while they are still true (sent in the last 24 hours)
("Daily usage limit reached. 4 chats continue by themselves: A, B, C and 1 more.").
A participant's run in someone else's shared chat paused by the daily limit is not resumed at
the day's turn (`resume_limited_runs` resumes only runs the chat's owner asked for), so it is
named apart: "1 chat waits until you continue it: B." (`sender::continues`). A provider's limit
is retried by the engine whoever asked.

Balance waits go out apart from usage limits and in two groups, `balance-owner` and `balance`
(`events::limit_group`), so one notification never names an own agent's chat and one on somebody else's
agent under the same sentence. To the payer: "A: " with the sentence of the reason, or "2 chats are
paused: A, B." with it when all have the same one, else "Open them to see why." To anybody else always
"This agent can't reply right now. Please try again later." Later: "1 chat continued by itself: A.",
which replaces the one about the wait. The agent's owner is not told about each visitor's chat.

**Texts** (`decide::body`; the title is the chat title, "Main chat › helper chat" for a helper,
at most 80 characters; the text at most 160): "Needs your approval: Send email. *the newest
line*", "Still needs your approval: Send email.", "Please check: it is not known whether 'Send
email' went through.", "Asks you: …", "Failed: …" and "Stopped: …" (only the run's public
error wording), "Could not do it: …", "Stopped with work left: …", "Finished: …", "Reminder: …",
"Scheduled task: …", and the grouped two. The first line is the first non-empty line of the
run's newest reply without Markdown, HTML, control or text-direction characters; a tool is
named in plain words, never with its arguments. Messages about the device itself have the
title the product's name (`docs/branding.md`). The three texts about a message, and the checks
used for it, are in [push-notifications.md](push-notifications.md), "When a message arrives".

**Places** (`tag` and `Topic`): `needs:{chat}`, `chat:{chat}`, `auto:{task}`, `limit`,
`message:{conversation}`, `device`. Before each send the sender looks again at up to 10 Needs you places sent to the
device in the last day; those no longer open go into the message as `closed`.

**Answers from the push service:** 2xx sent; 404 and 410 end the device `gone` (it comes back
at the next opening if its subscription still works) with a Notifications page entry; 429 and
406 again in 10 minutes; 401 and 403 a fresh token, then again like a failure (logged
`push_refused`); 5xx, no connection and time-outs again after 1, 5, 15, 30, then every 60
minutes; another 4xx, or an address our own check refuses, drops the job. Failures of three
different jobs in a row pause that service for 1, 5, then 15 minutes.

**The hourly clean-up** (`jobs::clean_up`, no account opened): jobs 2 days after they end,
ended devices after 30 days (removed ones after a day when nothing waits), devices whose
sign-in record is gone before its end end `revoked` (the sender looks each one up through the accounts
repository; a record that cannot be read leaves its device as it is), devices not opened for 27 days get "Open
the app on this device to keep notifications.", and at 30 days they end `unused` with a
Notifications page entry.

## Routes

All under `/api/v3`, body limit 16 KB. All but the stop route need a person's own sign-in
(`CredentialKind::Person`, not a guest, not a test account; widgets, agent browsers and
bearer tokens are refused) plus the normal request-token and origin checks; turning on,
opening, switches and tests also need a public https address and the audience to include the
person, or, unless it is `off`, the person to be staff of any agent. Rows in `src/api/credential_routes.rs` and `src/api/route_guard_table.rs`. Each
handler reads its surroundings (settings, public address, mail settings, the push services)
into one value and passes it on, so the route tests in `routes_tests.rs` run every rule with
a fake push service.

| Route | Does |
|---|---|
| `GET /push` | `{"available": false}`, or the server's public key and id, `finished_after_seconds`, `staff_only` (true outside the audience: only requests for staff are sent) and the person's devices (name from the user-agent header, service, state, times, switches; never an address). A guest gets `{"available": false, "account": true}` while the audience is `everyone`, and 403 otherwise |
| `GET /staff-requests` | The requests that wait for the caller as staff, whatever the audience: `{"requests": [{"session_id", "agent": {"id", "name"}, "person" (the chat owner's name or null), "requested_at", "reason"}], "count"}`, at most 100 rows. Each row is read from the request in the chat owner's database, and the caller's right to help there is checked now; one that no longer waits, cannot be joined or cannot be read is left out |
| `GET /notifications/counts` | What the side menu shows beside Notifications, with no text but the subject of the newest message, whatever the audience (guests too): `{"notices": [ids of the caller's unread entries], "help": the count of `GET /staff-requests`, "alerts": whether administrator alerts are unread}`; `alerts` is always false for anyone but an administrator; `messages` and `team` are the conversations with news for the caller and, for an administrator, those waiting for the team ([app-messages.md](app-messages.md)): `{"count", "newest": {"conversation", "number", "subject"} or null}`, `team` null for anyone else; `announcements` the ones the caller has not opened, with `{"number", "subject"}` as the newest |
| `POST /push/devices` | Turn on: `{"subscription": PushSubscription.toJSON(), "key_id"}`. Sends the first notification inside the request; if the push service refuses it, no device is kept. Then writes the device in one `BEGIN IMMEDIATE` transaction, only while the sign-in record exists (else 401); a refusal (sign-in gone, 10 devices) changes nothing. The record is read just before that transaction and again after its commit: if a revoke deleted it in between, the device ends as `revoked` and the answer is 401. Another person's device at the same push address ends as `other_person`. Answers `{"state": "on", "id", "proof"}`: the browser keeps the proof value. A device new to this person, or one they removed or that ended with a revoked sign-in or an account change, is announced and dated anew: a mail to their verified address when mail is set up (`push_device_added`), queued in the same transaction as the device (a mail held back by a sending cap is logged), and an entry on their Notifications page, written by its own task once the device is on; the push to their other devices comes with release 3 |
| `PUT /push/device` | The app was opened here: `{"id", "subscription" or null, "key_id", "proof"}`, in one `BEGIN IMMEDIATE` transaction, with the same two looks at the sign-in record. Refreshes the sign-in fields and `opened_at` and keeps the switches. Moving the device to a new push address needs the proof value; without it the answer is `stopped`, so the browser has to turn notifications on again, which announces and counts. A browser that holds the device's current address without a fitting proof is handed a new one. Answers `on`, `other` (another person's device holds this push address: it ends as `other_person`; a device id alone ends nothing of another person's), `resubscribe` (with the current key) or `stopped` (removed, unknown, no subscription, or a new address without proof; a device the person removed stays removed whatever id the browser names); `on` and `resubscribe` carry `proof` when a new one was handed out; `on` also carries `open` (the Needs you places sent there in the last day that are still open) and `newest` (the chat and time of the newest notification sent there). Outside the audience it only ends another person's device holding the subscription (`other`) and otherwise refuses |
| `PATCH /push/devices/{id}` | `{"switches": {all seven}}` (a missing `scheduled`, `model_problem` or `messages` stays on), or `{"test": true}` to send a test notification (`{"sent": true}`) |
| `DELETE /push/devices/{id}` | Remove (`removed`); it never comes back by itself. Works whatever the audience |
| `POST /push/stop` | **No sign-in.** `{"endpoint", "reason": "signed_out" or "left"}` ends the device at that push address and answers `{"on": bool}`. Knowing the address is the proof; it can only silence. It has no request limit of its own (public visitors share one unknown address): it looks first and writes only when a device at that address is on, so made-up addresses never take the write lock |
| `POST /admin/push/new-key` | Administrators, whatever the audience: replace the server key after a theft. Devices subscribed with the old key get nothing until the app is opened there and subscribes again |

At most 20 turn-ons and 20 tests per person per hour (in memory) and 10 devices ("Remove one
first").

Refusals: 400 a malformed subscription or body; 401 no sign-in, or its record ended during
the request; 403 not a person's own sign-in, or outside the audience; 404 not one of the
person's devices; 409 a subscription the push service no longer knows (404 or 410 from it),
a changed server key, 10 devices, or a device stopped by an account change; 424 a
notification the push service did not accept (any other answer, or no answer); 429 too many
tries. A failed delivery is never 403 (the browser repeats a write after a 403,
`web/shell/api.js`) and never a 5xx (Cloudflare replaces the text of a 502), so the page can
show why.


## When a device stops

| What happens | Result | State |
|---|---|---|
| Removed by the person | `removed` | In force |
| Sign Out in that browser (`logout`) | `signed_out`, in writes of their own right before and right after the sign-in is deleted | In force |
| The sign-in is revoked by the person or an administrator (`delete_auth_key`, `revoke_session`) | `revoked`, in writes of their own right before and right after the sign-in is deleted | In force |
| Another person opens the app there (found by the push address the browser holds, also outside the audience) | `other_person` | In force |
| Another person turns notifications on in that browser | `other_person` | In force |
| The app starts there signed out or as a guest, or Sign Out stops the subscription | `left` / `signed_out` through the stop route | In force |
| The push service no longer knows the address | `gone`, with a Notifications page entry | In force |
| Password, passkeys or second factors changed; account deactivated (the account generation changes; no sign-in record is deleted, so `end_sign_in` does not run) | `account_changed`, at the next event or test notification, with a Notifications page entry | In force |
| A sign-in record gone before its end some other way | `revoked`, at the next event, test notification, last call or hourly clean-up. **Known limit:** a device turned on or opened in the same moment as the revoke, when the app also stops (or cannot write) before the look after that write, is ended this way only until the sign-in's normal end; after that it counts as one that simply ran out and stays on until it is unused or the account changes | In force |
| Not opened for 30 days (a last call at 27 days) | `unused`, with a Notifications page entry | In force |
| Account suspended, removed from the agent, chat archived or deleted | Check 6 refuses each notification; the device stays | In force |

`prune_ended_sign_ins` (ordinary expiry) is not hooked: a device keeps working after its
sign-in simply runs out, up to 30 days after the app was last opened there, until someone
opens WebAgent there without signing in as that person. A Sign Out stops it at once.

**A last message.** When a device ends as `revoked`, `removed` or `account_changed`, the same
transaction drops its waiting jobs and queues one `ending` job for each place it was sent
something in the last day, with the same `Topic`: "Notifications are off on this device." It
replaces private text still waiting at the push service and text already on the screen. After
`account_changed` one goes out even if nothing was sent: "Notifications stopped here. Open
the app on this device to start them again."

**It comes back by itself** when the same person opens the app signed in in that browser
(`PUT /push/device`), unless they removed it; a new push address needs the proof value that
browser was handed. A device ended as `other_person` is kept, not deleted: its owner's list
says why it stopped, and its push address is freed (the digest column then holds
`ended:<id>`) for the person who uses the browser now. When the owner opens the app there
again, the other person's device ends first, and at the next opening the owner's comes back;
nobody is turned on in the same step that ends someone else's device. Turning a removed,
revoked or account-changed device on again (`POST /push/devices`) is announced like a new
device and resets its date.

## In the browser

**What a browser keeps.** Per person, in `localStorage` (`webagent.push.<user id>`): the device
id the server gave it, the server key and key id it subscribed with, the proof value, and whether
the server said the device stopped. The push subscription itself belongs to the service worker
registration at `/web/push/`. Clearing the site's data in the app
(`web/components/refresh/browser-data-reset.js`) keeps that registration.

**The service worker** (`web/push/worker.js`) has the narrow scope `/web/push/`: it controls no
page, has no fetch handler, and is registered again at every opening, which picks up a changed
copy. A push always shows something ("A chat has news for you" when the message cannot be read).
Only the title (at most 80 characters) and the text (at most 160) come from the message, cut by
whole characters; the icons are fixed. A repeat of the event already shown under the same tag
comes without sound, and the places named in `closed` close first. A tap leaves the chat for the
page in Cache Storage (`webagent-push`, read for 10 minutes), brings the most recently focused
app window forward (top level, `/app`, not the embedded widget's sign-in popup) and posts it the
chat; with no window, or when focus is refused, it opens `/app?session_id=<chat>&from=push`. The
page acts on such a message only from this site's notification worker, and only for a
well-formed chat id.

**Opening** (`start(me)` in `web/push/device.js`, called by `web/shell/shell.js` for a signed-in
person; again when the page becomes visible, at most every 30 seconds, and after a new request
token). A browser that never turned notifications on, or whose device the server stopped, sends
nothing. Otherwise the page registers the worker, subscribes again under the kept key when the
browser lost its subscription (permission given), and sends `PUT /push/device` with the device
id, the subscription, the key id and the proof:

| Answer | What the page does |
|---|---|
| `on` | Keeps a new proof when the answer carries one; closes the "paused" notification and every shown `needs:` notification whose place is not in `open` |
| `resubscribe` (new server key) | Ends the old subscription, subscribes under the new key, sends `PUT` again with the same proof |
| `other` (another person's device here ended) | Closes what that device showed, then asks again for this person's device |
| `stopped` | Ends the subscription and remembers that the device stopped: no request until the section turns it on again |

A refusal is final; a failure (a 5xx or no connection) is tried again after 5, 30 and 120
seconds.

**Signed out or a guest** (`pause()`: the sign-in gate on a 401, the shell for a guest):
`POST /push/stop` with `left`. When the device was on, everything it showed closes and one
notification says "Notifications are paused here until you sign in." The subscription and what
the browser keeps stay, so the person's next sign-in turns the device on again.

**Sign Out** (`signedOut()`, from the shell's Sign Out handler, at most 2 seconds whatever the
sign-out request answered): everything shown closes, the subscription ends, so nothing more is
delivered even while the server is down, then `POST /push/stop` with `signed_out` (`keepalive`).
What the browser keeps stays.

**Manage account, Notifications** (`web/pages/account/push-devices.js`, the row before Linked
browsers under Devices). Not shown while `GET /push` answers `available: false`, or when it refuses (not
a person's own sign-in); a guest sees "Create an account to get notifications on your devices."
while the audience is `everyone`. **Turn on for this device** asks the browser's question
first, inside the tap; then it registers the worker, subscribes, and sends `PUT /push/device`
with the kept device id and proof when this browser had a device (it comes back without a new
device or Notifications page entry), otherwise `POST /push/devices`. A refused turn-on ends the
subscription again and shows the server's own text. When on: "This device", **Send a test**
(`PATCH` with `test: true`), **Turn off** (`DELETE`, then the subscription ends and the browser
forgets the device), and "The last notification could not be delivered." after a failed one.
**Your other devices** lists the rest with the date turned on, when last opened, and **Remove**;
an ended one says "Stopped. Open WebAgent there to start again." Each situation of the browser
has its own text: the question closed or not answered, notifications blocked in the browser or
in the installed iPhone app, an iPhone or iPad outside the Home Screen app, no support, and
stopped (with **Turn on again**). Under "This device" are its seven switches ("Needs your
approval or an answer", "Failed or stopped", "Continued by itself after a limit or missing credit",
"Finished, for runs over 1 minute" with the configured length, "Reminders and scheduled
tasks", "Model problem", "Messages from the team" or, for an administrator, "Messages from users and the team"); each change sends all seven. Somebody outside the audience who is staff of an agent (`staff_only`)
reads "You get a notification when someone in one of your agents' chats asks for a person." and has no switches.

**Looking** (`web/push/looking.js`): the chat's refresh (`web/chat/session/progress.js`, through
`client.poll`) adds `looking=<device id, or 1>` while the page is visible and focused, the chat
is on screen and there was a touch, key, wheel or mouse movement within 3 minutes. It keeps its
own listener, because the idle pause does not count mouse movement.

**The Notifications page** starts with "People asking for help (count)" while somebody waits for the reader as staff
(`GET /staff-requests`, read again every minute): the person, the agent, the agent's reason and **Open chat**, which asks whether to join. An entry
goes by itself when somebody joins or the request ends; it has no "Mark read". Then come the messages with the team
and the announcements ([app-messages.md](app-messages.md)). Below, the page says "News from your chats is not kept here. Chats that need you are
marked in the chat list." with links to the chat list and to the Manage account section, and
shows administrators **Make a new notification key** with what it does (devices get nothing
until WebAgent is opened on them again; until then a stolen key stays usable against a
device). It labels device entries "Device" and model entries "Model inactive", "Model recovered"
and "Model closed"; an inactive entry also has **Check now**, which posts its id to
`POST /api/v3/notices/check` and disables the button as "Checking…" while the one probe is asked
for. The entry about turning notifications on shows as read, and does not count, in the browser
that did it (`web/push/caused.js` keeps those ids per person, the newest 20); other devices count
it as unread.

**The number in the side menu** (`web/shell/notification-count.js`): on every page the Notifications link shows
how many entries are unread, plus how many people ask for help, plus the conversations that wait
for the reader and the announcements they have not opened ([app-messages.md](app-messages.md)), at most "99+". Unread administrator alerts are a
dot beside it, not part of the number, because there can be hundreds. While the number is not zero, the button
that opens the side menu on a phone carries a dot too. It is read from `GET /notifications/counts` every minute while the app is on
screen, when it comes back on screen, and after something was marked read; a failed read keeps the last number.

**Icons**: `web/shared-assets/brand/icon-192.png` (the notification icon, a manifest icon, and the iPhone and
iPad Home Screen icon through `apple-touch-icon`) and `web/push/badge-96.png` (the one-colour
badge Android shows in the status bar). Both are copies of files in `brand/` (docs/branding.md).
