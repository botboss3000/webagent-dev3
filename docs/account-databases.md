---
status: living
covers: crates/modules/accounts/src/account_database.rs, crates/modules/accounts/src/groups.rs, crates/modules/accounts/host/src/groups.rs, crates/host-core/src/account_groups.rs, crates/modules/accounts/src/old_rows.rs, crates/modules/access/app/src/unreadable_accounts.rs, crates/modules/accounts/host/src/place.rs, crates/modules/storage/src/accounts_cipher.rs, crates/modules/access/src/client_accounts.rs, crates/modules/accounts/src/group_making.rs, crates/modules/accounts/host/src/group_making.rs, crates/modules/agents/src/own_accounts.rs, crates/modules/agents/host/own_accounts.rs, crates/modules/access/src/membership.rs, crates/modules/accounts/src/suspension.rs, crates/modules/access/app/src/client_people.rs, crates/modules/access/app/src/sign_in_group.rs
summary: Where the account records are stored: in a file of their own with its own key; the index, groups of accounts for clients and how an agent gets one, how a new installation makes it, and what every start checks
---

# Account databases

The app's own accounts are one group, `app_accounts`; an agent can have a group of its own ("Groups for
clients"). **The records of `app_accounts` are in a file of their own,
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

**Index.** For the app's own accounts `account_index` is written after an account is made and cleared after it is deleted,
each in its own transaction. Every start adds missing entries. Every access check
finds the person's group through it: no entry means an app account, and a wrong entry refuses that person, because
their record must also be in that group's file. If the entry of one of the app's own accounts
names another group, the next start of the app fails as well, because adding the missing entry conflicts with it;
correct or delete that row first.

## A new installation

A start without a marker, whose `app.db` holds no accounts, makes the file (`make` in
`crates/modules/accounts/host/src/place.rs`): tables, key and description under the name `app_accounts.db.new`, written
to the disk, then its real name, then the marker with the file's ID. **The marker is the turning point**: what a stop
before it leaves holds no account and is made again.

Every start holds `user_accounts/move.lock` from before it opens `app.db` until it has the accounts, so two
programs starting together make one file. The second one waits up to 60 seconds, then ends and has to be started again.
Every program holds its share of `user_accounts/use.lock` while it runs.

`app.db` of a new installation has no account tables.

## Groups for clients

An agent's owner can give it accounts of its own ("How an agent gets its own accounts"), **once the administrator has
switched that on; it is off as shipped.** A client's group has an ID `acc_` and 32 hex digits, and a file of the same kind with its own key, `user_accounts/<id>/<id>.db`.

| In `app.db` | Holds |
| --- | --- |
| `account_groups` | Each group: owner, its file's ID, state (`making`, `in_use`, `deleting`) |
| `account_index` | Who belongs to which group; `pending` while an account is being made or deleted |

The group's file also holds its sign-in from the client's website: the connection, its keys and the list of refused passes, and which file it was at
the last opening (`client_file`, `client_connections`,
`client_connection_keys`, `client_identities`, `client_sign_in_refusals`; [website-sign-in.md](website-sign-in.md)).

**Finding somebody.** `AccountsStore` (`crates/modules/accounts/host/src/lib.rs`) looks an ID up in the app's own file first, then
in the index. `account_by_username` and the repository itself stay in the app's own accounts, and so does `admin`, whatever the index says.

**"No such account" is only said when it is certain**: the index has no entry, or the group's file was read and has none. A group that
is unknown, unfinished, being deleted, missing, damaged or another file is an error. It is never made again, and nobody is looked for in
another group instead. In a client group the index entry comes before the account and goes after it, so a missing entry is
certain. A stop between the two leaves `pending`, and then the file decides. A settled entry is enough to say that somebody exists, so
going through everybody opens no group. An unreadable client group does not stop the start.

Each opening of a group puts its index right while nobody can be made or deleted in it (`repair_client_index`): people without an entry get
one, `pending` is settled. An ID that the index gives to another group keeps the file closed. So `app.db` and all files in `user_accounts/` are one
backup: never put back one of them alone.

