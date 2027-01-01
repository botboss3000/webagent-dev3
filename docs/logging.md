---
status: living
summary: Log levels per target (`config/system/logging.json`), development-only lines, loop dispatch diagnostics, the loop gate's two lines, a model step's read-only windows and step hold counters, standard-error output
covers: src/logging.rs, config/system/logging.json, config/engine/loop-runtime.json, crates/modules/storage/src/held_writes.rs, crates/modules/engine/src/runtime/scheduler.rs, crates/modules/engine/src/runtime/lane.rs, crates/modules/engine/src/runtime/step_counters.rs, crates/modules/engine/src/runtime/watchdog.rs, crates/modules/engine/src/runtime/dispatch_timing.rs, crates/modules/engine/src/supervisor.rs, crates/gate/src/lib.rs
---

# Logging

What the app writes to its container logs, how each kind of line is switched on and off, and
which lines are meant only for development. Read the logs with
`docker logs webagent-dev-v3` (API) and `docker logs webagent-dev-v3-loop` (agent loop).

## How levels are set

The API and agent-loop processes log through one `tracing` subscriber set up in `src/app.rs`
from `src/logging.rs`. When a process starts it reads the live file
`config/system/logging.json` (listed in `live-files.json`):

- `levels` maps a log target to `off`, `error`, `warn`, `info`, `debug` or `trace`. A target is
  a Rust crate (`webagent_chat`) or module path (`webagent_engine::runtime::cache_estimate`), or
  an explicit `target:` name (`feedback`). The most specific target wins.
- A target not listed logs **errors only**.
- `RUST_LOG`, when set in the container, is applied after the file and wins. The containers set
  none today.
- The file is read once at start: a change takes effect at the next restart of that container.
- An unreadable or invalid file (unknown level, odd target name, wrong `schema_version`) falls
  back to the copy shipped in the release binary and logs one error saying so.

Before 2026-12-11 the levels were fixed in `src/app.rs`, and only `webagent_v3` and
`webagent_engine` had levels above error. Warnings from every other module (chat, access,
notifications, administration and the rest) were dropped. The shipped file now sets those
modules to `warn`.

The tool worker (`--tool-worker`) starts without this subscriber, so its `tracing` lines are not
written; what it reports goes to standard error (below). The engine side services (models,
context, capability and assets services in the loop container) do not use `tracing`.

## Targets and what they log

| Target | Shipped level | What it logs | Production |
| --- | --- | --- | --- |
| `webagent_v3` | info | Start-up (open-file limit, local inference warm-up, API ready), resumed runs, released run slots, account and storage warnings | keep |
| `webagent_engine` | warn | Why a run was stopped, refused, paused or deferred; recovery, scheduler, background tasks, usage writer, watchdog, supervisor | keep |
| `webagent_engine::runtime::cache_estimate` | info | One line per model call with cache statistics, time between calls, context reorders | development: set to `warn` |
| `webagent_engine::runtime::keep_alive` | info | One line per experimental cache keep-alive ping | development: set to `warn` |
| `webagent_engine::runtime::dispatch_timing` | info | One line per account per scheduler pass with each dispatch step's duration (below) | development: set to `warn` |
| `webagent_chat` | warn | Session storage, message admission, follow-up queue, main chat, session naming and messaging | keep |
| `webagent_access` | warn | Access API problems | keep |
| `webagent_accounts` | warn | Index entries without an account, old rows or notification devices whose removal waits, and a guest creation whose detail could not be kept | keep |
| `webagent_accounts_host` | info | The move of the accounts to their own file (rows and seconds), accounts files that were set aside, unknown records that would stop the move, and before the move, once per start of the web program, a count of the records it could not open and the result of a trial copy in memory (`docs/account-databases.md`) | keep |
| `webagent_administration`, `webagent_administration_host` | warn | Host approval and production-release notices, administrator watch, dependency and test checks (debug) | keep |
| `webagent_notifications` | warn | Mail outbox, notification relay and retention problems | keep |
| `webagent_outside_agents_host` | warn | Outside agents: why an app's registration was refused (the kind of fault and a number of addresses, never the addresses or a name), sign-in requests that failed here, and work of an ended connection that is not stopped yet | keep |
| `webagent_push` | warn | Push notifications: every push service answer outside 200-299 and unreachable push services (device id, service and status only, never an address), unsupported push services (host name once), a new-device mail held back by a sending cap, and a new notification key | keep |
| `webagent_abilities`, `webagent_extensions`, `webagent_files`, `webagent_manager`, `webagent_models`, `webagent_system`, `webagent_system_host`, `webagent_webapp`, `webagent_host_core` | warn | Each module's own deferred or failed work | keep |
| `feedback` | info | One line per feedback attempt (user id, kind, outcome) | keep |
| `webagent_store_host::deleted_cleanup` | info | About once a day and at each loop start, one line per account with the number and size of the Main Notes copies long-deleted chats left; a line when copies are erased or brought back (`docs/storage-limits.md`). The rest of `webagent_store_host` is not listed (errors only) | keep |
| `webagent_storage` | error (not listed) | Database transactions held open too long (below) | keep |

