---
title: "Resources and execution"
status: runbook
summary: "Resources and execution, a part of Controlled V3 builds and source ownership"
index: false
covers: build-service/scheduler-defaults.json, build-service/README.md
---

# Resources and execution

Part of [Controlled V3 builds and source ownership](../controlled-build-scheduler.md).

Protected scheduler settings override reviewed build-service/scheduler-defaults.json. "Default" below means that file; `buildctl settings` shows the values in use. Most settings change without a restart (see "Live settings" below); the rest need a restart of the broker alone, while it is drained and the queue is empty. Application images remain unchanged. Observe mode retains the legacy build path; enforce mode admits measured phases and enforces claims.

Cold estimates guide admission rather than impose hard per-task RAM limits. Successful measured peaks inform later estimates. Admission accounts for host reserve and admitted phases' remaining peak demand. CPU quotas share a protected aggregate pool. Compilation, tests, dependency fetch and dedicated BuildKit packaging are identified separately. Each process group is bound to an exact generated Docker identity and cgroup inside the fixed instance slice. Packaging profiles distinguish API and loop contexts. Each context contains only artifacts declared by that runtime stage and streams from an owned temporary file; retained test executables are verification inputs rather than image inputs.

The controller samples RAM, swap, peak memory, CPU, I/O and pressure. Under memory pressure it may freeze only a compiler phase, confirm the kernel acknowledgment and attempt bounded reclaim/swap. It credits measured headroom rather than requested bytes. Tests, package publication, deployment and external effects cannot be automatically parked. CPU contention reduces fair quotas instead of freezing jobs.

A manually parked compiler waits for explicit resume. Automatic resume requires stable measured headroom. Insufficient reclaim waits for intervention; it never automatically cancels or restarts a build. Frozen intervals are excluded from execution timeouts while authorization expiration and cancellation remain effective. Broker restart fences orphan phases until exact-container reconciliation. Failed cleanup retains recovery state and blocks admission.

Merged releases (off by default, `scheduler.merge_queued_releases`, read live at each start decision): when the build slot frees, the first queued Rust release in queue order and other queued releases whose changes do not conflict line by line (`scheduler.merge_same_files`, default on), at most `scheduler.merge_max_members` (default 4) and two per session, build as one: one compile, one test run, one deploy. A release without a passed check merges too, in groups of at most `scheduler.merge_unchecked_max_members` (default 2; 1 makes it build alone), or at full size when exactly that set passed its ahead-of-time check, unless its own check failed on exactly these inputs; the merged build runs the whole suite either way. A release whose task already made a merged build fail merges again only after a full test check passed on its exact inputs; until then it builds alone. Each member keeps its own job, its own commit of its own paths, its own claim release and the same rollback point; a member's record never carries another member's paths, log or findings. Every member's changed files, live files (docs, config, ability Markdown and JSON) included, are in the merged build exactly as its own release would ship them, also when another release lands during the build. A compile or test failure before deployment is pinned on one member: by crate, or, when no crate explains it, on the only member that changed every file with a compile error, or that adds or rewrites every failing test. That member alone fails; the others rebuild quietly without it, or in halves when nothing pins it. After any other failure before deployment (packaging, candidate checks, changed live source) each member builds alone, as it does after three merged attempts. A waiting release that was held to its half or to building alone may merge with anyone again, unless it has reached the three-attempt limit, once another member of that failed build has failed or was withdrawn, or when the build failed only because live source changed under it or its page tests ran out of time and its log shows no failed one. Details: `build-service/README.md` "Merged releases". On the Builds page the merged build has a card of its own: its steps are read under its job ID (`GET /api/v3/builds/tasks/{job_id}`, since it belongs to no task), and it lists the releases inside with their sessions and files. In a lane its chip stands left of the chips of those releases, and while they are built together all of them show the merged build's progress. A card or chip drawn from an old answer says "Last known at" with the time, and its times stand still.

