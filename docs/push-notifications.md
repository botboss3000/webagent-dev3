---
status: current
summary: Browser notifications on a person's own devices (Web Push) - run events, requests for staff, model problems, messages from the team, the queue, devices, settings, server key, encryption, address rules, opening the right chat, backup restore; releases 1 to 3 of 4 (the installed app planned)
covers: crates/modules/notifications/src/push/*, crates/modules/notifications/push/src/*, crates/modules/notifications/src/outbox.rs, crates/modules/chat/host-storage/src/help_alerts.rs, crates/modules/accounts/src/push_device_mail.rs, web/push/*.js, web/pages/account/push-devices.js, web/pages/notifications/notifications-page.js, web/shell/open-chat.js, config/notifications/push.json, config/notifications/push.settings.json
---

# Push notifications on a person's own devices

A person can turn on notifications from their chats on their own phones and computers: the
browser's own push (Web Push), switched on per device, with no outside notification company.
A notification shows the chat title, the event and the first line of the reply or question.
A device gets only what the person's choices on the Notifications page send to their phone
([agent-notifications.md](agent-notifications.md)), outside their quiet hours. Seven switches per device: needs your approval or an answer; failed or stopped; continued by
itself after a limit or missing credit; finished, for runs over a set length; reminders and
scheduled tasks; model not working; messages.

Built in four releases. Release 1 is the server part: device records, settings, the server
key, encryption, address rules, the seven routes and the first and test notifications. Release 2
is the browser part: the service worker, the page side, the Manage account section and opening
the right chat ([In the browser](push-notifications-implementation.md#in-the-browser)). Release 3
sends notifications about runs: the events,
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

The code, the sender, the routes, ended devices and the browser side are in
[push-notifications-implementation.md](push-notifications-implementation.md).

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
| `needs_you`, `stopped`, `resumed`, `finished`, `scheduled`, `model_problem`, `messages` | The seven switches (default on; the last three are added to older tables with default on) |
| `created_at`, `opened_at`, `sent_at`, `last_result` | Times, and the last failure as one fixed word (`gone`, `failed`, `refused`, `unreachable`) |

At most 10 devices per person are on. Ended rows are kept 30 days, so a device can come back
by itself; removed ones go within a day, once their last messages are out (the hourly
clean-up).

`push_job` in `db/app.db`: one waiting notification for one device. Plain columns only: the
device, its service, the event id, the kind (`push.approval`, `push.decision`, `push.stopped`,
`push.limited`, `push.resumed`, `push.completed`, `push.help`, `push.model`, `push.message`, `push.reminder`, or
`ending` and `last_call` about the device itself), whether it is Needs you, the place, the person, the chat's
owner, the chat and run ids, the model health target and outage time of a `push.model` job (a
`push.message` job holds its conversation's id in the target's place), the event time, when it expires and is due, its attempts, its state (`waiting`, `sent`, `dropped`)
and a fixed result word. Never a title or a line of text. Kept 2 days after it
ends.

`docs` key `push_server_key`: the server's P-256 signing key as PKCS#8, sealed, made on first
use like the address lookup key. Our copy of the key bytes is held in `SecretBytes` and wiped
when dropped; the signing library's key object and the JSON text made to seal the key are
not. Its id (16 characters of the base64url SHA-256 of the public key) is stored with each
device.

**Title and first line are never stored by us**: read in memory during one send and encrypted
for that one device. At the push service they wait at most until the job expires (Needs you and
messages a day, a request for staff until it runs out, everything else 4 hours, continued half an hour).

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
transaction: no event (a JSON check, no SQL), 9,000 or more staged rows, an emitted key or any
error skips the event; it never fails the save. The audience does not matter here, because the
same row also becomes an entry on the Notifications page
([agent-notifications.md](agent-notifications.md)). The staged row holds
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
hidden designer chat stages none. Like a run's event it is written also with the audience `off`,
but an error fails the request, because the in-app alert is made from the same row. The relay
turns each row into the person's `help_alerts` row and a job for each of their devices with the
Needs you switch on.

**Clearing.** `session.help_taken`, `session.help_resolved` and `session.help_cancelled` remove
everybody's alerts of that request and drop the jobs still waiting, in the relay's transaction.
Their deduplication key is `help:{request}:{status}` (`push::help::end_key`), from which the relay
reads the request. A notification already on the screen closes like an approval's: with the next
message to that device, or when the app is opened there.

**Sending.** [Checks 1 to 5 and 13](push-notifications-implementation.md#the-sender) hold, but the audience only has to be something other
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

**Sending.** [Checks 1 to 5 and 13](push-notifications-implementation.md#the-sender) hold. Instead of the chat checks the sender checks that the
`model_health` record for the target is still inactive with the job's outage time, then the Model
problem switch, then the ordinary hourly limit. The title is the app's name and the text "Model
problem: <name> is not working." (the platform catalog display name for a catalog model, or the
entry's own name). A recovered, cleared or replaced outage drops the job as `handled`.

**The hourly pass** (`help_alerts::pass`) looks at every alert and reads its request again. One
whose time ran out (`help_open_days`) is ended as `expired` in the chat owner's database, which
clears its alerts and tells the agent that asked; alerts whose request was taken, ended or is gone
are removed, also those that came after their chat was deleted; a request still waiting after
`help_reminder_hours` is reminded of once. A chat that cannot be read is left for the next pass.

Beside that one reminder for everybody, each person can put a request away and be told of it again
([agent-notifications.md](agent-notifications.md), "Remind me later"); its event ends in
`later:<person>:<time>` and quiet hours let it through.

## When a message arrives

A message between a user and the administrators ([app-messages.md](app-messages.md)) queues one
`push.message` job, in the message's own transaction, for each device with the **Messages** switch
on: of the user when the team wrote, of every active administrator when a user wrote, never of
whoever wrote it. Which administrators have such a device is remembered for a minute, so a device
just turned on can miss a message. The event id is `message:<number>`, the place `message:<conversation>`, so a
newer message replaces the one on the screen; jobs last a day.

**Not while it is being read.** A job is due 75 seconds after its message
(`push::message::WAIT`). An open conversation is read again within a minute, which marks the
message read, and then nothing is sent.

**Sending.** [Checks 1 to 5 and 13](push-notifications-implementation.md#the-sender) hold. Instead
of the chat checks the sender asks `webagent_app_messages::unread_message`: the message is unread,
the conversation still waits (for the team) or is not closed (for the user), and the same side wrote
nothing newer; else the job ends as `handled`. The person must still be the conversation's user or
an administrator (`no_access`). The title is the app's name and the text "New message from the team:
<subject>", "The team needs your answer: <subject>" or "Message for the team: <subject>", never the
message itself. A tap opens the conversation: `/app?from=push#/notifications/<id>` or
`#/admin/messages/<id>`; the worker and the page open no other address from a message, apart from `#/notifications` and `#/plans`
for a button or a notification about several chats.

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
  the connection goes to exactly the IPv4 ones among them (never IPv6: this server and its network
  have ordinary public IPv6 addresses), no proxy, no redirect, 3 s to connect, 10 s
  in all, at most 1 KiB of the answer read. A `reqwest` error is never logged: its text holds
  the push address.
- Message encryption: RFC 8291 with `aes128gcm` (RFC 8188), a fresh P-256 key and salt per
  message, one record of 4096 bytes, at most 3993 bytes of text.
- The text is WebKit's declarative format: `{"web_push": 8030, "notification": {"title",
  "body", "navigate", "tag", "silent"}, "v": 1, "event", "chat" or "page", "closed"}`, title at most 80
  characters, text at most 160, and, for its buttons ([agent-notifications.md](agent-notifications.md#buttons-on-a-device)),
  `buttons` (names) with `approval` (its id) or `choice` (the question's id, revision and options).
- Headers: `Content-Encoding: aes128gcm`, a fixed length, `TTL`, `Urgency`, `Topic` (the first
  32 characters of the base64url SHA-256 of the device id and the place) and
  `Authorization: vapid t=<token>, k=<public key>`. The token (RFC 8292, ES256) names the push
  service's origin, this installation's public address and 12 hours of life; it is kept per
  origin and key id, reused for 6 hours, at most 64 at once. A token made at a later time
  than now (the clock was fast and has been corrected) counts as old.
- Logs (`webagent_push`): device id, service and status only; every status outside 200-299,
  and an unreachable push service, as a warning (the level `config/system/logging.json` lets
  through).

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
