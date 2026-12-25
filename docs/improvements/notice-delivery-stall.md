---
status: open
summary: Legacy backlog. A background notice stalled the loop dispatcher; mitigated, root cause not yet named.
---

# Background notice delivery held the loop dispatcher

## 1. A staged notice held `followup_tick` for minutes

- **Status:** mitigated, root cause not yet named. Guard (task `notice-delivery-bound`):
  `deliver_notices` gives each conversation 10 s (`NOTICE_DELIVERY_LIMIT`); a delivery that
  takes longer is dropped for that pass (its transaction rolls back), the notices stay staged
  and a warning names the session. Fix-and-locate (task `held-write-watch`, section 2): a
  database transaction left open is now logged with its statements, and one no code can end is
  rolled back. Approval cards are no longer cancelled by settings changes (1c89355, 053f21e).
- **Category:** bug, availability
- **Symptom:** release `7dd338a` (task `site-answer-wakes`) staged a `request_site` notice in
  the chat owner's store (`background_notice:{sid}:site:{request_id}`, source `tool`, the same
  fields as a finished background call's notice without `call_id`/`run_id`) and sent a
  `Background` wake. From then on the loop's dispatcher waited on `followup_tick` for account
  `admin` ("Loop dispatch step still waiting", up to 180 s), the watchdog reported "Loop
  dispatcher has stopped progressing", and the loop exited for a supervised restart at
  15:19 UTC (exit 70). After the restart the same step waited again from 15:21:54. The notice
  was never delivered (no `receipt:background_notice:site:*`). Deleting the notice record at
  about 15:24:30 ended the wait at 15:24:54 without another restart. While it waited, no work
  started for that account.
- **Code path:** `scheduler_tick` (`crates/modules/chat/host/followup_queue.rs`) first calls
  `deliver_notices` (`crates/modules/chat/host/session_messaging.rs`), which groups notices by
  session, opens the session's agent store and admits one steer message through
  `prepare_followup`, all inside the account gate the scheduler holds.
- **Not known:** which await held. Candidates: something in `prepare_followup` waiting on the
  account gate or a database slot the scheduler already holds; a notice record without
  `call_id`/`run_id`; the session's state after the run that called `request_site` ended.
- **Read 2026-12-11 (not proven):** no re-entry of the account gate on this path. The likely
  wait is `followup_submit` (`crates/modules/chat/host/storage/followup_queue.rs` ~134), which
  takes the agent store's `context_gate` write lock and then a SQLite write transaction with no
  bound. The second wait ended exactly 180 s after it began (15:21:54 to 15:24:54), so the
  deletion at about 15:24:30 may not be what ended it. The loop logs for the window were
  rotated before they were read.
- **Evidence capture (task `notice-delivery-trace`):** each delivery step (read session, open
  agent store, prepare message, read last run, write to the chat queue) that takes 2 s or more
  logs "Background notice delivery step was slow" with the step and `waited_ms`; a deferral
  logs the step it was in and saves a `notice_deferral:{at}:{session}` document (step,
  waited_ms, limit_ms), which survives the loop container being replaced at a release.
- **Reproduction attempts on development, 2026-12-11 (not reproduced):** with the 10 s guard
  and step timing live. (1) Chat A of the default agent waiting on a `save_site` approval
  while chat B's background `file_list` (`_execution_mode: background`, enabled for the test
  with the tool's execution mode `model`) finished: the notice reached B in about 5 s. (2) The
  same, with an agent settings change fired as B's background call started, which revoked A's
  waiting approval ("Specific action authorization changed") as the panel's Allow did in the
  incident: delivered normally. Neither logged a slow step or a deferral. Remaining
  differences from the incident: the record was written by the API process, not the engine;
  it had no `call_id`/`run_id`/`hint`; and it went to the chat that had itself just called
  `request_site`. The sidekick tester looked unusable; section 2 shows it was itself holding
  the same kind of lock.
- **Workaround removed (task `person-requests-continue`):** the Allow site answer was sent as the
  user's message for a while (task `site-answer-message`); it stages a notice again, as every
  answered request does, with the 10 s guard and the open-transaction watch of section 2 in place.

## 2. A write transaction left open on the admin database (sidekick tester, 2026-12-11)