**What a client account can never be.** An administrator, on a paid level, or a test account. A record in a client's file that says so is refused
at every read and write (`fits_group` in `groups.rs`), so no check of rights ever meets one. Nor can a client account own an agent or be its Operator.

**Open groups.** At most `account_database_pools.max_connected` (16) in each process, each with up to 4 connections. One in use is never
closed; when all are, a request waits and is then told to try again (503). Many first requests at once open a group only once.

**Who may use which agent.** `accounts_id` in an agent's own record (`agents`) says whose accounts it uses, `app_accounts` unless its owner changed it. The one rule
is `group_admits` in `crates/modules/access/src/membership.rs`; status, level and blocks are asked afterwards as always:

| The person's account | Agent on the app's accounts | Agent with a client's accounts |
| --- | --- | --- |
| The app's own | As its members and visitors are | The owner, an administrator, or a person (never a guest) somebody added by name above Visitor |
| In the same client group | Never | As its members and visitors are |
| In another client group | Never | Never |

Everybody else gets no access with the reason `OtherAccounts` (`AccessBlock`), which invitations, shared links and waiting runs all obey.
A level can be given only to somebody the table lets in. The person's record and the owner's are each read before and after the agent's record, from
their own files (`client_accounts.rs`). A group that cannot be opened is an error for its own people only. Work over everybody skips and logs them (`listed_account` answers
`Unreadable`, `unless_client` in `groups.rs`), and nobody counts as gone for it. A change of a level reaches the clients' people on it too. Setting `accounts_id` has to raise the agent's
`revision` in the same statement: kept answers about access are tied to it. A guest is made in the agent's
group; signing in, mail and clean-up per group: [accounts-sign-in.md](accounts-sign-in.md). A run's comparison counters (`revision_shadow.rs`) have no value for a client account, which counts as changed.

**The People list.** Somebody who signs up, or signs in with a password or a passkey, at an agent with a client's accounts is on its People list at once
(`list_at_agent` in `sign_in_group.rs`). The owner can add only people of the app by name, so without it nobody could be blocked before their
first chat, which lists everybody else. A sign-in with a second step is listed with the first chat. The entry gives no access and changes no block.

## How an agent gets its own accounts

The card "Accounts" on an agent's page Members & Access shows who would keep the agent, by name, and how many people and
guests would lose it; then the button asks once more. Behind it are `GET` and `PUT /api/v3/models/agents/{id}/accounts` (`crates/modules/agents/host/own_accounts.rs`).

- **Who:** the agent's owner or an administrator, never an Operator. Not for the app's built-in agents.
- **Switch:** `client_accounts.enabled` in `config/access/policy.json` (All Settings), off as shipped. Off, no agent gets a group. Groups
  in use go on working: switching it off takes nobody's account away.
- **One group per owner and agent.** Its ID is worked out from the two (`id_for`), so a repeat after a stop finds the same group and no
  second one. The steps are the row `making`, the file, then `in_use`; a stop after any of them is finished by the next try. A file in that
  place that is not the group's own is refused and stays as it is.
- **How many:** `client_accounts.groups_per_owner` (20) groups for one owner, administrators too. Every group counts that was ever made, also an
  empty one and one whose agent is deleted, so making agents anew does not get round it. It is counted in the statement that adds the
  group. Over it the answer is 409. A group that exists is found as before, and lowering the limit takes none away.
- **The change** is one statement in the agent's record, and raises its `revision`. It is refused (409) when the agent changed since the
  page showed it. The numbers on the page are those of that moment: a new member or guest does not raise the revision. From then on the table above decides. Nobody's account is moved: the same people sign up with the agent anew.
- **What ends:** access of everybody the table no longer lets in, with their chats there, open pages (within 3 seconds), places in
  shared chats, invitation links, website chats and outside connections. Work in progress on the agent is stopped.
- **Back** to the app's accounts, or to another group of the same owner, only while nobody has or is making an account in the
  group; a guest of the website chat counts too, and so does somebody who came with a pass ([website-sign-in.md](website-sign-in.md)). Every sign-up, new guest and new person with a pass asks again which group the agent uses, with the app's gate held, before the account is made, and is refused
  (409, reload; a pass like any refused one) when the agent changed it meanwhile (`agent_uses`). The empty group stays for the next time.
