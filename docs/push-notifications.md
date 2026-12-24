---
status: wip
summary: Browser notifications on a person's own devices (Web Push) - devices, server key, encryption, routes; release 1 of 4, setting off
---

# Push notifications on a person's own devices

A person can turn on notifications from their chats on their own phones and computers: the
browser's own push (Web Push), switched on per device, with no outside notification company.
A notification shows the chat title, the event and the first line of the reply or question.
Four events, each with its own switch: needs your approval or an answer; failed or stopped;
continued by itself after a usage limit; finished, for runs over about a minute.

Built in four releases. **Release 1 (in progress, broker task `push-release-1`)** is the
server part below: device records, settings, the server key, encryption, address rules, the
seven routes and the first and test notifications, with the setting `off`.

| Release | Content | State |
| --- | --- | --- |
| 1 | `push_device`, settings, crate `webagent-push` with key, encryption, address rules, routes, first and test notification; sign-in hooks; restore step | In progress (broker task `push-release-1`) |
| 2 | Service worker, `web/push/device.js`, the Manage account section, signed-out and Sign Out behaviour, `web/shell/open-chat.js`, icons | Planned |
| 3 | Run events, `push_job`, relay, sender, looking, grouping, last messages, hourly clean-up, the four switches in the page, the new-key button | Planned |
| 4 | The installed app (computers and Android) | Planned |

Until release 3 nothing about runs is sent: only the first notification when a device is
turned on, and test notifications.

## Settings

`config/notifications/push.json`, read live (`webagent_notifications::push::settings`),
descriptors in `push.settings.json`:

| Setting | Values | At first |
|---|---|---|
| `audience` | `off`, `administrators`, `everyone` | `off` |
| `finished_after_seconds` | 10 to 3600 | 60 when absent; read but not used until release 3, which adds it to the file and its descriptor |

With `off`, turning on, opening, switches and test notifications refuse (403) and `GET /push`
answers `{"available": false}`; devices are kept. Whatever the audience, opening the app still
ends another person's device in that browser, people can remove their own devices, an
administrator can replace the server key, and the stop route answers. Like every live file,
an edit that does not validate is refused and the last good version stays in use (after a
restart, the copy shipped with the release); the setting is `off` only when no version was
ever readable. Guests and test accounts never get notifications. The feature also needs
`V3_PUBLIC_ORIGIN` set to an https address in the API container; it is read directly, never
the built-in default public address (`webagent_push::public_origin`).

## Code

- `crates/modules/notifications/src/push/` (`webagent_notifications::push`): `settings.rs`,
  and `store.rs`, the only writer of `push_device`. The accounts crate uses `end_sign_in`.
- `crates/modules/accounts/src/push_device_mail.rs`: the new-device mail, made before the
  turn-on transaction (account and address key read first) and queued inside it.
- `crates/modules/notifications/push` (crate `webagent-push`): `keys.rs` (server key and
  tokens), `crypto.rs` (message encryption), `address.rs` (push-address rules),
  `send.rs` (the outgoing request), `routes.rs`, `device_name.rs`. It builds its own
  routers; the root only merges them (`src/api/mod.rs`), so the root compiles none of it.
- `webagent_push::app_address` is the one function that builds the address a notification
  opens (`/app?session_id=<chat>&from=push`).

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
| `needs_you`, `stopped`, `resumed`, `finished` | The four switches (default on) |
| `created_at`, `opened_at`, `sent_at`, `last_result` | Times, and the last failure as one fixed word (`gone`, `failed`, `refused`, `unreachable`) |

At most 10 devices per person are on. Ended rows, removed ones included, are kept without a
limit until the hourly clean-up of release 3 (planned) deletes them after 30 days (removed
ones within a day).

`docs` key `push_server_key`: the server's P-256 signing key as PKCS#8, sealed, made on first
use like the address lookup key. Our copy of the key bytes is held in `SecretBytes` and wiped
when dropped; the signing library's key object and the JSON text made to seal the key are
not. Its id (16 characters of the base64url SHA-256 of the public key) is stored with each
device.

**Title and first line are never stored by us** (release 3): read in memory during one send
and encrypted for that one device.

## Routes

All under `/api/v3`, body limit 16 KB. All but the stop route need a person's own sign-in
(`CredentialKind::Person`, not a guest, not a test account; widgets, agent browsers and
bearer tokens are refused) plus the normal request-token and origin checks; turning on,
opening, switches and tests also need the audience to include the person and a public https
address. Rows in `src/api/credential_routes.rs` and `src/api/route_guard_table.rs`. Each
handler reads its surroundings (settings, public address, mail settings, the push services)
into one value and passes it on, so the route tests in `routes_tests.rs` run every rule with
a fake push service.

