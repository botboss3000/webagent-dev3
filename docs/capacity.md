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
| **Shared databases** | SQLite: one `app.db` for the installation and one database per account. | Writes to one database happen one at a time; the number of account databases held open per process is capped. |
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
`/health/ready`, which runs four database queries in the API, timed 40 times 0.2 s apart; the load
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

"Restart" below means what must happen before a change takes effect.

### 2.1 Containers: processor weight, optional cap, memory, tasks

File: the installed broker configuration `/etc/webagent/<instance>/build-service.json`
(root-owned), section `scheduler.container_capacity`. Defaults are in
`build-service/scheduler-defaults.json`; a role or key you leave out keeps its default. The broker
refuses to start with a value outside its range (the broker's README, "App container capacity",
has the same table).

| Key | Default | Range | What it does |
| --- | --- | --- | --- |
| `api.cpu_weight` | 400 | 1–10000 | API's share when processors are contended. 100 is normal. |
| `loop.cpu_weight` | 100 | 1–10000 | Agent loops' share. |
| `browser.cpu_weight` | 100 | 1–10000 | Browser container's share. |
| `worker.cpu_weight` | 50 | 1–10000 | Worker container's share (when switched on): below the loops, so a user's command never slows chat, above builds. |
| `<role>.cpu_cap` | `null` (no cap) | `null` or 1 to the number of processor threads | A hard limit in processors (may be fractional, such as 1.5). The loop's cap, if set, is raised to loops + 1 so every loop process and its helpers fit. |
| `api.memory_bytes` | 2 GiB | 512 MiB to host memory | Memory limit. |
| `loop.memory_bytes` | 8 GiB | 1 GiB to host memory | Memory limit for all loop processes together. |
| `browser.memory_bytes` | 3 GiB | 1 GiB to host memory | Memory limit for all browsers together. |
| `worker.memory_bytes` | 2 GiB | 512 MiB to host memory | Memory limit for all commands, terminals and previews together (worker container only). |
| `<role>.pids_limit` | API and loop `null` (= `api_pids_limit`, 1024 on development); browser and worker 1024 | `null` or 256–65536 | Task (process and thread) limit. The loop's is raised to 512 per loop process. |
| `worker_container` (in `scheduler`, not in `container_capacity`) | `false` | `true`/`false` | Runs the tool worker in its own container `<api>-worker` from the next release. It takes effect only once the host has the worker network `webagent-worker` and its firewall script (broker README, "Worker container"); until then releases keep the worker inside the API container. |
| `builds.io_weight` | 1 | `null` or 1–10000 | Disk weight of all build jobs together (systemd `IOWeight` on the build slices). The broker switches the kernel's iocost controller on for the disk under the state root (off by default; the NVMe `none` scheduler ignores weights without it), so builds get the disk time the app leaves. `null` leaves disk sharing as the host has it. Measured 11-27: disk "fully stalled" pressure while building fell to 0.6 % on average. |
| `builds.cpu_weight` | `"idle"` | `"idle"` or 1–10000 | Priority of all build jobs together. `"idle"` is systemd's `CPUWeight=idle` (the control group's `cpu.idle` flag): build jobs get a processor only when nothing else wants it, so an app request never waits behind a compile. A number makes it an ordinary weight instead (20 was the earlier default). |

A default memory value larger than a small machine's memory shrinks to that machine's memory; a
value you set yourself is checked instead. Each container keeps the swap allowance it already had.
Nothing here changes the containers' isolation: user, mounts, network, read-only file system and
dropped privileges stay as they are.

How weights become Docker values: Docker takes "CPU shares", and its runtime (runc 1.3 or later)
converts shares to the control-group weight (1024 shares = weight 100). The broker converts your
weight to the shares that produce it. Check the result in
`/sys/fs/cgroup/system.slice/docker-<container id>.scope/cpu.weight`.

**How to change it, and what restarts:**

1. Change the installed file through Host Admin (`buildctl host request file_write` with the
   whole file, only that section changed; never a hand edit with sudo). `host_revert` of that
   request is its undo.
