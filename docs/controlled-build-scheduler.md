---
status: runbook
covers: build-service/scheduler.py, build-service/config.py, build-service/host.py, build-service/scheduler-defaults.json, build-service/README.md
summary: Build scheduler actions and policy, including the 12-21 lock, check-reuse and pressure settings
---

# Controlled V3 builds and source ownership

The protected broker separates source ownership, attributable execution and short serialized publication. Independent isolated ability packages can compile in parallel; the monolithic engine and its actual compiler inputs remain one component. Core image builds share an engine artifact component even when a task edits only packaging or broker code. Standalone checks reserve no source modules or tokens and use their own `engine-check` component: Rust checks share a pool of `scheduler.max_rust_checks` slots (default 4) beside a release, Python and UI checks take no slot, and all stay under `scheduler.max_phases` and the same memory and CPU admission. While a release is due (it could start but for a slot, or waits only for an install's hold, a live install's release or its audit), or another task's broker install is within its release grace, checks leave the last `scheduler.release_slots` (default 2) of those slots to releases (`build-service/README.md` "Release priority"). No manifest may hide a compiled dependency.

Features that are built but switched off, with their intent and measurements: `docs/switched-off-build-features.md`.

## Source lifecycle

Use one task ID and inspect reservations before editing. build_work reservations exposes module/path scopes, waiting requests, epochs and whether this caller owns a task. reserve takes source-relative paths with an expected ownership revision/epoch and stable request ID. It derives component claims and acquires the entire expanded scope atomically. Ordinary code claims are advisory: they show who is editing a path but never block, and drafts merge three-way at release. Only the build slot, the execution tokens, `module:workspace` and unrecognised claim tokens return concrete blockers (see `build-service/README.md` "Code claims are advisory" and "Re-merge after each release"). A queued unchanged draft refreshes to current published code when acquired. Reread its task digest before patching; preserve and replan a waiting draft that already contains changes.

Source file writes without a task create/reuse an isolated draft and return its ID. Continue with that ID and the latest task digest. Explicit runtime/workspace paths retain their domain tools; data, generated output and inspection snapshots are excluded from source writes. Shell/Python commands run in the session workspace with read-only source access. They cannot modify source or sibling workspaces. Use checked broker file tools or operator buildctl apply for source edits.

Cargo checks with a stable request ID return a durable queued receipt. Poll the same request or its job ID. Checks use the same component admission queue as release builds; queued checks do not occupy execution workers. A broker restart interrupts a running check rather than replaying it; a queued check is rebuilt from the task's draft and started again, or cancelled with a reason when it can no longer run. Reuse the request ID to reconcile its outcome, then use a new ID for a deliberate retry.

finish freezes one generation and schedules its supported checks/build/publication. It never marks the logical task complete. continue reopens a completed release for corrections, preserves the old generation and invalidates acceptance. It pins a new baseline and uses a recovery journal. Exact-request retry resumes an interrupted transition.

After healthy synchronized promotion and the exact release commit, record acceptance with the release job, commit and successful bounded checks performed by the agent. The broker verifies promoted bytes, commit history, current dependency closure, latest generation, release checks and healthy consumers. These machine checks do not replace behavioral acceptance. complete rechecks evidence and explicitly releases claims. Build-complete badges, stopping a session or hiding a receipt cannot release ownership.

handoff atomically transfers claims to an empty caller-owned followup, which refreshes to current publication. The old epoch is fenced and its draft preserved. Administrator takeover_preview and takeover require an explicit reason and no unresolved execution/effects. Cancel safe jobs and reconcile publication effects first. Unpublished edits in the old draft are preserved for reviewed recovery rather than silently merged.

Heartbeats retain activity without extending tool authority. An orphaned task's contested claims are freed after its board notice is delivered, and an Unattended or Permanently parked task frees every claim while keeping its files (see below and `docs/build-audit.md` "Unattended and Permanently parked tasks"); otherwise claims stay held until recovery or administrative transfer. Valid bounded delegated jobs keep ownership active. At enforcement cutover the broker derives claims for unfinished legacy work. Historical immutable completed generations remain classified separately; successful builds are not newly certified agent completions.

## Resources and execution

