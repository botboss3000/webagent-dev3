---
status: current
covers: crates/modules/files/src/storage_policy.rs
summary: Per-user storage limit - what is counted, levels and notices, the storage panel and auto-cleanup, what is never deleted
---

# Storage limits

## What is counted per user

`AttachmentStoreExt::storage_used` / `storage_used_from`
(`crates/modules/files/host-storage/src/attachments.rs`) add up:

- the account database's **live pages**: `(page_count - freelist_count) * page_size`, read
  by `database_live_bytes` (committed pages still in the write-ahead log included; the three
  reads run outside a transaction, so they may differ by a few pages). Pages freed by deletes stay in the file and are reused by the account's next
  writes; they are not counted. The `-wal` file is not counted separately (it repeats
  committed pages and is cut back to 16 MiB at checkpoints). Only the administrator route
  `POST /api/v3/storage/compact` (VACUUM) returns freed pages to the disk;
- attachment files, from the `attachment_quota` record;
- browser and Sandbox folders of the user's sessions, from the worker's
  `browser-usage.json` / `sandbox-usage.json` (`folder_bytes_of`);
  the API's startup sweep (`sweep_browser_folders`) recounts every browser folder; a
  call or purge updates one. A restarted worker starts from the last published
  `browser-usage.json`, so its first purge keeps the other folders' sizes;
- saved UI elements in every agent's `ui_elements/users/<id>/`
  (`webagent_native_tools::sandbox::elements::user_bytes`);
- the owner's guest archive files, the sum of the `guest_archives` rows' `bytes`
  (`docs/guest-accounts.md`, "Guest archive"; capped separately at
  `request_limits.guest_archive_percent` of the limit). The storage panel's "What uses your
  storage" shows them as their own part, Guest archive, deleted in the Guest archive card on each agent's Members & Access page.

Not counted: the rest of `/workspaces` (administrator app development only), per-account
compression dictionaries, own skills (per-agent records in the agent's database), entries about
agents on the Notifications page (`agent_news` in `db/app.db`: 30 days, at most 500 for each person;
`docs/agent-notifications.md`), and
notification devices (`push_device` in `db/app.db`: at most 10 turned on per person, a few
hundred bytes each; the hourly clean-up deletes ended ones after 30 days and removed ones after
a day, and their queued notifications, `push_job`, 2 days after they end;
`docs/push-notifications.md`).

## Limits

`config/access/policy.json` `storage`: `warning_percent` 80, `critical_percent` 90, per tier
`user_storage_mb`. Parsed by `crates/modules/files/src/storage_policy.rs` (`user_limit`).

## Where it is enforced

- `storage_cleanup::service` (`crates/modules/files/host/api/storage_cleanup.rs`) checks each
  account every 10 minutes (every minute once past a level). An account found below every
  level is remembered with its database write marks and its `StorageInputs` (attachment
  bytes, live database bytes, session keys); while the marks are unchanged it is checked
  without opening its database, since live bytes change only with a write. `evaluate`
  writes `storage_state` {level, full, used_bytes, limit_bytes, percent}.
- New messages are refused while full (`STORAGE_FULL`, HTTP 507,
  `crates/modules/chat/host/api/message_admission.rs`); runs wait for space.
- Uploads are refused past the remaining bytes (`crates/modules/files/host/api/uploads.rs`).
  One file may have at most `max_file_size_mb` (`config/chat/chat-preferences.json`, 100 MB as
  shipped, for every account, administrators included; an agent can only lower it). Chat and the
  website widget share this one upload route. The server refuses a larger declared size
  unread and otherwise stops reading at that limit, or at the tier's whole storage limit when
  that is smaller, before the storage check; the refusal names the limit. The
  whole limit, not the room left, so repeating an upload that was already saved still works.
- Browser screenshots have no limit shared between chats: each chat keeps its newest 40 (at
  most 1 MiB each), and they count in the account's folders. Between two checks an account can
  therefore pass its limit by those screenshots.

## What the user sees

- Notification entries at 80 %, 90 % and full, and after an auto-cleanup ran.
- The Sessions page storage meter (`GET /api/v3/storage`) opens the storage panel
  (`web/pages/sessions/js/storage-panel.js`): usage, rule actions (delete archived sessions;
  delete sessions unused N days; remove files only; clear browser/Sandbox folders), the
  largest sessions, Preview, two-click permanent delete, "Save as auto-cleanup" and
  "Turn off". Deleting sessions lowers the counted usage at once, because freed database
  pages are no longer counted.
- "What uses your storage" in the panel: the `breakdown` of `GET /api/v3/storage/sessions`
  (`storage_breakdown` in `crates/modules/files/host-storage/src/storage_limits.rs`), in MB:
  Chats and history (stored history, message and event payloads), Attached files (the
  attachment quota), Browser and Sandbox folders, Saved UI elements, and Other account data:
  the rest of the database's live pages (run records, Main Notes, settings, indexes and page
  overhead). The parts add up to the counted usage. Rows with 0 bytes are hidden. Saved UI
  elements are marked "Not removed here": the panel offers no deletion for them (they are
  removed with the Sandbox element tools). Other account data says what it holds and that a
  chat's run records go when the chat is deleted, so deleting sessions shrinks it too. The breakdown is read
  only when the panel opens, never by the meter.