The `warn` level is quiet while the app is healthy: those lines describe failures and deferrals.
For a production release set the three development rows to `warn`, and check that
`diagnostics.held_transaction_backtraces` in `config/storage/storage-settings.json` is false
(it is a tracing switch with a cost on every pool acquire; see below).

## Loop diagnostics in `config/engine/loop-runtime.json`

These live settings are read again on every scheduler pass, so a change applies without a
restart. They only log, and never change what the loop does.

- **`diagnostics.dispatch_wait_warn_ms`** (default 10,000; 0 = off; at most 60,000). For each
  account, the scheduler awaits up to seven dispatch steps in turn: `dispatch_work`,
  `dispatch_table` (the `dispatch_work` table comparison, `docs/dispatch-work.md`),
  `account_gate`, `acknowledge_loop_commands`, `followup_tick`, `drain_message_queues` and
  `scheduler_runs`. An account the `dispatch_work` read finds idle logs only that step (see
  below).
  Each time a step has waited another threshold, the loop logs `Loop dispatch step still waiting`
  with the step, the account and the time waited so far (target
  `webagent_engine::runtime::dispatch_timing`, level warn). The step keeps waiting. The
  watchdog (`docs/recovery-policy.md`) still restarts a loop stalled for 180 s. Keep this on in
  production: it is silent unless a step is slow.
- **`diagnostics.held_write_warn_ms`** (default 0 = off; at most 60,000). The loop warns about
  `Account database write transaction held long` for each account-database write transaction
  that held its lock at least this long, naming the function. Timing costs two clock reads per
  transaction, so it stays off unless something is being investigated.

The per-pass timing line (`Loop dispatch pass`, with `total_ms` and `steps`) is controlled only
by its target's level in `config/system/logging.json`. When that target is below info, no clock
is read.

### Accounts with no dispatch work skip the loop gate

Released in commit c44f9696 (broker task p1-dispatch-skip).

After an account is opened and before the loop's process-wide gate is taken, the scheduler
makes one fresh read of plain columns and key names, on every pass (`dispatch_work`; nothing
from it is kept between passes, and it decides nothing about access, permissions or tools).
The account has work when any of these holds:

- a run is queued, paused (component restore), waiting for approval or parked (`run_index`);
- a loop command is unacknowledged (`loop_commands`);
- a session has queued messages (a `message_queued:` marker), or this process has not yet
  scanned the account's sessions for queues older than markers;
- a follow-up ledger (`followup_queue:`) or a staged background notice (`background_notice:`)
  exists. Ledgers are kept after their entries finish, so an account that ever had one is
  always visited;
- this process has not stored the account's approval expiry as none (after a restart, or while
  an expiry is set).