Protected scheduler settings override reviewed build-service/scheduler-defaults.json. Operator lifecycle reconfiguration adopts policy by restarting only the broker while its exact maintenance drain is idle and the queue empty. Application images remain unchanged. Observe mode retains the legacy build path; enforce mode admits measured phases and enforces claims.

Cold estimates guide admission rather than impose hard per-task RAM limits. Successful measured peaks inform later estimates. Admission accounts for host reserve and admitted phases' remaining peak demand. CPU quotas share a protected aggregate pool. Compilation, tests, dependency fetch and dedicated BuildKit packaging are identified separately. Each process group is bound to an exact generated Docker identity and cgroup inside the fixed instance slice. Packaging profiles distinguish API and loop contexts. Each context contains only artifacts declared by that runtime stage and streams from an owned temporary file; retained test executables are verification inputs rather than image inputs.

The controller samples RAM, swap, peak memory, CPU, I/O and pressure. Under memory pressure it may freeze only a compiler phase, confirm the kernel acknowledgment and attempt bounded reclaim/swap. It credits measured headroom rather than requested bytes. Tests, package publication, deployment and external effects cannot be automatically parked. CPU contention reduces fair quotas instead of freezing jobs.

A manually parked compiler waits for explicit resume. Automatic resume requires stable measured headroom. Insufficient reclaim waits for intervention; it never automatically cancels or restarts a build. Frozen intervals are excluded from execution timeouts while authorization expiration and cancellation remain effective. Broker restart fences orphan phases until exact-container reconciliation. Failed cleanup retains recovery state and blocks admission.

Merged releases (off by default, `scheduler.merge_queued_releases`, read live at each start decision): when the build slot frees, the first queued Rust release in queue order and other queued releases with disjoint paths, at most `scheduler.merge_max_members` (default 4) and two per session, build as one: one compile, one test run, one deploy. A release without a passed check merges too, in groups of at most `scheduler.merge_unchecked_max_members` (default 4; 1 makes it build alone), unless its own check failed on exactly these inputs; the merged build runs the whole suite either way. Each member keeps its own job, its own commit of its own paths, its own claim release and the same rollback point; a member's record never carries another member's paths, log or findings. A failure is pinned by crate on one member, which alone fails; the others rebuild quietly without it, or in halves when nothing pins it, and build alone after three merged attempts. Details: `build-service/README.md` "Merged releases".

Release when passed: a check that finish --if-checked would accept as evidence (`check=test`, `check=check` default or live, `check=combined` with a compile part and, since broker e02dacf7, a `compile:core` part, a full `ui_test`; the optional `compile:stable` part, which type-checks the feature set of `rebuild --mode stable`, is never required) may carry `then_release` (`buildctl check --then-release`). The task's draft is then frozen: edits, rebases and new checks are refused with the cancel action named (`build_work action=check_release_cancel`, `buildctl check-release-cancel`). When the check passes on unchanged inputs the broker sends the task's own finish --if-checked through the same request entry as the requester's finish, under the identity the check was requested with, only while the app still renews that check's lease and has not revoked it, and only for the same owner and ownership epoch. Anything else, including the check's lease lapsing or the check running past its own time limit, ends the intent with a reason on the check receipt (`then_release_outcome`) and a board line. In the app, `build_work` takes `then_release` on `check` under its own authority (`build_work_then_release`): it is admitted only where a finish would run without asking for approval (deploy gate Auto), and refused with `then_release_refused` otherwise. Merge wait (`scheduler.merge_wait_seconds`, default 0 = off, at most 900, read live): a merge-eligible release about to start alone waits that long at most, once, for another task's running check that declared release-when-passed, when that release would join it (disjoint paths), its estimated remaining time is within the limit and its check is not more than 5 minutes longer than the waiting release's own. Both receipts record `merge_wait` (seconds, with whom, outcome). Details: `build-service/README.md` "Release when passed" and "Merge wait".

