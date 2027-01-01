---
status: living (maintained by codebase_admin skill)
summary: Server capacity limits and how to choose values
covers: build-service/config.py, build-service/scheduler-defaults.json, build-service/resource_control.py, config/engine/loop-runtime.json, config/access/policy.json, config/storage/storage-settings.json, config/browser/browser-limits.json, src/api/system/capacity.rs, crates/modules/access/src/run_limits.rs, crates/modules/storage/src/pool.rs, crates/modules/storage/host/src/requester_quota.rs, crates/modules/engine/src/runtime/config.rs
---

# Capacity: how the server's processors, memory and run limits are shared

This page explains what limits how much work one WebAgent server can do, every setting that
controls it, how to choose values for a different server, and how to measure the maximum number
of active users. It is operator documentation: it says nothing about accounts' commercial terms.

Labels: **read** means taken from the code or configuration; **measured** means taken on the
development server on the date given. Anything else is guidance, not a measurement.

## 1. The design in one page

The app runs as a few containers on one machine. Each has a job and its own limits:

| Process | What it does | What limits it |
| --- | --- | --- |
| **API** (`webagent-dev-v3`) | Every page, request and message admission. The tool worker (the isolated Rust process that runs approved low-level tools: file tools, commands, terminals, previews, session Git) lives in this container too, unless the worker container below is switched on. Each request is small, but it is the part people feel. | Processor weight (highest), optional processor cap, memory, task limit. |
| **Worker** (`webagent-dev-v3-worker`, off by default) | The tool worker in its own container (`scheduler.worker_container`, section 2.1): users' commands and terminals then use its memory, not the API's. | Processor weight (below the loops), optional cap, memory, task limit. Commands run one at a time per loop process, so its memory need is about (loops + 1) × the per-command limit (measured 2026-11-24: one 200 MB command added 210 MiB; eight at once from one loop still peaked at one). |
| **Agent loops** (`webagent-dev-v3-loop`) | Runs the agents: context, model calls, tool calls, recovery. The container runs `scheduler.loops` loop processes under a small supervisor; accounts are split between them. | Each loop process can use about **one processor thread** (its run steps share one in-process lock), so N loops use up to about N threads. Also the run ceiling and per-agent caps below. |
| **Browser** (`webagent-dev-v3-browser`) | The private Chromium browsers agents use. | Processor weight, optional cap, memory, task limit, and the browser limits (how many run at once). |
| **Build jobs** (the broker's compiles and tests) | Building and testing new releases. | They run only on processor time the app leaves idle (`builds.cpu_weight: "idle"`, the default), plus the broker's own build budget (`cpu_budget_millis`, `cargo_build_jobs`, `test_threads`). |
| **Shared databases** | SQLite: one `app.db` for the installation, one file for all accounts and their sign-ins, and one database per account for its chats. | Writes to one database happen one at a time; the number of account databases held open per process is capped. |
| **Model providers** | The outside services that answer model calls. | Their own rate limits and latency, which no setting here changes. With real models this, not the processors, is usually the first limit. |

**Processor sharing is by weight, not by reservation.** A weight only matters when the processors
are all busy: then each container gets processor time in proportion to its weight. When the
machine is not full, any container may use any idle processor. So the API, which has the highest
weight, keeps answering quickly while the loops or a build are busy, and the loops can use every
idle thread when nothing else wants it. Hard processor caps are optional and off by default,
because a cap leaves processors idle while a capped container waits.

Weights compete between neighbours in the Linux control-group tree. The app containers sit side by
side in `system.slice` (with other system services at the normal weight 100); build jobs run in
`webagent.slice/webagent-build.slice/webagent-build-<instance>.slice`, and the build weight is set
on all three of those, so builds compete with `system.slice` as a whole at a low weight.

Measured on the tester copy of the app, 2026-11-24 (one loop process; each command touched 200 MB
and kept one thread busy for 15 s): commands from different chats run one at a time per loop
process (8 at once took 8 × 16 s); with the worker in the API container the API's memory rose by
about 210 MiB per command and never by more than one command; with the worker container switched
on, the same command raised the worker container from 4 to 211 MiB while the API stayed at
119–157 MiB.

Measured on the development server, 2026-11-24 (12 threads; one loop process; the probe was
`/health/ready`, which ran four database queries then in the API, timed 40 times 0.2 s apart; the load
was 12 shell loops spinning inside the loop container for 15 s; other build work was running on the
server at the same time, so the numbers are noisy):

| | Before: hard caps (API 4, loop 4, browser 2 processors), no weights | After: weights 400 / 100 / 100, no caps |
| --- | --- | --- |
| Processors the loop used while spinning alone | 4.00 (held at its cap) | 11.17 |
| API idle: median / 90th percentile | 1.4 ms / 1.8 ms | 1.6 ms / 4.1 ms (later 2.8 / 5.3 and 3.1 / 8.9 as other work rose) |
| API while the loop uses all 12 threads | 2.8 ms / 18.5 ms | 12.7 ms / 17.6 ms |
| API while the loop uses 11 threads | — | 4.8 ms / 10.1 ms |
| API while the loop uses 10 threads | — | 3.7 ms / 6.9 ms |
| All 12 threads, API weight raised to 10000 | — | 12.0 ms / 17.9 ms |

What this shows:

- Without the cap, idle processors are used: the loop went from 4 to 11 processors.
- **A weight decides the share of processor time, not how fast a waking request gets a
  processor.** When every thread is busy, an API request waits for running work's time slice at
  each step, whatever its weight (10000 did no better than 400). Keeping one or two threads free
  keeps the API close to its idle times.
- Build jobs therefore do not rely on a weight: by default they run as "idle" work, which the
  kernel schedules only on processor time nothing else wants (`builds.cpu_weight`, section 2.1).
  On an otherwise idle machine a build still uses every thread it is given and takes its normal time.
- So size the busy work to leave room: the loop processes use about one thread each, so keep
  `scheduler.loops` at most C − 2; the build budget already leaves one thread (`cpu_budget_millis`
  defaults to C − 1 cores). If something in the loop container can use every thread (many agent
  commands at once, for example), set `loop.cpu_cap` to C − 2: a cap that only bites when the
  machine is nearly full.

## 2. Every capacity setting

Moved to its own page: [2. Every capacity setting](capacity/every-capacity-setting.md).

## 3. Choosing values for a server with C processor threads and M GB of memory

Moved to its own page: [3. Choosing values for a server with C processor threads and M GB of memory](capacity/choosing-values-for-a-server-with.md).

## 4. Validating the maximum number of active users

This section gives the **method**, and the measured delayed-model results of 11-27 on the test
machine ("Results, delayed model" below). The instant-model table is still to be filled in.

**Run queue ceiling.** `scheduler.max_unresolved_runs` (default 200) caps an account's *live*
runs: queued, running, or waiting for an approval, a gate or an external job. Stopped, paused
and recovery runs wait for the user and do not count, so old abandoned runs cannot lock an
account out of new chats ("Run queue is full"). Message admission and the follow-up queue both
count the whole account, from the run index, decrypting only parked runs' records, whose index
row does not show their status (`Repository::live_run_count`, broker task
`run-lookup-active-window`).

**Definitions.** A *run in progress* is an agent run queued, running or waiting for a tool. An
*active user* is someone who sends messages and reads replies in a given period. The server's
limit is how many runs it can keep in progress at once without people's waits growing, so active
users are derived from runs in progress.

**Tools in the repository:**

- the `loadtest` model provider (`config/models/providers/loadtest.json`,
  `crates/modules/models/src/transport/loadtest.rs`): the server answers model calls itself. A
  message's lines program it: `TOOL <name> <json>` makes a tool call, `REPLY <text>` sets the
  answer, `THINK <ms>` waits before each turn (up to 60 s) to stand in for model latency. Nothing
  leaves the server;
- the authenticated app API (sessions and messages) to send load and read replies;
- the broker's `performance_work` tool for fixed benchmarks and processor profiles;
- the control-group files of each container (`cpu.stat`, `memory.current`, `pids.current`) for
  processor, memory and task use.

The load driver that sends many sessions' messages at once and records timings is not in this
repository yet; until it is, any script that uses the app API as above works.

**Steps (on a copy of the app, never on a server people are using):**

1. **Idle cost.** With nothing running, record each container's processor use over 10 minutes and
   the statements per second. Targets: each under 1 % of a core and under 50 statements a second.
2. **Throughput per loop (instant model).** With `loadtest-echo` and no `THINK`, send runs from
   many sessions as fast as they are accepted. Record completed runs a minute, the loop's
   processor use (expect about one thread per loop) and the API's request times. Repeat for
   loops = 1, 2, 4.
3. **Runs in progress at once (delayed model).** With `THINK` set to a realistic model time (for
   example 5–20 s) and a few tool calls per run, raise the number of concurrent runs in steps
   until runs start to queue (a run waits before its first model turn) or the API's request time
   leaves its idle range. That number is the most runs in progress at once.
4. **Check the other limits** while doing step 3: memory of each container, task counts, open
   databases, browser queue, and the API's 90th percentile request time.
5. **Record** for each step: date, release, machine (C, M), every setting in section 2, the number
   of loops, completed runs a minute, most runs in progress without queueing, the API's median and
   90th percentile, and the peak memory and tasks of each container.
6. **Derive active users.** Measure, on real use, the fraction of the time an active user has a run
   in progress (their *duty fraction*). Then active users ≈ most runs in progress ÷ duty fraction.
   Real model providers' rate limits apply on top and must be checked separately.

**Results (not yet measured):**

| Machine | Loops | Settings | Runs a minute (instant) | Most runs in progress | API p50 / p90 | Duty fraction | Active users |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Development, 12 threads, 31 GB | — | — | not yet measured | not yet measured | not yet measured | not yet measured | not yet measured |
| Small cloud, 2 threads, 4 GB | — | — | not yet measured | not yet measured | not yet measured | not yet measured | not yet measured |

**Results, delayed model (measured 11-27 on the test machine).** All numbers are **measured**
unless marked *estimate*. Shares of processor time come from `perf` samples of one loop process.

- **Test conditions:**
  - Test machine ("sidekick"): Intel i7-10710U, 6 cores / 12 threads, 15.7 GB. It runs an isolated
    copy of the app (its own data) and the load generator (at most 0.11 core).
  - Load: `loadtest` model with a 10 s model wait per call, about 4-5 model calls and some tool
    calls per run.
  - Each simulated user thinks 2 x its previous run's time before sending again (closed loop), so
    the offered load falls when runs get slower.
  - Each level: a 60 s ramp and a 300 s hold. Pass rule: start p90 at most 5 s, and completed runs
    within 10 % of the offered load.
  - API task limit 2,048 in every level. Loop container task limit max(1024, 512 x loops), so
    2,048 at 4 loops and 3,072 at 6.
  - Storage pools: as shipped up to 250 users, 384x4 at 300 users, 512x4 at 350 users and above.
  - The 11-28 levels above 400 users: 800 test accounts, API task limit 3,072, storage pools
    768x4 at 4 loops and 1,024x4 at 6.
- **Core-s per run:** the loop container's processor time over the hold ÷ runs completed.

| Release | Loops | Users | Runs a minute | Start p90 | Pass | Loop cores | API cores | Loop core-s per run |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| before the catalog fix (2e6e67ed) | 4 | 200 | 82.6-82.8 | 16.0-18.0 s | no | 3.30-3.37 | 0.78-0.79 | 2.40-2.45 |
| after (20fc4d05) | 4 | 200 | 120.8 | 0.55 s | yes | 2.02 | 0.72 | 1.00 |
| after (20fc4d05) | 4 | 250 | 149.2 | 1.02 s | yes | 2.67 | 0.90 | 1.07 |
| after (20fc4d05) | 4 | 300 | 160.4 | 1.57 s | yes | 3.26 | 1.10 | 1.22 |
| after (0d5d0396) | 4 | 200 | 121.0 | 0.56 s | yes | 1.97 | 0.74 | 0.98 |
| after (0d5d0396) | 4 | 400 | 157.6 | 15.46 s | no | 3.94 | 1.61 | 1.50 |
| after (0d5d0396) | 6 | 350 | 192.8 | 0.67 s | yes | 3.93 | 1.36 | 1.22 |
| after (0d5d0396) | 6 | 375 | 195.0 | 1.85 s | yes | 4.57 | 1.58 | 1.41 |
| after (0d5d0396) | 6 | 400 | 200.4 | 6.79 s | no (narrowly) | 4.53 | 1.63 | 1.35 |
| slot indexes (0d6a5585) | 4 | 200 | 121.6 | 0.53 s | yes | 1.38 | 0.58 | 0.68 |
| slot indexes (0d6a5585) | 4 | 400 | 222.2 | 2.53 s | yes | 3.24 | 1.25 | 0.88 |
| slot indexes + S2 (716c724) | 4 | 450 | 231.6 | 6.15 s | no (narrowly) | 3.37 | 1.40 | 0.87 |
| slot indexes + S2 (fac7e58) | 4 | 500 | 204.2 | 22.6 s | no | 3.49 | 1.70 | 1.03 |
| slot indexes + S2 (716c724) | 6 | 500 | 277.6 | 1.64 s | yes | 4.38 | 1.70 | 0.95 |
| slot indexes + S2 (716c724) | 6 | 550 | 278.6 | 6.15 s | no (narrowly) | 4.61 | 1.85 | 0.99 |

- **The releases:**
  - The "catalog fix" (commit 20fc4d05) stopped the run step from copying the whole tool-schema
    list once per tool name. That copying was about 40 % of a loop's processor time.
  - 0d5d0396 adds one installed-tool read per run step and one live-version computation per
    source check. At 200 users it measured -2 % core-s per run, within run-to-run noise.
  - 0d6a5585 (measured 11-28) adds three indexes to the run-slot table, which keeps every
    released slot. Seven run-path statements had read that table whole (6-7 ms each at 86,843
    rows): the slot reconcile at each run end, each claim's place in line and each admission's
    next sequence number. Loop core-s per run fell about 30 % at 200 users and 40 % at 400.
  - fac7e58 and 716c724 add the "Statement reduction S2" changes on top of the indexes (fewer
    statements per access check). The levels above 400 users ran on those two releases; each
    row names its release.
- **Before the catalog fix,** this machine's 4-loop maximum was **150 users**, with a plateau of
  about 82.6 runs a minute. The 150-user figure is *read*, from the 11-27 series of the session
  "Loop lock work" on 2d7e742b (150 users: 84.4 runs a minute).
- **Maximum users that passed:** before the slot indexes, 300 at 4 loops and 375 at 6 loops.
  After them, **400 at 4 loops** (450 failed narrowly) and **500 at 6 loops** (550 failed
  narrowly; completed runs level off at about 278 a minute).
- **Core-s per run rises with load:** 0.98-1.00 at 200 users, 1.07 at 250, 1.22 at 300-350,
  1.35-1.50 at 375-400.

**What limits each configuration (measured):**
- **4 loops: the loops' own processor time.** Before the slot indexes, at 400 users the four
  loops used 3.94 cores, about one core each, which is one loop's ceiling. Completed runs stayed
  at about 158-160 a minute from 300 to 400 users. After the indexes, 400 users used 3.24 cores
  and passed. At 450-500 users the loops used 0.84-0.87 core each and the host's 1-minute load
  was 10.8-13.6, so the loops and the rest of the machine both run close to full.
- **6 loops: the whole 12-thread test machine.** At 375-400 users the host's 1-minute load
  reached 13-14.5 on 12 threads. The loops (4.5 cores), the API (1.6 cores), the generator and
  the system share it. After the indexes the same holds at 550 users: load 15.8, with the loops at
  0.77 core each, below one loop's one-core ceiling.
- **Not the task limits.** Peaks: API 1,356 of 2,048 tasks; loop container 1,460 of 3,072 at
  6 loops and 1,318 of 2,048 at 4 loops. On 11-28 (550 users): API 1,789 and loop 1,968, both
  of 3,072. Account-database pools: no waiting and no wait timeouts
  in the counters.
- **Other machines:** with more processor threads, more loops would raise the ceiling until the
  next limit (*estimate*, not measured).

## 4a. The loop's shared-database writer: what a crash can lose

Each agent-loop process queues its usage-ledger writes (one per model call, plus each run's usage
flush) for one writer task on its own connection to `app.db`, instead of writing them inside the
loop's process-wide lock. The writer commits what is queued in one transaction at most every
`scheduler.writer_interval_ms` (default 50 ms, at most `writer_batch` records), and a stopping loop
drains it for up to 5 s. Settings: `scheduler.writer_queue`, `writer_interval_ms` and `writer_batch`
in `config/engine/loop-runtime.json`. A full queue makes the run step wait; nothing is dropped.

- **Lost in a crash:** only the records still queued, about one interval of work. Their model
  turns are missing from the daily counts (`usage_daily`), so usage is under-counted by that much.
- **What repairs it:** the usage feed (`usage_turns`, owner and agent totals) is repaired at the
  run's next flush, which adds the difference from the run record's own totals in the account
  database (the durable source). The daily turn counts are not repaired. A flush also happens when a
  run's model changes (failover, a mode or composer change), charging the earlier model's tokens
  to it; after a loop restart the first switch is not split. Before the Plus tier bills
  from `usage_daily`, add a reconcile from the run records' totals.
- **Also queued (R2):** the requester-slot reconcile after a run finishes (one per drain, after
  that drain's records; a crash before it leaves the slot to the next reconcile, so the next
  admission waits a little longer, never less) and the approval-expiry due row of an account visit
  (written again on the next visit if lost). Either one that fails 5 times in a row is logged and
  skipped, so it cannot hold the writer; the usage records themselves are retried until `app.db`
  takes them.
- **Limits stay safe:** the daily-limit check adds the process's queued turns. Another loop
  process's turns are seen after its next drain, so a requester on several loops can pass a daily
  limit by at most one model call per loop, as calls already in flight could before.

### The writer of catalog calls

Every process that opens the app's state has a second, separate writer on its own connection to
`app.db`, for the [records of Model catalog calls](model-usage.md#one-record-per-model-catalog-call).
A call only puts its row in memory, so it never waits for the database. The writer commits the
waiting rows at most every 250 ms, up to 1,000 at a time, and tries again (at most 5 s apart) while
the database is locked or fails. It also deletes old rows. The limits are constants in
`crates/modules/usage/src/catalog_calls.rs`.

- **Full queue:** at 100,000 waiting rows new ones are dropped, counted and logged as an error.
- **Stopping:** a process that ends normally writes what is waiting for at most 5 s. A killed process
  loses the rows of about the last 250 ms and of the calls still going.

### The connection to billing

Only while `socket_path` in `config/access/billing.json` names a billing program ([billing.md](billing.md)): the API
process keeps one connection to it, with at most 32 requests open in each direction (links use at most 16
of them, prices at most 12). Every 5 s it reads the newest recorded call and the oldest waiting tier change by index.
Model calls never wait for it; each reads at most one more row while billing charges. Without a path the only
work is a look at the settings file's date each second.

## 4b. When run slots are recounted (admission-lock R5)

A full recount (`reconcile_requester_slots`, every account changed since the last one) runs once
when a process is ready (no longer after a fixed minute: the open-account-database cap bounds what it
and the start-up scans open together), then every `scheduler.slot_reconcile_seconds`, after each
finished run (the loop's writer, section 4a) and before a reservation is refused (then it counts
again; only that second refusal is final and raises the owner's alert). A reservation below every
limit does not walk the accounts: it waits only for the start-up recount and, in its own
transaction before counting, takes back the set-aside slot of every run resumed since (paused,
stopped, parked or in recovery, now going again).

- **Resumed runs (R6, reserve before reopen):** every path that makes a stopped, paused, parked,
  failed or in-recovery run go again (resume, recovery decisions, a restored engine component,
  start-up recovery, a parked approval ended) first takes its slot back in `app.db`, without the
  limit check, and only then saves the run as going. The database's write lock orders that with
  every count in any process, so an admission after it counts the run. If the slot write fails the
  run is not reopened and that path's own retry applies; if the run is then not saved, the next
  recount sets the slot aside again.
- **Freed slots** (finished runs) can stay counted until the next recount: stricter only, and a
  refusal recounts first, so no request is refused because of it.
- **What can still be under-counted:** an open run with no slot row at all is counted at the latest
  one interval later (default 30 s). Every admission path reserves its slot in `app.db` before the
  account transaction that writes the run commits, so this needs a lost or restored `app.db`, a
  process stalled for more than 600 s between those two commits (the left-behind sweep frees the
  slot first), or a run from before slots existed. A failed run that is resumed takes its slot back
  at its claim or at the next recount.
- **Counters:** `GET /api/v3/admin/system/admission` reports `reconcile_pass` (count, time),
  `retake_check` (time), `refusal_passes` and the rest of the admission counters.

## 5. More than one machine

Worker machines (a second machine taking browser work, commands, voice or local models, and
possibly loops) are planned and not built. Today everything above runs on one machine.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