Release when passed: a check that finish --if-checked would accept as evidence (`check=test`, `check=check` default or live, `check=combined` with a compile part and, since broker e02dacf7, a `compile:core` part, a full `ui_test`; the optional `compile:stable` part, which type-checks the feature set of `rebuild --mode stable`, is never required) may carry `then_release` (`buildctl check --then-release`). A passed Rust or page-test check stays evidence when only `docs/**/*.md` pages changed after it; any other change needs a new check (`build-service/README.md` "Which check finish --if-checked relies on"). With `then_release` the task's draft is frozen: edits, rebases and new checks are refused with the cancel action named (`build_work action=check_release_cancel`, `buildctl check-release-cancel`). When the check passes on unchanged inputs the broker sends the task's own finish --if-checked through the same request entry as the requester's finish, under the identity the check was requested with, only while the app still renews that check's lease and has not revoked it, and only for the same owner and ownership epoch. Anything else, including the check's lease lapsing or the check running past its own time limit, ends the intent with a reason on the check receipt (`then_release_outcome`) and a board line. In the app, `build_work` takes `then_release` on `check` under its own authority (`build_work_then_release`): it is admitted only where a finish would run without asking for approval (deploy gate Auto), and refused with `then_release_refused` otherwise. Merge wait (`scheduler.merge_wait_seconds`, default 0 = off, at most 900, read live): a merge-eligible release about to start alone waits that long at most, once, for another task's running check that declared release-when-passed, when that release would join it (no conflicting changes), its estimated remaining time is within the limit and its check is not more than 5 minutes longer than the waiting release's own. Both receipts record `merge_wait` (seconds, with whom, outcome). Details: `build-service/README.md` "Release when passed" and "Merge wait".

Release priority (user request 2026-12-20, "the building task takes priority of resources"; `scheduler.release_priority`, read live): while any release step runs, a Rust release's steps weigh `weight` (8) and other releases' steps (UI, plugin, host) `other_release_weight` (4) in the CPU split, both keeping the age bonus; checks and the ahead-of-time merge check keep their plain weight without the age bonus, get at least `check_floor_millis` (300), and start with `check_shares` (128) CPU shares. A release's own suite (`test`) still gets twice its own compile's weight; the compile takes the lowest shares only while that suite runs on this server. Components and plugins built beside the compile (`scheduler.early_confined`, on by default) take only a small share while their own release's compile runs and a release's share after it (`build-service/README.md` "Components and plugins beside the compile"). Shares are fixed when a container starts. Queued releases that do not start carry why (`waiting_reason`): the drain of which broker install, the job holding what they need, or the uncertain release holding the queue. Details: `build-service/README.md` "Release priority" and "Waiting reasons".

Manual queue order (user request 2026-12-20): `buildctl queue move|bump JOB front|back|before|after [OTHER] [--reason]`, build_work `queue_move` and `queue_bump` (`job_id`, `place`, `target_job_id`, `reason`), and the broker request `v3_build_queue_move` for the Builds page. Each job's queue place is a stored `queue_key` (unmoved jobs keep the old order: hot UI releases ahead, then oldest first); `_start_next`, its reservations, merged-group formation and every queue view follow it, and it survives broker restarts. The release of a live uncommitted broker install always goes first. A bump stops a running release build at its next step, at the latest just before its first deployment effect, and returns it to the chosen place with its record as it was when admitted; its partial work is not kept and it is refused once deployment began. In a merged build, bumping one member stops the group and the rest rebuild without it; bumping the group returns all members together. A bumped job joins a merged build only as its head (or with its own bumped group) until it has started once; a plain move keeps merging. A session moves its own jobs freely when no other session's job is passed; passing, moving or bumping another session's job needs an administrator (local operators are) and a reason from every caller. Each passed job counts how often it was passed; an in-app agent may not pass a job already passed three times (the local operator and the Builds page may). Every move is recorded on the job (`queue_moves`) and each session passed gets one board note. Details: `build-service/README.md` "Manual queue order".