Release priority (user request 2026-12-20, "the building task takes priority of resources"; `scheduler.release_priority`, read live): while any release step runs, a Rust release's steps weigh `weight` (8) and other releases' steps (UI, plugin, host) `other_release_weight` (4) in the CPU split, both keeping the age bonus; checks and the ahead-of-time merge check keep their plain weight without the age bonus, get at least `check_floor_millis` (300), and start with `check_shares` (128) CPU shares. A release's own suite (`test`) still gets twice its own compile's weight; the compile takes the lowest shares only while that suite runs on this server. Shares are fixed when a container starts. Queued releases that do not start carry why (`waiting_reason`): the drain of which broker install, the job holding what they need, or the uncertain release holding the queue. Details: `build-service/README.md` "Release priority" and "Waiting reasons".

Manual queue order (user request 2026-12-20): `buildctl queue move|bump JOB front|back|before|after [OTHER] [--reason]`, build_work `queue_move` and `queue_bump` (`job_id`, `place`, `target_job_id`, `reason`), and the broker request `v3_build_queue_move` for the Builds page. Each job's queue place is a stored `queue_key` (unmoved jobs keep the old order: hot UI releases ahead, then oldest first); `_start_next`, its reservations, merged-group formation and every queue view follow it, and it survives broker restarts. The release of a live uncommitted broker install always goes first. A bump stops a running release build at its next step, at the latest just before its first deployment effect, and returns it to the chosen place with its record as it was when admitted; its partial work is not kept and it is refused once deployment began. In a merged build, bumping one member stops the group and the rest rebuild without it; bumping the group returns all members together. A bumped job joins a merged build only as its head (or with its own bumped group) until it has started once; a plain move keeps merging. A session moves its own jobs freely when no other session's job is passed; passing, moving or bumping another session's job needs an administrator (local operators are) and a reason from every caller. Each passed job counts how often it was passed; an in-app agent may not pass a job already passed three times (the local operator and the Builds page may). Every move is recorded on the job (`queue_moves`) and each session passed gets one board note. Details: `build-service/README.md` "Manual queue order".

Compile ahead (`scheduler.sidekick.compile_ahead`: `off` by default, `observe` or `on`; read at broker start, so a change needs an idle broker restart): while a build holds the slot and its own test half has left the sidekick, the release (or merged set) that would start next is compiled there, optimised, on top of the running build's candidate, with the exact deployed recipe and image. The binaries are stored under a key bound to the exact source, recipe, compile environment and dependencies. With `on` that release adopts them at its compile step only when its own captured source gives the same key, and every proof after the compile runs unchanged on them; with `observe` it compiles here as before and the two results are compared and recorded, so nothing built on the sidekick is deployed. Otherwise, including when the running build fails, it compiles on the server as before. On the sidekick a release's test half pre-empts compile ahead, which pre-empts checks and the merged precheck. Details: `build-service/README.md` "Compile ahead (off by default)".

Reusing a kept build: the broker checks every kept file against its recorded hash and copies the build in a separate
process, so other broker work does not slow it down. A changed file fails the release. If that process fails or is
killed, nothing is reused and the release compiles and tests itself.

Early release work (trial; `scheduler.early_release_work`, `off` by default, `on` or `stacked`, read live). `on`: when a check sent with
`then_release` starts, the broker also runs that release's own compile-and-test step as a separate job, the optimized
compile on the server and the full suite on the sidekick. The release then finds the finished record through its usual
evidence checks. Nothing goes live unless the full suite passed and the binaries were compiled on exactly the released
inputs; any mismatch means the release compiles and tests itself. A release waits for a running early job on its own
inputs at most `scheduler.early_release_wait_seconds` (default 300). The job holds no build slot, is cancelled for any
other release or a broker install, and works on the backup copy of the warm release folder. The release's
`early_release` field says what was used, or why not. With the setting on or off, the test evidence now also names the
sidekick program, so the first release after that install that reuses a kept compile replays its tests once.
`stacked`: while a Rust release runs, the release or merged set that would start next is compiled and tested on that
release's own source instead, starting when the running release's compile and suite are settled, with the compile
waiting for its last image and at the lowest CPU shares. It is cancelled when something else would start next or the
running release fails. While `stacked` is set, `merge_precheck` and `compile_ahead` start nothing; the cost is that a
failing merged set is found in its own build, not ahead of it.

Memory pressure headroom (`scheduler.memory_pressure_headroom_factor`, 0-8, default 0, live value 2 since
12-21): with a factor set, memory pressure stops or holds work only while free memory is under that many times the
reserve; free memory under the reserve always counts. Each pressure decision is kept in `scheduler/pressure.jsonl`.