A failed read counts as work. An account with none of these is not gated, runs none of the steps
and offers no candidates; its `Loop dispatch pass` line lists only `dispatch_work`. Claims, their
order (by the level of the agent owner's plan, then in turn over requesters; `docs/capacity.md` 2.2) and every claim check are unchanged.

The run statuses in this read and in the walk's run read come from one list
(`scheduler_statuses!` in the engine repository), and the key prefixes are the writers' own
constants (`message_queued:`, `webagent_chat::followup::LEDGER_PREFIX`,
`session_messaging::NOTICE_PREFIX`), so the read and the walk cannot drift apart.

Two kinds are counted conservatively:

- **Any follow-up ledger keeps its account visited on every pass.** Ledgers are kept after
  their entries finish, and whether one is idle (and any review deadline) is stored only inside
  its encrypted value, which this read does not open.
- **The approval expiry is process-local.** Whether the expiry is settled comes from what this
  loop process last stored, so after a restart every account is visited once before it can be
  skipped. Approval-waiting runs themselves are work on every pass by status.

**Fallback full visit** (`scheduler.idle_full_visit_seconds` in `config/engine/loop-runtime.json`,
default 60, 0 = never, at most 3,600, read live on every pass). An account the read finds idle
is still visited in full, under the gate, once its last full visit in this loop process is that
old. Only the time of each account's last full visit is kept; every full visit refreshes it
(also one made because the read found work), and accounts no longer in the pass's account list
are dropped from it. An account first seen by the
process gets a last visit spread over the interval by a hash of its id, so accounts that appear
together do not all fall due in the same pass. If such a visit finds work the read said was
absent (a loop command acknowledged, a staged notice or a follow-up ledger that is not idle, a
queued message, or a run to act on), the loop logs one warning, `Dispatch fallback visit found
work the plain read missed or that arrived since`, naming the kinds, and counts it in the loop
counters row under `dispatch_work` (`fallback_visits`, and `fallback_misses` by kind:
`loop_commands`, `followups`, `messages`, `runs`). When `scheduler.dispatch_work_source` is
`table` and the table decided the account was idle, the same warning (with `by_table`) counts
under `table_misses` instead, and `table_read_fallbacks` counts accounts where the table gave no
answer and the plain read decided (default `plain_read`: both stay 0). The same row's `dispatch_work.table` holds the comparison with the
`dispatch_work` table (`docs/dispatch-work.md`): `missed` and `extra` by kind, and the count of idle
follow-up ledgers. A disagreement logs `dispatch_work table disagrees with the plain read (or work
was written between them)` at most once a minute per account. A miss can be a false alarm: work written
between the read and the walk is counted too, so a low count is expected and is not by itself a
defect; a kind that keeps counting is. The counters are per process and start at zero when it
starts; each process's last values are also kept in `dispatch_work_totals` (Capacity answer
`storage_in_force.dispatch_work_totals`, 30 days) so they can be summed across restarts.

Planned follow-up: one plain `dispatch_work` table in each account database, written by every
writer of account work in the same transaction as the work (with a due time for time-based
work), would replace these separate checks with a single read.

For tests, `DISPATCH_CROSS_CHECK` (off in production) walks every account in full even when the
read finds it idle, and records whether the walk found work (a loop command, a staged notice, a
follow-up ledger that is not idle, a queued message, or a run to act on); a walk that finds work
after an idle verdict is a mismatch.

## Held database transactions

`crates/modules/storage/src/held_writes.rs` watches every connection of the application, account
and agent databases (`pool::connect_pool`) through SQLite's statement trace. Always on; it logs
only on a fault, at error level:

- `Database transaction held open too long`: checked every 30 s in each process; a transaction
  open 60 s or more is logged once with `database` (its last three path parts), `open_ms`,
  `statements` (how many it ran) and `kept` (the first four and the latest four, SQL text with
  `?` placeholders, never bound values). Use `kept` to find the code that opened it.
- `Database connection returned to its pool inside a transaction; closing it to roll back`: a
  connection whose transaction no code can end any more (for example one begun with a raw
  `BEGIN` on a pooled connection) is closed instead of reused, which rolls the transaction back
  and frees the database's write lock; same fields.

Both lines also carry `taken_by`, empty unless `diagnostics.held_transaction_backtraces` is true
in `config/storage/storage-settings.json` (off by default; on since 2026-12-13 while the loop
gate stall of that day is traced; read at process start). When it is on,
each connection keeps a backtrace of the code that last took it from its pool (or opened it), and
`taken_by` lists that backtrace's `webagent_*` functions, innermost first, joined by ` <- `.
That names the function that began the transaction even when `kept` matches many call sites (for
example `UPDATE docs SET key=key WHERE key=?`, which most writers run first). It costs one
backtrace capture per pool acquire, so turn it on only while tracing a held transaction. Release
binaries keep their symbol table (`strip = "none"` in `Cargo.toml`); without it the names are
missing.

Unlike `diagnostics.held_write_warn_ms` above, which logs a write transaction after it ends,
these catch a transaction that never ends (docs/improvements/notice-delivery-stall.md).

## Watchdog and supervisor lines

`webagent_engine::runtime::watchdog` warns `Loop dispatcher has stopped progressing` after 120 s
with the stage name and exits at 180 s (`Loop dispatcher stalled; exiting for supervised
restart`). The supervisor logs `Loop exited; restarting`. Stage `command_validation` covers
`acknowledge_loop_commands`, `followup_tick` and `drain_message_queues`; the dispatch-wait warning
above names which one.

Both watchdog lines also carry `gate`: every exclusive hold of the loop's process-wide gate open at
that moment (`webagent_gate::open_holds`), as `held <file>:<line> <seconds>s` for the holder and
`waiting <file>:<line> <seconds>s` for each code site queued behind it, joined by ` | ` (`none`
when nobody holds or waits). The holder's line is the call site that took the gate, so a stall
names the code that kept it. Call sites only, no content.

