---
title: "3. Choosing values for a server with C processor threads and M GB of memory"
status: living (maintained by codebase_admin skill)
summary: "3. Choosing values for a server with C processor threads and M GB of memory, a part of Capacity: how the server's processors, memory and run limits are shared"
index: false
covers: config/storage/storage-settings.json
---

# 3. Choosing values for a server with C processor threads and M GB of memory

Part of [Capacity: how the server's processors, memory and run limits are shared](../capacity.md).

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
   `max_connections` (384 × 4 = 1,536 in the shipped file), plus the application pool (8), the pool of the accounts' own file (8), the
   administrator's and each agent database's (4 each), the runtime's workers (C) and its blocking
   pool (`process.max_blocking_threads`, 256): 1,536 + 256 + 12 + 100 (20 agents) ≈ 1,900 at most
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
   pool + C workers + the fixed pools (application 8, accounts 8, administrator 4, 4 per open agent
   database). With the shipped values on a 12-thread server and 20 agents that is
   1,536 + 256 + 12 + 100 ≈ 1,900 tasks per loop process. Rule: **loop container limit ≥ loops ×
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

## Worked example: the development server (6 cores, 12 threads, 31 GB)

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

## Worked example: a small cloud server (2 processor threads, 4 GB, no builds)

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
