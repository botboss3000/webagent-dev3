---
title: "5. When the app restarts"
status: living
summary: "5. When the app restarts, a part of Recovery policy"
index: false
covers: crates/modules/engine/src/runtime/recovery.rs
---

# 5. When the app restarts

Part of [Recovery policy](../recovery-policy.md).

The app runs as an API process and a separate agent-loop process (`webagent-dev-v3` and
`webagent-dev-v3-loop`), sharing the same databases.

**Who owns a run.** The loop claims a queued run with a 90-second lease (`RUN_LEASE_SECONDS` in the
engine repository), renewed every 5 seconds. A run saved by a process whose lease has expired is
refused, so two processes never advance the same run. Renewal reads the run record to check its
generation, status and lease epoch (a plain read that takes no writer lock), then makes one `UPDATE`
of the run index matched on owner, lease epoch and `running`. It runs on its own one-connection pool to the user's
database that waits up to the lease length for the writer lock, so other runs of the same user
holding long write transactions delay a renewal instead of failing it. The lease stays in the
user's database because the write fences elsewhere check it inside their own transactions; moving
it to a separate file is tracked in issue #299. A renewal that finds the run no longer owned stops
it at once. A renewal that fails is logged and retried; the run stops only once no renewal has
succeeded for 80 seconds (`lease_lost` in `runtime/scheduler.rs`), so a busy database no longer
cuts off tool calls in flight and turns their results into unknown outcomes.

**Planned restart (deploy or update).** The loop stops taking new work, records that the restart
was planned, and waits up to `scheduler.drain_timeout_seconds` = 180 for running runs to pause
between steps ("Paused for app update; resumes automatically"). Runs still going after that are
cancelled and recovered at startup as below.

**Startup.** Before the loop reports ready it restores the global shutoff state (a missing record
counts as shutoff on), then recovers every unfinished run. It reads the account's runs by
status (paused at startup, running and waiting on an external job) with no window, so old
stopped runs never hide one that needs taking back (`recovery.rs`, broker task
`run-lookup-active-window`):

| Run was | After restart |
| --- | --- |
| Queued | Stays queued and runs when its retry wait has passed |
| Running, between steps or mid model call | Queued again; the interrupted model call is simply sent again |
| Running a read | The read is reset and the run queued |
| Running a write | Queued; the outcome comes from the tool worker or is settled as unknown (section 4) |
| Waiting for a build (`waiting_external`) | Follows its build job again |
| Paused because the restart interrupted context preparation (within 24 h) | Queued again, "Recovered after interruption" |
| Paused because the payer's plan or balance refuses catalog models | Still waits: the first pass after the start continues it once they may run again, within 24 hours of the pause ([model-assignment.md](../model-assignment/the-owner-s-catalog-switch.md#a-run-that-waits)) |
| Waiting for approval | Stays waiting. An approval past `tools.approval_expiry_seconds` = 86400 counts as denied; a changed authorization stops the run; in Auto mode a plain approval is queued |
| Stopped, paused, failed, completed, cancelled | Unchanged |

Any run that would be queued is stopped instead when automatic startup resume is off (the
administrator setting `boot_orphan_resume`, on by default, stored in the database: "Automatic
startup resume is disabled; explicit resume required"), the shutoff is on, the model is no longer
authorized, or its chat no longer exists.

**A build finish with no broker reply.** When `build_work` `finish` fails in transport (the
broker socket closed, or the broker was stopped or restarting, for example during a broker
install), the run cannot know whether the broker received it. It never sends `finish` again:
it records the call as `waiting_external` with `no_reply: true` and follows the task by ID. If
the broker then shows the task still open with no job for that finish, the call's result is
`not_submitted` with: "The broker was unreachable or restarting and never answered this finish;
no job was created and nothing was built. Wait a minute, then finish again with the same
expected_inputs_sha256." That result carries no list of earlier release attempts (they are
unrelated to this finish). There is no automatic retry. A finish that did get a broker reply
and still created no job keeps the older text, "Nothing new was built", with those attempts
listed. Code: `crates/modules/engine/src/runtime/run.rs` (the transport-error branch) and
`not_submitted_reason` in `crates/modules/engine/src/runtime/recovery.rs`.

While running, the loop repeats this check every `scheduler.recovery_interval_ms` = 10000 for runs
marked running that no process is executing: a running run is taken back only when its lease has
lapsed (the owning loop renews it every 5 s for 90 s) or its lease owner is not a live loop member.
Start-up recovery takes back every running run of the loop's own accounts except one leased to a
live loop of another index. A run whose processing errors three times on the same
turn pauses with "Paused after 3 failed attempts".