2. Restart the broker while it is idle (Host Admin `unit_restart` of
   `webagent-build-<instance>.service`; `buildctl status` shows `busy`).
3. At start the broker updates the running app containers live with `docker update`: no container
   restart, no rebuild, nobody is signed out. Its log prints `Container capacity <role>: updated`.
   Every later start of an app container by the broker (release, browser sync, rollback, restore)
   applies the same values, and releases create new containers with them.
4. One exception: a processor cap added back after a cap was removed live waits for the next
   release (Docker keeps a live-removed cap removed across restarts; the log says so).
5. The build priority (`builds.cpu_weight`) is set when the broker next admits a build. Check it
   in `/sys/fs/cgroup/webagent.slice/cpu.idle` (1 for `"idle"`) or `cpu.weight` (a number).
6. **A broker install writes the defaults it knows into the installed file.** So a default that a
   later release changes does not apply on a server that was installed before it: the installed
   file then holds the old value explicitly. Change the value in the installed file instead. On
   the development server `builds.cpu_weight` was such a case: the installed file said `20` until
   2026-11-24, when it was set to `"idle"` (Host Admin request `41ee9b0b`; measured afterwards:
   `cpu.idle` 1, the next build in its normal time, API `/health/ready` 1.3–1.8 ms median during
   it against 1.6 ms idle).

### 2.2 Agent loops and runs

