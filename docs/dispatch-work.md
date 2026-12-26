---
status: wip
summary: The per-account dispatch_work table (one plain row per piece of scheduler work, kept in the same transaction by triggers); release 1 writes and compares it; release 2 adds the read switch, off by default (the plain read still decides); removal of the old reads is planned
covers: crates/modules/storage/src/dispatch_work.rs, crates/modules/engine/src/runtime/scheduler.rs, crates/modules/engine/src/runtime/components.rs, crates/store-host/src/followup_queue.rs, config/engine/loop-runtime.json
---

# dispatch_work: one row per piece of scheduler work

The scheduler skips the loop gate for an account its plain read finds idle (`docs/logging.md`,
"Accounts with no dispatch work skip the loop gate"). That read checks several sources one by
one. `dispatch_work` replaces them with one table that every writer of account work keeps in the
same transaction as the work, so it is right by construction.

## The table (current since broker task dispatch-work-table-1)

`dispatch_work(kind, key, due_at)` in each account database (`user_data/<id>/<id>.db`), primary
key `(kind, key)`, index on `due_at` (unix seconds; 0 = due now). A row holds no content and no
permission. It says only that there is something for the scheduler's own-work steps.

| Kind | Key | Row exists while | Kept by |
| --- | --- | --- | --- |
| `run` | run id | its `run_index` status is queued, waiting_approval, parked or paused | triggers on `run_index` |
| `command` | loop command sequence number | the command is not acknowledged | triggers on `loop_commands` |
| `messages` | `message_queued:<session>` | the session's queued-message marker exists | triggers on `docs` |
| `notice` | `background_notice:<parent>:<event>` | the staged notice exists | triggers on `docs` |
| `followup` | `followup_queue:<session>` | the follow-up ledger is not idle | the ledger writer (`queue_write_tx` in the chat host storage), explicitly, because the ledger is encrypted; a deleted ledger's row goes with it (trigger on `docs`) |

- **Code:** `crates/modules/storage/src/dispatch_work.rs`. The status list is shared with the
  engine's run reads (`webagent_storage::scheduler_statuses!`). The key prefixes are tested
  against the chat writers' constants.
- **Triggers never fail a write:** each trigger statement is a `DELETE` followed by a plain
  `INSERT` of constant or `COALESCE`d values, with no `RAISE` and no sub-select. A writer's own
  conflict policy can't turn it into an error.
- **Created at account open:** the table, its index and its triggers are created in one
  transaction when an account database is opened (idempotent). When the table is new, the same
  transaction fills it from the work already there. Every existing follow-up ledger is counted
  as due until its next write.
  - The common case only reads: the write lock is taken only when the table, its index or a
    trigger is missing.
  - Release 1 only observes, so a failed install never stops an account from opening. It logs
    one warning and counts `dispatch_work.table.install_errors`; the comparison then counts read
    errors.
- **Read switch, off:** `scheduler.dispatch_work_source` in `config/engine/loop-runtime.json`
  (read live every pass, so switching back needs no release) says what decides whether an
  account is visited. `plain_read` (the default, and the development setting) keeps the plain
  read deciding, exactly as before: the table read is not in use yet. `table` decides from
  `EXISTS(dispatch_work WHERE due_at <= now)` (`dispatch_work::due`, one statement before the
  account gate; no new read under the gate). If the table, its index or a trigger is missing,
  or the read fails, the plain read decides for that account (counted as
  `dispatch_work.table_read_fallbacks`), never "no work". It will be turned on live after 24 h of
  clean development evidence and clean tester counters.
  - With `table`, an account this process has not scanned yet is no longer visited for that
    reason alone (the plain read's `dispatch_work_pending` says yes for it; the table does not),
    so the scan for queues older than the markers waits for the fallback visit. The table
    therefore decides only while `scheduler.idle_full_visit_seconds` is above 0; at 0 the plain
    read decides whatever the source says.
  - The fallback visit (`scheduler.idle_full_visit_seconds`) and the test cross-check still walk
    an idle account in full. When the table decided, work that visit finds is counted as
    `dispatch_work.table_misses` by kind (otherwise `fallback_misses`, as before) and logged.
  - The table only decides whether to look: claims, access, permissions, tool availability,
    approvals and limits are read fresh during the visit and at claim, as before.
- **Comparison:** On every pass, for each account it opens, the loop compares the
  plain read with the table, kind by kind, in one statement. The comparison runs before the
  account gate is taken, for visited and skipped accounts alike. `scheduler.dispatch_work_compare`
  in `config/engine/loop-runtime.json` (default true, read live every pass) set to false skips
  that read entirely. A disagreement is counted in the loop
  counters row under `dispatch_work.table` (`missed` and `extra` by kind, `followup_idle_ledgers`,
  `compares`, `errors`). It also logs one warning per account per minute at most (`docs/logging.md`).
  It runs whichever source decides, as long as `scheduler.dispatch_work_compare` is on.
- **Totals across restarts:** each loop process also writes its `dispatch_work` counters every
  10 s to its own row in the app database's `dispatch_work_totals` (kept 30 days after its last
  write). The Capacity answer lists them under `storage_in_force.dispatch_work_totals`, newest
  first, so a gate can sum them over every process since a given time.
- **Follow-up ledgers:** the plain read counts any ledger, but the table counts only a ledger with
  work. So an idle ledger is counted as `followup_idle_ledgers`, not as a miss. A ledger the
  follow-up tick found work in, with no table row, is counted as `missed.followup`.

## Paused runs on a visit

A visit offers every `paused` run to component restore (`runtime/components.rs`), which restores
only a component pause (`retained_pause`). Each loop process remembers, per account and run, the
`run_revision` at which the saved run was found not to be a component pause, read from the small
run view, and skips the full run read until a save raises the revision (broker task
paused-restore-skip). Runs no longer listed as paused are dropped, the set is capped at 10,000,
and a restart costs one read per run. A component pause is never remembered: while its component
is off the visit returns before reading, and it is restored on the first visit once the
component is back. Only that outcome is kept, never access, permission or tool state. A visit
whose paused-run step takes 100 ms or more logs `Loop paused-run pass` with the account,
the paused count and `restore_ms`.

Paused rows still count as scheduler work, so an account holding them is visited even when idle.
Giving component pauses their own index status would let such accounts go idle (not planned yet).

## Next steps

- **Turn the read switch on:** Planned. Set `scheduler.dispatch_work_source` to `table` once
  `missed` stays 0 for every kind over a tester load level and a day on development.
- **Remove the old reads:** In progress (broker task dispatch-work-table-1, step 3). This drops
  `scheduler_has_work`, `dispatch_work_pending` and the per-process scan check, once the table has
  decided for a week with `table_misses` at 0.
- **Not planned yet:** approval-waiting runs due at their expiry instead of now. Automatic
  approval reacts to settings stored in other databases, which these transactions don't see.

## Access

The table decides at most *whether* the scheduler visits an account. Claims, chat access, tool
policy, approvals and model checks are read during the visit and at claim, as before. A missing
row costs at most the fallback visit interval (`scheduler.idle_full_visit_seconds`). A stray row
costs an extra visit.