- **Finding:** the tester's "not a database" errors were the catch-all wording for errors that
  are *not* database errors (`crates/host-core/src/error.rs`), not damage: all 809 database
  files passed `quick_check`. The real fault: from about 18:14 UTC loop process 0 held SQLite's
  write lock (`WAL_WRITE_LOCK`, from `/proc/locks`) on `user_data/admin/admin.db` for over four
  hours with every thread idle, so every other write to the account failed with "database is
  locked" (new chats returned 500, the API's notification relay acknowledgement failed every
  6 s). It began on the first start of a newly installed release (`d193aee`), which also ran the
  one-time model-record move (the Load Test agent lost its model) and hit thread-limit errors
  (`os error 11`) while opening 800 account databases. Two chats' background `file_list`
  calls at 18:13 and 18:14 never got their result notices and were the first writes to notice
  the lock. Restarting the loop released it.
- **How this explains section 1:** a delivery that must write to an account database waits on
  such a lock (`followup_submit`'s write transaction), and before the 10 s guard the dispatcher
  waited with it.
- **Ruled out:** a cancelled `BEGIN` or `COMMIT` (sqlx 0.8.6 rolls back an unacknowledged
  `BEGIN` and ignores the rollback after an unacknowledged `COMMIT`), a half-read row stream (the
  code has no `fetch` streams), the one-time chat-table rebuild (every tester account already
  has it), file damage.
- **Not reproduced:** 12 attempts on the tester after the restart (the two-chat recipe, six more
  pairs, four under a 90-task loop limit forcing thread-limit errors), with SQL statement logging
  (`TESTER_RUST_LOG`, `work/tester-app/tester.py` on the T480). The first-start conditions are
  the remaining difference.
- **Fix-and-locate (task `held-write-watch`):** `crates/modules/storage/src/held_writes.rs`
  watches every pool connection through SQLite's statement trace. A transaction open 60 s or
  more is logged once (`Database transaction held open too long`) with its database and the SQL
  it ran; a connection returned to its pool still inside a transaction is closed, rolling it
  back (`Database connection returned to its pool inside a transaction`). See
  `docs/logging.md`, "Held database transactions". The next occurrence either clears itself or
  names the statements, and so the code.
- **Reproduced (12-12 01:38 UTC):** the tester's data was rebuilt on release `313945a4`
  (11-30) with 300 seeded accounts, kept as a copy (`*.replay-313945a4` beside the tester data),
  then release `a685a63` (the watch) was started on it. That first start logged 249 thread-limit
  errors (`os error 11`: account recovery, queue drains, the usage writer). 30 s later the seed's
  admin check chat completed, and 140 ms after its reply a transaction on
  `user_data/admin/admin.db` began and never ended. The watch logged it after 87 s:
  `statements=2`, `kept=BEGIN | UPDATE docs SET key=key WHERE key=?`. Loop process 0 held the
  write lock; all its SQLite worker threads and tokio threads were idle, so the code that owned
  the transaction was parked between its first `UPDATE` and its next statement, never woken and
  never dropped. API writes for the account failed with "database is locked" again. A plain
  restart on the same data followed by the same admin chat did not reproduce it: the first start
  with thread-limit errors is the trigger. More than 20 call sites run that `UPDATE` first, and
  every one of them runs more SQL right after it, so the statements alone do not name the code.
- **Locate (task `held-write-backtrace`):** with `diagnostics.held_transaction_backtraces` on in
  `config/storage/storage-settings.json`, each connection keeps the backtrace of the code that
  took it from its pool, and the held-transaction line names it (`taken_by`, see
  `docs/logging.md`). Next: replay the copy with it on and fix the code it names.
- **Possible follow-ups if a stall recurs without a held transaction:**
  1. Deliver notices outside the dispatcher's exclusive hold of the process-wide gate
     (`crates/gate`, taken in `crates/modules/engine/src/runtime/scheduler.rs` around
     `followup_tick`): a background task taking the gate's shared mode and the account's stripe,
     as a typed message does (`message_admission.rs`). Today one slow delivery holds every
     account for up to 10 s per pass. It does not help when the wait is a database lock.
  2. A time limit on `followup_submit`'s `context_gate` wait and write transaction, so the wait
     ends at the step that holds it rather than at the whole delivery.

Back to the [improvements list](README.md).
