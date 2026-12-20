---
status: wip
summary: The per-account dispatch_work table (one plain row per piece of scheduler work, kept in the same transaction by triggers); release 1 writes and compares it, the read switch and removal of the old reads are in progress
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
- **Nothing decides from it yet.** On every pass, for each account it opens, the loop compares the
  plain read with the table, kind by kind, in one statement. The comparison runs before the
  account gate is taken, for visited and skipped accounts alike. `scheduler.dispatch_work_compare`
  in `config/engine/loop-runtime.json` (default true, read live every pass) set to false skips
  that read entirely. A disagreement is counted in the loop
  counters row under `dispatch_work.table` (`missed` and `extra` by kind, `followup_idle_ledgers`,
  `compares`, `errors`). It also logs one warning per account per minute at most (`docs/logging.md`).
- **Follow-up ledgers:** the plain read counts any ledger, but the table counts only a ledger with
  work. So an idle ledger is counted as `followup_idle_ledgers`, not as a miss. A ledger the
  follow-up tick found work in, with no table row, is counted as `missed.followup`.

## Next steps

- **Read switch:** In progress (broker task dispatch-work-table-1, step 2). The visit decision
  uses `EXISTS(dispatch_work WHERE due_at <= now)`, behind a live setting that can switch back to
  the plain read. The old read keeps running on fallback visits and in the test cross-check.
  - Prerequisite: `missed` stays 0 for every kind over a tester load level and a day on
    development.
- **Remove the old reads:** In progress (broker task dispatch-work-table-1, step 3). This drops
  `scheduler_has_work`, `dispatch_work_pending` and the per-process scan check, once step 2 has run
  a week with `missed` at 0.
- **Not planned yet:** approval-waiting runs due at their expiry instead of now. Automatic
  approval reacts to settings stored in other databases, which these transactions don't see.

## Access

The table decides at most *whether* the scheduler visits an account. Claims, chat access, tool
policy, approvals and model checks are read during the visit and at claim, as before. A missing
row costs at most the fallback visit interval (`scheduler.idle_full_visit_seconds`). A stray row
costs an extra visit.