| Route | Does |
|---|---|
| `GET /push` | `{"available": false}`, or the server's public key and id and the person's devices (name from the user-agent header, service, state, times, switches; never an address) |
| `POST /push/devices` | Turn on: `{"subscription": PushSubscription.toJSON(), "key_id"}`. Sends the first notification inside the request; if the push service refuses it, no device is kept. Then writes the device in one `BEGIN IMMEDIATE` transaction, only while the sign-in record exists (else 401); a refusal (sign-in gone, 10 devices) changes nothing. Another person's device at the same push address ends as `other_person`. Answers `{"state": "on", "id", "proof"}`: the browser keeps the proof value. A device new to this person, or one they removed or that ended with a revoked sign-in or an account change, is announced and dated anew: a mail to their verified address when mail is set up (`push_device_added`), queued in the same transaction as the device (a mail held back by a sending cap is logged), and an entry on their Notifications page, written by its own task once the device is on; the push to their other devices comes with release 3 |
| `PUT /push/device` | The app was opened here: `{"id", "subscription" or null, "key_id", "proof"}`, in one `BEGIN IMMEDIATE` transaction. Refreshes the sign-in fields and `opened_at` and keeps the switches. Moving the device to a new push address needs the proof value; without it the answer is `stopped`, so the browser has to turn notifications on again, which announces and counts. A browser that holds the device's current address without a fitting proof is handed a new one. Answers `on`, `other` (another person's device holds this push address: it ends as `other_person`; a device id alone ends nothing of another person's), `resubscribe` (with the current key) or `stopped` (removed, unknown, no subscription, or a new address without proof; a device the person removed stays removed whatever id the browser names); `on` and `resubscribe` carry `proof` when a new one was handed out. Outside the audience it only ends another person's device holding the subscription (`other`) and otherwise refuses |
| `PATCH /push/devices/{id}` | `{"switches": {all four}}`, or `{"test": true}` to send a test notification (`{"sent": true}`) |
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
| Sign Out in that browser (`logout`) | `signed_out`, in the same transaction that deletes the sign-in | In force |
| The sign-in is revoked by the person or an administrator (`delete_auth_key`, `revoke_session`) | `revoked`, in the same transaction | In force |
| Another person opens the app there (found by the push address the browser holds, also outside the audience) | `other_person` | In force (route); the browser part is release 2 |
| Another person turns notifications on in that browser | `other_person` | In force |
| The app starts there signed out or as a guest, or Sign Out stops the subscription | `left` / `signed_out` through the stop route | In force (route); the browser part is release 2 |
| The push service no longer knows the address | `gone` | In force for test notifications; the sender is release 3 |
| Password, passkeys or second factors changed; account deactivated (the account generation changes; no sign-in record is deleted, so `end_sign_in` does not run) | `account_changed` | In force for test notifications (the device's generation is compared with the caller's); the sender's check and the hourly clean-up are release 3 (planned) |
| Not opened for 30 days | `unused` | Planned (release 3) |

`prune_ended_sign_ins` (ordinary expiry) is not hooked: a device keeps working after its
sign-in simply runs out, until someone opens WebAgent there without signing in as that person
(the 30-day limit comes with release 3).

**It comes back by itself** when the same person opens the app signed in in that browser
(`PUT /push/device`), unless they removed it; a new push address needs the proof value that
browser was handed. A device ended as `other_person` is kept, not deleted: its owner's list
says why it stopped, and its push address is freed (the digest column then holds
`ended:<id>`) for the person who uses the browser now. When the owner opens the app there
again, the other person's device ends first, and at the next opening the owner's comes back;
nobody is turned on in the same step that ends someone else's device. Turning a removed,
revoked or account-changed device on again (`POST /push/devices`) is announced like a new
device and resets its date.

## Restoring a backup

A backup brings back removed devices, their sign-ins and the key together. Before the
restored server starts, run on its `db/app.db`:
`DELETE FROM push_device; DELETE FROM docs WHERE key='push_server_key';`
(release 3 adds `DELETE FROM push_job;`). People then turn notifications on again. The same
step is in `docs/restore-development.md` and the migration and rollback part of
`docs/workflow-foundation.md`.
