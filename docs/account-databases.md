---
status: wip
covers: crates/modules/accounts/src/account_database.rs, crates/modules/accounts/host/src/place.rs, crates/modules/storage/src/accounts_cipher.rs
summary: Where the account records are stored: in app.db today, planned in a file of their own with its own key; the index, the one-time move, what every start checks, and the command that copies them back
---

# Account databases

All accounts belong to one group, `app_accounts`. **Today its records are in `db/app.db`.** The code
that gives them their own file is in the app but switched off (`MOVE_AT_START` in
`crates/modules/accounts/host/src/place.rs`). Everything below about the own file is **Planned**
until a release switches it on. In force already: the index, the separate connection
(`StoreCore::accounts_pool`), the lock files, and that every start reads the marker.

## The two files

| In `user_accounts/app_accounts/app_accounts.db` | Stays in `db/app.db` |
| --- | --- |
| Accounts, profiles, their numbers, one-time tokens, second factors, passkeys, sign-in challenges, waiting password resets | `account_index`: which group an account belongs to |
| Sign-in records (`docs` keys `auth:` and a digest) and the first administrator's old record | All other `docs`, also the old registration policy and the key for address lookups |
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

## The move (Planned)

It runs once, at a start, while the start holds `user_accounts/move.lock`. Every start takes that lock
before it opens `app.db` and keeps it until it knows where the accounts are, because step 2 holds `app.db`
for longer than a connection waits. So a second program waits
for it up to 60 seconds, then ends and has to be started again. `--recover-admin` never moves.

1. Refuse while another program uses the accounts (`user_accounts/use.lock`) or an agent loop
   goes on reporting itself for 15 seconds, or when less than twice the size of `app.db` is free. Every
   program holds its share of that lock while it runs. A web program from before the lock existed cannot be
   noticed: stop it first.
2. Take the write lock of `app.db` until the end. Make `app_accounts.db.moving`, copy all rows with
   their numbers, each value sealed with the new key.
3. Reopen it; compare the row count of each table and a digest of the opened content; run SQLite's
   integrity check. The unfinished file never has a `-wal`, `-shm` or `-journal` beside it. A difference, or one record that cannot be opened, stops the start with nothing changed.
   Only the rows of `account_tokens` that count wrong tries at a re-check (`wrong_try`,
   `recheck_paused`) have an empty value, and it goes along as it is, here and on the way back.
4. Write it to the disk, give it its name and write the folder, all before step 5.
5. In `app.db`: fill the index, delete the old sign-in records, add triggers that refuse new and
   changed old rows and account events, write the marker (`accounts_place`) with the file's ID, and
   commit. **This commit is the turning point.**

An unknown `docs` key that starts with `auth:` but is no sign-in record (`auth:` and 64 hexadecimal
digits) also stops the move, and its form is named, never the key. Every start before the move counts
such keys in the log. The web program also reads every account record once after it has started and
logs, as numbers per table, how many there are and how many the move could not open (`Account records
looked through for the move`). When that is none and no such key is there, it copies and compares the
accounts as steps 2 and 3 do, but into a database in memory that is then dropped, and logs `Trial copy
of the accounts for the move: ok`, or the reason why the move would stop. Both only read `app.db`, others write
on meanwhile, and no file is made. The trial does not cover the disk space, whether other programs run, and
steps 4 and 5. `--accounts-check` lists, for the state folder it runs on, the rows
per table, how many cannot be opened, such keys, and the kinds of events without a chat that would stay
in `app.db` (`events_that_stay`): none of them may be about an account. It changes no record, but SQLite may leave files
beside `app.db`: run it on a copy of a backup. After the move those rows are old: it
answers `accounts_have_moved` and lists the unknown records of the accounts' file (`unknown_records`, see
"Going back") without opening any value. The content of a mail that
failed is not taken along: nobody sends it any more.

| Stopped | The next start |
| --- | --- |
| Before the file has its name | Deletes the unfinished file, starts again |
| Before the commit (no marker, file in state `copied`) | Sets the file aside (`app_accounts.db.aside-…`), starts again |
| After the commit | Goes on with the file |