Compile ahead (`scheduler.sidekick.compile_ahead`: `off` by default, `observe` or `on`; a live setting): while a build holds the slot and its own test half has left the sidekick, the release (or merged set) that would start next is compiled there, optimised, on top of the running build's candidate, with the exact deployed recipe and image. The binaries are stored under a key bound to the exact source, recipe, compile environment and dependencies. With `on` that release adopts them at its compile step only when its own captured source gives the same key, and every proof after the compile runs unchanged on them; with `observe` it compiles here as before and the two results are compared and recorded, so nothing built on the sidekick is deployed. Otherwise, including when the running build fails, it compiles on the server as before. On the sidekick a release's test half pre-empts compile ahead, which pre-empts checks and the merged precheck. Details: `build-service/README.md` "Compile ahead (off by default)".

Reusing a kept build: the broker checks every kept file against its recorded hash and copies the build in a separate
process, so other broker work does not slow it down. A changed file fails the release. If that process fails or is
killed, nothing is reused and the release compiles and tests itself.

Early release work (trial; `scheduler.early_release_work`, `off` by default, `on` or `stacked`, read live). `on`: when a check sent with
`then_release` starts, the broker also runs that release's own compile-and-test step as a separate job, the optimized
compile on the server and the full suite on the sidekick. The release then finds the finished record through its usual
evidence checks. It counts only when the full suite passed and the binaries were compiled on exactly the released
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

Memory pressure headroom (`scheduler.memory_pressure_headroom_factor`, 0-8, default 0): with a factor set, memory pressure stops or holds work only while free memory is under that many times the
reserve; free memory under the reserve always counts. Each pressure decision is kept in `scheduler/pressure.jsonl`, with the server's load; each step run on this server also keeps its load and CPU limits in the job (`build-service/README.md` "Broker timings").

Page tests (12-30): only files without a recorded pass on identical inputs run, in groups of 40, and each group's passes
are recorded before the next starts, so a run that reaches its time limit leaves only the rest for the next attempt. A
test keeps its passes on the newest 12 versions of the files it reads, so a draft's check does not cost the live source
its pass. Failing tests are named together at the end, rerun once, and any files the time limit left run after that.
On the sidekick (`buildctl sidekick ui-on`) up to `scheduler.sidekick.page_tests_max` runs go side by side; when tests fail
there, the files that passed count and only the rest run on this server. A check or page test run that still reports progress at its
time limit goes on for `scheduler.check_reactions.more_time_percent` of it, at most `scheduler.time_limits.more_time_times` times, here and on the sidekick.
A filtered test check that runs out of time keeps the tests that passed; the same check on unchanged code runs only the rest.
`scheduler.time_limits` (live) holds the time limits for every build, and a task may set its own (`buildctl build-settings`).
`scheduler.page_test_lanes` (default 1, up to 4, read live) lets one check or release run several groups at once, the slowest first by
the time each file took before. When another release goes live during a build, the page tests it made stale run again beside
that build (`scheduler.page_tests_follow_live`, default on), not after it.
Details: `build-service/README.md` "Cross-release UI fixture reuse".

Affected tests (`scheduler.check_reactions.affected_tests`, default on, read live): an unfiltered `check=test` runs only the
tests of packages its change can affect: those owning a changed Rust file, those whose source names a changed other file or
its folder or lists folders, and everything depending on them. A shared build file, or a file nothing names, runs the
full suite. The check's `affected_tests` lists what ran and what was left. A release and a merged build always run the full
suite, and such a check counts as compile evidence only. Details: `build-service/README.md` "Affected tests".

Kept check folders (`scheduler.warm_check_targets`, default 0 = off, at most 32):
combined checks, filtered test checks and `--check check` rename a kept Cargo target into place for their server
compiles instead of compiling cold in an empty one (group K trial: about 150 s with one root file changed, against
223 s cold). Each task keeps its own folder; a task without one starts from a copy of the most recently returned
folder while a place is empty, else takes the one unused longest. The freshness audit accepts
units an earlier compile of the same check built. Full test checks, lints, the sidekick and releases do not use them.