**An access check that cannot be read.** When an access check fails because its records cannot be
read (a busy or failing database), that is neither a permission nor a refusal: nothing runs on it,
and nothing is ended as "Access changed". Only an answer that access is gone, a missing account or
agent included, does that. What happens instead (#442, #605):

| Check | When it cannot be read |
| --- | --- |
| At the start of a step, right before a model call or a single-call summary, after such a call (the reply is kept) | Repeated every 2 seconds, 5 times in all; then the run stops with the database text above and the Resume button. A model call that was not sent because of it does not count as one of the step's attempts (unless that cannot be saved either) |
| When an approved call starts | The approval stays and the step starts again, with the check above |
| Before a tool call | Repeated the same way; then the call is not run and the agent is told that access could not be checked; an approval given for this call is used up |
| After a restart, for a waiting approval card, before a background call starts or its result is delivered | Left as it is for the next pass |
| Before one block of a block summary | That summary fails with the database text and the run pauses |
| At start-up, for a run paused in the middle of a model call | It stays paused, with the Resume button |
| While a background call runs | The call ends once access has been unreadable for 10 seconds |

**Unexpected hangs.** Each loop process writes its row in `loop_members` (`app.db`) every 2
seconds. Its watchdog warns after 120 seconds without progress and exits after 180 seconds so that
Docker restarts it. Before that, each per-account dispatch step that has waited longer than
`diagnostics.dispatch_wait_warn_ms` (10 s by default) logs a warning naming the step and the
account, and keeps waiting ([logging.md](../logging.md)). `/health/ready` and the loop container's health check fail unless every loop
`0..n` has a serving row (written once its start-up recovery is done) younger than 10 seconds
and all live rows agree on `n`.

While no loop is serving, the API process applies the same rule every 10 seconds and, after 30
seconds without a live loop, writes one stall notice to every chat with a running run: "Stalled —
The agent loop is not responding", with the action to wait for the restart. The
notice uses the engine's own chat row (`notice:<run>`, `status: "stalled"`): a run that later
pauses has it replaced by the pause notice, a run that settles removes it, and the sweep deletes
the stall notice it wrote as soon as a loop serves again (by its exact bytes, so a pause notice
written in the meantime is kept), so no stale notice survives a recovery. An open chat page
(and the embedded chat) learns of either deletion at its next run-progress read (within 3 seconds
while a run is busy, 15 seconds otherwise): it names the notice cards it holds and the answer's
`removed_notices` lists the deleted ones, which leave the page at once and its saved copy at the
next open. A loop that starts but
never reports a serving row also keeps the stall notice until its recovery finishes. `src/api/loop_stall.rs` holds the sweep; a restart or drain shorter than the
30-second grace writes nothing.

**Several loop processes.** Loop `k` of `n` (`V3_LOOP_INDEX`, `V3_LOOPS`)
serves only the accounts whose id hashes to it (`webagent_engine::partition`; the administrator is
always loop 0, with board notes and the local model warm-up). It keeps its own lock
(`loop-k.lock`), wake socket (`dispatch-wake-k.sock`) and restart mark (`restart-cause-k.json`);
loop 0 keeps the single-loop names. A loop does not start while a live loop of another index runs
with a different `n`, and stops when one appears.

`scheduler.loops` in `config/engine/loop-runtime.json` (1 to 16, absent means 1; the shipped file sets 2) sets `n`. It is
read when the loop container starts: with `n` above 1 its program supervises `n` loop processes of
itself, forwards a stop (SIGTERM) to each and waits for their drains, restarts a loop that exits
on its own (or cannot be started) after 1, 2, 4 and 8 seconds, and exits (Docker then restarts the container) after a
loop's fifth exit within a minute of starting. To change `n`, edit the setting and restart the
loop container; to go back to one loop, remove the setting (a release without it rejects the
file while it is there) and restart. The server-wide run ceiling `scheduler.max_active_runs` and
the administrator's reserved runs are counted over every loop in `running_runs` (`app.db`). Host-level recovery of unhealthy
containers is described in `docs/boot-supervisor.md`.

**Background work after a restart.**

| Work | After restart |
| --- | --- |
| Context summary in progress | Marked failed ("Background summary interrupted by a restart"); the next trigger plans a new one. A summary that fails on the chat's model is retried on the Compaction model |
| Keep-alive pings | Their records survive; pings resume within 30 seconds and are sent about 2 minutes before a cache would expire, never after it has expired |
| Session naming | A failed call follows its pinned plan's backup policy (same-model retries, then Models-page backups); blank titles and failed jobs are retried with its own limits (`config/configuration/prompts/session_naming.json`: `attempts_per_job` = 3, `recovery_retry_delay_seconds` = 60, `max_job_attempts` = 3); after that the "New:" title stays |
| Queued follow-up messages | Re-checked on every pass. After a failed or cancelled run the queue holds ("Previous run stopped or failed; resume the queue when ready") |
| Bridge calls waiting in the queue | Dropped; the waiting run fails over as in sections 1 and 2 |
| Broker builds and claim waits | Followed again |

**Settings files after a restart.** A live settings file that becomes invalid keeps serving its
last good version, but only in memory: after a restart there is no last good copy, so the invalid
file is rejected. For `config/engine/loop-runtime.json` this means the loop logs "Live runtime
configuration rejected" and runs nothing until the file is fixed.

**Power loss.** The databases use SQLite write-ahead logging with full sync, and the shutoff marker
and key files are synced to disk. There is no special handling for a settings file left empty by
a power loss; it is treated as invalid as above.