- **Deleting the agent** does not delete its group: the accounts and their file stay, nobody can sign in to them any more, and nothing
  deletes them yet. This has to be settled before `client_accounts.enabled` is first switched on.

Anybody who knows or guesses an agent's name can see whether it has accounts of its own ([accounts-sign-in.md](accounts-sign-in.md)).

## Suspending somebody in a client's accounts

An administrator finds the person on the page Users, "People of clients' agents", by the agent and the start of a username (at most 50), by the agent and
the ID the client's own website has for them (exactly; their username here is made up), or by their ID here, and suspends or restores them. Behind it are `GET /api/v3/admin/access/client-accounts` and `PUT …/client-accounts/{id}`
(`crates/modules/access/app/src/client_people.rs`, the writing in `crates/modules/accounts/src/suspension.rs`): administrators only, never from a widget or an agent's browser.

- **It counts for every agent that uses the same accounts.** The agent's owner can only block somebody from that one agent (Members & Access).
- **What ends:** every sign-in for good, open pages (within 3 seconds), waiting work at once, and work in progress at its next step. Signing in is refused.
- **Restoring** lets them sign in again. No old sign-in comes back, so a guest, who has no password, comes back only as a new guest.
- **Only active to suspended and back.** Somebody waiting for approval is not let in this way. Level and role stay.
- A person of the app's own accounts is refused here; the lists of the page change those. A page that is out of date is refused (409).
- The change and its entry in the account history are one transaction in the client's own file. Right after it the administrators' history
  (`GET /api/v3/admin/access/audit`) gets one too, with IDs only (`client_person_changed`). If that one cannot be written, the log says so and the change counts all the same.

## Older accounts

This version does not read accounts in `app.db`. It refuses to start, and changes nothing, when `app.db` has no marker but
holds accounts or the first administrator's old record (`docs` key `admin`), or when its marker says that they were
copied back. Commit `91a861964` is the version that moves them: start it once on the same state folder, then this one.
For a backup, docs/restore-development.md has the order.
An old single database (`runtime.sqlite`) is no longer imported or looked for.

### The old rows in `app.db`

The move left the old rows in `app.db`, which nothing reads. A start deletes them for good (`old_rows.rs`), once the accounts'
file is opened and checked and while the program still holds the start lock:

- the account tables (`TABLES` without `docs` and `events`), dropped;
- events of the kinds in `EVENT_KINDS` that belong to no chat;
- the triggers `moved_…`, which refused changes to all these;
- the first administrator's old record (`docs` key `admin`).

`app.db` changes in one transaction: all or nothing. After it the same record in the accounts' file goes too; if that fails, a
warning of its own says so and the next start repeats it. Nothing is deleted, a warning says why and the app starts normally when

- a table, trigger or view that stays refers to one of the tables;
- an old event is not in the accounts' file, or the first administrator's account is not there although it was here.

Each start tries again. The log line of the deletion has the number of rows by table, and how many old accounts were of people
who have deleted theirs. Deleted content is overwritten in the database, and the log is emptied unless another program is
reading it just then. What earlier writes left in unused space, in free pages or inside pages in use, is not overwritten:
sign-in records deleted by the move itself, older copies of events. It is sealed with the installation key; only
rewriting the whole file (`VACUUM`) would remove it.

**After that only a version that does not need the old tables can start:** commit `817c78e3a` or a newer one.

## Every later start