## The loop gate: run steps wait in their own line

Released with broker task gate-step-turn.

Each loop process has one process-wide gate (`webagent_gate::Gate`, one holder at a time). Two
kinds of caller take it:

- **Run work** takes it with `lock_step`: the run step's holds in `runtime/run.rs`, tool calls
  and batches (`tools/dispatch.rs`, `runtime/batch.rs`, `runtime/background.rs`), the media lane
  (`runtime/lane.rs`), the resume of a cut-off call (`runtime/resume.rs`) and the interrupt note
  after a run task ends with an error (`runtime/scheduler.rs`).
- **The scheduler pass and recovery** take it with `lock`: the pass's shutoff and pause read,
  each account visit, each claim, the restore sweep and recovery's per-account turn and writes
  (`runtime/scheduler.rs`, `runtime/recovery.rs`). Recovery makes its build polls (broker socket
  calls, up to 3 s) before taking the gate and applies one only when the run, re-read under the
  gate, still waits on the same job of the same task; detached build follows take the gate only
  around their writes; claim waits (which may resend an edit) are still polled under it. The
  release of gone loops' run places is one database statement and takes no gate. Everything
  outside the engine (API routes, chat host, manager) also uses `lock`.

Run steps first wait in a line of their own, first come first served, and only the first step
in that line waits for the gate itself; it leaves the line as soon as the gate is granted. So a
scheduler visit or claim waits for the current hold and at most one step's hold, however many
steps are queued, and steps still go one at a time in arrival order. Neither side can starve:
each scheduler hold lets the waiting step go next. What every holder does and checks under the
gate is the same as before; only the order in which waiters are granted changed.

`gate_sites` counts a step's wait from the moment it asked, time in the steps' line included, so
its figures stay comparable with releases before this one.

### Steps of different accounts side by side

Released with broker task account-locks-r1, shipped switched off. With
`scheduler.step_parallelism` above 1 (`config/engine/loop-runtime.json`, `docs/capacity.md`),
`lock_step` takes the gate in shared mode, so steps of different accounts run at the same time
in one loop process. Each step is called with the chat's owner (the account whose database the
run lives in) and the run's requester (`requester_user_id`, the owner when absent), and waits,
in this order, for: the owner's own step line (64 lines, chosen like the stripes), one of the
`step_parallelism` permits, the gate in shared mode, and the stripes of the owner and the
requester (low index first, each once). It keeps all of them until the hold ends. So two steps
for one account, as owner or as requester, never overlap: the requester's stripe keeps one
person's repeat protection of tool calls (kept in the requester's database) and use counts in
order across the chats of different owners. That protection reads the requester's ledger before
it writes (`prepare_with` in `crates/store-host/src/actions_ledger.rs`): the "consecutive" window
takes its key from the latest recorded action and the "seconds" window from the previous slot's
match, so two calls checked at the same time could each miss the other. Today's three protected
tools (`source_remote_commit`, `source_publish`, `commit_and_push`) all use "forever", whose key
comes from the call's own arguments only, with no earlier read; two such calls meet at the same
key in the ledger's write, so they were never exposed. Test
`runtime_tests::account_lock_tests` checks both read-first windows with their own rules. Message admissions take the gate shared and then
their stripes, the same order; the scheduler pass, recovery and every other `lock` caller still
take the gate exclusively and keep every step out. Nothing about access, permissions, approvals
or tool availability is kept from one step to the next: every step reads them afresh, as before.
At 1, the default, nothing changes: every step holds the gate exclusively as above, and the run
is not read to find its requester.

While steps run side by side their holds overlap: the summed hold time in `gate_sites` can exceed
the clock time, and the watchdog's line starts with "N held side by side". The loop row's
`gate_steps` counts the microseconds side-by-side steps waited for the line, a permit, the gate
and the stripes, and the most permits in use at once (`permits_high`); all stay 0 at 1.

### Read-only windows in a model step

Released with broker task run-step-hold. A model step does not hold the gate through its whole
preparation. It takes the gate at the top and keeps it for everything that writes the run or
decides on it: reading the run, the generation and status check, steering, the model choice,
live access and the model grant, shutoff, the step's access inputs, the workflow policy, the
early saves, context loading, and the run limits with the daily usage check. Between those it
lets the gate go for read-only windows (`release_window` in `runtime/run.rs`):

- the source fence and the asset key (before the run limits);
- tool schemas and gating, capability guidance and the skill guidance read with its retries;
- the provider profile, guidance, gate controls, and the compaction, cache-warmth and tool-output
  settings. This window starts already at the tool reads when the skill sync has nothing to write
  (broker task run-step-hold-2): the sync state is read without the gate, and only a step that
  changes it takes the gate back, reads it again and writes it under the gate;
