---
status: living
summary: Log levels per target (`config/system/logging.json`), development-only lines, loop dispatch diagnostics, standard-error output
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
| `webagent_access` | warn | Access API and billing problems | keep |
| `webagent_administration`, `webagent_administration_host` | warn | Host approval and production-release notices, administrator watch, dependency and test checks (debug) | keep |
| `webagent_notifications` | warn | Mail outbox, notification relay and retention problems | keep |
| `webagent_abilities`, `webagent_extensions`, `webagent_files`, `webagent_manager`, `webagent_models`, `webagent_system`, `webagent_system_host`, `webagent_webapp`, `webagent_host_core` | warn | Each module's own deferred or failed work | keep |
| `feedback` | info | One line per feedback attempt (user id, kind, outcome) | keep |
| `webagent_storage` | error (not listed) | Database transactions held open too long (below) | keep |

The `warn` level is quiet while the app is healthy: those lines describe failures and deferrals.
For a production release set the three development rows to `warn`, and check that
`diagnostics.held_transaction_backtraces` in `config/storage/storage-settings.json` is false
(it is a tracing switch with a cost on every pool acquire; see below).

## Loop diagnostics in `config/engine/loop-runtime.json`

These live settings are read again on every scheduler pass, so a change applies without a
restart. They only log, and never change what the loop does.

- **`diagnostics.dispatch_wait_warn_ms`** (default 10,000; 0 = off; at most 60,000). For each
  account, the scheduler awaits five dispatch steps in turn: `account_gate`,
  `acknowledge_loop_commands`, `followup_tick`, `drain_message_queues` and `scheduler_runs`.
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