Kept check folders (`scheduler.warm_check_targets`, default 0, at most `max_rust_checks`, live value 2 since 12-21):
combined checks rename a kept Cargo target into place for their server compiles instead of compiling cold in an
empty one (group K trial: about 150 s with one root file changed, against 223 s cold). The freshness audit accepts
units an earlier compile of the same check built. Standalone checks, the sidekick and releases are unchanged.

Ahead-of-time check (`scheduler.merge_precheck`, read live, only while merging is on; live value on): while a Rust
build holds the slot, the set that would start next is checked on the sidekick; a failure pinned on one member
fails that member before the set starts, a pass enters the test-pass ledger, and a start never waits for it.

Broker test gate: a `host_service_deploy` runs every broker test file that reaches a changed `build-service` module in
its own phase, `broker_tests`. A passed `python_test` check of the same task on byte-identical inputs that ran every
gate file replaces that run (`buildctl check --check python_test --python-test gate` runs exactly that set); the
receipt's `python_gate_choice` says whether the gate ran, was reused or was not needed.

Broker lock (12-21): requests run only the claim part of housekeeping; the rest runs at most once per
`scheduler.housekeeping_full_seconds` (30) and on the 60 s tick. The journal's pending index is never rebuilt inside a
request: the rescan runs on the tick and at start outside the lock, and a saved copy
(`coordination/scheduler-requests.index.json`) serves the first request after a restart. Progress-only job saves,
preflight's archive parsing, lease renewals and check-cache pruning also run outside the lock; state changes still
save, synced, before their reply. A watchdog logs the holder's stack and the waiting count for any hold longer than
`scheduler.slow_hold_seconds` (2), at most once per `scheduler.slow_hold_report_gap_seconds` (10).

Settings validation: an operator's hand edit of the settings file is checked strictly before a restart
(`lifecycle.py validate --config FILE` refuses any key this release does not read); only a broker start and an
install tolerate keys the other release knows, so an upgrade or a revert can start.

Detail for every item above: `build-service/README.md`.

## Interfaces and verification

Use the administrator Builds page (`#/admin/builds`). Unfinished tasks remain visible independently of receipt filters. Its resource cards and their larger graphs read the half hour and the 30 days of host readings the broker keeps (`build-service/README.md` "Resource history"). "Measured build phases" exposes opaque phase IDs and bounded pause/resume/priority/reconciliation controls. Completion belongs to the actual owner; administrative takeover is explicit. Each unfinished task card shows its owner, last heartbeat, reserved areas and claimed files. Administrators can suspend a whole task (free its claims and queued requests, keep its edits) or abandon it, with a required reason that reaches the owning chat (POST /api/v3/admin/builds/tasks/{task_id}/control with the exact task_key); the broker refuses both while the task has a queued or running job, so a stuck release is reconciled instead.

A waiting task posts one automatic note per blocker and claim set; resolving that note suppresses re-posting until the claim set changes. Releasing, suspending or abandoning claims posts a note to every task still queued on those paths. A note to a finished task is refused with its owning session named instead. `buildctl monitor` follows a check-only task's latest check job and exits with a check result that is never reported as a release.

Warm compile target (off by default, `scheduler.warm_target_in_place`): one Cargo target per compiler recipe is kept under `<state_root>/warm-targets/` and renamed into each dev Rust release instead of a seeded copy (stable releases never use it), so the roughly 80 s of copying and hashing before the compile goes away. The compile commands, flags, profiles and environment stay the same, so the deployed app is built exactly as before. A crash marker (`in-use.json`) makes any release that never finished start the next one cold, as does a target older than `scheduler.warm_target_cold_rebuild_days` (default 7) or any failure other than a test failure or a Rust code error (a killed or crashed compiler is not one). The proof of compiled inputs reads only the units this release's Cargo JSON messages name, plus dep-info it wrote. With the setting off every release seeds as before. Details: `build-service/README.md` "Warm compile target (off by default)".

