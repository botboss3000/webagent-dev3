---
status: current
summary: Browser notifications on a person's own devices (Web Push) - run events, requests for staff, the queue and its sender, devices, server key, encryption, routes, the browser part; releases 1 to 3 of 4 (the installed app planned)
covers: crates/modules/notifications/src/push/*, crates/modules/notifications/push/src/*, crates/modules/notifications/src/outbox.rs, crates/modules/chat/host-storage/src/help_alerts.rs, crates/modules/accounts/src/push_device_mail.rs, web/push/*.js, web/pages/account/push-devices.js, web/pages/notifications/notifications-page.js, web/shell/open-chat.js, config/notifications/push.json, config/notifications/push.settings.json
---

# Push notifications on a person's own devices

A person can turn on notifications from their chats on their own phones and computers: the
browser's own push (Web Push), switched on per device, with no outside notification company.
A notification shows the chat title, the event and the first line of the reply or question.
Six switches per device: needs your approval or an answer; failed or stopped; continued by
itself after a limit or missing credit; finished, for runs over a set length; reminders and
scheduled tasks; model not working.

Built in four releases. Release 1 is the server part: device records, settings, the server
key, encryption, address rules, the seven routes and the first and test notifications. Release 2
is the browser part: the service worker, the page side, the Manage account section and opening
the right chat ("In the browser" below). Release 3 sends notifications about runs: the events,
the queue, the sender with its checks, looking, grouping, last messages, the hourly clean-up,
the switches and the new-key button.

| Release | Content | State |
| --- | --- | --- |
| 1 | `push_device`, settings, crate `webagent-push` with key, encryption, address rules, routes, first and test notification; sign-in hooks; restore step | In force (commit `54b901234aebfd9fa10e5e6b8e058e494bf1ee68`) |
| 2 | Service worker, `web/push/device.js`, the Manage account section, signed-out and Sign Out behaviour, `web/shell/open-chat.js`, icons | In force (broker task `push-release-2`) |
| 3 | Run events, `push_job`, relay, sender, looking, grouping, last messages, hourly clean-up, the five switches in the page, the new-key button | In force (broker task `push-release-3`) |
| 4 | The installed app (computers and Android) | Planned |

Undoing release 3: set `audience` to `off` first, then go back to the older release. Rows still
staged then reach the older relay, which copies a few `push.*` rows (ids only, no text) into
the event list.

## Settings

`config/notifications/push.json`, read live (`webagent_notifications::push::settings`),
descriptors in `push.settings.json`:

| Setting | Values | At first |
|---|---|---|
| `audience` | `off`, `administrators`, `everyone` | `off` |
| `finished_after_seconds` | 10 to 3600 | 60 when absent: a finished run started by the person notifies when it ran at least this long |

Staff of any agent (its owner or an active Operator) may turn on, open, switch and test devices
outside the audience as well, and then get only requests for staff ("When somebody asks for a
person"). An administrator is not staff of an agent by being an administrator; the built-in agent
belongs to the first one. With `off`, turning on, opening, switches and test notifications refuse (403) and `GET /push`
answers `{"available": false}`; devices are kept. Whatever the audience, opening the app still
ends another person's device in that browser, people can remove their own devices, an
administrator can replace the server key, and the stop route answers. Like every live file,
an edit that does not validate is refused and the last good version stays in use (after a
restart, the copy shipped with the release); the setting is `off` only when no version was
ever readable. Guests and test accounts never get notifications. The feature also needs
`V3_PUBLIC_ORIGIN` set to an https address in the API container; it is read directly, never
the built-in default public address (`webagent_push::public_origin`).

## Code

- `crates/modules/notifications/src/push/` (`webagent_notifications::push`): `settings.rs`;
  `store.rs`, the only writer of `push_device` (the accounts crate uses `end_sign_in`);
  `events.rs` (which saved run gives which event, pure); `stage.rs` (staging it with the run);
  `help.rs` (requests for staff: staging, the relay's step, clearing, the reminder);
  `jobs.rs`, the only writer of `push_job` (queueing, taking, the last messages, the hourly
  clean-up, the wake signal); `model.rs` (model-problem jobs); `presence.rs` (who looks at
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
  `send.rs` (the outgoing request), `routes.rs`, `staff_requests.rs` (the list of waiting requests), `device_name.rs`, `sender.rs` (one task per
  push service and the hourly clean-up). It builds its own routers and starts its own tasks;
  the root only merges the routers (`src/api/mod.rs`) and calls `webagent_push::start` beside
  the mail service (`src/app.rs`), so the root compiles none of it.
- `webagent_push::app_address` is the one function that builds the address a notification
  opens (`/app?session_id=<chat>&from=push`).
- In the browser: `web/push/worker.js` (the service worker), `web/push/device.js` (the page
  side), `web/push/caused.js` (Notifications page entries this browser caused),
  `web/pages/account/push-devices.js` (the Manage account section), `web/shell/open-chat.js`
  (opening one chat from anywhere) and `web/push/looking.js` (whether the person looks at the
  chat now). Tests beside each.

## Data

`push_device` in `db/app.db`, created by `push::schema` when the accounts repository
initializes (beside the mail outbox), so it exists wherever sign-ins are ended.

| Column | Holds |
|---|---|
| `id`, `user_id` | The device and its person |
| `service` | `google`, `mozilla`, `apple` or `microsoft` |
| `address_digest` | `webagent_configuration::digest` of the push address (unique). No secret key is needed: a push address contains a long random part |
| `sealed` | The push address, its two browser keys and the browser's user-agent text, sealed with the store's key |
| `key_id` | Which server key the browser subscribed with |
| `proof` | Digest of the random value handed to the browser when it turned notifications on (or when it proved itself by holding the device's current push address after its storage was cleared). Moving the device to a new push address needs that value |
| `status`, `end_reason`, `ended_at` | `on` or `ended`; why: `signed_out`, `left`, `revoked`, `account_changed`, `other_person`, `gone`, `unused`, `removed` |
| `generation`, `auth_epoch`, `auth_key`, `auth_expires` | The sign-in it was last turned on or opened under |
| `needs_you`, `stopped`, `resumed`, `finished`, `scheduled`, `model_problem` | The six switches (default on; `scheduled` and `model_problem` are added to older tables with default on) |
| `created_at`, `opened_at`, `sent_at`, `last_result` | Times, and the last failure as one fixed word (`gone`, `failed`, `refused`, `unreachable`) |

At most 10 devices per person are on. Ended rows are kept 30 days, so a device can come back
by itself; removed ones go within a day, once their last messages are out (the hourly
clean-up).

`push_job` in `db/app.db`: one waiting notification for one device. Plain columns only: the
device, its service, the event id, the kind (`push.approval`, `push.decision`, `push.stopped`,
`push.limited`, `push.resumed`, `push.completed`, `push.help`, `push.model`, or `ending` and
`last_call` about the device itself), whether it is Needs you, the place, the person, the chat's
owner, the chat and run ids, the model health target and outage time of a `push.model` job, the
event time, when it expires and is due, its attempts, its state (`waiting`, `sent`, `dropped`)
and a fixed result word. Never a title or a line of text. Kept 2 days after it
ends.

`docs` key `push_server_key`: the server's P-256 signing key as PKCS#8, sealed, made on first
use like the address lookup key. Our copy of the key bytes is held in `SecretBytes` and wiped
when dropped; the signing library's key object and the JSON text made to seal the key are
not. Its id (16 characters of the base64url SHA-256 of the public key) is stored with each
device.

**Title and first line are never stored by us**: read in memory during one send and encrypted
for that one device. At the push service they wait at most until the job expires (Needs you a
day, a request for staff until it runs out, everything else 4 hours, continued half an hour).

## Which runs notify

`events::run_event` maps a saved run to at most one event and one person:

| Saved run | Event | Key (one notification each) | Switch |
|---|---|---|---|
| `waiting_approval` | `push.approval` | `run:{id}:push:approval:{card id}` | Needs you |
| `recovery` (an action may or may not have run) | `push.decision` | `run:{id}:push:decision:{lease epoch}` | Needs you |
| `failed`, `stopped`, `paused` | `push.stopped` | `run:{id}:push:{status}:{lease epoch}` | Failed or stopped |
| `paused` by the daily usage limit, or waiting for a provider's limit, with `limit_wait` | `push.limited` (grouped) | `run:{id}:push:limited:{limit_wait}` | Failed or stopped |
| `paused` with an open `balance_wait` | `push.limited` (grouped apart) | `run:{id}:push:balance-owner:{number}` for the person who pays, `run:{id}:push:balance:{number}` for anybody else | Failed or stopped |
| `running` with `push_resumed` | `push.resumed` (grouped) | `run:{id}:push:resumed:{push_resumed}`; after a balance wait `resumed-balance-owner:` or `resumed-balance:` with the number | Continued by itself |
| `completed` | `push.completed` | `run:{id}:push:completed:{lease epoch}` | decided at sending |

Nothing for `cancelled`, a stop by the person (`stopped_by` = `user`), `module_silent` and
`compaction_only` runs, and a `component_pause`. An approval goes to the chat's owner, who alone
decides it, whoever asked; everything else to the requester, else the chat's owner.
**Known limit:** nobody outside the chat is told that an approval waits. A refund request reaches
staff as a request for help (below; `shop_refund_request` in [shop.md](shop.md)); email for staff
is planned: `docs/roadmap/staff-request-notices.md`.

**Usage limits.** `limit_wait` names an open limit wait (`begin_limit_wait`: where a provider
limit's resume is scheduled and where the daily limit pauses the run; `limit_waits` counts
them, and both are kept when a role model's failure is copied back). When the model answers
again (`retry_answered`), `limit_wait` becomes `push_resumed`, which the next answer removes.
A person's Resume clears `limit_wait` (no "continued" notification); the automatic resume at
the day's turn (`limit-resume-…`) keeps it. The error text and `usage_resume` are not used:
other steps clear or reuse them.

**Balance waits.** A run whose catalog models are refused waits (`docs/model-assignment.md`, "A run that
waits"). Its number comes from the same counter as `limit_waits`, so one number gives one notification.
From the moment it is continued until a model answers it gives no event, so nobody is told "paused"
about a chat that is going again. The kinds are the limit kinds, because the sender of an older release
takes an unknown kind for a message about the device; that release finds no event with these keys and
drops the job.

**Staging.** `stage_run` calls `push::stage::stage` first, inside the run's own save
transaction: no event (a JSON check, no SQL), the audience `off`, 9,000 or more staged rows,
an emitted key or any error skips the push; a push never fails the save. The staged row holds
`{"v":1,"person":…}` and ids only. The relay's `commit` queues it with `jobs::enqueue` for each
of the person's devices that is on and whose switch may want it (a completed run while any of
its possible switches is on), in the transaction that raises the account's watermark, and it
never enters the event list. A row past its lifetime is not queued.

## When somebody asks for a person

A request for staff in a chat (`docs/shared-conversations.md`) alerts the agent's owner and its
active Operators: not whoever asked, not the chat's owner, no guest, test or suspended account,
nobody for a test account's chat, and nobody while the agent is stopped
(`help_alerts::recipients`, worked out before the request's transaction). An administrator gets
one only as owner or Operator of that agent.

**Staging.** `help_alerts::stage` writes one `push.help` row for each of them in the transaction
that makes the request, with ids and times only (`{owner}:help:{request}:push:ask:{person}`); a
hidden designer chat stages none. Unlike a run's event it is written also with the audience `off`,
and an error fails the request, because the in-app alert is made from the same row. The relay
turns each row into the person's `help_alerts` row and a job for each of their devices with the
Needs you switch on.

**Clearing.** `session.help_taken`, `session.help_resolved` and `session.help_cancelled` remove
everybody's alerts of that request and drop the jobs still waiting, in the relay's transaction.
Their deduplication key is `help:{request}:{status}` (`push::help::end_key`), from which the relay
reads the request. A notification already on the screen closes like an approval's: with the next
message to that device, or when the app is opened there.

**Sending.** Checks 1 to 5 and 13 below hold, but the audience only has to be something other
than `off`. Instead of the chat's access the sender checks that the request still waits, that staff
may join the chat, and that the person is staff of the agent now; then the look at the chat, the
waiting rules and the Needs you switch. The title is the agent's name and the text "Someone in a
chat asks for a person." or, for the reminder, "Someone in a chat is still waiting for a person.":
no chat title, name or reason.

## When a model stops working

A model that becomes inactive tells its audience in the app (`docs/model-health.md`, "In-app
notices"). When an outage notice is created, `push::model::enqueue_problem` queues one `push.model`
job for each device of that person that is on and has the **Model problem** switch on (on by
default for existing and new devices). No job is queued for recovery. A job's event id is
`model:<hash of target>:<outage>` and its place is `model:<hash of target>`, so a newer outage of
the same model replaces the previous one on the screen; jobs last 4 hours.

**Sending.** Checks 1 to 5 and 13 hold. Instead of the chat checks the sender checks that the
`model_health` record for the target is still inactive with the job's outage time, then the Model
problem switch, then the ordinary hourly limit. The title is the app's name and the text "Model
problem: <name> is not working." (the platform catalog display name for a catalog model, or the
entry's own name). A recovered, cleared or replaced outage drops the job as `handled`.

**The hourly pass** (`help_alerts::pass`) looks at every alert and reads its request again. One
whose time ran out (`help_open_days`) is ended as `expired` in the chat owner's database, which
clears its alerts and tells the agent that asked; alerts whose request was taken, ended or is gone
are removed, also those that came after their chat was deleted; a request still waiting after
`help_reminder_hours` is reminded of once. A chat that cannot be read is left for the next pass.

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
title the product's name (`docs/branding.md`).

**Places** (`tag` and `Topic`): `needs:{chat}`, `chat:{chat}`, `auto:{task}`, `limit`,
`device`. Before each send the sender looks again at up to 10 Needs you places sent to the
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
| `POST /push/devices` | Turn on: `{"subscription": PushSubscription.toJSON(), "key_id"}`. Sends the first notification inside the request; if the push service refuses it, no device is kept. Then writes the device in one `BEGIN IMMEDIATE` transaction, only while the sign-in record exists (else 401); a refusal (sign-in gone, 10 devices) changes nothing. The record is read just before that transaction and again after its commit: if a revoke deleted it in between, the device ends as `revoked` and the answer is 401. Another person's device at the same push address ends as `other_person`. Answers `{"state": "on", "id", "proof"}`: the browser keeps the proof value. A device new to this person, or one they removed or that ended with a revoked sign-in or an account change, is announced and dated anew: a mail to their verified address when mail is set up (`push_device_added`), queued in the same transaction as the device (a mail held back by a sending cap is logged), and an entry on their Notifications page, written by its own task once the device is on; the push to their other devices comes with release 3 |
| `PUT /push/device` | The app was opened here: `{"id", "subscription" or null, "key_id", "proof"}`, in one `BEGIN IMMEDIATE` transaction, with the same two looks at the sign-in record. Refreshes the sign-in fields and `opened_at` and keeps the switches. Moving the device to a new push address needs the proof value; without it the answer is `stopped`, so the browser has to turn notifications on again, which announces and counts. A browser that holds the device's current address without a fitting proof is handed a new one. Answers `on`, `other` (another person's device holds this push address: it ends as `other_person`; a device id alone ends nothing of another person's), `resubscribe` (with the current key) or `stopped` (removed, unknown, no subscription, or a new address without proof; a device the person removed stays removed whatever id the browser names); `on` and `resubscribe` carry `proof` when a new one was handed out; `on` also carries `open` (the Needs you places sent there in the last day that are still open) and `newest` (the chat and time of the newest notification sent there). Outside the audience it only ends another person's device holding the subscription (`other`) and otherwise refuses |
| `PATCH /push/devices/{id}` | `{"switches": {all six}}` (a missing `scheduled` or `model_problem` stays on), or `{"test": true}` to send a test notification (`{"sent": true}`) |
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

## Rules for push addresses and requests

- Allowed hosts, fixed in code: exactly `fcm.googleapis.com`, `jmt17.google.com`,
  `updates.push.services.mozilla.com`, and any host under `.push.apple.com` or
  `.notify.windows.com`. Another host is refused with "This browser's push service is not
  supported yet" and its name logged once.
- Checked when saved and before every send: https on port 443, a host name (never an IP
  address), no user name, password or fragment, at most 2048 characters as sent and as
  parsed; `p256dh` is 65 bytes starting with 0x04 that pass one throwaway key agreement (a
  real P-256 point), and `auth` 16 bytes (base64url, bounded before decoding). The parsed form
  of the address is stored and digested, so spellings the parser makes equal (a host's letter
  case, the default port) are one device; others, such as a percent-encoded character, stay
  apart (browsers send one form).
- The request: every looked-up address must be public (`webagent_platform::egress::public`),
  the connection goes to exactly those addresses, no proxy, no redirect, 3 s to connect, 10 s
  in all, at most 1 KiB of the answer read. A `reqwest` error is never logged: its text holds
  the push address.
- Message encryption: RFC 8291 with `aes128gcm` (RFC 8188), a fresh P-256 key and salt per
  message, one record of 4096 bytes, at most 3993 bytes of text.
- The text is WebKit's declarative format: `{"web_push": 8030, "notification": {"title",
  "body", "navigate", "tag", "silent"}, "v": 1, "event", "chat", "closed"}`, title at most 80
  characters, text at most 160.
- Headers: `Content-Encoding: aes128gcm`, a fixed length, `TTL`, `Urgency`, `Topic` (the first
  32 characters of the base64url SHA-256 of the device id and the place) and
  `Authorization: vapid t=<token>, k=<public key>`. The token (RFC 8292, ES256) names the push
  service's origin, this installation's public address and 12 hours of life; it is kept per
  origin and key id, reused for 6 hours, at most 64 at once. A token made at a later time
  than now (the clock was fast and has been corrected) counts as old.
- Logs (`webagent_push`): device id, service and status only; every status outside 200-299,
  and an unreachable push service, as a warning (the level `config/system/logging.json` lets
  through).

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
stopped (with **Turn on again**). Under "This device" are its six switches ("Needs your
approval or an answer", "Failed or stopped", "Continued by itself after a limit or missing credit",
"Finished, for runs over 1 minute" with the configured length, "Reminders and scheduled
tasks", "Model problem"); each change sends all six. Somebody outside the audience who is staff of an agent (`staff_only`)
reads "You get a notification when someone in one of your agents' chats asks for a person." and has no switches.

**Looking** (`web/push/looking.js`): the chat's refresh (`web/chat/session/progress.js`, through
`client.poll`) adds `looking=<device id, or 1>` while the page is visible and focused, the chat
is on screen and there was a touch, key, wheel or mouse movement within 3 minutes. It keeps its
own listener, because the idle pause does not count mouse movement.

**The Notifications page** starts with "People asking for help (count)" while somebody waits for the reader as staff
(`GET /staff-requests`, read again every minute): the person, the agent, the agent's reason and **Open chat**, which asks whether to join. An entry
goes by itself when somebody joins or the request ends; it has no "Mark read". Its count is part of the number on the menu entry. Below, the page says "News from your chats is not kept here. Chats that need you are
marked in the chat list." with links to the chat list and to the Manage account section, and
shows administrators **Make a new notification key** with what it does (devices get nothing
until WebAgent is opened on them again; until then a stolen key stays usable against a
device). It labels device entries "Device" and model entries "Model inactive", "Model recovered"
and "Model closed"; an inactive entry also has **Check now**, which posts its id to
`POST /api/v3/notices/check` and disables the button as "Checking…" while the one probe is asked
for. The entry about turning notifications on shows as read, and does not count, in the browser
that did it (`web/push/caused.js` keeps those ids per person, the newest 20); other devices count
it as unread.

**Icons**: `web/shared-assets/brand/icon-192.png` (the notification icon, a manifest icon, and the iPhone and
iPad Home Screen icon through `apple-touch-icon`) and `web/push/badge-96.png` (the one-colour
badge Android shows in the status bar). Both are copies of files in `brand/` (docs/branding.md).

## Opening the right chat

`web/shell/open-chat.js` opens one chat from anywhere: the All sessions page and a notification
tap. A phone already on the chat page opens it there. A hidden chat column on a computer shows for
this visit; the remembered choice stays (the `from=push` marker in the address does the same at
start-up and is then removed). A deleted chat, or another account's, says "This chat isn't
available. It was deleted or belongs to another account." instead of opening another one. A
signed-out visitor keeps the `session_id` in the address, so signing in opens that chat.

## Restoring a backup

A backup brings back removed devices, their sign-ins and the key together. Before the
restored server starts, run on its `db/app.db`:
`DELETE FROM push_device; DELETE FROM push_job; DELETE FROM docs WHERE key='push_server_key';`.
People then turn notifications on again. The same
step is in `docs/restore-development.md` and the migration and rollback part of
`docs/workflow-foundation.md`.