| Found | Result |
| --- | --- |
| Marker, and the file with its ID | Normal |
| Marker changed while the program waited for the lock | Refuses; the next start reads it again |
| Marker, but the file is missing, damaged or another one | Refuses and names the file; never makes an empty one |
| No marker, but a file in use or with accounts (an older `app.db` was put back) | Refuses. Put back the `app.db` that belongs to the file |
| No marker, or marked copied back, and accounts in `app.db` | Refuses ("Older accounts") |
| The file is right, but some account records in it cannot be read | Starts; those accounts stay closed ("An account that cannot be read") |
| The file is right, but none of its account records can be read (the app's own test accounts do not count) | Refuses |

Not noticed: an older copy of the accounts file alone. It has the same ID, so blocked people and old
passwords would count again. Always put back both files of one backup. Before
that, with every program stopped, move away what lies beside the old files: `app_accounts.db-wal` and `-shm`, `app.db-wal`
and `-shm`. A log that a crash left belongs to the old file, but SQLite would write it into the copy. Only when the
very same file returns to its place do its `-wal` and `-shm` stay: the log holds its newest changes. A log that the backup itself
holds goes back with its file.

`/health/ready` also reads the accounts' file. Afterwards an unreadable file is an error to every function that looks for an account, never "no such
account": some callers delete a person's files when an account is gone.

## An account that cannot be read

While another account can be read, one damaged record stops no start (`readable_account_states_in` in
`access_records.rs`), also the first administrator's.
The start changes nothing in it. The account stays closed: signing in to it and every look at it is an error, its
username stays taken, and no new administrator can be made in its place. The log names the account IDs at every start.
Administrators get one alert on their Notifications page with its ID (`account_unreadable`,
`crates/modules/access/app/src/unreadable_accounts.rs`); another follows for a newly damaged account, or at a start after
the old alert was deleted for its age. The account's interrupted runs end as stopped.
Agents that account owns refuse everybody else until the record is repaired, and their interrupted runs end as stopped too.
For the first administrator this includes the standard agent (`shared_default`).

Work over several accounts asks `listed_account` (`AccountsStore`), which says `Gone`, `Unreadable` or `Whole`; a database
that does not answer stays an error. A record that opens but whose status, level or access revision is invalid counts as
`Unreadable` too; only the start still takes it for readable. Skipped accounts are named in the log. What it means for the unreadable one:

- **Shown by its ID:** the Users page (a section "Cannot be read", `unreadable` in the answer), an agent's people, its
  connections (paused; they can be cancelled), messages and announcements (`unreadable`), and a held payment of it.
- **Left out, the others served:** notices of a model outage (its entries stay, they go only with an account that is
  gone), people alerted when somebody asks for a person, the administrator in whose name the background watches work
  (another active one takes over until the next restart).
- **Only a damaged profile, or a damaged database of the person's own:** the Users page, an agent's people and the messages
  keep the person, without what cannot be read (`profile.unreadable`, counts that are null). A busy
  database is not a damaged one: then the whole list is an error, to be tried again.
- **Later:** a widget trial notice, also when only the person's own database does not open, is tried again every hour and
  holds up nobody else's.
- **Held:** other people's automations on an agent that account owns. They run nothing and keep what they miss for after
  the repair; those people's other automations go on (docs/removable-modules.md).
- **Done all the same:** the work of its ended outside connections is stopped.

**Refused while any record of the app's own accounts cannot be read:** saving a level's settings, before anything is written, because every account on
the level must be found to end its old rights; and connecting to billing, where a missing account would count as Free.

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
every sign-in, one-time link, widget credential, event reader and notification device, in `app.db` and every group's file, and
withdraws every invitation link to a shared chat. Website visitors without an account can't get back to
their earlier chats after it: they have no password to sign in with. If a group's file doesn't open, everything else is
ended first and the command then fails, naming the group; repeat it once that is settled. It also switches off the sign-in
from every client's website. Three things it leaves to a person:

- Outside agents have a step of their own (docs/restore-development.md).
- Webhooks that were removed or changed since the backup are there again: look through every agent's webhooks once the app runs.
- Computers paired for bridge models are in `db/bridge.db`. If the backup holds that file, one that was revoked since is paired
  again. Once the app runs, revoke those that should be gone: an administrator those of the shared models before the app is
  reachable from outside, everybody else their own afterwards.

Website sign-in keys removed since the backup are back too. Each owner looks through them before switching the sign-in on again;
the card says so. The app notices a file put back by itself, but not a copy written into the existing file (`cp` over it,
`sqlite3 .restore`), a whole disk set back, or the original file moved aside and later moved back. So the command is a must after every restore ([website-sign-in.md](website-sign-in.md)).

Block those people again and give new passwords while the app runs but is not reachable from outside yet: the command
changes no account, password or passkey. docs/restore-development.md has the whole order.
