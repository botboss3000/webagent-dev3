---
title: "Migration and rollback contract"
status: living
summary: "Migration and rollback contract, a part of V3 workflow and storage decision (Phase 0)"
index: false
covers: crates/modules/storage/src/agent_stop.rs, crates/modules/agents/host-storage/src/lib.rs
---

# Migration and rollback contract

Part of [V3 workflow and storage decision (Phase 0)](../workflow-foundation.md).

Migrations are numbered and idempotent. Stage new schema without deleting the
old representation; copy and validate record IDs, ordering, encryption, counts,
and references; then write a completion marker only after all records verify.
Retry must detect conflicting destinations instead of overwriting them. Back
up the whole v3 data directory, including its key, before a deployment that
migrates live state. A compatible rollback may read the preserved old records;
an incompatible rollback requires restoring that whole backup. Never copy v2
accounts, tokens, credentials, keys, or session data into v3 as part of this
phase. The migration from one single database (`storage:split_migrated`) was removed;
future schema changes need their own versioned marker and tested retry path.

Restoring a backup brings back notification devices a person had removed, their sign-ins and
the notification key together. Before a restored server starts, run on its `db/app.db`:
`DELETE FROM push_device; DELETE FROM push_job; DELETE FROM docs WHERE key='push_server_key';`;
people then turn notifications on again
([push-notifications.md](../push-notifications.md)). It also brings back cancelled connections of outside
agents and used links; the statements that end them are in
[restore-development.md](../restore-development.md).

The Phase 3 agent split keeps `agent_data/shared_default/shared_default.db` as the
default agent store and preserves legacy nondefault agent rows there as rollback
material. The additive `storage:agent_split_v1` marker binds a digest of those
source rows; an initial copy or interrupted retry must match every destination
record before the marker is written. After completion, each nondefault agent's
database is authoritative. Later configuration edits go only to that database,
so the preserved legacy rows become stale and cannot provide a current rollback.
Rolling back after such edits requires restoring a whole-v3-data backup captured
at a compatible point or explicitly reconciling agent changes. The runtime must
fail on changed legacy source rows, missing agent databases, ownership conflicts,
foreign rows, or malformed encrypted records rather than silently choosing one
copy. When one agent is the cause, the start error names its ID and the reason.
The legacy row of an agent that was deleted stays too. The deletion writes the agent's ID to `agent_deletions` in
`app.db`, and the start passes over the legacy rows of those agents only.
The record goes when the ID is registered again. The rows passed over still count in the digest. A version
whose code does not create `agent_deletions` does not know the record: once such an agent was deleted, that
version refuses to start.
This migration never opens or copies user session databases.

## An agent stopped by the safety check

An agent can carry a mark that closes its database (`crates/modules/storage/src/agent_stop.rs`). The mark is
kept outside that database and has two parts: a row in `agent_stops` in `app.db` (reason and time) and the file
`db/agent_stops/<agent>`. Either part alone closes the agent, and a mark that cannot be read counts as set.
`StorageStore::for_agent` refuses a marked agent, and every connection to an agent database looks for the file when
it is opened and each time it is taken from its pool, so a mark set by one process also stops databases other
processes hold open. A statement or transaction already running ends normally.
After a return, pools and keys from before the stop are dropped (`db/agent_returns/<agent>`), because the file
may have been replaced. A queued run ends stopped, and a stopped agent cannot be deleted. The agent's pictures and saved
elements are refused as well. Work over all agents skips it; memberships of accounts deleted meanwhile are recorded
in `agent_stop_removals` and removed before the agent returns. A restart keeps the mark. Only
`recheck_stopped_agent` removes it, after the full check passed; it never creates a missing database. The default
agent is never marked. Its owner and administrators get it from `GET /api/v3/models/agents` under `stopped`, apart
from `agents`, with the reason, the time and when its folder was made; its page shows these in place of the agent's
pages. Only administrators can have it checked again
(`POST /api/v3/admin/access/agents/{id}/safety-check`), and there is no way to start it without a passed check.
Everyone else reads that the agent is unavailable.

**At start** the web part and each loop check every agent but the default one before they use any of them
(`agents/host-storage/src/start.rs`). The read-only look described below judges a database that is up to date and at rest. One made by
an older version, or with a side file beside it, is opened normally, updated and checked in full; if it is locked, up to
four openings each wait about five seconds, and then the start stops. A refused agent is judged a second time after two
seconds with a new connection, and only a second refusal counts.
- The first start of a program (web part or one loop, and the fingerprint of its file, `started_programs` in `app.db`) stops when it refuses any
  agent, so a release that refuses an agent the version before it accepted fails. A program is recorded once it is ready.
- Any other start stops when it refuses two or more agents and they are over one in five of those checked. Agents already
  marked do not count.
- Otherwise each refused agent is marked and the app starts without it. The mark is reported in the issue tracker by agent ID and
  reason; when another agent was marked within seven days (`agent_stop_times`, which outlives a return), with high priority.
- Trouble of the machine (disk, memory, open files, the app's own database) or a mark that cannot be read or saved stops the start. A stopped
  start names every refused agent and saves no mark, unless saving a mark itself failed.

Known limit: when a whole table such as `agent_prompts` or `agent_connections` is missing from an agent's database, the normal opening creates
it again empty and the check passes, because it cannot tell damage from a table an older version did not have.

`agent_names` in `app.db` keeps each agent's last known name, written at start, when the agent is made or renamed and after a passed
check, and deleted with it. Only the owner and administrators get it, with the stopped agent.

Two minutes after it is ready, the web part looks once at every agent's database, except the default agent's, by
the start check's rules (`agents/host-storage/src/look.rs`). It logs only counts: passed, busy, made by an older
version, trouble of the machine, not reached in time, and refused by fixed reason. "Busy" also holds a database
nobody has open whose `-wal` file stayed because its last connections closed at the same moment. The look opens the files
read-only, creates nothing and decides nothing; a half-saved stop mark it meets on the way is made whole.