- the tool-result dedup and capability preparation, after the retained-result restore (which
  decides tool access and stays under the gate): dedup computes on the step's copy of the run,
  and its save, when it changed the run, follows the regain;
- a vision model's images;
- the provider request, from the lineage read on; the gate is then not taken back until the
  dispatch block.

Nothing is written in a window. Before the next write the step takes the gate back (`regain`)
and reads the run's counter: when anything wrote the run meanwhile, the step writes nothing and
starts again from the top, reading everything afresh. After two such restarts in a row the step
keeps the gate through its whole preparation. The step's call fields and its context receipt
are one save (before run-step-hold-2, two saves in a row). Context projection (Main Notes and
task list views, history rows) stays under the gate: it writes. A pause found inside a window takes the gate back
first in the same way. Access inputs read in a window are never trusted by themselves: the
dispatch block re-reads access, grants, visibility, loaded state, mode, chat choice, workflow
policy and the source fence under the gate and rebuilds or restarts on any change, as it always
did; tool calls are decided again when they run. The other process's writers (API, releases)
never took this gate, so the windows make those reads no less fresh. Nothing is kept from one
step to the next. The ability catalog is loaded once per step, just before the gate is taken.

### Step hold counters

The `steps` snapshot in the loop counters row (shown by the Capacity answer under
`storage_in_force.loops[i].counters.steps`) carries `hold`: for the gate hold at the top of each
run step (`execute_run_inner`), how often each part of the step's preparation ended and the
microseconds it took, plus `holds`, the holds timed. The parts, in the order a model step passes
them: `run_read`, `checks`, `policy` (both phases), then for model steps `preparation`, `tools`,
`skill_read`, `guidance`, `settings`, `projection`, `assembly`, `compaction`, `record` and
`provider_request`. A hold that ends early (a compaction wait, or a tool step, which hands the
gate on to the tool's own admission) stops counting there, so the parts sum to at most the
`gate_sites` hold of that call site; the rest is the tool steps' admission and the early ends.
The parts count only time under the gate; time a part spent in a read-only window is under
`hold.free.<part>`, and the wait to take the gate back is in neither. The `steps` snapshot also
counts `step_restarts` (a window found its run written) and `steps_held_through` (a step kept
the gate after two restarts). It also carries `run_save` (long chats stage 0): `save` (whole run saves),
`claim_write` (a claim's write of the run it takes) and `metadata_unseal` (unsealing the stored run record
inside a save), each `{count, us}`. Counters only: plain atomics, read by no decision.

In debug and test builds only, a task that already holds the gate and asks for it again
(`lock`, `lock_step` or `shared`) panics with both call sites instead of hanging; a hold counts
for the task that took it until it is dropped, and a dropped wait leaves no mark. Release builds
keep nothing for this (broker task account-locks-prep). The check works per task, so it cannot
tell a second take from two futures polled in one task (`tokio::join!`, a pinned future polled
with a timeout) where one holds the gate and the other only waits for it; tests that hold the
gate while another call waits for it hold it in a task of their own.

## Standard error, outside the level settings

These files print straight to standard error with `eprintln!`. No level setting controls them:

- tool worker: `crates/modules/worker/src/{runner,launch,terminal}.rs`
- live catalogs: `crates/modules/abilities/src/{catalog,live}.rs`,
  `crates/modules/configuration/src/{catalog,live}.rs`, `crates/modules/engine/src/components.rs`
- root: `src/main.rs`, `src/abilities.rs`, `src/accounts.rs`, `src/optimization.rs`,
  `src/engine/tools/mod.rs`, `crates/modules/engine/src/runtime/run.rs`,
  `crates/modules/administration/host/src/find_log.rs`
- ability plugins: `abilities/Web/web_search/plugin/lib.rs`,
  `abilities/Administrator/diagnostics/plugin/lib.rs`,
  `abilities/Core/agent_management/plugin/lib.rs`

Moving them onto `tracing` targets would bring them under `config/system/logging.json`; that
has not been done.

## Background notice delivery

`deliver_notices` (`crates/modules/chat/host/session_messaging.rs`) gives each conversation
10 s per dispatcher pass. A step that takes 2 s or more warns "Background notice delivery step
was slow" (`step`, `waited_ms`, `session`); a delivery past the limit warns "Background notice
deferred" with the step it was in and keeps a `notice_deferral:{at}:{session}` document, since
container logs are lost when a release replaces the loop container.