- A panel delete runs only the previewed plan: the preview returns a `plan_token` (SHA-256
  of every session id it lists for deletion, files and folders); the run must send it back
  and is refused with 409 ("The cleanup changed since your preview; preview again.") when
  the plan made at run time differs, or 400 without a token. The preview lists up to 50
  sessions per kind (scrollable, "and N more"). Saved auto-cleanup needs no token: saving
  the policy is the owner's approval.

## Never offered for deletion

`removable()` in `storage_cleanup.rs`: pinned sessions, Main Chats and already-deleted
sessions; and everything that is not a session's chat, files or folders (Main Notes,
agents, own skills, settings, credentials, saved UI elements, guest archives: only the owner
deletes those, or their year runs out).

## Long-deleted chats

Deleting a chat for good ("Delete permanently") erases its content at once, its own copy of the Main
Notes (`session_main_notes:ID`) included; sub-agent chats that go with it lose theirs the same way.
Archiving keeps the copy, and the Main Notes themselves and other chats' copies are never part of a
deletion. Two records stay for good: the deletion marker (`session:ID`), which keeps a late write from
recreating the chat, and the receipt of the delete request (`receipt:session:delete:ID:...`), which lets
a repeated request succeed. They cannot restore the chat.

Until 2026-12-25 a deletion left the copy behind: the whole text of the Main Notes as that chat last
had them, so also entries removed from the notes since. The clean-up
(`crates/store-host/src/deleted_cleanup.rs`) is for these copies, and for the rare one that a model step
still running at the deletion writes again; both only for the chats named below, other copies stay. It
touches nothing else.

It runs in the loop's background pass, per account, by `deleted_sessions` in
`config/storage/storage-settings.json`, which it reads each time. It reads the file as it is, never the
last good version other settings fall back to, so a missing or broken file, or an invalid value, means
off. Once a day, and at each loop start, the pass visits every account, idle ones too.

- `count` logs one line per account about once a day (and at each loop start), also when there is
  nothing: how many copies are due and their size, in numbers only: "Main Notes copies of long-deleted
  chats counted". It changes no chat record.
- `erase` erases the copies that are due. On since 2026-12-25 (issue #641); it has to stay on until
  the last erased copies have run out, because only then do they go.

Due is only the copy of a chat deleted at least `retention_days` ago (30) that its owner deleted. These
stay, each counted under its reason: the copy of a chat whose marker lists actions with an unknown
outcome; of a chat that another chat, not deleted, names as its parent; of a sub-agent chat that went
with its parent; and of a chat deleted with its agent, by a test or guest expiry or by a storage clean-up
(the panel's and the saved one use the same label), or without a receipt.

Erasing takes the account's lock for one chat at a time; each chat is one transaction that decides
again from the records themselves. `erase_per_pass` and `erase_per_day` limit it, and switching it off
stops it before the next chat. Each erased record stays, sealed as it was, in the same account database
(`deleted_chat_copies`) for `copy_days` (14); `bring_back: true` puts it back and pauses erasing. These
run out only while `erase` is on.

## How session sizes are computed

Per session: `SUM(LENGTH(..))` over `interactions`, `chat`, `events` grouped by session, plus
attachment records and worker folder files (`storage_limits.rs` `session_bytes`), only when
the panel opens.
