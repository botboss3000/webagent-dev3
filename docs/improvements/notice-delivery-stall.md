# Background notice delivery held the loop dispatcher

## 1. A staged notice held `followup_tick` for minutes

- **Status:** guard done (task `notice-delivery-bound`): `deliver_notices` gives each
  conversation 10 s (`NOTICE_DELIVERY_LIMIT`); a delivery that takes longer is dropped for that
  pass (its transaction rolls back), the notices stay staged and a warning names the session,
  so one notice can no longer hold the account's dispatcher. Root cause still open.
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
  `request_site`. The sidekick tester could not be used (its storage reports "not a
  database" since before this test); its Load Test agent had also lost its model and was
  restored.
- **Next:** reproduce on the sidekick tester with a hand-staged notice of the same shape on an
  idle chat, with a per-await timing trace in `deliver_notices`; add a bound so one notice can
  never hold the dispatcher (time-box delivery per pass and defer).
- **Workaround in place:** the Allow site answer no longer stages a notice; it is sent as the
  user's message (task `site-answer-message`).

Back to the [improvements list](README.md).