A version that does not move the accounts ignores a file in state `copied` and uses `app.db`.

The move is the one place that holds the write locks of both files: nobody else can use the new
one yet. Other writers of `app.db` would wait five seconds and then get an error.
A version from before the own file does not start after the move: at every start it adds the first
administrator's row to `user_accounts` again if missing, from the old record (`docs` key `admin`), and
the triggers refuse that before SQLite sees that the row exists. An installation without that record has no such protection.

**Old single database.** A start imports `runtime.sqlite` completely and marks that before it moves the
accounts; a stopped import is repeated first. When such a file turns up after the move and was never
imported, the start refuses before it imports anything: its accounts are older.

The other old rows stay in `app.db`, unread. Deleting an account deletes them too, and so does the
end of a guest entry's detail.

## Every later start

| Found | Result |
| --- | --- |
| Marker, and the file with its ID | Normal |
| Marker changed while the program waited for the lock | Refuses; the next start reads it again |
| Marker, but the file is missing, damaged or another one | Refuses and names the file; never makes an empty one |
| No marker, but a file in use (an older `app.db` was put back) | Refuses. Put back the `app.db` that belongs to the file, or move the file away to go on with the older accounts |

Not noticed: an older copy of the accounts file alone. It has the same ID, so blocked people and old
passwords would count again. Always put back both files of one backup. Before
that, with every program stopped, move away what lies beside the old files: `app_accounts.db-wal` and `-shm`, `app.db-wal`
and `-shm`. A log that a crash left belongs to the old file, but SQLite would write it into the copy. Only when the
very same file returns to its place do its `-wal` and `-shm` stay: the log holds its newest changes. A log that the backup itself
holds goes back with its file.

`/health/ready` also reads the accounts' file. Afterwards an unreadable file is an error to every function that looks for an account, never "no such
account": some callers delete a person's files when an account is gone.

## Going back

A version from before the own file reads `app.db`. With every program of the app stopped, run the
app's program with `--accounts-back` on the same state folder. It hands over waiting mail and makes
sure that nobody else has the file open. Then in one transaction it removes the triggers, replaces the
old rows with the current ones, compares them and marks them copied back; then it sets the file aside.
It refuses to run as another user than the owner of `db/app.db`. Then start only a version that does not
move the accounts, or they move again.

Nobody else has the file open: SQLite writes the log (`-wal`) back into the file and deletes it only when
no other connection is left, in any program. The command waits ten seconds for that and otherwise refuses;
the file still decides then, and the command can be repeated. So a change that was only in the log comes back too, and one complete file gets
its new name, with nothing beside it.

| Stopped | What a repeat, or the next start, does |
| --- | --- |
| Before the commit | The file still decides; a repeat starts again |
| After the commit, before the rename | Sets the file aside; the accounts are back already |
| After the rename | Nothing is left to do |

A failed mail comes back without its content; an older version may try it once more, fails and sends
nothing.

**Event numbers.** After the move both files count events on, so the same number can mean two events;
the combined history sorts by time. At copy-back, events from before the move keep their number and
newer ones get the next free numbers of `app.db`. No event is overwritten or left out: one list,
`EVENT_KINDS` in `account_database.rs`, says which events are about accounts. The writer refuses a kind
that is not in it, and a test compares it with the kinds the code writes.

**Unknown records.** Before any change, copy-back stops when the file holds a table, a `docs` record or a
kind of event that this version does not know, and lists them (of a key only the form). The app can then be
started again as before. Go back with the newest version that used the file; if that one stops too, its lists
in `account_database.rs` have to be completed first. SQLite's own tables do not count. A test looks for such
records after a whole start.

**New columns.** Copy-back writes the file's columns into the old tables. Until those are removed
(step 4), a release that adds a column to an account table adds it to the old table too; the test
`a_new_column_is_added_to_the_old_tables_too` reminds of it.

## Copies

Files set aside (`app_accounts.db.aside-…`) hold everybody's accounts as they were, with password
hashes and sign-ins, also of people who deleted theirs. The app never deletes them; every start logs
how many there are.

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
