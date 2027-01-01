---
status: living
covers: crates/modules/accounts/src/account_database.rs, crates/modules/accounts/host/src/place.rs, crates/modules/storage/src/accounts_cipher.rs
summary: Where the account records are stored: in a file of their own with its own key; the index, how a new installation makes it, and what every start checks
---

# Account databases

All accounts belong to one group, `app_accounts`. **Its records are in a file of their own,
`user_accounts/app_accounts/app_accounts.db`.** Every start reads the marker (`accounts_place`) in `db/app.db`,
which names the file; the accounts have a connection of their own (`StoreCore::accounts_pool`).

## The two files

| In `user_accounts/app_accounts/app_accounts.db` | Stays in `db/app.db` |
| --- | --- |
| Accounts, profiles, their numbers, one-time tokens, second factors, passkeys, sign-in challenges, waiting password resets | `account_index`: which group an account belongs to |
| Sign-in records (`docs` keys `auth:` and a digest) | All other `docs`, also the old registration policy and the key for address lookups |
| Tier index, tier changes waiting for billing, their counter | Billing's own records |
| Mail of an account change until it is handed over | The mail outbox, notification devices |
| Detail of the guest creation log | Its entries and daily counts |
| Changes of accounts (events) | All other events |

The list in code is `TABLES` in `account_database.rs`. The folder is 0700, the file 0600.

**Key.** The file has a random data key of its own, wrapped by the installation key inside the
file and bound to the group's ID (`accounts_cipher.rs`). An account record copied into another
group's file does not open there, nor with the installation key. What accounts write into `app.db`
stays under the installation key: `RecordCodec` in the accounts crate has one pair of functions
for each side. A missing installation key is never replaced while this file exists.

**Index.** `account_index` is written after an account is made and cleared after it is deleted, each
in its own transaction. Every start adds missing entries. Nothing decides access by it today.

## A new installation

A start without a marker, whose `app.db` holds no accounts, makes the file (`make` in
`crates/modules/accounts/host/src/place.rs`): tables, key and description under the name `app_accounts.db.new`, written
to the disk, then its real name, then the marker with the file's ID. **The marker is the turning point**: what a stop
before it leaves holds no account and is made again.

Every start holds `user_accounts/move.lock` from before it opens `app.db` until it has the accounts, so two
programs starting together make one file. The second one waits up to 60 seconds, then ends and has to be started again.
Every program holds its share of `user_accounts/use.lock` while it runs.

A new installation also gets the account tables in `app.db`, empty: the version before this one looks into them. They go
with the old rows (next section).

## Older accounts

This version does not read accounts in `app.db`. It refuses to start, and changes nothing, when `app.db` has no marker but
holds accounts or the first administrator's old record (`docs` key `admin`), or when its marker says that they were
copied back. Commit `91a861964` is the version that moves them: start it once on the same state folder, then this one.
For a backup, docs/restore-development.md has the order.
An old single database (`runtime.sqlite`) is no longer imported or looked for.

An installation whose accounts moved still has their old rows in `app.db`, unread, with triggers that refuse new and
changed ones. Nothing removes them yet: also those of a person who deletes their account, and old details of guest
entries, stay until a later release removes all of them. The accounts' file holds the first administrator's
old record too, no longer read or updated.

## Every later start

| Found | Result |
| --- | --- |
| Marker, and the file with its ID | Normal |
| Marker changed while the program waited for the lock | Refuses; the next start reads it again |
| Marker, but the file is missing, damaged or another one | Refuses and names the file; never makes an empty one |
| No marker, but a file in use or with accounts (an older `app.db` was put back) | Refuses. Put back the `app.db` that belongs to the file |
| No marker, or marked copied back, and accounts in `app.db` | Refuses ("Older accounts") |

Not noticed: an older copy of the accounts file alone. It has the same ID, so blocked people and old
passwords would count again. Always put back both files of one backup. Before
that, with every program stopped, move away what lies beside the old files: `app_accounts.db-wal` and `-shm`, `app.db-wal`
and `-shm`. A log that a crash left belongs to the old file, but SQLite would write it into the copy. Only when the
very same file returns to its place do its `-wal` and `-shm` stay: the log holds its newest changes. A log that the backup itself
holds goes back with its file.

`/health/ready` also reads the accounts' file. Afterwards an unreadable file is an error to every function that looks for an account, never "no such
account": some callers delete a person's files when an account is gone.

## Events

Both files count events on, so the same number can mean two events; the combined history sorts by time. One list,
`EVENT_KINDS` in `account_database.rs`, says which events are about accounts. The writer refuses a kind that is not in it,
and a test compares it with the kinds the code writes.

## Copies

Files that an older version set aside (`app_accounts.db.aside-…`) hold everybody's accounts as they were, with password
hashes and sign-ins, also of people who deleted theirs. The app never deletes them.

A backup put back brings back its accounts too: people blocked since then can sign in again, and
passwords, passkeys and sign-ins that were ended since then count again. So before the app starts, with
every program of it stopped, run the app's program with `--end-all-sign-ins` on the state folder: it ends
every sign-in, one-time link, widget credential, event reader and notification device, in both places, and
withdraws every invitation link to a shared chat. Website visitors without an account can't get back to
their earlier chats after it: they have no password to sign in with. Three things it leaves to a person:

- Outside agents have a step of their own (docs/restore-development.md).
- Webhooks that were removed or changed since the backup are there again: look through every agent's webhooks once the app runs.
- Computers paired for bridge models are in `db/bridge.db`. If the backup holds that file, one that was revoked since is paired
  again. Once the app runs, revoke those that should be gone: an administrator those of the shared models before the app is
  reachable from outside, everybody else their own afterwards.

Block those people again and give new passwords while the app runs but is not reachable from outside yet: the command
changes no account, password or passkey. docs/restore-development.md has the whole order.