Checks of several sessions together (`scheduler.check_merge_max_members`, default 3, 1 to 6, 1 is off, read live): when a Rust
check starts after a wait and no other could start beside it, waiting checks of other tasks join it. Their drafts are
laid over the current source, built once, and each check gets its own verdict. A pass is check evidence for `finish`,
never a certificate for the draft alone, and the release still runs all tests. Checks a failure is not proved against run alone at
their own queue place. Full suites and lints never join. Details: `build-service/README.md` "Checks of several sessions together".

Ahead-of-time check (`scheduler.merge_precheck`, default off, read live, only while merging is on): while a Rust
build holds the slot, the set that would start next is checked on the sidekick, or on this server while the sidekick is off (`scheduler.merge_precheck_here`, default on); a failure pinned on one member
fails that member before the set starts, a pass enters the test-pass ledger, and a start never waits for it.

A failed release (`scheduler.failed_release_hold`, live): it frees its build slot and keeps its queue place for its fix, 30 minutes
and 3 failures in a row by default (`Broker._kept_place`). Its owner gets the error, one reminder and word of a lost place as
waking notes. An owner who wants to edit a queued release withdraws it (`buildctl withdraw`): the task opens and the place is
kept for 4 hours ("Withdraw for edits" in the same file). One build's owner can set its time limits, another try, an early audit or building alone, with a reason, within
`scheduler.build_settings_max` (`Broker.build_settings`). Details: `build-service/README.md` "A failed release keeps its
place" and "Settings for one build".

Broker test gate: a `host_service_deploy` runs every broker test file that reaches a changed `build-service` module in
its own phase, `broker_tests`. A changed or deleted `tests/test_*.py` file also starts the gate, with itself and the test
files that import it, whatever the release's lane. A passed `python_test` check of the same task on byte-identical inputs that ran every
gate file replaces that run (`buildctl check --check python_test --python-test gate` runs exactly that set). A broker install runs
the same gate before it goes live, and its release then repeats only the tests that read the app's own files; the
receipt's `python_gate_choice` says whether the gate ran, was reused or was not needed. When no broker test reaches the
changed files, that check completes as `not_applicable` instead of failing. A release can be ordered with a broker install: the local
`broker-cycle.py install` sends that order by default (12-31), any other `broker_install` needs
`buildctl install-release-order` or a finish by hand. Without a check it can rely on, the ordered release runs its tests itself; only a check that failed on the same files refuses the order (`build-service/README.md` "Release when live").

Broker lock (12-21): requests run only the claim part of housekeeping; the rest runs at most once per
`scheduler.housekeeping_full_seconds` (30) and on the 60 s tick. The journal's pending index is never rebuilt inside a
request: the rescan runs on the tick and at start outside the lock, and a saved copy
(`coordination/scheduler-requests.index.json`) serves the first request after a restart. Progress-only job saves,
preflight's archive parsing, lease renewals and check-cache pruning also run outside the lock; state changes still
save, synced, before their reply. A build auditor's brief needs the task's whole draft. A finish, a full check
that starts the audit and a broker install's gate read the draft before the lock and use that copy under it while the draft's fingerprint is unchanged, else they
read it again there; a late audit's brief reads it wholly outside the lock. A watchdog logs the holder's stack and
the waiting count for any hold longer than
`scheduler.slow_hold_seconds` (2), at most once per `scheduler.slow_hold_report_gap_seconds` (10).

Live settings: most `scheduler` settings change without a restart. `buildctl settings` shows each one and when a change
takes effect, and `buildctl settings --set KEY=VALUE` changes one (`Broker.adopt_settings`; README "Live settings"). While
a release compiles on the server, a Rust check that can run on the sidekick waits for it, at most
`scheduler.checks_sidekick_wait_minutes` (20) (README "Checks wait for the sidekick").

Settings validation: an operator's hand edit of the settings file is checked strictly before a restart
(`lifecycle.py validate --config FILE` refuses any key this release does not read); only a broker start and an
install tolerate keys the other release knows, so an upgrade or a revert can start.

Detail for every item above: `build-service/README.md`.