| Setting | File and key | Default | What it does | Restart |
| --- | --- | --- | --- | --- |
| Number of loops | `config/engine/loop-runtime.json`, `scheduler.loops` (absent = 1) | 1 | Loop processes in the loop container; each uses up to about one processor thread. 1–16. | Read when the loop container starts: `docker restart webagent-dev-v3-loop` or the next release. For more than 3 loops run a release, which also raises the loop container's processor and task limits. |
| Run ceiling | same file, `scheduler.max_active_runs` | 10 | Agent runs executing at once on the whole server, across all loops. 1–64. The settings pages refuse a value below a level's own limit (`max_active_runs`, `owner_limits.runs_at_once`, `owner_limits.agent_users_at_once` in `config/access/policy.json`, Administrator excepted). When a hand edit or a release brings one, the app starts all the same and uses each such level limit lowered to the run ceiling, never raised; each start writes an error to the log and files an entry in the issue tracker (feature "Run limits") with the values. The file keeps its values: a save of the access policy leaves each lowered one as the file has it, unless the save changes it. A save of the level itself writes the values shown, so it can lower one for good. Every value replaced this way is logged as a warning with the level, the old and the new value. | Read when the loop process starts; compared with the levels on every read. |
| Background workers | same file, `scheduler.max_background_workers` | 4 | Background tasks (detached tool calls, follow-ups) at once, per loop process. | Loop start. |
| Media requests | same file, `scheduler.max_media_requests` | 8 | Media (voice, images) requests at once. | Loop start. |
| Steps side by side | same file, `scheduler.step_parallelism` (absent = 1) | 1 | Run steps of different accounts each loop process runs at the same time under the loop gate (`docs/logging.md`, "Steps of different accounts side by side"). 1 runs every step on its own. Each step holds a database connection while it runs, so keep it well below the app database pool. 1–16. | Loop start. |
| Slot recount interval | same file, `scheduler.slot_reconcile_seconds` (absent = 30) | 30 | Seconds between the periodic full recounts of run slots in each API and loop process (section 4b). 5–3600. | Read live before each wait. |
| Administrator reserve | `config/access/policy.json`, `run_limits.reserved_admin_runs` | 1 | Run slots ordinary accounts cannot take, so an administrator can always start a run. | Read live. |
| Queue order by plan | the account ladder `tier_order` in `config/access/policy.json` (no setting of its own); `run_limits.free_max_wait_seconds` (120) | Administrator, Plus, Free, guest-owned | Queued runs start by the level of their agent owner's plan (`run_limits::queue_level`: an administrator's own run on an administrator's agent 0, a tier above Free 1, Free 2, below Free 3; anyone else's run on an administrator's agent, its visitors and members, stands at Free's 2, behind Plus, by the user's decision of 2026-12-23), lowest first, and inside a level the requesters take turns (`scheduler::level_order`). A Free or guest-owned run that has waited `free_max_wait_seconds` counts as Plus's level, behind the administrator's, so nobody waits for ever. The level is stored on the run's slot (`requester_run_slots.queue_level`) each time the slot is taken (a new run, or a resume taking it back): a plan change, or an edit of `tier_order`, applies to a queued run from its next slot take. `plus_reserved_runs` stays 0, so no place is held empty. **Limit:** each loop process orders only the runs of the accounts it serves; when the server's run ceiling is reached, a loop holding only lower-level runs can take a freed place before another loop's better-level run. The way to make the order strict across loops is a check in the claim transaction that refuses a run while going runs plus waiting better-level runs fill the ceiling; its price is that a better-level run held back for its own reason (its requester's or owner's runs at once, the agent's people at once) would keep a place empty. Worth it only with more than two loops under a full ceiling. | Read at each pass; levels at each slot take. |
| Per-agent cap | built in (`RunLimits::agent_cap`, `crates/modules/access/src/run_limits.rs`); not a setting | half the run ceiling, at least 2 (5 with a ceiling of 10) | Active runs one agent may have at once for non-administrators. There is no agent-wide daily turn total; per-person daily turns come from capability levels. | Follows the run ceiling. |
| Command budgets | same file, `run_limits.concurrent_commands_per_run` (2), `concurrent_commands_per_user` (4), `command_cpu_seconds_per_run` (3600), `command_cpu_seconds_per_user_day` (14400) | as shown | How many shell commands run at once and how much processor time they may use. | Read live. |
| Open account databases | `config/storage/storage-settings.json`, `user_database_pools.max_connected` | 384 shipped (64 when the key is absent) | Per-account databases holding open connections at once in each process (each connection is a thread). It is a hard bound: a request that finds every slot in use runs one eviction pass (an idle database chosen at random gives way: least-recently-used made 300 users on 256 slots evict exactly the account needed next), then waits first-come; another pass runs only when an account's last open handle closes. A database with an open handle (for example a chat's live view) keeps its slot. At least 8. | Read at process start: the next release. |
| Connections per account | same file, `user_database_pools.max_connections` | 4 shipped (2 when the key is absent) | Connections one per-account database may hold. Account threads ≈ `max_connected` × this. 1–8; use at least 2 (with 1 a request needing a second connection on its own account stalls). Measured 2026-11-27: 4 gave about 70 % more runs a minute than 2 at 200 users. The administrator's and the agent databases keep a fixed 4. | Process start. |
| Idle account lifetime | same file, `user_database_pools.idle_seconds` | 5 | Seconds before an idle per-account connection closes (the administrator's and agent databases: a fixed 5). 1–60. | Process start. |
| Connect wait | same file, `user_database_pools.connect_wait_ms` | 5000 | How long a request waits for a free account-database slot before it is refused with a retryable 503 (`Retry-After: 2`). Only refusals that wrote nothing (no free slot, a pool timeout, no thread) are 503; a database that stays locked in the middle of a request stays a 500. 0–10000. | Process start. |
| Runtime blocking threads | same file, `process.max_blocking_threads` | 256 | Threads the runtime may add for blocking work; each is one task against the limit. 8–256. | Process start. |
| Browser limits | `config/browser/browser-limits.json`: `max_running_per_app` (5), `max_running_per_user` (4), `idle_seconds` (180), `queued_idle_seconds` (30), `max_wait_seconds` (600); also `min_extension_version` (0.2.0), the oldest Browser Extension that may take actions | as shown | Private browsers running at once, per server and per user, and how fast idle ones close while others wait. | Read live for each new browser. |

The storage values each running process actually uses (read at its start, so they can differ
from the file until the next release) and each process's container task limit are in
`storage_in_force` of the administrator's `GET /api/v3/admin/system/capacity`: `api` for the
answering API process, `loops` for each agent-loop process as it recorded them at its start. Each also carries `counters` since its start: `evictions`, `released`, `reopens`, slots `open`, requests `waiting` now and `wait_timeouts` (503s); the loops report theirs every 10 s. `counters.kept_copies` also has `run_hits`, `run_misses` and `run_stale` (run records only), and `counters.run_input` the run-input save and read costs (long chats stage 0, counters only): `saves_first`, `saves_proven` (stored rows proven by a kept copy), `saves_unproven` (rows read again), `save_rows_us`, `rows_appended`, `rows_replaced` (rows rewritten inside the history, such as by compaction or deduplication), `saves_with_edits`, `rows_deleted`, `manifest_items_max` (longest per-row hash list written), `full_reads`, `full_read_rows` and `full_read_us`. The save counts cover saves that reached their record, while `save_rows_us` (and the loops' `steps.run_save` timings) include failed saves too, so time per save reads slightly high when saves fail. `dispatch_work_totals` lists each loop process's last `dispatch_work` counters, stopped processes included (30 days; `docs/dispatch-work.md`).

The Capacity page's Memory section shows, per process (the API and each loop), the allocator
values that process applied when it started, as the answer's `memory` part: `allocator_setting`
(`arena_max`, `trim_threshold_bytes`; 0 is glibc's own value, also when the file was invalid or
glibc refused the value; `wipe_on_free` and `perturb_byte`, the freed-memory wipe of the security
spec's DATA-12, `wipe_on_free` on for development since 12-22 by user decision, `perturb_byte` off; measured on the tester, one level, not repeated: about 5 % more API and 4 % more loop processor time, level W1 against D, work/unified-plan/lane-measurement/report-D-W.md) and `auto_release` (`enabled`, `interval_seconds`, `min_free_bytes`, with
its counters). Each process records them itself at its start (`webagent_system::memory`; the
loops report them in their counters row), so they are not the settings file's current text.
`memory.file` is what the file holds now, read the way a starting process reads it (an invalid
or missing section is glibc's values with the release off), and each process's
`restart_pending` is `true` when that differs from the process in a way that would change what
it does (the release's interval and threshold only count while it is on), `false` when not, and
`null` for a row that does not carry its values (a process started before they were reported).
The page then adds "takes effect at next restart" for that process. The values are read-only
here; they change only in `config/storage/storage-settings.json`.

The JSON files under `config/` are the app's single live settings files. Change them in the
administrator's All Settings pages or through a broker task; each has a settings descriptor that
states its range.

## 3. Choosing values for a server with C processor threads and M GB of memory

1. **Loops:** one loop per processor thread you want agents to use, leaving room for the API, the
   browser and the system. A starting point is `loops = max(1, C/2 - 1)` on a machine that also
   builds, `C - 2` on one that does not. Measure before raising it (section 4).
2. **Run ceiling:** with real models a run spends most of its time waiting for the model, so the
   ceiling is usually set by memory, the model providers' rate limits and the per-agent cap, not by
   processors. Raise it in steps and measure.
3. **Weights:** keep API highest (400), loop and browser normal (100), builds `"idle"`. Raise the
   browser's weight only if browser tools feel slow while agents are busy.
4. **Caps:** leave them off unless the machine is shared with something that must be protected,
   or the loop container can fill every thread: then cap the loop at C − 2 so the API always finds
   a free thread (section 1 shows why a weight alone does not do that).
5. **Memory:** keep about 15 % of M (at least 1 GB) for the system. Of the rest, the loop needs the
   most (context and tool results for every run in progress): give it about half, the browser
   about a quarter (each Chromium needs a few hundred MB), and the API 1–2 GB.
6. **Tasks:** the broker raises the loop's limit to 512 per loop process. Budget the API's threads
   and set its limit from that budget: account databases take at most `max_connected` ×
   `max_connections` (384 × 4 = 1,536 in the shipped file), plus the application pool (8), the
   administrator's and each agent database's (4 each), the runtime's workers (C) and its blocking
   pool (`process.max_blocking_threads`, 256): 1,536 + 256 + 12 + 92 (20 agents) ≈ 1,900 at most
   on a 12-thread server, so the API needs a task limit of 2,048
   (`container_capacity.api.pids_limit` in the broker's host config).
   Why 384 (measured on the tester, 2026-11-27, 4 loops, 300 active users, 10 s model): 256 × 4
   gave 54.0 and 57.2 runs a minute with random eviction (9.6-22.4 and 503 refusals with the
   earlier least-recently-used eviction); 512 × 4 gave 84.8 with no refusal (the bound not
   reached, 887 API tasks); 384 × 4 was not measured here. Anyone raising `max_connected`
   further recomputes this worst case first and raises the API limit and the loop limit (rule
   below) to cover it: at 512 × 4 the API needs about 2,600 and two loops about 5,300.
   Measured on the tester, 2026-11-27, 4 × 4096 (no effective bound): 200 active users kept about
   200 account databases open and about 590 API tasks, 400 users 401 databases and 1,245 tasks. A
   server that must keep 1,024 sets `max_connected` to 160 (160 × 4 = 640 account threads). Measured on the sidekick tester, 2026-11-24, four loops,
   400 users, a 20 s model: before the bound held, the API reached 1,011 threads, 362 account
   databases and refused 44 requests with HTTP 500 (the notes on the run after the bound are
   not kept in this repository).
   **Loop container:** every loop process (`scheduler.loops` of them, one container) has the
   same per-process worst case as the API: `max_connected` × `max_connections` + the blocking
   pool + C workers + the fixed pools (application 8, administrator 4, 4 per open agent
   database). With the shipped values on a 12-thread server and 20 agents that is
   1,536 + 256 + 12 + 92 ≈ 1,900 tasks per loop process. Rule: **loop container limit ≥ loops ×
   per-loop worst case + headroom** (about 10 %, for reducers and tool helpers), so 2 loops need
   about 3,800 at the worst case (4,180 with the headroom); the development server's 4,096 covers
   the worst case itself with about 300 to spare, not the full 10 %: raise it to about 4,300 before
   `max_connected` or `scheduler.loops` grows (`container_capacity.loop.pids_limit` in the
   broker's host config, applied at broker start). Check it again before raising
   `scheduler.loops`: the broker's own floor of 512 per loop process does not cover this worst
   case. Reaching it needs each loop to hold `max_connected` account databases at once (more than
   loops × `max_connected` accounts active together, 768 with two loops at 384); idle blocking
   threads exit after 10 s.
7. **Builds:** if the server builds, keep `cargo_build_jobs` at most C − 2 and `test_threads` at
   most C − 4 (broker README, "Tuning settings"); the low build weight keeps the app responsive
   even then.

### Worked example: the development server (6 cores, 12 threads, 31 GB)

| Setting | Value | Why |
| --- | --- | --- |
| Weights API / loop / browser / builds | 400 / 100 / 100 / idle | Defaults. |
| Caps | none | Use idle threads. |
| Memory API / loop / browser | 2 / 8 / 3 GiB | Defaults; about 18 GB stays for builds (the compiler takes up to 12 GiB) and the system. |
| Loops | 2 since 2026-11-24 | User decision; the broker also builds here (`cargo_build_jobs` 10). The loop container's task limit must cover two loops' worst case (step 6: about 3,800; 4,096 on development; start-up peak 285 tasks). |
| Worker container | on since 2026-11-24: 2 GiB, weight 50, 1024 tasks | The host has the worker network `webagent-worker` and its firewall unit (installed by the user); users' commands, terminals and previews no longer use the API's memory. |
| Browsers at once | 5 per app, 4 per user | User decision 2026-11-24. The real memory one browser uses has not been measured; measure it before production. |
| Run ceiling, reserve | 10, 1 | Defaults; raise with more loops after measuring. |
| Open databases | 384 × 4 | Shipped `storage-settings.json` (the code falls back to 64 × 2 when the keys are absent); see step 6. |

In force on development since 2026-11-24: builds `"idle"`, browsers 5 per app, **two agent loops**
(`scheduler.loops: 2`, switched on 09:25 by a live configuration save and a loop-container restart),
run ceiling 10 with 1 place kept for administrators, worker container on (`scheduler.worker_container:
true`, release `82a6f9a0`). Checked at two loops: the `multi_loop` test group passed; both loops serve
(`loop_members` rows 0 and 1, readiness 200); runs of the administrator (loop 0) and of ordinary
accounts on loop 0 and loop 1 start as fast as at one loop (claimed in 0.4–1.2 s); five ordinary
accounts at once ran 2 on loop 0 and 3 on loop 1 and all completed; a loop-1 run cut off by a
loop-container restart recovered with exactly one reply; a 60 s reminder fired exactly once for an
account on each loop; a loop-1 account's sandbox command ran in the worker container; with six long
runs on one agent five ran across both loops and the sixth waited while an administrator's run
started; with 12 runs asked for, exactly 10 ran at once. Idle cost: the two loops together used
about the same processor time as one loop (4.1 % against 3.9 % of a core over 10 minutes while
other work ran). Session naming works on both loops (title 2 s after the reply) once the default
agent's "system" model role is an API model; with the bridge model it had no answer at either loop
count. The Dashboard and Builds pages show no loop count or
per-loop state (the Dashboard's run counts cover only the signed-in account's runs on the current
agent). To go back to one loop: remove `loops` from `scheduler` (administrator configuration
save of `loop_runtime`) and restart the loop container; remove it as well before rolling back to
a release older than `a79e8f1`.
Checked with the worker container on: from its network the host, Tailscale peers,
100.100.100.100, the LAN gateway and the app containers are unreachable and the internet works;
commands of the administrator and of an ordinary account run as the worker user (1103, group
1105) with `/state` refused; file tools, a terminal, session Git, a private browser page and a
preview tunnel work; a run waiting for approval survives restarts of the worker container and the
API; one 200 MB command raised the worker container from 6 to 212 MiB while the API stayed at
about 235 MiB. To switch off: set `worker_container` back to `false` in the installed broker file
(Host Admin `host_revert` of that write), restart the broker while idle, then any `build_deploy`.
Ability-only and Markdown releases (`plugin_deploy`) need broker `0ad17c1` or later, which probes the
worker on the API's own socket.
Since stream D5 (2026-11-24) the API and the loop mount only the socket folders they use (not all of
`runtime/`), the API runs without added capabilities and with a read-only checkout, and the
diagnostics database lives in `/state/diagnostics/`; these hold only with the worker container on
(with it off the API again mounts all of `runtime/`). The browser host answers only the worker itself: at each start it writes a new key beside its socket (`runtime/browser/host.key`), the worker sends it with every request, and the host refuses a request without it. A command, Git or an ability plugin shares the worker's account but its file fence does not include that folder, so it does not get the key (a workspace symlink that tried to reach it is refused separately, issue #733). The preview connector (`cloudflared`) has no file fence and is trusted here. After D5 the multi-loop tests passed again
(`buildctl test-group multi_loop`, one run of 97 s on 2026-11-25; 20 of 20 on 2026-11-24).

### Worked example: a small cloud server (2 processor threads, 4 GB, no builds)

| Setting | Value | Why |
| --- | --- | --- |
| Weights | 400 / 100 / 100 (builds unused) | Same priorities. |
| Caps | none | Two threads are too few to split. |
| Memory API / loop / browser | 1 GiB / 1.5 GiB / 1 GiB | Leaves about 0.5 GB for the system. |
| Loops | 1 | One thread for the loop, one for everything else. |
| Run ceiling | 4–6 | Memory-bound; measure. |
| Browser limits | `max_running_per_app` 2, `max_running_per_user` 1 | Each browser needs a few hundred MB. |
| Open databases | 16–32 | Fewer threads per process. |
| Task limits | 512 | Enough for one loop at this size. |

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