Queued jobs expose a queue block (position, blocker, jobs ahead and a short progress note); long queues wake `buildctl monitor` at 10 minutes and every 20 minutes after. `build_work status`, resources, reservations and cancel return compact bounded views by default; resources hides finished phases unless `detail=phases`, reservations filters by paths and hides claimless waiting rows, and reads or `begin` paths report non-blocking holder and waiter labels. `check=crate` refuses a crate excluded from the workspace with the working next call instead of a Cargo error, an unfiltered `check=test` gets the release suite time limit, UI test notices lead with the requested fixtures and per-file status, fixture load errors lead with their first error line, and Rust failure lines keep both sides of an assertion. `finish --if-checked` admits only when the task's latest full check passed on the same inputs and records that check evidence on the release job. A check's `timeout_seconds` (and the unfiltered-test 3600 s limit) counts only execution: time a phase waits for a compiler slot or host headroom is recorded as the job's `admission_wait_seconds` and not charged, and the check's authority lease is extended past that wait. A failed Rust release test stage first reruns each failing test (up to 10) once on its own, one thread, in the candidate's own test executables; one that passes alone is listed as `flaky: passed on rerun alone` in `rust_test_rerun`, the notice and `failure_line`, and the release still fails. It then compares only its failing tests against the published base snapshot, preferring cached base test artifacts and otherwise using a bounded base-test compile and rerun; the notice and `failure_line` say `also fails on published <base>: pre-existing, not caused by this task` or `passes on published <base>: caused by this task` when the comparison finishes, and otherwise say the comparison was unavailable without changing the original failure. An orphaned task's contested claims are freed after its board notice is delivered to an unreachable chat (stopped, inactive or gone at once; otherwise after five minutes from delivery, never while a job is active), with the reason recorded and waiting tasks notified.

Operators use buildctl schedule --input request.json for structured actions with revisions, epochs and stable request IDs. Agents use build_edit, build_release and build_status, whose calls run as build_work (see `docs/host-administrator.md` section 4). Model-supplied owners, host commands, PIDs and cgroup paths are never accepted.

Publication retains synchronization checks, dependency-aware rebasing, live authority, frozen input attestations, immutable source receipts, healthy adoption and rollback; no review is required. Privileged host edits are outside agent locks; checkout drift is detected before promotion/completion. Logical reservations cannot prevent a privileged SSH operator from changing files.

Acceptance must cover concurrent unrelated compilation, same-component serialization, corrections before completion, fresh queued baselines, duplicate requests, handoff fencing, orphan/restart recovery, resource controls, source-write confinement and authenticated Builds journeys. Retained test and release receipts provide evidence; this document alone is not deployment evidence.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.

## Broker installs

A broker change goes live only through `broker_install`, and it must not break or block other sessions: the new broker is tried beside the running one first (frozen release copy, one real UI fixture, a deploy dry run) and refused on failure; an install over another task's uncommitted install merges it in instead of waiting; the installing task's own release goes to the front of the queue; and the broker reverts the install by itself when its own release fails or never comes, or when releases of two tasks fail the same new way in the same stage right after it. A refused or queued install waits without draining anything and starts by itself when the task ahead commits or is abandoned. Repeating an install request for the same task and tree returns the request already made, so a rerun reports where it stands, and the installing task gets a board note when its install goes live. A release paused on a decision before any deployment effect gives up its queue place and stops holding installs after `decision_hold_seconds`, and gets its place back when decided. Settings: `scheduler.install_safety`. Details: `build-service/README.md` "Install trial, stacking and automatic rollback".

## Where the code is

- `build-service/scheduler.py`: `Scheduler` (queue order, start decisions, the Rust check pool via
  `rust_check` and `scheduler.max_rust_checks`), `merge_policy`, `merge_select` and the other
  `merge_*` helpers (merged releases), `queue_key`, `queue_keys`
- `build-service/config.py`: `SCHEDULER_KEYS` (every accepted `scheduler.*` setting) and `validate`
  (bounds, such as `max_phases`, `release_slots`, `max_rust_checks`, `warm_check_targets`)
- `build-service/host.py`: `Broker._release_wants_slot` (checks leave the last
  `scheduler.release_slots` build slots to a due release), the job-runner pool sized by
  `scheduler.max_phases`
- `build-service/scheduler-defaults.json`: the shipped `scheduler.*` defaults
- `build-service/README.md`: "Release priority", "Merged releases", "Code claims are advisory",
  "Re-merge after each release"
