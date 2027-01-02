---
title: "2. Every capacity setting"
status: living (maintained by codebase_admin skill)
summary: "2. Every capacity setting, a part of Capacity: how the server's processors, memory and run limits are shared"
index: false
covers: build-service/scheduler-defaults.json, config/engine/loop-runtime.json, config/access/policy.json, config/storage/storage-settings.json, config/browser/browser-limits.json, crates/modules/access/src/run_limits.rs
---

# 2. Every capacity setting

Part of [Capacity: how the server's processors, memory and run limits are shared](../capacity.md).

"Restart" below means what must happen before a change takes effect.

## 2.1 Containers: processor weight, optional cap, memory, tasks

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

## 2.2 Agent loops and runs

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
| Open groups of accounts | same file, `account_database_pools.max_connected` | 16 | Clients' groups of accounts (`docs/account-databases.md`) open at once in each process, each with up to 4 connections (threads). None exists until an agent is given accounts of its own. The app's own accounts are always open and not counted. A group in use is never closed; when all are, a request waits `connect_wait_ms` and is refused with a retryable 503. 4–64. | Process start. |
| Connections per account | same file, `user_database_pools.max_connections` | 4 shipped (2 when the key is absent) | Connections one per-account database may hold. Account threads ≈ `max_connected` × this. 1–8; use at least 2 (with 1 a request needing a second connection on its own account stalls). Measured 2026-11-27: 4 gave about 70 % more runs a minute than 2 at 200 users. The administrator's and the agent databases keep a fixed 4. | Process start. |
| Idle account lifetime | same file, `user_database_pools.idle_seconds` | 5 | Seconds before an idle per-account connection closes (the administrator's and agent databases: a fixed 5). 1–60. | Process start. |
| Connect wait | same file, `user_database_pools.connect_wait_ms` | 5000 | How long a request waits for a free account-database slot before it is refused with a retryable 503 (`Retry-After: 2`). Only refusals that wrote nothing (no free slot, a pool timeout, no thread) are 503; a database that stays locked in the middle of a request stays a 500. 0–10000. | Process start. |
| Runtime blocking threads | same file, `process.max_blocking_threads` | 256 | Threads the runtime may add for blocking work; each is one task against the limit. 8–256. | Process start. |
| Browser limits | `config/browser/browser-limits.json`: `max_running_per_app` (5), `max_running_per_user` (4), `idle_seconds` (180), `queued_idle_seconds` (30; only for a browser whose chat has no run at work, others keep `idle_seconds`), `max_wait_seconds` (600); also `min_extension_version` (0.2.0), the oldest Browser Extension that may take actions | as shown | Private browsers running at once, per server and per user, and how fast idle ones close while others wait. | Read live for each new browser. |
| Browser page | same file, `page`: `requests_burst` (600), `requests_per_second` (30), `site_burst` (250), `site_per_second` (12), `live_connections` (12), `megabytes_per_day` (3072) | as shown | What one person may load through the server with the browser on an agent's Browser page ([browser-page.md](../browser-page.md)). | Read live for each request. |
| Browser page of visitors | same file, `visitors`: `each` (burst 200, 10 a second; per website burst 120, 6 a second; 3 live connections; 200 MB a day), `address` (20 a second, 8, 600 MB), `agent` (60 a second, 40, 5000 MB), `all` (150 a second, 120, 20000 MB) and `owner_megabytes_per_day` (10000) | as shown | What people without an account may load through the server: one visitor, all from one client address, all of one agent, all together, and the megabytes the visitors of one owner's agents may use ([browser-visitors.md](../browser-visitors.md)). A request needs room in each. | Read live for each request. |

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
