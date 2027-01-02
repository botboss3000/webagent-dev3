# Current v3 broker workflow

Deployment runs the applicable functional/safety tests and exact source/artifact,
ownership, compatibility, synchronization and health checks. A build audit, when one is
assigned, judges the release before it goes live (see "Audit gate and progress notes").

Source paths in task trees, candidates, release archives and receipts carry a virtual
`v3/` prefix (`v3/src/app.rs`, `v3/web/index.html`), so historical candidate hashes and
receipts stay valid. The checkout root holds V3 directly: promotion strips `v3/` only
at the filesystem boundary, and `v3/data/` is never source. Names under the old
top-level `ui/` prefix are retired inputs (`release.retired`); the UI is `v3/web/`.

A completed release closes itself, whoever finished it (`_closes_itself`): the broker commits
exactly the released paths under the task summary and releases the task's claims
with that commit, recording the outcome as `rebuild_closeout` in the job (a task its session already closed by hand keeps the
commit it was closed with, #559; also shown
by `v3_worker_job`). Reading a job's receipt or progress renews its task's heartbeat.
Any `build_work` call naming the task renews it too, so `heartbeat` may omit
`expected_revision`/`expected_epoch` (they default to the task's current values; a
stale pair is still refused). In-app results stay inside the 8192-byte tool budget:
`status job_id=…` replaces any field over 1500 bytes, and then the largest others,
with its size in `omitted_fields` until the view fits 6500 bytes (`detail=record`
pages the whole record); `review` lists every changed file's counts and fits its
diff into what the rest of a 7000-byte result leaves. A refused `check` names the
argument at fault (missing `expected_inputs_sha256`, unknown kind, bad timeout,
unsupported arguments).
Local operators (shown as `t480` or `t480/<harness>`; internally a fixed identity set by `scheduler.local_operator` in build-service.json: `codex-local`, or `t480` once switched) run `close` after it: when the
broker has closed the task, it reports the commit and stops the heartbeat; when that closeout failed
(`rebuild_closeout.status` `failed`, tried again automatically while its claims are held), it commits the
exact promoted bytes and releases the claims with that commit (`release_claims`). The broker verifies the
completed synchronized release, commit bytes and health; releasing the last held
claim this way completes the task, with no separate acceptance or complete call.
A release answered `proceed` at the synchronization prompt also qualifies when the
acknowledged drift was neither affected by the build nor a promotion conflict: that
drift belongs to the checkout, not the task. Prefer `synchronize` when the drift is
committed source that should ship. A partial release keeps the task owned. Reserve only modules fundamental to the
actual edit; acquire other affected paths when changing them and release them
when their deployed changes are safely committed. Post-deployment metadata work
does not need an open task.

## Agent guide: releasing and monitoring

Start here if you are an agent (or person) changing the app and have no other
instructions. Every release goes through this broker; never edit, build or restart
the live checkout or containers by hand. All commands below run **on the server**
(`ssh` in from any machine), so every operator uses the same code.

**Two ways in.**
- *In-app agents* use the WebAgent source tools: edits open a broker task
  automatically, and `build_work` finish, check and wait return at once with the job
  running as a background task. The agent ends its turn; a background notice wakes it
  when the job ends and when a stage stalls. The chat's Broker chip shows the
  stages meanwhile (the same data as `buildctl progress`), and a completed release closes
  itself (commit and claim release, see above). The second Stop in the chat stops those
  notices but leaves the job running.
- *Remote operators* use `buildctl` over SSH:
  `WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B <service_dir>/buildctl.py COMMAND`,
  where `<service_dir>` is `service_dir` in that JSON file (it changes with every
  broker install, so read it each time).

**One release, step by step** (remote operator):
1. `begin TASK "what changes [origin=<tool>; session=<chat name>; session_id=<id>]"`
   (the sentence up to 200 characters, the bracket not counted, itself up to 400; the Builds page and blocker messages name
   the session). A longer sentence is shortened at a word and the reply says so (`summary_shortened`); nothing is refused for it.
   A Claude Code session adds `; chat=<claude.ai session>` before the closing bracket: `session_` then letters, digits or underscores, as in the
   session's claude.ai/code address. Pressing the session's name on the Builds page shows
   where it runs and its session ID, both links when its address is known. What does not fit in the summary goes in
   `session-details` ("Who made a build").
   Then run `heartbeat TASK start`. Keep the heartbeat running until close.
2. `workcopy TASK ~/scratch/TASK` copies the task's tree (its `v3/` sources) to a
   private folder. Edit there. Run quick checks there if useful (Python suites:
   `python3 -B -m unittest` from `tests/`).
3. `patch TASK ~/scratch/TASK` writes a unified diff from the task tree to your
   copy after the Git Control credential guard (blocked files are named with the
   line and kind of match, never printed). Build test fixtures without credential-shaped literals.
4. `inputs --task TASK` gives the digest; `apply TASK --patch PATCH --expected DIGEST --request-id TASK-apply-N`.
   Apply again with a new patch from the same workcopy for later edits.
   The reply lists the claims the edit took (`module:` scopes). Ordinary code claims
   are advisory (see "Code claims are advisory"); only `module:workspace`, the `execution:*`
   tokens and unrecognised claim tokens block other writers.
   **Queued applies.** When another task holds the files, the apply is refused with
   the blockers and `queued_patch` (your request ID, paths and `fit`): the broker
   stores the patch on your waiting task. Apply again with the same request ID,
   patch and digest until it succeeds; the queue orders tasks, not requests, so
   you keep your place. When your turn comes the broker moves your tree to current
   published source and applies the stored patch if it still fits there by a clean
   context match (no 3-way merge, no fuzz; changed files need context lines). The
   receipt then carries `rebased: true`, `rebased_onto`, `base_changed_paths`,
   `base_commits` (checkout commits that changed those files) and `check_evidence`:
   checks you ran before were on a different base. Preflight shows the same under
   `rebased`. If it no longer fits, the apply is refused naming each path and why
   (changed in or next to the patched lines, deleted or renamed upstream, added
   upstream while the patch creates it, a mode change, or `build-service/` mixed
   with other files); your task keeps the claims, its tree is current, and you
   reread only those files and apply a corrected patch with a new request ID and
   the current digest. Held claims still drop when the heartbeat lapses (orphan
   rules under "Failed releases" below), so a dead session blocks nobody for long.
   After every release the broker dry-runs each stored patch where its turn will
   apply it: on the task's draft moved onto the new source (`_refreshed_draft_blob`,
   the merge `rebase_draft` makes, nothing written); when one stops fitting it leaves
   a blocker-board note on that task at once. Until 12-20 it used the bare published
   files, which lack the task's own earlier edits, so any release posted a false
   note for a file the task had already changed (root-split-1). A draft that no
   longer merges is named as such, and the same request stored again keeps its last
   dry run, so one release never notes it twice. Send a corrected patch made on the current published files, with a new
   request ID and the same digest: it replaces the queued one and keeps your place.
   A releasing task's preflight lists under `waiting_overlaps` the waiting tasks
   whose stored patch touches files it changes. Only the stored request may still
   use its pre-refresh digest, once, after a grant another call took (for example a
   `reserve`); every other apply is judged against the current digest.
5. Optional server checks: `check TASK --check check|test|fmt|clippy|crate|combined|plugin|ui_test|python_test|dependencies [--test-filter NAME] --expected DIGEST --request-id ID`.
   Ignored, load-sensitive tests run as listed groups: `test-group` (see Opt-in test groups).
   A release runs the full suite anyway; use checks to catch errors before queueing.
   A `test` check whose `--test-filter` matches no Rust test fails (nothing was checked).
   A list of names that are all full test paths matches exactly; a list with a bare name, or a name ending in `::` (every test below that module), matches by substring.
   `finish` returns `advice` when source changed with no test change (a test file, or more
   `#[test]` functions in a changed Rust file); it never blocks the release. `finish` and `preflight` also say in
   `advice` when a change makes 60 or more page test files run again, about how long that takes and which changed
   file causes it (`page_test_advice`, from the files each test's newest pass read).
   `ui_test` runs the browser fixtures the task's changed paths select, exactly as a
   release's UI stage does, and never deploys; a failure's output is in `log_excerpt`.
   `--ui-test FILE[::exact test name]` (repeatable; API `ui_tests`) runs only those
   fixtures or tests. That result says `PARTIAL run, not a full gate`, lists skipped
   fixtures, and records nothing for reuse; releases ignore it.
   A Rust check (check, test, crate, clippy, test groups) the local operator queues with enforced resources
   (`dependency_fetch_allowed`, set by the broker) runs that locked download step itself on a cache miss,
   including after a rebase that changed `Cargo.lock`, and continues; an in-app check still stops with
   "Offline dependency cache miss" (12-20, root-split-box check 14ae4859).
   `dependencies` (local operator only; also `buildctl check --check dependencies`) runs
   the locked download step for the task's manifests and lock, the step a release adding a
   crate needs first (12-20: Root split 2 had to send it as a hand-built request).
   A check or build phase whose `docker create` times out or fails (before anything ran in it) is
   retried twice on the same container name and resource reservation, after removing the half-made
   container, with a 90 s limit instead of 30 s; each failed try is kept in the receipt's
   `container_create_retries`, and the final error reads "starting the build container failed after N tries"; a check
   is then queued again once ("A build container that does not start"). A stop
   request and anything after the container started are never retried (12-21, check bf95b62f).
   `python_test` (API, `build_work` and `buildctl check --check python_test --python-test FILE`, with `python_tests`: 1-16 of `tests/test_x.py`
   or `tests/test_x.py::Class.test_name`) runs those broker Python tests with `unittest -v` in
   the pinned UI-test image: no network, read-only, app user, 1 GB, 2 CPUs. A
   release whose changed paths include `build-service/` files (`broker_change`: any operation, so a `ui_deploy`
   or `plugin_deploy` chosen for its `web/` or ability files and a `build_deploy` with Rust files too; 12-22: ui_deploy
   2fb78177 released `boot_host.py` untested) runs the same check before it switches or publishes (`broker_gate_tests`:
   every top-level `tests/test_*.py` that imports or names a changed `build-service/*.py`
   module, directly or through another test module (`test_file_refs`; in a file that builds file names in code, as
   `name+".py"`, the one quoted word of a call such as `load("ownership")` names a module, #675, and so do the
   quoted words of a list a `for` loops over, #467; so does `sibling("executor")` or `import_module("test_x")` anywhere;
   a test that lists the broker folder (`glob`, `rglob`, `iterdir`, `listdir`, `scandir`, `walk` on a line naming
   `build-service` or a name assigned it) runs for any broker module change, #467, and one that lists the folder of a
   named broker file (`folder = PATH.parent`) too, but without the tests that import it);
   a broker module that loads a reached one (a `spec_from_file_location`, `sibling(`, `import_module(` or `load(` line
   naming it, or a `with_name(` or `_module_root /` line building its path; a file name in a list does not count) is reached too, so an `ownership.py` change also runs the tests of
   `scheduler.py` and `host.py`, #467 note 3, 12-25;
   a changed broker file that is not Python reaches the tests that name it (`reads_file`): `scheduler-defaults.json`
   also reaches the users of `config.py` and `lifecycle.py`, which read it, and `README.md` only the tests that read
   the broker's own README (`read_text`/`read_bytes`/`open` on a line naming `build-service/README.md`, a name
   assigned that path or the folder, or `with_name("README.md")`), not tests citing its sections; a guard test
   (`test_every_test_touching_the_broker_is_selected_by_some_broker_file`, no exceptions) fails when a test that
   names `build-service` is reached by no broker file. Known escapes: a module loaded through a name held in a
   variable with no quoted word in a call, a listing whose folder name is built across lines, and a test that reads a
   broker file through an app helper; such a test needs the module named once, or an entry in the guard's
   `GATE_EXCEPTIONS` with the reason; a changed
   `tests/test_*.py` file, whatever it imports (#996), also starts the gate on its own, with itself and its importers, also
   inside a merged build; so does a deleted one (judged by its checkout copy) and a changed or deleted shared
   helper `tests/x.py` that a test file imports, which then runs those importers) and fails on a new failure; releases with no broker
   or Python test file never run these tests. The gate is the release's `broker_tests` phase (12-21: group G's gate ran 75 files,
   2,004 tests, about 5.5 min with no phase, so its job read "admitted"). `python_tests: ["gate"]`
   (`--python-test gate`) runs exactly the gate's file set as a check (receipt `python_gate_files`), in the same
   `broker_tests` phase. When no broker test reaches the changed files it completes with nothing run and
   `python_test_result.status` `not_applicable`, never as failed (#813). The
   release skips its gate only when a passed check of the same task ran every gate file on byte-identical
   inputs. Otherwise a passed check still counts for the tests that could read nothing that changed since. Gate runs
   use a tree without the app's own files (`GATE_LEFT_OUT`: `src`, `crates`, `web`, `docs`, `abilities`, most of
   `config`, ...; `GATE_KEPT` stays, except `GATE_LIVE_ONLY`, the live build lessons), so no test there can depend on them. The check records digests of every file in that
   tree, of the image and of the container recipe (`python_gate_proof`); only when all of them equal the release's own,
   and every gate file ran, is that part reused (`_gate_proof`). The install's front check leaves the same record and counts
   the same way ("Front check"). Test files that compare the broker with the app's files
   (`GATE_WHOLE_TREE`), and tests that skip themselves without those files, run on the whole tree, again in every
   release; one that fails only without them fails the gate until its file is listed. A check that failed, was cancelled
   or has no record never counts this way, nor one with a failure excused by the published source (on identical
   inputs that one still counts, as before). The receipt's `python_gate_choice` says which: `check` (with its job), `check_part` (its job, the digests and
   what ran again), `ran` (with the reason no check qualified) or `none` (no broker test reaches a changed module). Each test file runs in a process of its own,
   four at once (`PYTHON_TEST_PROCESSES`, as many CPUs for the container; #491: one after another took 8 to 10 minutes). Each test runs under `PYTHON_TEST_WATCHDOG` (it prints
   each test's name at its start, the names of failed ones, their tracebacks at the end, and the skipped tests at the very end, so a cut log still names them all): after
   `PYTHON_TEST_LIMIT` (60 s) faulthandler's own thread ends the run even when the test blocks
   or ignores signals, and that test counts as failed. When some fail, the same tests run on published source; failures it shares
   are listed in `python_test_result.failing_on_published_too` and do not fail the check
   (some suites need host access the container lacks), and any other failure does, except by chance: in the gate, a failed
   test whose file the task did not change is run again three times (`GATE_RERUNS`) on the tree it failed on: twice its file by itself, then
   with all the files it failed among, because something a test of its own file, or the load of the others, can break it every time but only there. When every
   run passes, the test failed by chance, or the change made it unreliable: it is listed in `python_test_result.by_chance`, does not fail the gate, and becomes a
   `test_by_chance` problem the Steward agent looks into (`docs/broker-steward.md`). A failure in more than three files
   (`GATE_CHANCE_FILES`), a hung test, a file that does not import and a test file the task changed are never chance. Such a check
   leaves no `python_gate_proof`. Case (12-27, #750): release e43f91e0 failed on one such test, so its good install was undone
   and the queue stood for half an hour.
   An unfiltered `check=test` runs the tests its change can affect ("Affected tests"); the release runs them all. It tests
   the way a release does (`executor.evidence_test`): on the sidekick when it is free, the release's test half
   there (test compile on its warm target, the suite in lanes at `test_threads` / `suite_side_threads`, the
   core-features and live-feature compile checks beside the suite); otherwise here, the release's test compile
   (`DEV_COMPILE_TEST_ARGV`), the same lane suite and both compile checks beside it. A failing test gets the
   one re-run alone; a suite failure is reported before a compile-check failure, and a broken live or Core build
   fails the check (`evidence_check` in the job).
   A filtered `check=test` runs as before.
   Every check stops at its limit, `timeout_seconds` (default and at most 600) unless named below, with `fixed build task
   timeout after Ns; stage ...; last test reported: NAME` (or `no test reported yet` when no
   test started, `still compiling, no test had started` when the compile used up the time). A run that still reports
   progress at its limit gets extra time once (`more_time_percent`, 50; "Tests kept after a time-out").
   `ui_test` follows `page_test_minutes` instead (30; "Time limits"), and `plugin` gets 60 minutes.
   Two more kinds get longer at the default 600: an unfiltered `check=test`, or one whose filter names nothing but "tests"
   (`broad_test_filter`), the release suite's 60 minutes, and a
   check that compiles Rust (`check`, a filtered `test`, `clippy`, `crate`, `combined`) the setting
   `check_compile_minutes` (20, for `combined` times its parts, at most 60; see "Time limits"), because a cold compile alone takes up to about 750 s. A shorter `timeout_seconds` is kept as asked. NAME is the last test that began, from Rust `test name ... ` or unittest -v
   `test_x (module.Class.test_x) ... ` lines, so a hang shows as a test that never finishes.
   A check's lease (its host authorization) has two windows. Queued, the broker renews a local
   caller's check ("Time limit of waiting jobs"), an app session's stays valid
   for as long as the session renews its lease. At start the broker still refuses it when it was
   revoked, its task changed ownership or, for a check that carries a release, its draft changed, then narrows the lease to the run
   window: the check's own time limit ("Time limits") + 120 s (`page_test_minutes` + 120 s for `ui_test`); a test group keeps the lease that
   covers every repetition. Before 12-20 the run window counted from queueing, so a check that
   waited longer than that behind releases was cancelled unrun with `host job authorization
   expired; no automatic replay` (job 9ac5b654).
   `python_test` runs `unittest -v` with `PYTHONUNBUFFERED=1`, so each test's name reaches the
   log as it starts.
   **Check queue places.** A new check supersedes the same task's older check of the
   same kind (`check_task`, `feature_profile`, source and the same selected tests or parts) while that one is still
   `queued`: the older job ends `cancelled` with phase `superseded` and reason
   `superseded by <new job id>`, and the new job takes the earliest `created_at` of the
   jobs it replaced, so it keeps their queue position. The submit reply lists them in
   `superseded_job_ids`. Running jobs and other tasks' jobs are never superseded. A check
   that ended `stale` (its task changed while it ran) and finished within the last hour
   gives its original `created_at` to the task's next check of the same kind, once
   (`requeued_as` on the stale job). A queued job's `queue.blocker` names what runs ahead:
   kind `running_job` with `operation`, short `job_id` and a detail such as `running check
   for <task>` or `running release build for <task>` (`another task` for another caller).
   **A waiting check uses the newest draft** (2027-01-01). A check that has not started yet keeps its place while its task is
   edited: it reads the draft when it starts (`Broker._check_take_draft`, under the broker lock, so an edit is either in it or
   came after the start), and its receipt then names those bytes (`inputs_sha256`, `changed_paths`, `lint_paths`;
   `newer_draft.ordered` keeps the digest it was ordered with). Its evidence and the answer to a repeated request
   (`_same_check`) count for the bytes it ran on only. An edit after the start ends it `stale` as before. A shared run reads its
   members' drafts when it starts, and from then on they count as started. A check that carries a release
   (`--then-release`) keeps the bytes it was ordered with, and its draft stays frozen; once that release is called off it follows the
   draft like any other (`Broker._carries_release`). Selected tests and parts stay as
   ordered: one that no longer matches fails with the same message as in a new check. A release order of a broker install is bound to its
   own digest, so an edit still ends it. Once the task is no longer open, nothing newer is taken.
6. `preflight TASK`. A change confined to `build-service/` is a broker-only task:
   `install-broker TASK` while the broker is idle (it drains, installs from the
   task tree and always restarts the service; the app keeps running), then preflight again.
   (`install-broker` has no health test and orders no release. The Host Admin `broker_install`, which `tools/broker-cycle.py
   install` requests, has both: see "Release when live".)
   While a Host Admin `broker_install` waits for its gap it HOLDS new starts (`buildctl maintenance hold`, maintenance.json
   `held`): queued checks and releases of other tasks wait ("broker install pending"), running ones finish,
   so the gap comes within one job length; resume or the drain clears it, and it lapses by itself after the
   gap wait plus five minutes. Once a broker install is live and uncommitted, other tasks' releases (page and
   plugin releases too) wait for its own release while that release is queued or running, or for
   `scheduler.install_release_grace_seconds` (300) after the install so its owner can finish (12-21: a page
   release queued during group C's install published first and failed group C's release). The install owner's
   release of any kind goes to the front of the queue.
   One turn between installs (#530): before an install holds the queue, its trial asks the running broker whether releases go
   first (`lifecycle.turn_wait`, `buildctl maintenance status --task-id TASK --install-turn`). The install then
   waits, its request still approved and nothing held, and asks again every minute, while (1) the release of another task's live
   install runs (one parked or paused for a decision does not count), or is ordered or queued within `install_release_grace_seconds`, or (2) a turn is open and one of its releases can
   start now. A turn opens when the last live, uncommitted install is gone, for the releases queued at that moment, and ends after
   `scheduler.install_turn_seconds` (600; 0 gives no turn). A release that waits for its audit, its base task, a pause or a running
   release does not keep the install waiting, and one queued later does not extend the turn. Live installs and the open turn are
   in `coordination/install-turn.json`, so the restart of an install keeps them; each turn is the event `install_turn`. The
   install keeps its front place in the install queue meanwhile. An install whose owner does not release within the grace is
   stacked over as before, and a broker that is down never holds up its repair. `install-broker` by hand does not ask. Case
   (2027-01-01): each of four installs held the queue while the release of the one before still ran, so eight releases waited
   50 minutes without one free moment.
   Holds that end by a clock wake the queue themselves (12-21: after group E's install a release waited 27 min,
   far past the grace, because only a request or a finished job ran the queue): the release grace and the
   install hold's lapse each set a timer for their end plus one second (`Broker._wake_queue_at`, one timer, the
   earliest deadline wins), and the broker's minute tick runs the queue while anything waits (`queue_tick`), which
   covers the holds housekeeping ends (parked claims, orphaned claims, leases). `queue_tick` runs admission under the broker lock, as
   every other caller does (#408, 12-23: from 12-21 it ran unlocked, so a request path could admit the same job
   again or a cancel could land between admission's read and its writes); its wait for the lock is timed as
   `queue_tick.lock_wait` and its hold as `queue_tick.queued_test` and `queue_tick.start_next` in `performance.json`
   (before 12-23 the wait counted in `queued_test`). The owner of an install still
   uncommitted gets a board note at the end of the grace and at 15 minutes ("your broker install ... is live and
   uncommitted for N min; finish TASK", `_install_reminders`, once per install and age, not while its release is ordered,
   queued or running; sent ages are kept in `coordination/install-reminders.json`), and the Builds page
   Steward card shows the Steward incident `install_uncommitted` with its age from the end of the grace until
   the install commits or is reverted.
   The Host Admin `broker_install` first waits WITHOUT draining for a gap (`host_helper.wait_for_gap`), until nothing
   a restart would cut runs (seen twice 5 s apart). New checks and releases of other tasks are held during this wait, but ONE
   page or plugin release (without broker or test files) starts beside the jobs it waits for (`_install_wait_fits`; the job's
   `install_wait_start` keeps the figures): the first of the queue only, when its usual slow time (p90) is shorter than
   what the longest running job usually still needs (p50), and never beside another install not released yet. The
   install waits for it like for any running release; after `scheduler.park_after_minutes` without a gap it drains as before. The request record shows
   what it waits for (`install_wait`) and the task gets one board note. Within a minute the broker puts running checks of other tasks
   that began less than 5 minutes ago back in the queue (`INSTALL_FRESH_CHECK_SECONDS`, `Broker._install_frees_checks`), with a note to their
   owners, unless an older check keeps the install waiting anyway; they start over after the install (12-27: two checks not two
   minutes in held an install and the queue for 15 min). A check past its compile is never
   thrown away: it is waited for past the check cap, up to 30 minutes (`checks_past_compile_requeued` names
   one that runs longer). These install-path rules live in the root host helper, which a broker install does
   not update: Host Admin `supervisor_update` does. The broker compares the running helper
   (`/usr/local/lib/webagent-host/host_helper.py`) with its own release's copy and, when they differ, raises the
   Steward incident `helper_outdated` (Builds page) and adds "host helper is older than the broker ..." to the
   broker release's result (`host_helper`).
   The Host Admin `broker_install` waits after its drain for running release jobs and production releases to end and
   never kills them. It also waits for running checks, for at most `scheduler.park_after_minutes` (the install
   queue's front timeout, 15 min; `host_helper.running_checks`), and up to 30 min for one past its compile; only checks still running after that are cut off
   and queued again (the drain record names them: `checks_requeued`). For those: every container a job starts carries the label
   `webagent.job=<job id>` (`label_job_container` in `Runner.command`). The stop marks each running check
   `shutdown_requeue`, and the check's own stop error leaves it running; a revoked, expired or cancel-requested one still ends
   cancelled. At startup the new broker removes a running
   check's labelled containers and its scratch folders (`checks/<job id>`, `execution/<job id>`) (`_remove_job_containers`) and queues the check again, so `_start_next` rebuilds it as
   below; when docker cannot confirm the removal the check is marked interrupted instead, so it never runs twice.
   While an install drains, queued checks of other tasks wait too (`_check_held`); a drain that names no task holds only
   release work. As long as the drain still waits for a running build or deploy, page and plugin releases keep starting
   beside it (`_drain_fast_lane_open`). Queued jobs do not hold it, and a queued job that never started stays queued across
   the restart (one with a cancel request is cancelled). A queued check's call lives only in
   memory, so after the restart `_start_next` rebuilds it from the task's draft, keeping its queue
   lease (at least a fresh run window) and its saved `check_timeout`; it is cancelled with a reason instead (its session gets the end
   notice) when it was revoked by a permission change, its task is no longer open, or the draft
   changed since it was queued. Past `scheduler.install_drain_seconds`
   (default 600, 1–86400) it keeps waiting and logs `broker_install_waiting` once; its result's
   `drain` block gives the wait, the jobs, the cap and `past_cap`. The health test fails only on a
   lost receipt or a changed completed, failed, cancelled or stale one; a check queued or running
   before the restart may change or vanish. The installed release's own `host_helper.py` runs that
   health test (the copy `supervisor_update` would install), so a health-test fix judges its own
   install. One `broker_install` or `supervisor_update` runs at a time: another approved one stays
   `approved` with `waiting_for` and starts when the running one ends; the helper's `cancel` op
   cancels it until then.
   The helper's drain and resume (`host_helper.maintenance`) are judged by the broker's own
   `coordination/maintenance.json`, read directly, because a call can fail yet take effect. A refused call (a
   broker just restarted refuses its socket for a few seconds) is sent again, 2 s apart, until `health_seconds`; a
   call with no answer within 60 s may still wait inside the broker and land later, so it is never sent again and
   the file is watched until `health_seconds`. The hold is asked once. After a failed drain the helper resumes only
   when the file shows this task's own drain or hold (watching `health_seconds` more for a drain that got no
   answer); another task's drain is left to that task, whose resume also clears a drain of this one landing before it (12-20: a
   timed-out drain landed minutes later and nothing resumed it for 6 min; a timed-out resume recorded a working
   install as failed). A drain that lands later still is not caught: `maintenance status` shows it.
   After the restart, the broker's first queue pass holds the broker lock like every other caller (#408, 12-23: it
   ran unlocked, so a job it admitted could end and admit the same queued job again; `tests/test_startup_admission.py`).
   A release's UI check retries each served file up to `UI_VERIFY_ATTEMPTS` (6) times, 5 s apart, on a
   timeout or refused connection, so an app still starting never leaves the release uncertain. Adopting an
   uncertain release (`reconcile` adopt) waits only for another running release, never for a check. When an
   install would revert another open task's uncommitted install (it changed the same lines, so stacking
   cannot merge it) and that task's heartbeat is idle for `lifecycle.HOLDER_IDLE_SECONDS` (1800 s), the refusal names it: `build_work take_over` that task and
   finish it, which commits its install, then install again. A job waiting in line for resource admission
   keeps the lease time it had on entry (`resources.enter`), so only revocation or a stop cancels it there.
   A retry of a failed release (R1, 12-20) runs the tests that failed last time first: at start the broker
   copies the task's previous release's `failing_tests` (Rust test paths) and failed page-test files
   (`ui_test_failure`, else `ui_verification_history`) into `retry_failed_first`, only when that previous release
   failed. The suite script (`suite_script`, identical in the early sidekick suite and the final one) runs each
   named Rust test alone in the test program that lists it before anything else and stops at the first failure,
   so a still-broken retry fails within seconds of the test compile; page tests run the named fixture files
   first, through today's failure path. The full suite and every page test then run exactly as before.
   A release step after compile and tests and before any deployment effect is repeated when it fails on a
   broker or machine fault (`_repeat_step`, `STEP_FAULTS`: resource helper errors, a vanished container, a
   lost BuildKit session or connection), `STEP_FAULT_ATTEMPTS` (3) times in all with `STEP_FAULT_PAUSE_SECONDS`
   (10 s) between; each repeat is in `step_retries`, and a fault that persists fails the release naming the
   step. Repeated: `building_loop`, `preparing_plugins`, `rollback_export` (writes a temporary file, then
   replaces), `checking_candidate_images`, `checking_runtime_mounts`. Never repeated: the api build (it runs
   the compile and tests), `creating_candidates` (failed candidates are renamed aside), and every step from
   `stopping_loop` on (deployment effects). Compile errors, test failures and other refusals never match.
   A CPU rebalance skips another phase whose container is gone (not running, already removed, or exited
   between the helper's lookup and its `cpu.max` write, which leaves no cgroup: `FileNotFoundError`); the
   starting phase's own missing container is retried once and then fails it (12-20: release aba506b0 failed
   after 23 min over a finished check's container).
   The resource helper serves four calls at once and lets a fifth wait up to 1 s before closing it. A connection it
   drops is tried twice more for calls that read or set the same value again (`RESOURCE_REPEATABLE`), never for the
   others (#571: one reset connection failed release 1e30c0b2 after its tests had passed).
7. `finish TASK --expected DIGEST` (add `--sync-decision ... --sync-digest ...` only
   when preflight lists drift). Record the job ID it returns; never submit finish
   twice to recover a lookup, use `job JOB_ID`.
8. Follow it with `monitor --task TASK` as a **background** command (below) until it exits 0, 1 or 2.
9. `close TASK --message-file FILE` (or `-` for stdin) after a completed, healthy
   release. The broker has usually committed it already, under the task summary; then `close` only reports
   that commit and stops the heartbeat. Otherwise it commits exactly the released paths (refusing checkout drift or
   another writer's staged changes), releases every claim with that commit and
   stops the heartbeat. Run acceptance checks after close, without claims; a fix
   is a new task. Pushing is separate and needs the owner's say-so.

**Draft file tools and refusals** (12-22, tests/test_broker_draft_fixes.py).
- One limit covers a draft edit, restore, new text, page read and both searches: `host.SOURCE_TEXT_LIMIT`, 4 MiB, the same as a release's
  merge. The installer takes each broker file up to the same size (`install.MAX_MODULE_FILE`). Before, 1 MiB stopped every in-app edit of
  `host.py` and a search skipped it without a word. One write still changes at most 1 MiB of diff text.
- `file_search` with a Broker ID takes `query`, `path`, `regex`, `limit`, `file_glob` (published search's rules: `*` crosses `/`, `{a,b}`
  braces) and `full_lines` (1,000 characters of a line instead of 200). A file it could not search (over the limit, binary, unreadable) is
  in `skipped` (the first 20, with `skipped_total`) and in `warning`.
  A whole-draft search scans at most `TASK_SEARCH_FILE_BOUND` (10,000) searchable files and reads for at most 10 s (12-22: the tree
  held 2,961 files, 34 MB, read in 0.1 s; files are read one at a time); past either it asks for a narrower `path` or `file_glob`.
- After a failed release the owner's `file_read` and `file_search` still read the closed task's draft (`draft_state` says it is read only);
  edits need `reopen` first.
- A path no draft holds (`AGENTS.md`) is refused as outside the broker source tree. `Stale task source inputs` gives the current digest and
  the files the draft changes; a check that ends stale names the files changed since it was sent. An accepted edit that changes the draft
  a running check of the same task is checking stops that check at once (#374): it ends `stale`, its reason starting `Stopped early by
  edit <request_id> (<paths>)`, and the edit's receipt lists it in `stopped_checks`. An edit that leaves the checked inputs identical
  stops nothing, and releases are never stopped this way. `check=crate` on a crate outside the workspace is refused when it is sent, before any job.
- A refused `suspend` names the job that blocks it and the call that clears it. While a task is suspended and unedited, the message that a
  release changed the same lines is posted passively: `notes` shows it, no chat is woken.
- `build_work status` takes `target_task_id` as `task_id`. `detail=log` takes `offset` -1 for the last page (`last_page_offset` on earlier
  pages); an empty log's `note` gives the failure line and points to `detail=tests`.

**Monitoring.** `monitor --task TASK` (or `--job JOB`) polls every 15 s and exits at
the next thing worth reporting, printing a status line and the stage tables:
- `0` a release completed with healthy containers, or a check that passed (the job's own receipt must say completed: a terminal progress read
  over a receipt still queued or running keeps following). A check deploys nothing, so container health is neither asked nor
  printed for it: its result decides (`passed`, and `python_tests` with the outcome and counts, #833); `1` failed, cancelled, uncertain,
  interrupted, needs a decision, or completed unhealthy; `2` no job appeared for
  the task within `--timeout` (default 3600 s). A task with only a check makes `--task` follow that check and exit 4
  when it ends (`check_completed` and so on, `released: false`): follow a check with `--job` to get 0 or 1.
- `4` the live step reported nothing for 15 min, nothing started after a finished stage,
  a board note needs an answer, or the broker did not answer several reads in a row. A job that starts, a finished stage and failed background work (the release does it
  again) are printed and wake nobody (12-31). A stage that is only slow, or a job that is only queued, does
  not wake either: the Builds page shows both against their normal range. However long a job waits in the queue, its
  monitor does not wake (12-27); a stuck queue is the Broker Steward's and the Dashboard's to report.
  Passive (informational) board notes never wake a monitor, the local `--notes` watcher or an in-app chat:
  queue moves, a check stopped for a release and queued again, overlapping drafts, a release that changed
  UI files, merge holds, and since 12-31: an overlapping release that only touched a crate yours depends on (or that
  depends on yours), checks that no longer count, a stacked draft moved cleanly, an install that waits for its audit or a
  gap, a cleared queue hold, and "Released" with audit follow-ups. `buildctl check` prints a task's open notes before it
  starts, and `tools/broker-cycle.py finish` before a release. A note wakes when the session must act: a send-back or a
  question, a refused or live install, a conflict, or a release that changed its own files or crate.
Relaunch the same command after 4; it keeps its state under
`~/.cache/webagent-buildctl/monitor/` so an event wakes it once. Run it as a
background command so your harness wakes you when it exits; do not end your turn
while a job is in flight and do not poll by sleeping. `progress JOB --table`
prints the tables once; `watch JOB --step` is the older, simpler follower.

**Reading the tables.** Stages sharing a number with letters run at the same
time: the full suite (3a) beside the release build (3b) when compiling; the test
replay beside packaging when compiled artifacts are reused. "api ‖ loop" means
both images build at once. Each cell is time taken and the normal p50–p90 range
for that kind of job; `n=` marks a range from few jobs, "(no baseline)" none yet.
build_deploy ranges count only jobs since broker eb579161 (2026-11-02), when these
timings changed. The **Background** table lists work started beside the stages:
the early UI fixture run and the rollback image save, waited for just before the
UI checks ("Needed by"), with their result (fixtures run and reused, rollback
save used or saved again). Background failures never fail a release; they only
cost the time they would have saved.

**Where checks run.** The server (12 threads) is the default gate: release
builds, deployment and promotion always run here. When `scheduler.sidekick` names a
broker sidekick, a dev Rust release's test half (test compile and full suite) runs there
beside the release compile; see "Broker sidekick" below. An
operator may also mirror a task's sources to another machine for a fast local
edit-and-check loop (same Rust 1.99 toolchain, Mold 1.10.1 linker,
`CARGO_INCREMENTAL=1` as in dev engine compiles, `RUSTFLAGS="-C debuginfo=0 -C link-arg=-fuse-ld=mold"`),
for example while the broker is busy with another release. Local results are
advisory: note any divergence, and still release through the broker.

**When things go wrong.**
- Failed, cancelled or interrupted before any deployment effect: reopen the same task
  (`schedule` action `reopen`, see "Failed releases, reopen and abandon"), fix, apply, finish again,
  or abandon it. In-app agents use `build_work` `reopen` or `abandon` the same way.
  Unchanged Rust inputs reuse the verified compile.
- `needs_decision`: synchronization prompts take `decide TASK --sync-decision ...`;
  UI fixtures that failed twice may be accepted by the local operator with
  `decide JOB --accept-ui-failure FILE ... --reason "..."` (see below).
- `uncertain`, or `interrupted` after deployment effects began: reconcile before anything else (`adopt JOB` for an
  operator continuation); never retry an uncertain deployment blindly. An uncertain
  UI release blocks every later release; when its files never went live, `not-installed
  JOB` checks that the active assets are not that release and every changed file is still
  served as the active release holds it, then records it failed and resumes the queue.
- Blocked by another task: name it by its owning session (the `session` field),
  not its label; wait or coordinate, never take over its claims.
- Blocker board: notes live in the standalone board service (`board_host.py`, unit
  `webagent-board-<instance>`, socket `runtime/board/board.sock`), so they work while the
  broker is down. `note YOUR_TASK "text" --to OTHER_TASK` posts (the broker vouches for your
  task and session; if the broker does not answer, buildctl goes to the board directly and
  the task is marked unverified), `notes TASK` reads a task's open notes, its one-time
  notices and wait cycles, `notes TASK --archived` its archive, and `note-remove YOUR_TASK
  NOTE_ID --kind retract|resolve|clear [--reason …]` removes one (clear needs a reason and
  tells the author once). The monitor prints a new note on your task, with the exact reply
  command, and wakes; a queued job names an uncertain release that holds the queue, with its
  task, owning session and the exact reconcile call (the monitor's "queued behind" line too).
  A task whose uncertain release holds the queue still takes notes after it closed
  (`Scheduler.holds_queue`) and stays on the board's live list, so an in-app owner's chat gets
  them until it is reconciled; for a local owner the note waits on its board. The hold itself
  stays for every release kind: an uncertain release may have moved the asset pointer, the
  serving containers or the checkout, every later release (broker installs too) rebases onto
  that live source and promotes the checkout, and `reconcile=adopt` compares what is serving,
  so no kind is provably independent (12-20, release 6dd9d958). When the
  progress read reports a `wait_cycle`, agree on the board which side gives way instead of
  waiting, and clear stale notes you find. Removed notes and notes on ended tasks move to the
  archive, open notes are archived after 30 days, and the archive is deleted after 30 days.
  Limits (`scheduler.board` in scheduler-defaults.json): a task takes at most
  `session_notes_per_task` open notes written by sessions, and the board `max_open` in all;
  past them a post is refused with the reason, never dropped. Automatic broker notes (overlaps,
  releases that changed shared crates, lost heartbeats; the broker's own, with no sending task)
  do not count there: a repeat replaces its open copy, and past `automatic_notes_per_task` the
  oldest informational (passive) ones are archived as `superseded`
  first, an action note only when no passive one is left (12-21: 19 of 20 open notes on a long task were automatic,
  so a session could not post a conflict note).
  The service trusts callers by Linux user: root is the broker, the app's user the app, the
  checkout owner and the release login local operators; everyone else is refused.
- Work dropped: `abandon TASK` releases its claims and queued requests. Every route that abandons a task
  (`abandon`, a finish answered with `sync_decision=cancel`, an ownership transfer) also takes it out of
  the install queue at once, so the next install's turn starts.
- `buildctl monitor --task` follows a release only once the task is closed by `finish`: an open task
  (after `reopen` or `continue`) still names its previous release job, and following that one reported
  its old outcome at once (the early exit 0, found 12-20).
- Restricted release keys run `operator_shell.py` as a forced command: only release commands,
  file arguments from stdin (`schedule --input -`, `apply --patch -`), and the key's own identity
  (listed in `scheduler.operators`). Broker installs and drains still need full operator access.
- Waiting for `phase_recovery` (reason `unresolved_phase`): a stopped job left a phase record
  the automatic cleanup could not confirm; the wait names it. Every way a job without deployment effects ends
  runs that cleanup (`reconcile_stopped`: checks, merge precheck, compile ahead and early release work whatever
  their outcome, stopped releases, and broker start); it clears a row only
  when Docker confirms its container is gone. Reconcile it with `schedule --input -`
  and `{"action":"reconcile","job_id":JOB,"phase_id":sha256(phase name),"request_id":ID,"expected_revision":REV}`.

## Tuning settings

Build parallelism and CPU sharing are settings, not code. Defaults live in
`build-service/scheduler-defaults.json` (released with the broker); the installed
`/etc/webagent/development/build-service.json` (root-owned) overrides any key under
`scheduler`. `config.py` validates every key and refuses unknown keys or values out
of range. Most of them change live: see "Live settings" below. For one that needs a
restart, edit the installed file with sudo, then restart the broker
while it is idle (`sudo systemctl restart webagent-build-development.service`;
`buildctl status` shows `busy`). Watch the next builds with `buildctl monitor` and
compare stage times. The build-speed keys:

| Key | Default | Range | Effect |
|---|---|---|---|
| `cpu_budget_millis` | 0 (cores − 1) | 1000 – (cores − 1) × 1000 | Total CPU the build steps share (1000 = one core). |
| `cpu_priority` | `balanced` | `balanced`, `broker` | `broker` keeps the whole budget; `balanced` shrinks it under host CPU pressure. |
| `cpu_floor_millis` | test, ui_test, plugin_test 1000; default 100 | 100 – cores × 1000; needs `default` | CPU each running step is guaranteed; the rest is shared by weight. |
| `cpu_phase_weights` | `{}` (every step weighs 1) | integers 1–10 | Multiplies a step's share of the spare budget, e.g. `{"test": 2}` gives the full suite twice the release compile's share while both run. |
| `release_cpu_shares` | 2 | 2–1024 | Docker CPU weight of the release compile while its own suite runs on this server (and of every opt-in test group step): the lowest, so the suite beside it wins contended CPU. With the suite on the sidekick the compile keeps normal shares (`release_priority` on). |
| `release_priority` | `{"weight": 8, "other_release_weight": 4, "check_shares": 128, "check_floor_millis": 300, "preempt_checks": true, "compiler_margin_percent": 20}` | weights 1–32, check_shares 2–1024, check_floor_millis 100–4000, preempt_checks true/false, compiler_margin_percent 0–100 (0: admit at the cap); read live | Releases come first, a Rust release before other releases; see "Release priority" below. All weights 1, check_shares 1024 and check_floor_millis 100 is the behaviour before it. |
| `cargo_build_jobs` | 10 | 1–64 | `CARGO_BUILD_JOBS` for engine compiles and tests (plugin and workspace builds keep 3). |
| `early_confined`, `early_confined_jobs` | true, 4 | true/false, 1–64 | Build components and plugins beside the release compile, with this many compile jobs ("Components and plugins beside the compile"). Live. |
| `phase_pids_limit` | 1024 | 256–16384 | `--pids-limit` (processes and threads) of every build phase container. The suite at 8 test threads peaked at 254–256 of the former 256 and failed with os error 11; the dependency compile also reached 256. 1024 matches the API container. |
| `test_threads` | 8 | 1–64 | `--test-threads` for the full suite and retained-test replays. Part of the test fingerprint, so a change runs the suite once instead of reusing its result. |
| `page_test_lanes` | 1 | 1–4 | Groups of page test files one check or release runs at the same time ("Lanes"). Live. |
| `page_tests_follow_live` | true | true/false | A building release runs its page tests again beside the build when another release goes live ("Again after another release"). Live. |
| `filtered_test_threads` | 8 | 1–64 | Tests a filtered check (`test_filter`, `test:<filter>`) runs at once; a test that fails is run again alone before it counts. 1 runs them one by one, without that rerun. Live. |
| `filtered_tests_on_sidekick` | true | true/false | Filtered tests, busy-time combined checks, and `clippy` and `crate` checks use the sidekick ("Filtered tests on the sidekick"). Live. |
| `check_reactions` | see right | | Speed hints and reused check results (section of that name): `hints` (true), `reuse_passed` (true), `affected_tests` (true; section "Affected tests"), `split_areas` (5, 2–100: from how many separate areas a change gets the split hint), `more_time_percent` (50, 0–100: extra time for a check or page test run that still reports progress at its limit, 0 = none). Live. |
| `suite_side_threads` | 3 | 0–64 | `--test-threads` of the suite's side lane (doctests and every executable but the top-level package's, which keeps `test_threads`); 0 runs the suite in one lane. Both machines have 12 threads, so 8 + 3 stays below them. Part of the test fingerprint. |
| `ui_test_concurrency` | 1 | 1–8 | Page-test (UI fixture) files run at once in the fixture container (`node --test --test-concurrency`). Each file keeps the single-file allowance, so the container gets N × 1 GB memory and swap, 256 processes, 1 CPU, 256 MB `/dev/shm` and 512 MB `/tmp`; it stays in the build cgroup at its low CPU weight. Every file runs in its own node process, which stops itself after 240 s (`UI_TRACER`): the run then names that file as failed, finishes the others and reruns it alone as any failed file. A change keeps every recorded pass (until 12-30 it voided them all); memory above 1 is measured as its own profile. |
| `queue_pause_minutes` | 60 | 1–1440 | How long `buildctl maintenance pause` lasts without `--minutes` ("Pausing the queue"). Live. |
| `fast_lane` | see right | | When a release may go live before its last tests ("Live before the last tests"), and releases that build the app's own code without optimisation ("Fast releases"): `full_ahead` (true: an ordinary optimised release may go live before its last tests; false: only a fast one), `mode` (`off`, `auto` or `always`; off), `audit_first` (true: such a release waits for its audit before it takes a build slot), `route_additions` (true: one that only adds lines to the central route table may be fast), `gate_seconds` (180, 0–3600: how long the tests run at least before a release may go live; 0: every release waits for all of them) and `always_tests` (1 to 40 parts of test names that always pass first). Live. |
| `audit_timing` | see right | | When a build audit starts and what a send-back stops ("When the audit runs"): `mode` (`auto`, `early` or `late`; auto), `busy_waiting_jobs` (3, 1–100), `busy_wait_minutes` (15, 1–1440), `calm_minutes` (10, 0–1440), `auditor_restarts` (2, 0–20: how often an auditor that gave no verdict may be started again), `audit_checks` (true), `stop_on_send_back` (true). Live. |
| `lesson_hints` | see right | | Build lessons in one reply ("Build lessons"): `edit` (10) at an edit, `failure` (5) after a failure, each 0–60, together under `reply_bytes` (4000, 500–20000). Live. |
| `lesson_pruning` | see right | | When a build lesson is retired by itself ([docs/build-lessons.md](../docs/build-lessons.md) "Pruning"): `enabled` (true), `min_answers` (10, 3–200), `not_needed_percent` (80, 50–100), `wrong_sessions` (2, 1–20). Live. |
| `failed_release_hold` | see right | | The queue place a failed or sent-back release keeps for its fix ("A failed release keeps its place"): `hold_minutes` (30), `audit_hold_minutes` (240; also after a withdraw), `reminder_minutes` (5), each 0–480, `tries` (3, 0–20). Live. |
| `build_settings_max` | see right | | The most a session may set for its own build ("Settings for one build"): `more_minutes` (30, 0–120), `check_minutes` (60, 0–180), `page_test_minutes` (60, 0–120), `page_test_file_seconds` (600, 0–1800), `step_minutes` (120, 0–240), `quiet_seconds` (600, 0–1800), `more_time_percent` (100, 0–100), `more_time_times` (3, 0–5), `extra_tries` (2, 0–10), `audit_tries` (10, 0–20), `early_audit` (true), `build_alone` (true). Live. |
| `time_limits` | see right | | How long runs may take, for every build ("Time limits"): `page_test_minutes` (30, 5–120), `page_test_file_seconds` (240, 60–1800), `step_minutes` (60, 10–240), `quiet_seconds` (180, 30–1800), `more_time_times` (1, 1–5). Live. |

How the split works: each running step gets its floor, and the rest of the budget
is divided by weight (weight × (1 + priority + up to 2 for steps running past
15 min)), rebalanced every few seconds as steps start and end.

**Live settings** (user request 12-30, "make as many settings as possible live editable so we can tweak on the fly").
`buildctl settings [KEY ...]` shows each setting in use, its reviewed default when that differs, and when a change
takes effect. `buildctl settings --set KEY=VALUE` changes one (repeat `--set` for several at once; `GROUP.KEY=VALUE`
changes one value of a group such as `release_priority` or `sidekick`; `KEY=default` drops the installation's own value):
`lifecycle.py settings` checks the whole file as root, keeps the file before the change in `history/` (the newest 50, `settings-*.json`), writes it in one
step, and the broker takes it over at once. A hand edit of the file is taken over within about a minute, or at once with
`buildctl settings --apply`. While the broker is drained for an install or a revert, `--set` and a memory policy change are refused:
one that fails puts the file back as it was before. A hand edit of a `scheduler` setting made while an install works is carried into the file it writes, but is lost when that
install fails (#1066). Other values of the file changed by hand in that time are overwritten: change them when no install works. The groups are named in `config.py`:

- **live** (`ADOPT_KEYS`, `RESOURCE_KEYS` and the values of `sidekick` other than its machine and key): used at the next
  decision or the next step; a step that runs keeps what it started with. CPU and memory policy needs the root
  helper's agreement, and higher `cpu_floor_millis` values wait until the steps running now fit in the CPU budget.
- **between jobs** (`IDLE_KEYS`: `test_threads`, `suite_side_threads`, `warm_target_in_place`): one job
  must see one value, so the broker takes them over at the first moment when no job runs and no release is parked for
  its audit or waits to build again after it (or at a restart).
- **restart**: everything else (accounts, paths, containers, `mode`, `app_name_servers`, `container_capacity`, `board`, the RAM packaging
  and package cache switches). `ui_file_reservations`, `component_indexing` and `concurrent_ui_preparation` decide which
  claims and build path a job got when it was queued; `authorship_gate` and `session_reconcile` are protections, so
  changing one stays a deliberate step; `startup_ready_seconds` is read only while a broker starts. `--set` refuses these. While such an edit waits for its restart, CPU and memory policy
  does not change live either.

`Broker.adopt_settings` does this on the 60 s tick. A file that is invalid, or whose live part does not fit the values
still in use, changes nothing: the reason is in the broker log and in `buildctl settings`. Each change taken over is
logged with its old and new value. The root resource helper takes the memory reserve and disk limits (`HELPER_KEYS`)
from the same file at its next request.

**Release priority** (user request 12-20, "the building task takes priority of resources";
`scheduler.release_priority`, read from the installed settings file through
`Broker._release_priority`, parsed again only when the file's inode, size or mtime changes, so a
change needs no install or restart; an unreadable or invalid file keeps the values last taken over
with). Three ranks while any release step runs (`Resources.rebalance_cpu`; each phase row records
`release` for `build_deploy`/`build`, merged builds included, and `other_release` for `ui_deploy`,
`plugin_deploy`, `host_service_deploy`, `deploy`): a Rust release's steps weigh
`weight`, other releases' steps `other_release_weight`, both keeping the age bonus and their own
floors; every other step (checks, the ahead-of-time merge check) keeps its plain weight without the age
bonus and is held to `max(its floor, check_floor_millis)`. A release's own suite on this server is its
rows with phase `test`; `cpu_phase_weights {"test": 2}` (default `{}`) gives it twice its own
`compile_release` row's weight. With no release step running, or all weights 1 and the floor 100, the
split is exactly as before. At container start `Executor.cpu_weight_args` gives check steps
`check_shares` CPU shares (releases keep Docker's default 1024), so a release also wins when the build
slice itself is short of CPU; the release compile takes `release_cpu_shares` only while its own suite
runs here (sidekick `decision` not `started` or `passed`). Shares are fixed when a container starts: a
sidekick fallback mid-compile leaves the compile at normal shares beside its own local suite. Measured before it (12-20 job receipts): release compiles
beside server-side Rust checks took a median of about 458 s against 386 s alone, up to 806 s beside a
26-minute check test whose age bonus gave it six times the compile's weight. Cost: a check that
overlaps a release runs slower for those minutes; timing-sensitive check tests keep their 1000-millis
floor.

Releases also come first for build slots (`scheduler.release_slots`, default 2, 0-15; 0 turns it off, and at most
half of `max_phases` take effect, so checks always keep the other half; a live setting). While a release is
due, a check does not take the last `release_slots` of the `max_phases` slots (`Broker._release_wants_slot`, tested
in `_start_next` before `queue_eligible`, so the waiting check reserves no scope); it waits with "waits: the last 2
build slots are kept for releases". A queued release is due when it could start but for a slot, or waits only for
something that ends by a deadline and frees no slot: an install's hold (it lapses), the release of a live uncommitted
install (`install_release_grace_seconds`), or its build audit (`audit_wait_until`). A release parked for its audit
counts too (the park ends after `audit_minutes`, "Time limits"), and so does another task's broker install inside
`install_release_grace_seconds`: its own release is due. Not due: a release behind a running job (its scopes, the
Rust build token, paths) or behind an earlier queued release, because that job frees its own slot when it ends and
the release is due again in that pass, ahead of older checks; one whose ownership needs recovery; and, because they
wait for a person, the queue hold of an uncertain release, a drain, and `needs_decision` releases. With no release
due, checks use every slot, as before. A running check is never stopped for a slot. While every slot is in use, a
queued release that something else holds shows that hold (`_release_held`, `_audit_queue_wait`), and a queued check
its install hold (`_check_held`), else "waits for a free build execution slot" (#411: an ended install's text stayed
on checks while every slot was in use); a check the Rust check pool refuses names that (`_scope_reason`). Case (#426, 12-23): at 06:19:41 a broker install's hold ended and the held checks started at once, while the
other releases stayed held for that install's own release; the checks filled all 8 slots (three of them only
waiting for memory), the install's release arrived at 06:22:20 and waited 31 s for a check to end, and six
releases queued behind checks.

A release never waits for a check's memory (`preempt_checks`, 12-21 case: release a18b8e57 waited
239 s for memory headroom, not a token, while check c2e49f62 compiled; its compile then ran 260 s).
Memory admission (`can_admit`) needs the new phase's estimate plus the unused part of every active
phase's estimate below the free memory less the reserve; a parked (frozen) phase still counts, so
parking frees no admission room. Estimates carry a margin and one outlier stays in them for 12 runs, so a Rust release
beside a running check is judged by measured needs before any check is stopped (`Resources.release_room`, #422): each
phase counts with the second largest of its last 12 measured peaks (`measured_need`; its estimate with fewer than 5),
less what it already holds. If that fits, the release starts beside the check, and the slice check gets the same
needs. Only while a check runs in a phase the controller can stop (`PARKABLE`: the compiles): outgrown, that check
goes first, as below. Beside other check phases, and with every place taken, the estimates count. Checks themselves are still admitted by estimates.
Case (12-24 12:50:16): 25.3 GB free, packaging booked at 10 GB (2 to 5.5 measured) and a check compile at 12.9 GB because
of one 11.7 GB peak; that check lost its compile twice to one release. So when a release phase waits for headroom alone (no component,
CPU-floor, disk or recovery wait), `Resources.preempt_victims` picks running checks whose
needs cover the shortfall, and of all such choices the one that loses least: checks no release stopped before, then the
fewest seconds worked since the check last started over, waiting not counted (an estimate: `Resources.work_lost`, `work_before`) (none when stopping every check would still not make
room, never a release or another kind of job, and for the first 120 s of the wait, `SPARE_SECONDS`, or a quarter of a shorter phase timeout, never a check this
same release stopped before; the pressure controller still may, when memory really runs low), and `Broker._preempt_checks` marks each check
`preempt_requeue` and sets its stop event. While those checks end (or one the pressure controller stopped) and until free memory was read again (`Resources.stop_under_way`,
`STOP_SECONDS`, 20, at most) the release picks no others. Every stop records why (12-21: 9d24ed16 was stopped with no
reason on record): `preemptions[].trigger` on the check's receipt and the `pre-empted` line in
`broker-error.log` give the rule (`admission_headroom`, `slice_refused` or `pressure_controller` with
cause `available_below_reserve` or `memory_pressure`), free memory, the reserve, the phase with its
estimate and measured need, the need and use of every running phase (`running`), or the memory pressure value, threshold and duration, and how long before acting it was sampled.
With `memory_pressure_headroom_factor` (0–8, default 0: memory pressure counts at any free memory, as
before; 2 is proposed and is the user's decision) set, memory pressure counts only while free memory is under that many times the reserve (`Resources.pressure_counts`; 12-21
sampling: PSI reached 8.7 % during release image builds with 21–23 GB free, and check 9d24ed16 lost
about 4 min to such a stop); free memory under the reserve always counts. The monitor keeps the history
in `scheduler/pressure.jsonl` (each tick while PSI is over 1 % or free memory under three times the
reserve, else once a minute; rotated at 8 MB). A pressure stop reads memory again once it holds the broker lock (`Resources.pressure_recheck`; the
first reading is kept as `trigger.decided`) and is dropped, with a log line, when memory is no longer low.
A check put back in the queue follows its draft when only the broker moved that onto a new release (a clean merge, `_move_queued_checks`,
`broker_moves`): it runs on the new version and keeps its release-when-passed. After an edit by its owner it runs on the edited draft (one that carries
a release ends instead); a release that changed the same lines ends it.
Same lines in `docs/*.md` pages alone end no check, queued or put back: the draft's bytes are unchanged, so the check's result still holds for them (#886). Only
its release-when-passed ends, because that release could not merge. A conflict is told once, by the release that brought it, with its file and lines
(`release.new_conflicts`, `conflicts_told`; #911); later releases that also touch the file are not named for it.
`_execute_check` then removes its containers, fenced phase rows and scratch, records `preemptions`, and puts it back as `queued, queued_check` with a fresh stop
event; `_start_next` rebuilds it from its draft (`_restore_queued_check`, also used after a broker
restart) and it starts when headroom allows, but not before the release that stopped it has begun its effects, waits for
the publication lock, or no longer runs (parked for its auditor, too; `_stopped_check_held`).
It comes back before every check ordered after it, and passes none ordered before it. While it is held, later checks leave it a build slot and, when
they compile Rust, a Rust check place (`_behind_stopped`; checks stopped in one shared run need one place), and until it
compiles again they do not take memory it needs (`_stopped_checks_line`, with what its stopped compile was booked at; a later
check that fits beside it goes on). Ordered again while it waits, its replacement takes over the stop as well as the place. If anything but that release keeps it waiting (an install, a pause), it holds no memory for itself.
Case (2027-01-01): 5ed80a1b was held for release d195d7bb while two checks ordered later took both Rust check places.
What it had compiled is not kept: a stopped compiler can leave a half-written unit (`warm_trusted_failure`). A test group queued without a task (the nightly opt-in
groups) has no draft: it is rebuilt on the current published release, its `inputs_sha256` updated
to that source, and its per-run limit kept (`test_run_timeout`); a cancelled one stays cancelled. Its task gets one
board note. A check and a release compile never contend for cargo locks: each phase has its own
`CARGO_TARGET_DIR` in its own output folder, and the release compile its own copy of the cargo home.
Two releases still never compile at once (same `engine` component).

Measured admission for capped compiles (`compiler_margin_percent`, same incident): a compiler phase
with a memory cap used to be admitted at its whole cap (12 GiB for both the release compile and a
check's `compile_test`), so a release compile beside a check compile needed 24 GiB plus the 15 %
reserve on a 31 GiB host, leaving about 2.3 GiB for everything else. Measured peaks are far lower
(12-20 release compile 4.1–9.2 GiB, `compile_test` 6.2–7.1 GiB). `Resources.compiler_estimate`
admits it, and since 12-24 image packaging on the disk cache too (#484: booked at its 10 GB cap before), at the
largest of its profile's last 12 measured peaks times (1 + margin), never above the
cap, and at the cap with fewer than 5 peaks or the margin 0. The container's `memory.max` stays at the
cap, the protected slice check before admission still counts every phase's whole cap, and the memory
controller still freezes and reclaims a compiler under pressure. If a compile then grows past its admitted estimate
(a large change after small ones) while another compile runs, the controller acts on live usage as
before (free memory below the reserve, or memory pressure for 5 s), but while a release runs and a
check row exists it only ever takes a check: with `preempt_checks` it stops that check and queues it
again (a frozen check keeps its memory unless swap takes it), otherwise it freezes the check; the
release rows are exempt. Without a check beside it, parking is as before (largest memory first).

Open files of the tests (12-24): containers of the `test` phase, here and on the sidekick, may hold 4,096 files open per process (`TEST_OPEN_FILES`), other
phases keep Docker's default. The app's whole suite runs in one process with 8 threads; at the default limit of 1,024 a normal
release run held 775 open, one held back by other work 872, and check 8962a814 failed with "Too many open files" in seven tests that
passed when run alone. So many open files hint at tests that close their databases late. The highest count of a run is on its phase record
(`execution_history[].open_files_peak`, looked at every 5 s), so that a real leak still shows.

Page tests share one slot (`ui-browser`), and it has an order (12-24: a full build waited 83 s and a page
release 252 s for a check's page test; whoever looked first got the slot). When it comes free, a waiting release goes
before a waiting check; releases by how long they have waited, checks by their queue place (`Resources.page_tests_ahead`). A check that has waited
`PAGE_TEST_TURN_SECONDS` (900) gets the next turn, the oldest first, and after it a waiting release goes again. A running page
test is never stopped, and one that waits for memory, a CPU floor or disk holds nobody up. The receipt says `waiting_in_line` for
`ui-browser` with the jobs that go first (`owners`).

A second page test may run beside the first (12-26: in two days 40 jobs waited over 3 hours for that slot, mostly with memory
free), but only on memory no build needs (`Resources.page_test_beside`): fewer than `scheduler.page_tests_max` (default 2, 1-4;
1 is one at a time) run, no phase waits for memory, no running release still has its compile ahead, and above the
reserve and everything booked `scheduler.page_tests_free_bytes` (default 10 GiB, a full compile) stay free after its
own estimate. While a release runs it gets a check's processor share, also when it is a release's own page test. Its receipt
says `page_test_beside`. Both settings are read live. A page test peaks at 1.5-2.2 GB, a full compile at 5-10 GB.

Waiting for memory has an order (12-24: check c133a4e4 waited 1,329 s while three checks that began waiting later got in;
whoever looked first after memory came free took it). A check phase lets go first every phase of another job that waits
for memory and is a release's, or a check's that was ordered earlier (`Resources.waiting_ahead`, `check_place`: the queue place, a shared run's is its first member's). It passes one only when
that cannot start later for it (`Resources.delays`): for every set of the phases running now whose end would let the
earlier one in, it must still get in, with a free place, beside the newcomer. So a small check uses memory a large one
cannot use yet, and nobody starves. After a phase ends, none passes until free memory was read again
(`FRESH_ROOM_SECONDS`, 5, at most): its memory is in no reading for that moment. A check whose wait timed out or that was stopped keeps its
place. A wait that ends in any way, a cancellation or a stop too, gives up its place, and
one not seen for `WAITER_LOST_SECONDS` (60) counts no more; a phase that waits for something else (a component, a CPU
floor, disk, a release's compile) holds nobody up. Releases keep to no line and wait for no check. The receipt's
`resource_waiting` and `last_resource_wait` say `waiting_in_line` with the jobs it lets go first (`owners`), and `ahead`
lists everyone who was before it during the wait; the Builds page and the monitor name the first.

The build slice and pushed-off checks (12-21, release e3e27546 waited 169 s): the protected slice check
before admission (`initialize required_bytes`) now counts measured needs like admission does, not every
phase's 12 GiB cap; two caps alone exceeded the 23.56 GB slice although both compiles used under 9 GiB.
When the slice still refuses a release phase, the check compile that loses least is stopped and queued again,
one per wait round; it gives its build slot and Rust check place back at that moment, so while it waits it
counts toward neither `max_phases` nor `max_rust_checks`, and if it then ends unrun (superseded, cancelled,
or its task changed) it leaves no place behind (#446, 12-23: three such checks filled the pool of 4 until a restart). A stopped check is credited with max(its need or estimate, its measured use), so a check
holding more than it was admitted at is stopped when that covers the shortfall. And a check's compile
phase does not start on this server while a running release (not a merged build's waiting member)
still has its release compile ahead of it (`Broker._release_compile_pending`, waiting reason
`release_compile_ahead`); its dependency step is not held, and a release that reuses a verified compile
(`compile_reused`) holds nothing. All of this follows `release_priority`; off,
nothing changes. If two compiles admitted on measured need then outgrow it together, three layers act: each
container stays under its own 12 GiB cap (memory.max); when host free memory falls below the reserve
the controller stops or parks a check first (release rows exempt); and if the build slice itself
reaches its MemoryMax (23.56 GB) the kernel kills inside the slice by OOM score, and check containers
start with `--oom-score-adj 800` (`Executor.oom_args`) so a check dies before a release compile (0).
App containers are outside the build slice, so a slice limit never kills them.

Start gaps: when a job leaves the release slot (a release, broker install, plugin or UI deploy; not a
check or a parallel UI release), `_note_slot_freed` notes the time and its closeout seconds; each
start pass adds its housekeeping, watcher, lock-wait and merge/precheck seconds; the next admitted
release or merged group gets `start_gap` on its receipt (`after_job`, `seconds`, `steps` with
`idle_before_queued` when it was queued after the slot freed and the rest as `other`,
`closeout_seconds`, and `finish_steps`: the parts of `finish_to_free` — `audit`, `join_early`,
`publication_release`, `reconcile`, `lock_wait`, with the closeout in between), so a gap between releases
explains itself. A release admitted once the previous one's status is final but before its runner thread
freed the slot (12-21: 893778b6 after broker release 3b7a11e2) takes its gap from that job's `finished_at`
(`before_slot_freed: true`, no per-step split); the late slot-free then opens no second gap. The deferred draft re-merge runs after the job leaves the slot (`after_publication_seconds`). Memory, disk,
packaging and admission keys are described in their own sections below.

### App name servers (`app_name_servers`)

`scheduler.app_name_servers` lists the name servers the API, loop, browser and worker containers start with (Docker `Dns`):
2 or 3 different public IPv4 addresses, by default `1.1.1.1` and `9.9.9.9` (two providers, so one outage leaves the other). Without
them Docker copies the host's own at each start. On 2027-01-01 a release started during a Wi-Fi drop, when that was the home
router, which the app's firewall blocks: no website, model or push message was reachable and the release read healthy (#994).
A private address is refused for that reason; the app needs no local or Tailscale name, and its firewall blocks those addresses too.
A change needs a broker restart and reaches the containers at the next release that replaces them.

After such a release `Runner.outside_names` looks up `OUTSIDE_NAMES` in each running container. When neither name is found, the
release still completes, its reason ends with `WARNING: No outside name can be looked up in ...` and says whether the
server itself can (then check these name servers and the app's firewall) or can't either (its internet is down);
`outside_names` on the job has the result. The same look-up every 5 minutes opens the Steward problem `app_offline` once it has
failed for 15 minutes, and closes it when a name is found again. Tests: `tests/test_app_name_servers.py`.

### App container capacity (`container_capacity`)

The app containers share the processors by weight instead of hard caps, and build jobs
get the lowest weight, so an idle processor is always usable and a build cannot starve
the app. The design and how to choose values for a server are in `docs/capacity.md`.
One section under `scheduler`, with a key set per role; a role or key left out keeps
its default:

| Role / key | Default | Range | Effect |
|---|---|---|---|
| `api`, `loop`, `browser`, `worker` `.cpu_weight` | 400, 100, 100, 50 | 1–10000 (100 = normal) | cgroup processor weight while processors are contended; given to Docker as CPU shares (runc: 1024 shares = 100). |
| `.cpu_cap` | `null` (no cap) | `null` or 1–cores (may be fractional) | Hard processor limit. The loop's cap is raised to loops + 1 when the app's `scheduler.loops` (`config/engine/loop-runtime.json`) asks for more. |
| `.memory_bytes` | 2 GiB, 8 GiB, 3 GiB, 2 GiB | api and worker ≥ 512 MiB, loop and browser ≥ 1 GiB; ≤ host memory | Memory limit. The container's existing swap allowance is kept. A default above a small host's memory shrinks to it. |
| `.pids_limit` | `null` (= `api_pids_limit`), `null`, 1024, 1024 | `null` or 256–65536 | Task limit. The loop's is raised to 512 per loop process. `api_pids_limit` is a top-level key of build-service.json (256–4096; an omitted key means 256; development sets 1024); `reconfigure.py` applies a change to the API alone from retained images. |
| `builds.io_weight` | 1 | `null` or 1–10000 | Disk weight of the build slices (systemd `IOWeight`); `null` leaves disk sharing as it is. |
| `builds.cpu_weight` | `"idle"` | `"idle"` or 1–10000 | Processor priority of `webagent.slice` and the build slices under it (they compete with `system.slice`, where the app containers run). `"idle"` is systemd `CPUWeight=idle` (cgroup `cpu.idle`): builds run only on processor time nothing else wants, so a waking app request never waits behind a compile. A number is an ordinary weight (20 was the earlier default). Set at the next build admission. |

Every app container also gets core-file limit 0 (`Ulimits` core 0/0), so `tini`, `docker exec`
processes and anything started outside the app's own `main` cannot write a core dump either.

When it applies: every start of an app container by the broker (release, browser
sync, rollback, restore) brings it to these values first, and a broker start updates
the running containers live with `docker update` (no restart, no rebuild). So to
change a value, edit the installed file and restart the broker while idle ("Tuning settings" above); the log prints `Container capacity <role>: updated`. One exception:
a processor cap added back after a cap was removed live takes effect at the next
release (Docker keeps a live-removed cap removed across restarts). Retained-image
reconfiguration (`reconfigure.py`) keeps the HostConfig it selects. The build weight
is set when the scheduler next initializes its slice (each admitted build).

Build output redacts the values of the app containers' environment variables only
when the variable's name contains key, token, password, passwd, secret, credential,
cookie, auth or private (any case), plus the names listed in `secret_env_names`
(default `[]`, at most 64 names). Other values, such as `V3_PROCESS_ROLE=loop`, stay
readable in logs. Pattern redaction of `authorization:`, `bearer`, `password=` and
similar text applies to all output regardless.

Two credential shapes are masked as well, by `mask_credentials` in `board_host.py` (since
12-22, broker task `broker-output-masking`). It is the one function `host.scrub` calls for every
log, excerpt and notice text, and that the board service applies to every note posted, from
any writer:
- the password of a URL: `scheme://user:password@host` keeps scheme, user and host;
- a token used alone as an http(s) URL's user (`https://TOKEN@host`); `git@host:path` and
  `ssh://user@host` stay as they are;
- a private-key block (`-----BEGIN … PRIVATE KEY-----`, or `PRIVATE KEY BLOCK` for PGP, to its footer) becomes
  `[redacted private key]`, also when an excerpt cut it (no footer: masked to the end; no
  header: the key lines before the footer). Streamed command output (`CommandOutput`) withholds
  the block line by line however the output chunks split it.

URLs without a password (`host:port`, `git@host:path`, `user@host` outside an http(s) URL) stay unchanged; a password
containing `/` is masked unless the part before its first `/` is all digits, which cannot be
told from a port (`host:8081/path@x`); IPv6 hosts (`[::1]:8081/@x`) are never matched.

## Pausing the queue

`buildctl.py maintenance pause [--minutes N] [--allow-task TASK ...]` lets running jobs finish and starts no new check or
release until the time is up; then the queue goes on by itself. Without `--minutes` it lasts `scheduler.queue_pause_minutes`
(60, live). `--allow-task` names tasks whose jobs may still start, in their usual order; `--task-id` names your own task, whose session waiting jobs then name. `maintenance unpause` ends it early,
a new `pause` replaces it, and `maintenance status` shows it (`pause`: `until`, `allow_tasks`, `session`). Waiting jobs keep
their places and say "the queue is paused until HH:MM". Editing, finishing and requesting checks go on, and broker installs
run. Unlike `drain` and `hold`, which belong to an install and end with its resume, a pause is kept in `maintenance.json`
beside them and survives installs and restarts. The release of a live, uncommitted broker install is never paused, since
that install would be reverted. The Steward does not report paused jobs. Naming tasks to let through passes other sessions'
jobs, so only do it when the user asked.

## Opt-in test groups

Some tests are too slow or too sensitive to load for every release's suite (they are
`#[ignore]`d there). They are listed by name in `OPT_IN_TEST_GROUPS` in `executor.py`; each
entry fixes the whole cargo command, so a caller can only name a group, never pass arguments.
First entry: `multi_loop`, the two-process agent-loop tests of the `webagent-v3` binary
(`cargo test --bin webagent-v3 multi_loop -- --test-threads=1 --ignored`, 1800 s per run).
Second entry: `browser`, the tool worker's journey through a real Chromium (300 s per run). Its
executable is compiled as usual, then run in the image of the running app, because the compiler
image has no browser (`"app_image": True`). A run in which no test passed, for example because the
test skipped itself, counts as failed.
To add a group, add one entry there (a broker-only task and install).

The test step that runs the app's Rust tests, here and on the sidekick, has ripgrep at
`/usr/local/bin/rg`: the static build of the version the app image installs, pinned by checksum
(`TEST_RG_SHA256` in `executor.py`), kept in `build-jobs/test-tools`, checked on every use and
mounted read-only. While it is missing, the broker fetches it in the background and the step runs
without it: its log starts with "ripgrep is missing in this test step", and tests that need it skip
themselves. Such a job is marked `test_rg_missing`, and its result is not reused as a pass by later jobs. It is not part of the compiler image, so changing it recompiles nothing.

```bash
buildctl test-group multi_loop --repeat 20                       # published source
buildctl test-group multi_loop --task TASK --expected DIGEST     # an open task's tree
buildctl job JOB_ID     # test_group_result: each repetition, each test, failure output
```

- Local operator only (the in-app `build_work` tool does not expose it). Deploys nothing,
  promotes nothing, takes no source claim for a published-source run (only the check token).
- `--repeat` 1–30 (default 1); `--run-timeout` 60–3600 s per repetition (default: the group's).
- The broker admits the job only while no release build (`build`/`build_deploy`) runs; until
  then it waits with `waiting_reason`. Every phase runs at the lowest CPU weight
  (`release_cpu_shares`), with the normal recipe, dependency cache and memory admission.
- The group's test binary compiles once; every repetition then runs, even after a failure.
  `test_group_result.runs[]` lists each repetition's status (`passed`, `failed`,
  `timed_out`), seconds, every test's outcome and, for a failed one, `failure_output`: the start
  of libtest's failures section and its last 28 KiB (where the panic is). Any failed repetition
  fails the job. A failed test whose result line was broken by other output is read from libtest's `failures:`
  list; when a name still cannot be read, the repetition has `names_missing`, the summary says so and the nightly
  report lists `name_not_readable` (#616).
- **Nightly:** the broker install writes `webagent-dev-opt-in-tests.timer` (between 02:40 and 02:55, as the
  checkout owner, `Nice=19`). It runs `buildctl nightly-tests`: every listed group once on the
  published source. A run still queued behind release builds after 3 h is cancelled and recorded
  as skipped, and so is a run the broker cancelled itself before any test ran (a broker restart,
  12-22). The summary (states, job ids, test counts and failed test names only) goes to
  `../opt-in-tests/latest.json` beside the checkout; administrators read it through
  `v3_opt_in_tests` (bounded, strict, no links), which feeds the Dashboard card and the
  administrator alert.

### Worker container (stream D4, off by default)

`scheduler.worker_container` (default `false`) moves the tool worker out of the API container into
its own container `<api>-worker`, a follower like the browser container. It takes effect only when
the host is ready: the Docker network `webagent-worker` exists and its firewall script
`/etc/webagent/<instance>/worker/worker-firewall.sh` is installed (the operator sets both up, like
the browser's network; containers on it must reach no host address, no LAN and no Tailscale peer,
only the internet's ports 80 and 443). Then each release starts the API and loop with
`V3_TOOL_SOCKET=/runtime/worker-c/tools.sock` and the API with `V3_EXTERNAL_WORKER=1` (its
launcher starts no worker of its own), and after a healthy release the broker (re)creates the
worker container on the API's image: user 1103 with group 1105 (`webagent-work`), read-only root,
all capabilities dropped, no `/state` mount and no app secrets, the checkout and release files
read-only, `/workspaces`, `runtime/worker-c` as its `/runtime/worker`, the control files read-only
and the browser socket folder; memory, tasks and processor weight from
`container_capacity.worker` (2 GiB, 1024, weight 50: below the loops, above builds); and its own
ephemeral port range of 4,096 ports (`net.ipv4.ip_local_port_range` 32768-36863,
`WORKER_PORT_RANGE`, above the preview ports). Commands may connect to every port of that range
(their test servers listen on port 0), one Landlock rule per port, so the narrow range keeps a
command's start at about 5 ms instead of 25-38 ms. What commands lose: direct connections to
outside hosts on ports 36864-60999, which the kernel's default range allowed by accident; such a
connection now fails at once with "Permission denied" (EACCES). More than 4,096 connections to
one outside address and port at once, or closed by the command within the last minute, fail with
"Cannot assign requested address" (EADDRNOTAVAIL); other destinations keep working. The sandbox
reads the range as each command starts, so a worker container created without it (an older one
restored) still works, only slower. To undo only the range: delete the
`"net.ipv4.ip_local_port_range": WORKER_PORT_RANGE` item from the worker's `Sysctls` (host.py
`worker_container_body`) and the `WORKER_PORT_RANGE` constant, keeping the other three items, and
install the broker; the worker gets the kernel's default range when it is next created (the next
release with a new image), or at once by restoring the previous worker container.

Three more `Sysctls` items keep the worker's commands on ordinary TCP and UDP, the traffic the
command sandbox's network rules are written for (the rule: a command's network use goes through
what those rules cover, nothing beside it). Each applies only in the worker container's own network
namespace; the host and the other containers keep their settings.

- `net.mptcp.enabled=0` (`WORKER_MPTCP`): multipath TCP is off. What commands lose: opening a
  multipath socket fails with "Protocol not available" (ENOPROTOOPT); programs that try it fall
  back to plain TCP, which works as before.
- `net.ipv4.tcp_fastopen=0` (`WORKER_TCP_FASTOPEN`): no TCP Fast Open. What commands lose: data
  sent with the connection request (`MSG_FASTOPEN`) fails with EOPNOTSUPP; an ordinary `connect`
  then `send` is unchanged, a little slower only on the first round trip.
- `net.ipv4.ping_group_range=1 0` (`WORKER_PING_GROUPS`): no unprivileged ping sockets. What
  commands lose: `ping` and other ICMP echo tools fail; check a host with a TCP or HTTP request
  instead.

To undo one of them: delete only its item from `Sysctls` and its constant in host.py, keep the
others, and install the broker; it takes effect when the worker container is next created, as
above.
A failure never fails the release: the previous worker container is restored and `worker_sync`
records it.
When the API runs without that layout (switch off, host not ready, or a rollback to an older
release) the broker stops the worker container. The separate socket folder means a rollback to a
release whose API starts its own worker (on `runtime/worker`) never puts two workers on one
socket. One previous worker container is kept for restoring.

With the worker container on, the API and the loop mount only their own folders of `runtime/`
(`SOCKET_FOLDERS` in host.py). A folder that does not exist when a release creates the container is
left out, and the release goes on; the first release after it appears mounts it. `runtime/billing`,
the socket folder of an optional private billing service, goes to the API only, read-only. With the
worker container off both containers mount all of `runtime/`, so the loop sees that folder too.
Once a release has mounted it, keep the folder itself (empty is fine) while the current or any
kept rollback container names it: Docker does not start a container whose mounted folder is
missing. Replace only the socket inside it, never the folder.

## New broker files need two installs

An install runs the installed broker's own installer, which copies only the files on its list.
The first install of a tree that adds a broker file (for example `board_host.py`) therefore
installs the new installer but not the new file; a second install of the same tree copies it.
Code that imports a new file must start without it (load it on first use, as
`scheduler.BoardClient` does), and a list that requires it (the reviewed modules in host.py)
can only name it from the release after it is installed.

## Host helper updates

`host_helper.py` is installed by the Host Admin action `supervisor_update` after a
`broker_install` that changed it. The update runs the *running* helper's code, so it writes the new file and then runs
`host_helper.py install REQUEST_ID` from that new file, which installs what ships beside the
helper (the host file service and the root-owned `/usr/local/sbin/buildctl` wrapper) before
the restart. A helper that adds install-time behaviour therefore needs one update. A new
profile key the new helper requires (for example `approvers`) goes into
`/etc/webagent/host-profile.json` before the update, or the helper falls back to its
fail-closed default.

The request records the
sha256 of the running release's `host_helper.py` and `host_files.py` and the card shows them;
the update refuses other bytes (a broker install that landed after approval) and a request made
without them (request again). `host_revert` of a `supervisor_update` puts back the helper, and
the host file service when that update replaced it, from its snapshot; it runs in its own
transient unit like the update and puts the newer helper back when the restored one does not
answer within 30 s.

`buildctl host request broker_install --session ID` records the asking session, and
`buildctl host withdraw REQUEST_ID --task TASK --session ID` ends that session's own install until
it drains: one that waits for its gap ends within seconds and frees its hold on new checks and releases (#714;
docs/host-administrator/host-helper-actions.md).

## Local models relay

`local_models_relay.py` lets the app use self-hosted models (Laya and Kev on the sidekick)
while the firewall keeps containers off Tailscale addresses. It is not on the broker's install
list; it is installed by hand as root:

- code: `/var/lib/webagent/development/local-models/relay.py`, unit
  `webagent-local-models-development.service` (`Restart=always`, `UMask=0077`);
- registry: `/etc/webagent/development/local-models.json` (root, 0644), schema version 1, one
  entry per model: `id`, `name`, `capabilities` (`decision`, later `text`), `api`
  (`system_one`; `openai_chat` is reserved), `url` (https, or http to a Tailscale address),
  `upstream_model` (sent as the request's `model`), `key_file`, `max_input_tokens`,
  `needs_instructions`, optional `health_path` (default `/health`);
- keys: `/etc/webagent/development/local-models/<key_file>` (root, 0600);
- socket: `<runtime>/local-models/relay.sock`, `/runtime/local-models/relay.sock` in the
  containers, served only to the app's user (SO_PEERCRED). Its folder is checked at every start as
  the other root services' folders are (`listen_at`, docs/host-administrator.md section 1).

A change to the file goes live when it is copied to that path as root and the unit is restarted;
a release alone doesn't do it.

One JSON request per line: `{"op":"models"}` lists the registry with an `up` health flag, and
`{"op":"decide","model":ID,"body":{state,questions}}` forwards to `/v1/systemone` with the
model's key. Failures carry `kind` (`unknown_model`, `unavailable`, `timeout`, `rejected` with
the HTTP `status`, `too_large`, `invalid`). The registry is re-read when it changes and a bad
file keeps the last good one, so adding a model is: copy its key file in, add its entry, then
publish it from the Model Catalog. Tests: `tests/test_local_models_relay.py`.

## Release-scope guards

`brand/` (product name, colours and logos, `docs/branding.md`) releases like `tools/`: no compile, one
claim per file, part of the production export.

Checked source patches are text unified diffs, except that image and font assets
under `web/` and `brand/` (`.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, `.ico`, `.woff`, `.woff2`)
may be added or replaced with Git binary hunks from `git diff --binary`. Binary
hunks elsewhere, data-less `Binary files ... differ` diffs, renames and copies are
refused. One patch changes at most 500 files (`release.MAX_PATCH_FILES`), and the 1 MiB
operator patch bound applies to the encoded patch.

Preflight and finish refuse a release whose changed files hold possible credentials (private keys, provider tokens, credential URLs or credential-shaped literals), naming each file with the line and kind of its first match (for example `docs/x.md line 41 (API key or token)`), never the matched bytes. Key prefixes (`sk-`, `ghp_`…, `AKIA`) count only at the start of a word, so hyphenated names such as `ask-mode-…` or `task-status-…` pass (`release.credential_finding`). The scanner is `release.possible_credentials`, a broker copy of the git_control commit/push scanner kept in agreement by tests; test fixtures keep their values but avoid credential-shaped literals.

Source changes are compared by bytes and the executable bit only, in task review,
preflight, finish and acceptance alike. A private-tree mode rewrite (for example
0664 to 0600) is not a change, so a byte-identical revert leaves the release.
preflight returns release_plan with the input digest, computed operation and
changed_paths. Pass the intended set as finish expected_paths (V3-relative) and
the lane as expected_operation; finish refuses a mismatch before any reservation
or job exists, and rechecks after reservation. Narrow claims on an open task with
release_claims and explicit scopes. When scope changes, start a fresh task rather
than reverting by reverse patch. Acceptance accepts a released path absent from
the commit only when its released bytes and executable bit equal the job base.
A change limited to host-lane broker files is refused unless its tree is already
installed (lifecycle.py install --install-tree), because build_deploy would
rebuild unchanged app images and leave the old broker running; preflight shows
the refusal. When a task's host-lane broker files already match the installed
broker, its other files alone choose the lane (a broker + UI task publishes as
ui_deploy); the changed paths still list every file. Host-lane files are the listed
broker modules, docs and tests, any top-level `tests/test_*.py`, any other top-level broker file the installed
broker carries, and, beside a broker file, the change's own `docs/` pages (`in_host_scope`, `host_source_only`):
Python tests never enter app images, so a new broker test file no longer sends a
broker-only change to build_deploy and its plugin compile. The sidekick program
(`sidekick.py`) ships with the broker and is in this lane too (12-20: a sidekick-only change
went to build_deploy). Any other release touching
build-service/ records broker_install.required, and a host_service_deploy
records the installed service_dir. The live config names a new release folder only once every file is in it: while it
copies, the installer reads its target from `build-service.json.installing` beside it (#1048). The local operator and administrator sessions
both use this lane: once a Host Admin `broker_install` has installed a task's tree,
the same task's `finish` publishes it as host_service_deploy (commit and claim
release included), so the next install is not refused as stale. The installed
bytes were already approved and health-tested, so publishing them adds no code.
`production.py` and `deploy.py` (`BROKER_APP_INPUTS`) never use the host lane, even when installed: they are released
by installing them and then finishing, as build_deploy (12-25). For an administrator or the local operator, finish
accepts broker code outside the host lane once the installed broker carries exactly its bytes (`_installed_differs`,
the check host_source_only uses); otherwise it refuses with "Broker code is not installed" and names the first file
that differs. The same check covers such files beside host-lane files. Two exceptions (12-25): a broker file the
installer never copies (`HAND_INSTALLED`: `local_models_relay.py`, `sidekick_bootstrap.py`, installed by hand) or a file
in a subfolder of build-service/ is never asked to be installed and keeps the full build. A new module the running
broker does not carry yet is still refused until it is installed; the refusal says to list it in install.py
`INSTALLED_MODULES`, or in host.py `HAND_INSTALLED` and the tests' `NOT_INSTALLED`, if it is new.
Deleting an installed module works the same way (#727): delete the file and take it off `INSTALLED_MODULES` in install.py.
The running broker's installer does the copying from its own, older list; it leaves out a file that is missing when the
source's list no longer names it, and refuses a missing file that is still listed. Finish then counts the deleted file as
installed and broker-only (`removed_module`). It works from the first install made by an installer with this rule.

Preflight also reports `checkout_drift` (digest, total, paths) when the checkout
differs from the deployed release on its own; that digest is the
`expected_sync_digest` an administrator's `rebuild_checkout` quotes. A `finish`
that answers `needs_decision` for drift is answered by sending `finish` again with
`sync_decision` and `expected_sync_digest` (its reply says so in `next`); `decide`
answers only a paused job.

A checkout rebuild marks its
task before writing the tree and makes read-only files writable before rewriting
them, so a press that stops partway resumes with the same `request_id`.

# Host build service
All maintained host build and legacy source-workspace code lives here.
Administrator tools are protocol clients. Ordinary shell, browser, Git and live
file tools remain in the isolated worker. Agents receive neither root nor Docker
access. Docker-group membership is privileged host authority.

## Linux installation
Requires Docker/Buildx, Python 3, systemd, and the project's pinned Rust builder.
Run the reviewed lifecycle.py install --checkout-root /srv/webagent --instance
myapp --api-container myapp-api --loop-container myapp-loop --public-origin
https://dev.example.com as root. A missing default webagent-build service
account is created. Use --service-account for an existing Docker-enabled account.
Source ownership is resolved from the checkout independently of service identity.
Write claims follow the edited files' owners only; see Cargo module source
reservations below.
Operators run buildctl as the configured service account (sudo -u ACCOUNT when
needed); Unix peer identity authenticates this operator channel.
Root-owned configuration under /etc/webagent/<instance>/ owns paths and identities.
CLI calls use WEBAGENT_BUILD_CONFIG or lifecycle --config. Writable configuration,
symlinks, and excluded targets are rejected.

Reviewed code installs under /var/lib/webagent/<instance>/build-service/releases/
<digest>/. The webagent-build-<instance>.service unit runs the protected supervisor.
The broker drops privileges; its helper supplies allowlisted snapshots and
creates only canonical session workspace directories with the fixed worker identity.
Use lifecycle validate, settings, start, stop, status, drain, resume and reconfigure. A source release
cannot replace the installed service; operators install an exact reviewed tree
with --install-tree HASH while idle.

Startup readiness: the supervisor (`install._supervisor`) forks the broker, then probes `build.sock` every
0.1 s until the broker's accept loop answers. (A release's own boot host read repeats for up to
`scheduler.boot_read_seconds`, default 30, when the boot host socket does not answer; UI publication recovery too.) It waits up to `scheduler.startup_ready_seconds`
(default 90 in `scheduler-defaults.json`; the installation JSON may set a whole number of
seconds from 10 to 900). A broker that exits first fails with "broker exited during startup";
one that never answers fails with "broker did not become ready within N seconds (scheduler
startup_ready_seconds)". Either way the supervisor sends SIGTERM, waits up to 10 s, then
SIGKILLs the process group and publishes `ready.json` as `{"ready":false}`; the broker's
stderr is in `broker-error.log` under the runtime root. Startup time grows with the number of
job receipts: `Broker.__init__` parses every `*.json` receipt in the state root and runs its
recovery passes over all jobs before it accepts connections.

buildctl.py maintenance stacks (local operator only) writes every broker thread's
name and Python stack (code locations, no values) to
`coordination/diagnostics/stacks-<time>.txt` and keeps the newest 200. It runs
before the broker lock and changes nothing, so a series of dumps taken a second
apart shows which request or loop keeps a thread busy. In those dumps the broker's own frames
are named `/proc/self/fd/N` (the protected main file), not `host.py`, and a thread whose
innermost broker frame is a `with self.lock` line is waiting for the broker lock, not holding it.

buildctl.py maintenance memory (local operator only) reports what the broker holds in memory: process and allocator
totals, then the largest holders (broker attributes, module caches, running threads, `elsewhere`) and object types, as
names, counts and bytes, never values. Each object counts once, for the first holder that reaches it. `allocator.free` is
memory Python has freed but not yet returned. It takes no broker lock; the walk slows the broker for some seconds and stops
after 45 s or 6 million objects (`complete: false`).

Slow-hold watchdog: while one broker-lock hold passes `scheduler.slow_hold_seconds` (default 2,
1-60), a watchdog thread writes to `broker-error.log` "broker lock held Ns so far by LABEL
(K waiting)" with the holder thread's current stack (code locations, no values). It reports
each hold once and at most once per `scheduler.slow_hold_report_gap_seconds` (default 10, 1-300; 30 until
12-21 group J, which hid most holds), so bursts cannot flood the log. The release-time line
"broker lock held Ns by LABEL" (holds over 5 s) only names the holder; this names the code.
(12-21: after group F, holds of 8-35 s remained that 1-per-second stack samples did not catch.)

`begin` unpacks a new draft into `coordination/trees-staging/` before it takes the broker lock, then moves it into place
under the lock. If a release or a live edit changed the source in between, it unpacks again under the lock (#563).

buildctl.py maintenance drain --task-id TASK persists a migration gate: no new
job starts except that exact local operator task's (and page and plugin releases while the
drain still waits for a running build or deploy). Isolated task work (begin,
edits, reservations, checks and finish) is still admitted; its checks and
releases queue and start when maintenance resume reopens the queue, so an
in-app agent's finish or check job simply waits queued (the agent stays idle and is
woken when it ends). Other new work (legacy
checkout builds, profiling, index maintenance, release retries) is refused.
Reads, receipts, cancellation and lease controls remain available. Installs and
gate maintenance need nothing running; jobs queued behind the drain may remain.
State stays under the configured state root. Sockets, PIDs and supervisor
diagnostics stay under the runtime root. Receipts and archive names are preserved.
Retain previous configuration, installed release and stopped application containers.
Reconcile uncertain effects before rollback.

For a new instance, run deploy.py build and build-loop with
WEBAGENT_BUILD_CONFIG, then start and start-loop. There is no gate container: the
optional publication-size gate runs inside the app. The browser container is created with
`deploy.py start-browser`. Subsequent releases use
isolated broker tasks rather than direct deployment commands.

A dedicated account requires the Linux acl utility. The installer grants that
account source promotion rights only over source paths; it does not grant access
to application data. Operators retain access to newly promoted files through
directory default ACLs. Container UIDs remain fixed by the pinned images and
installation validation rejects incompatible identity values.

Run first-start deployment commands as root with the explicit protected
WEBAGENT_BUILD_CONFIG path. API bootstrap uses retained directory descriptors
to create the app-owned data folder and rejects symlinks. Configuration is live source in the
checkout and is never seeded. Ordinary
releases continue through the unprivileged broker and preserve runtime state.

The administrator Builds dashboard returns every unreviewed retained-task notice, every
unfinished job and the 3 newest finished releases, with the next 30 in a light index
(`dashboard_selection`). Caller-scoped
agent notice reads remain bounded independently from this administrator feed.


General drop-in ability publication is described in ../docs/drop-in-abilities.md.
All ability catalogs/skills and source JSON configuration templates can use
plugin_deploy once the general engine/worker contract is installed. New isolated
Python or standalone executable packages publish independently; the installed
engine validates the complete candidate and API/loop adoption is verified.
Existing native adapters keep their core interfaces. Runtime configuration changes
use domain APIs; protected infrastructure changes use lifecycle reconfigure, which
retains images and replaces only affected services. It holds the boot host's effects.lock
(the lock deploys and boot recovery take) from before the broker stops until the swap or its
rollback ends, so no automatic restart lands mid-swap; a lock still busy after 120 s refuses
the change before anything is touched (receipt `failed_no_application_effects`).

Controlled ownership, attributable parallel phases and operator policy adoption are described in ../docs/controlled-build-scheduler.md.

Compilation and tests use identified containers and measured admission; unrelated
standalone packages compile before taking the serialized publication lock.
Publication rebases and revalidates verified cached outputs before activation.
Compile directly from the job frozen source; create its immutable served asset
revision only after the publication rebase, so independent releases cannot pin
an earlier candidate under the final job revision.
A successful build keeps its source claims until its released files are committed
and the claims released, which the broker does itself.
Between broker installation and source promotion, use the exact protected installed
buildctl.py so its configuration parser matches the installed broker.

## Engine component publication

The registered context-assembly interface uses `plugins/engine/context-assembly/component.json`. The broker builds only the context-service package and local Cargo dependency closure, runs service/library checks in the pinned toolchain, and binds compiler dep-info and executable hashes to a content-addressed artifact. A complete immutable publication seals the executable under that generation’s `artifact/` directory before index construction and retained-host validation. Invalid candidates do not activate. Removing the descriptor uses the existing plugin publication lane and pauses affected work through the engine host.

Development core builds select `live-context`; stable builds select `linked-context`. Published core-inputs follow the live main package’s resolved Cargo dependency graph, so changing service/assembly implementation can retain API and loop binaries, while contract changes request coordinated builds. Cargo workspace membership alone does not grant hot publication. Engine and ability adoption must acknowledge the same revision before release completion.

Ownership FIFO applies only to live waiting requests. Orphaned tasks retain every held scope and historical requested scope, but requests they never acquired do not reserve components or block new work. Recovery remains explicit; this distinction neither releases held claims nor deletes old source or ownership records.

Engine publication seals `plugins/engine/catalog.json` with the exact revision, descriptor/executable hashes and sorted withdrawn IDs derived only from the prior protected publication. Empty membership with an explicit withdrawal pauses dependents; unknown requirements remain invalid. Reinstall clears that ID from withdrawals. Cargo dependency caches may be reused across implementation edits only after locked manifests, pinned recipe and retained cache integrity match; artifact reuse still requires exact complete input hashes.

Checks persist admission headroom status and include admission waiting in their overall deadline. Completed non-OOM Rust diagnostic checks can supply measured peak estimates for the same fixed check recipe with the existing 20 percent margin; killed, interrupted, timed-out and incomplete executions never calibrate estimates. Memory reserve and source claims remain authoritative.

Independent engine replacement requires current API and loop adoption receipts both reporting live execution. Linked, unknown, missing or stale mode receipts route engine source edits to a coordinated core release; admission rechecks the mode before hot publication. Successful release receipts retain actual per-consumer engine execution modes, so a linked application never represents a newly published service as its executing implementation.

Compiler checking, test compilation, test execution and release compilation use separate measured profiles. Public job views expose the bounded waiting cause, memory estimate/headroom and admission deadline.

Local operators may explicitly request a `compiler_memory_cap` in bytes for checks or coordinated releases: a multiple of 4096 between `compiler_memory_min_bytes` (default 1 GiB) and `compiler_memory_max_bytes` (default 16 GiB). Only the compile phases (`compile_test`, `compile_release`, `compile_linked`, `plugin_compile`, `plugin_test`) use it; runtime tests and publication retain their normal profiles. Admission retains the configured host reserve and requires actual kernel memory.max readback and zero swap allowance before compiler execution. Receipts record requested/observed cap, recipe, container identity, peak and OOM counters. Any OOM is a failed check and cannot calibrate successful memory history. Without one, `compiler_memory_default_bytes` (default 12 GiB) applies while resource admission is enforced.

Test checks may supply test_filter (in-app callers when resource admission is enforced; local operators always) as an ASCII Rust unit-name substring (letters, digits, underscore, colon; maximum 160 characters), or up to 16 comma-separated names: when every name is a test path (contains `::`, as `failing_tests` gives them) they match exactly, otherwise each name matches as a substring, so bare test function names work, as does a module path ending in `::`. The matching tests run `scheduler.filtered_test_threads` (default 8, a live setting) at a time, going on to every test executable after a failure, and a failure is rerun alone before it counts. A name that is nowhere in the draft is refused before the check is queued ("Named tests that do not exist"); a filter that still matches no test fails the check, and other check kinds refuse a filter. It selects runtime tests and enables nocapture for bounded diagnosis, never arbitrary Cargo arguments. The filter is bound to the idempotency signature and public receipt; omitted filters retain full-test behavior.

check=fmt with `fmt_write: true` (`buildctl check --check fmt --fmt-write`, #180) runs rustfmt without `--check` on the check's copy and,
when the draft is unchanged at the end, writes the formatted text of the task's own changed Rust files (`lint_paths`, nothing else)
into the caller's draft; the log names the files and the draft's new digest, and the check's result counts for that digest. A
check queued and saved answers `queued` even when starting the next job then fails; the failure is logged and the 60 s tick starts it, and a retry with the same `request_id` returns the same job.

check=fmt runs `rustfmt --edition 2021 --check` and check=clippy runs `cargo clippy --locked --offline --tests --message-format=short` in the compiler image, under enforced resource admission. The workspace is not rustfmt- or Clippy-clean, so both report and fail only on findings in the Rust files the task changed against its baseline (`lint_paths`, bound to the receipt and verification certificate). Findings elsewhere, including files rustfmt reaches through `mod`, are ignored; compile errors and rustfmt parse errors fail the check.

The coordinated engine recipe compiles one release root binary: the live (`live-context`) build that is deployed. The linked-mode reference is the default-features debug binary that `compile_test` already builds and the workspace suite exercises; it runs the fixed offline context smoke right after the test compile, and the live smoke must produce identical prepared results (`optimized_mode_equivalence.linked_profile: debug`). No linked release binary is compiled, shipped or run (boot has no linked fallback). The live compile runs beside the full suite from a verified private source copy, after the release base is re-attested. Built-input attestation for UI rebases (`linked_stable.compiled_inputs`) names the deployed live closure. The live binary is always compiled; there is no equivalence-skip path.

`compile_test` also runs `cargo check` of the root with the Core tier's features (`--no-default-features --features linked-context,stable-abilities`, the set `crates/app-shell/package.py` builds installers with), so a missing `administrator` or `local-worker` gate fails the release instead of the next installer build. Its log prints `Core features check: N s`. A stable release runs it at the end of `compile_test`; a dev `build_deploy` runs the same command as its own phase (`compile_test`, recipe `engine:rust1.90:compile_test:core-v1`, same target and incremental setting) beside the suite, on the sidekick when the sidekick runs the suite (re-run here only if it never finished there: a kill, a timeout or a lost container; a compile error there is the compiler's verdict and fails the release without a second compile, 12-21: c69000fe compiled the same E0433 twice, 31 s there and 143 s here). A suite failure is still the failure reported; otherwise a failed core check fails the release before deployment, and a compile whose core check did not pass is never kept for reuse. The stage table leaves this phase out of "compile tests".

A dev release's live compile also adds `webagent-v3/dev-boundaries` (`DEV_BOUNDARY_FEATURE`, the
build-time boundary checks of crate `webagent-boundary`) when the captured root `Cargo.toml` declares that
feature (`declared_feature`, the stable release's guard style). The feature sits in `default` only, so test
and check compiles already have it and `--no-default-features` builds do not. A stable release never passes
it, and the core-features check stays as it is (stable configuration, feature off). The compiled-dependency
and workspace snapshot compiles add it the same way (`snapshot_compiles`), so once the app declares it their
keys change and each rebuilds once; engine artifacts and seeds follow the root `Cargo.toml` change as usual.
No compiler recipe token changed, and before the app declares the feature every recipe is byte-identical.

`compile_test` and the live release compile run with Cargo's `--timings`. The HTML reports move out of the target when the compile exits (pass or fail) to the job's execution output, `output/timings/<compile_test|compile_release>-<n>.html` (sidekick reports are fetched there); `cargo_timings` in the job names the folder and files. They never enter images, releases or the receipt body, and `live_recipe()` itself (bound into snapshot keys) is unchanged.

Live compilation and deployment use /output/target. Fixed optimized live smoke runs beside the official context service, requires reuse/drain, and compares its two prepared results exactly with the linked (debug) smoke before certification; both proofs are retained.

Candidate preparation stream-hashes private inspection members by mode, exact size and SHA-256; changed inspection snapshots still fail, while release candidates retain only application source. Full allowlist validation remains mandatory. Attested archives are released after durable source preparation, and the protected snapshot helper clears its last archive on both successful and failed sends. Durable inspection snapshots and source reservations remain unchanged.

Fixed linked/live smoke recipes write their mode-specific JSON proofs under /output/stable. The broker verifies bounded regular single-link files before parsing; environment-value redaction applies only to public logs, preserving typed true/false proof values. Successful phase output is persisted immediately as a bounded already-scrubbed job log, so later proof validation failures retain test/compiler evidence. Failed or unsealed outputs do not receive cache certification.

Local coordinated releases may request package_memory_cap=4026531840 (--package-memory-cap), bounding only their dedicated BuildKit ancestor with actual kernel memory.max/zero-swap proof and OOM-failure receipts; ordinary profiles and host reserve are unchanged. Packaging admission has a 600-second deadline.

The complete-tests certificate (its version is part of `PLUGIN_COMPILER_RECIPE`) retains the exact Cargo-declared unit/integration ELFs plus official debug context-service support, hashes and package/source provenance. Replay restores that debug binary at its original /output/target/debug path and rejects missing/tampered/incomplete manifests. Older incomplete caches do not qualify; failed/unsealed output is never retro-certified.


`engine_components.REGISTRY` lists the registered engine interfaces: context-assembly, background-dispatch, boot-supervisor, context-assets, capability-context, provider-projection, and the module services module-toy, usage-reports and model-discovery.

One of them is background-dispatch (`background.plan`, interface 2; interface 1 is still accepted). Its fixed independent recipe builds webagent-background-service and the declared background-dispatch/contracts plus reusable engine-service closure. Requests contain only bounded lifecycle metadata; storage, authority and execution remain core-owned. New contracts require coordinated release and broker registration installation. Compatible implementation publications retain core consumers only when live adoption and actual compile closure permit it. Each output is sealed by its component identity; multi-component retries must process every output. See docs/engine-modularization.md for current progress/evidence.


## Boot recovery component and host authority
Another fixed engine registration is boot-supervisor (boot.plan, interface 1).
Its declared closure builds webagent-boot-service, boot-supervisor/contracts and
the reusable engine-service wrapper. Stable builds call the Rust library through
--boot-plan. Shared boot-contracts edits require coordinated publication even
when a changed manifest is not a Rust dep-info file. Compatible implementation
updates use the engine lane only with actual API/loop/boot live-mode adoption.

The protected boot_host.py adapter owns Docker event transport, persistence,
desired state, manual/uncertain pauses, crash guards and every container effect.
webagent-boot-host is a fixed host executable reusing the existing pre-exec
confinement; install it only from the successful release's attested artifact,
alongside its protected hash receipt. Library/service descriptors cannot replace
that authority or choose its targets. The UI is an unprivileged keyboard-woken
status/control client outside this checkout. See docs/boot-supervisor.md.
`lifecycle.py install` also repoints the boot host's systemd drop-in
`webagent-boot-<instance>.service.d/50-reviewed-broker-release.conf` at the
installed release's boot_host.py: the previous file is kept as
`boot-supervisor/50-reviewed-broker-release.conf.previous`, the new one is written
atomically (symlinks and any drop-in not naming exactly one release boot_host.py
are refused), then systemd reloads and only the boot host restarts; app containers
are untouched. An absent drop-in is left alone and the install reply says so
(`boot_host`).

Host-source publication allows only the already-installed fixed boot authority
module and its explicit docs/tests, with exact protected byte equality. Actual
boot adoption also binds the running host-code SHA and rejects an enabled but
unavailable service. Descriptor withdrawal remains valid and retains pending
host input. Source-only host publication does not require container recreation.
The shared effect lease serializes recovery/manual effects with deployment.

After adding a fixed installed module, verify the full installed manifest.
If the prior lifecycle installer omitted a newly inventoried module, use the
newly protected bootstrap's supported --install --install-tree while drained
and stopped, then verify exact bytes before resuming. Do not execute mutable
source as privileged service code or bypass publication/classification gates.

## Sleep when idle

With `scheduler.idle_sleep_minutes` set (default 0: never; 5-1440; read live) the broker process ends once nobody has used it
for that long, and starts again at the next request. Meanwhile only the supervisor remains, replaced by a fresh process
image that holds the socket. `tests/test_idle_sleep.py` runs its real loop.

- **When.** `Broker.sleep_blocker` asks once a minute (`sleep_tick`). It stays awake for: a request in the last N minutes; a
  queued, running, parked or deciding job; an uncertain release; a drain, a broker install or one not yet released; a
  release order; a task whose owner sent a heartbeat in the last 30 minutes; a production release under way; a waiting or
  running auditor, docs or Steward chat; a publication step. The app's own background reads (`PASSIVE_REQUESTS`) are no use of
  the broker. An open Builds page does not keep it awake either, but its next read wakes it.
- **Going to sleep.** The broker tells the supervisor over a pipe, which publishes `asleep.json` beside `build.sock`. The app's
  watches ask nothing while that file exists, so they never wake the broker; what a person, an agent or `buildctl` asks
  always does. The broker goes on answering for a moment, stops accepting, finishes the open requests, checks once more and
  ends with status 75 (`SLEEP_EXIT`). If anything came up it goes on, and the file is removed.
- **No lost requests.** The listening socket belongs to the supervisor and never closes: requests that arrive meanwhile wait
  in it (up to 128) and are answered by the next broker, after its usual start time.
- **Waking.** On a waiting request, and at the latest after `scheduler.idle_wake_minutes` (default 60; 15-1440, read when the
  supervisor starts to sleep) for the upkeep: pruning, cache refresh, journal checks. After such a timed wake it
  may sleep again after 3 minutes. Nightly timers call `buildctl` and wake it like any request. `last-wake.json` in the
  runtime directory holds the last cause.
- **Failed starts.** A woken broker that does not start is tried 3 times (`WAKE_ATTEMPTS`) with the requests still waiting;
  then the service ends with an error and systemd starts it anew with a new socket. A broker that ends by itself in any
  other way also ends the service with an error, for the same restart.
- **What it would give.** Also while the setting is 0, `coordination/idle-sleep.json` counts the minutes each reason kept the
  broker awake and those it could have slept (`could sleep`, judged with 15 minutes).

## Broker timings

The background cycle and request handler record content-free timings: step and
operation names, durations and process read/write byte counts, never arguments
or output. Each cycle rewrites `build-jobs/coordination/performance.json` (last
300 steps plus request totals since start, keyed by operation and action). Use it to attribute
idle broker load; it carries no authority and is safe to delete.
Preflight and finish record each step they run under the broker lock as `preflight.<step>` and
`finish.<step>` (snapshot, candidates, release plan, authorship, ...; `perf_begin`/`perf_mark`, 12-23), so
work can be moved out of the lock by measured cost. The compile-ahead watcher's tick is timed the same way:
`ahead_tick.reads` (install lineage and sidekick state, read before the lock since 12-23), `ahead_tick.lock_wait`,
`ahead_tick.held`, `ahead_tick.selection`, and `ahead_tick.rest` when it returns inside the hold; only steps of
half a second or more are recorded (`PERF_FLOOR_SECONDS`), as the watcher ticks every 30 s.

Data for explaining a slow build stays in the job:

- A `phase_timings` entry of a step run on this server has `load` (`start` and `end`: CPU, disk and memory
  pressure, 1 minute load average, free memory, and each running step with its CPU limit in thousandths)
  and `cpu_limits` ([seconds after the step's start, limit] for each of the last 128 limits it was given), with
  `cpu_seconds`, the processor time its containers had used at their last reading.
- `ui_test_usage` (last 32 UI test runs of a job, check or release): `where` it ran (`server` or `sidekick`; a sidekick
  run with failing tests, or that did not count, has a `reason`; it has no processor limits or load; `waited_seconds` for its slot), seconds, `cpu_seconds`, how many test files
  ran at once (`files_at_once`), the processor limits it was given (`cpu_limits`, as for a step), whether it passed, and the server load at its start and end.
- `cargo_timings.summaries` keeps, per `--timings` report: rebuilt, reused and total units, the CPUs Cargo
  saw, total time and the 20 slowest units. The HTML reports are still pruned with the execution output.
- A failed sidekick control command names the verb, exit code and the end of its error output (credentials
  masked), in the job's `sidekick.reason` and the sidekick's saved `last_error`.
- `scheduler/pressure.jsonl` lines carry the same `load` values, a time series of the whole server.

`buildctl progress JOB_ID` returns finished, running and upcoming stages for a
job, each against its class p50/p90, plus a remaining-time range. Stages are
built from step spans (`execution_history`, last 128 steps) and the job's
`active_phases` list, so overlapping phases such as the full suite beside the
live compile both show as running; steps started inside a later job phase
(engine component plugin builds) count toward that phase. Host steps record
`started_at` and appear in `phase_timings` from their start (outcome `running`,
seconds `null` until they end), so image packaging and image builds show as the
package stage while they run, and the early rollback save and UI fixture run are
listed under `background`. That save writes at most 60 MB/s and flushes every 4 MB,
because the apps' databases share the disk (#582); once the release waits for it, the
rest goes at full speed, and a release that ends before needing it stops it. Each stage carries an `id` (letters for stages that run
at once), `samples` and `late` (its p95); `idle_seconds` is the time since the live
step last reported, and a queued job lists `queued_behind`.
Classes are the work actually done (operation, compiled or reused artifacts,
tests run or reused), computed from completed receipts. The read follows the
same ownership rule as `buildctl job` and never returns logs.
The vulnerability scan's image saves (`supply_chain_scan.save_image`) always keep the same pace, because nothing waits for them: on 12-25 and 12-31 writes of the app's database failed as locked while such a scan saved the new images (#749).

The same read carries a `detail` block (`progress_detail` in `host.py`) for the
Builds page card and the `buildctl` status line and step table:
- `steps`: every recipe-level step as its own row (dependency fetch, offline
  check, test build, core-features check, tests, optimized compile, smoke tests,
  metadata, linker proof, packaging, image builds, plugin and UI builds, each
  deployment step), from `phase_timings`, `execution_history`, `active_phases`,
  the live `execution_observation` and `phase_history`. Each has `state` (done,
  running, waiting, failed, skipped, upcoming), `seconds`, `where` (server or
  sidekick), `normal` p50-p90 and `samples`, and an `id` whose letters mark rows
  whose times overlapped. A running local step adds `idle_seconds`, its last
  meaningful output line (`last_line`, scrubbed of secrets, at most 160 characters;
  the "Compiling <crate>" line when there is one) and `tests` (done, failed,
  current). Cargo prints no unit count without a terminal, so there is no
  "N of M units". A step held for a shared resource lease is a `waiting` row with
  `waited_seconds`. Upcoming rows are the steps the job's class usually runs.
- `waiting`: what a running job waits on (resource lease, publication, review or
  its merged build), for how long and, for a lease, the holding job, task and
  session. Queued jobs keep `queue` and `queued_behind`; a check re-queued by a
  broker restart has `requeued` with the time.
- `totals`: `queue_seconds` (admission wait), the three slowest steps and the last
  finished `resource_wait` (resource, seconds, holding job and task).
- `merge` (members, each with the check that admitted it), `check` (kind,
  profile, threads, where, whether it counts as release evidence) and `failure`
  (failing step, first error line, broker-fault step repeats from `step_retries`).

Step ranges come from `step_baselines`: each class's 30 newest completed jobs
(checks per kind), recomputed only when the number of completed jobs changes,
beside the stage baselines, so a progress read never scans other receipts.

## Compiled-dependency snapshots

Engine compiles start from a verified copy of third-party objects instead of an
empty target. The first job for a key (`snapshot_binding`: the third-party inputs
in `third_party_binding` — Cargo.lock's crates.io entries, `.cargo/` configuration,
toolchain, architecture and each registry package's resolved features from
`dependency-metadata.json` — plus compiler image, flags and compile recipes;
`compiled-dependencies-v3` since 12-20) builds `build-jobs/compiled-dependencies/<key>`
from a stub workspace: exact manifests, every workspace target replaced by an
empty file, the engine's test and live compiles, then `cargo clean` of
every member and a check that no stub product survived. No task source is
compiled into it. Each job copies the snapshot into its private target and
verifies every file's hash against the receipt; Cargo fingerprints still decide
freshness and all test, smoke and equivalence gates are unchanged. Any failure
leaves an empty target and the job compiles cold (`dependency_snapshot` in the
receipt records hit, prepared, skipped or unavailable). The three most recent
keys are kept; the cache is rebuildable and safe to delete while no job runs.
Workspace-member lock entries and member manifests are not in the key, so a
member-only change (a moved file, a new crate: every root-split release) reuses
the snapshot instead of rebuilding it (12-20: root-split-1 rebuilt it in 145 s).
The snapshot holds third-party objects only; a feature change the metadata does
not show can make a hit less warm, never wrong. The root `Cargo.toml` profile
sections are outside `third_party_binding` on purpose: a profile change makes a hit
less warm (the third-party units get new hashes) and Cargo fingerprints rebuild them.

## Live files

`live-files.json` at the checkout root lists config files (`.json`/`.md`, and ability icons as `.svg`; `*` in
the last path segment or as one whole folder name, not the first; never broker, test, data or code paths) that are edited in
place in the checkout, by hand or by the app, and read live. The published release's
list applies. Live edits are never checkout drift, so they never pause a release. A
task may change a listed file alongside code it depends on, in the same release. Its
change is checked against the task's base bytes, not the released copy (which is stale
by design): an in-place edit made after the task began shows as a promotion conflict at
admission and stops promotion, so it is never overwritten; reopen the task to take it.
A task that changes only listed files (plus other hot-lane paths) publishes as
`plugin_deploy` without a core build, when installed compiler evidence excludes each
file, refuses a listed `.json` that does not parse, and runs the retained app image's
`--validate-assets` over the candidate, as a full release does before activation. Both
validation containers mount the candidate's `v3` tree read-only at `/code`, so
relative live-file reads (gate manifests, provider files) see the candidate. Preflight of any
task also refuses a changed ability file the app would skip without a word, naming the file and
the key: a `.tool.json` with an unknown key (also under `hints`), a name other than its folder, no
description, an `effect` other than `read` or `write`, an unknown `default_policy` role, a
malformed `parameters` object or `required` list, or `hints` naming an argument or `action`
value the tool does not have (or with empty or over-1000-character text); a selectable
`.skill.md` without valid front matter; a bad `.skill.json`. Other rules of the app's tool
loader (tier and role lists, repeat guards) are found later by `--validate-assets` ("Ability file is invalid: ...";
`release.ability_file_problems`). Preflight and finish also refuse a changed file that types the
product's name or web address on a line that is not live yet ("The product name or web address is typed in ...";
`release.typed_names`); lines already live or only moved, comments, tests, `docs/` and `web/` (which has its own test)
pass. Exceptions with their reasons are in `brand/typed-names.json` (`docs/branding.md`). A listed file the compiler reads, or unavailable evidence, takes
`build_deploy`, as does a task that also changes code. A new task's tree takes listed files from the checkout, so it starts from their current
bytes. Creating a file and listing it in the same task is an ordinary change. A rebuild keeps
the released bytes of listed files. The broker's 60-second maintenance loop commits settled edits (no
change for 10 seconds, and not held by a release that is running or not yet committed) to listed files as one `Live config edit: ...` commit with
`git commit --only`, so other writers' staged work is never included. The same loop
makes listed files and their folders readable by the app's UID. Both app containers
mount the checkout at `/code` (the loop read-only). The app saves a live file
through the broker action `live_file_write {path, content, expected_sha256}`: only a
listed file, only while its bytes still match the digest the caller loaded (`null` for
a new file), at most 4 MiB, JSON must parse, written atomically (`delete: true` instead of `content` removes the file); the app never writes the source tree.

## File Manager checkout edits and the authorship journal

Since stream D2 nothing in an app container writes the checkout through the file system: the
administrator File Manager's checkout edits are the broker action `checkout_write` (app socket
identity only; operator callers are refused the name, and the app must mark the
request as an administrator's). The Codebase Admin tool `checkout_edit` uses it too: the worker
prepares the edited bytes and the app sends them here with the agent's user as author. Actions: `write {path, content, encoding utf-8|base64,
expected_sha256}` (only over the bytes the page loaded, empty digest for a new file whose missing folders are created, at most
1 MiB, written atomically, never through a link), `create {path, kind file|dir}`, `rename
{path, new_path}` (never replaces) and `delete {path}` (at most 2000 entries, stops at protected
entries). The same paths as before are refused: `.git`, `data`, `target`, `workspaces`,
`rollback`, `runtime`, `gate-runtime`, `host-build-service`, `deployment-secrets`, `.cache`, `build-jobs` and
`.v3-*` anywhere in the path. The broker makes the change as the checkout owner (`source_owner`),
so new files stay in the checkout's group.

The File Manager's Git page on the checkout (stream D3) is the broker action `checkout_git {git,
repository}` (app socket identity, administrator only): `git` is the page's request (actions
`git_status`, `git_graph`, `git_commit_detail`, `git_branches`, `git_tree_status`,
`git_line_stats`, `git_ignore`, `git_tool`, `git_commit`, `git_settings`), `repository` the
connection with its token for fetch, pull, push and settings. The broker runs the app's own Git
code (`webagent-v3 --checkout-git`) in a one-shot container from the API's current image, as the
operator account (`source_owner`, plus the checkout's group), read-only root, all capabilities
dropped, on the API's network, with the checkout mounted at `/code`, for at most 5 minutes; the
request (and the token) travels on stdin only and error text is scrubbed of it. Actions that
change the repository hold the checkout lock; reads do not. A timeout or crash of a changing
action is reported as uncertain. So nothing in the app's containers needs write access to
`.git`: `buildctl checkout-git-owner` (operator) then makes `.git` writable by the operator
account only (files another account owned are replaced by operator-owned copies, group set to the
operator's own, group write, setgid and access lists removed; reading stays open: Git's
`core.sharedRepository` is set to `0644` so files the operator's Git writes later stay readable,
and files already written privately become readable).

Every change to the checkout outside a release commit is recorded in
`build-jobs/coordination/authorship.jsonl`, one JSON line per path (`at`, `kind`, `path`,
`sha256`, `tree` for a whole folder, `author`): `file_manager` (with the administrator's user and
the action), `live_file` (`live_file_write`), `release` (a release promoting its files, with job
and task) and `adopted` (an operator's hand edit, recorded with
`buildctl authorship-adopt PATH... --reason TEXT`). Lines older than 30 days are dropped once the
file passes 1 MiB.

Preflight reports `authorship`: the tracked checkout paths that differ from `HEAD`, are not the
task's own and have no journal entry newer than their last commit. `scheduler.authorship_gate`
chooses what happens: `"report"` (default) only lists them, `"enforce"` refuses the release
naming the paths, `"off"` skips the check. Plan: report for a week, then enforce.
What the reports showed: `docs/switched-off-build-features.md`, "Refusing unrecorded checkout edits".

## Fast releases (off by default)

`scheduler.fast_lane` (live; `buildctl settings --set fast_lane.mode=always`, `=off` to stop) lets an ordinary app release
build its own code without optimisation. `auto` does so only while the broker is backed up (the rule of
`audit_timing` "auto"), `always` for every release that may. `finish` decides once (`_fast_lane_mark`): the job gets
`release_mode` `light` and `fast_lane` (`why`, `audit_first`); a later change of the setting leaves it as it is.

- **Full route all the same**, with the reason in `fast_lane_reason` (`fast_lane_paths` and `fast_lane_change` in
  `scheduler.py`): shared build files (every `Cargo.toml`, `Cargo.lock`, `build.rs`, the Dockerfile, `deploy.sh`), the
  broker, high-risk files (`HIGH_RULES` in `audit.py`), changed lines of a `.rs` or `.sql` file that create, alter or drop
  a table, index, trigger or view or name `user_version`, and a checkout rebuild. `src/api/credential_routes.rs` is the one
  high-risk file that may go along, while every old line stays in its order and `route_additions` is on.
- **Audit first** (`audit_first`): the release stays queued without a build slot until its auditor decided, and the next
  ready release starts meanwhile (`_audit_queue_wait`). Its auditor starts without waiting for a compile: with the
  full check when that check's files would allow a fast release, at the latest when the release is ordered
  (`_audit_start_proven`). Past `audit_minutes` it builds and parks like any other release; it never goes live unjudged.
- **The build** (`live_recipe(light=True)`, `LIGHT_PROFILE_ARGS`): Cargo profile `light`, set on the command line: the dev
  profile without debug assertions and overflow checks, in its own folder `target/light`. Its warm folder and kept
  results are apart from full releases' (`release_mode`). `check --feature-profile light` times the same build.
- **Images** start when that compile ends; they do not wait for the linked program of the test build. The comparison with
  it and the linker proof follow once the tests ended, before anything is kept or deployed (`late` in `_engine`).
- **Tests**: every test of a full release runs, but the last ones may still run when it goes live ("Live before the last tests").
- **Thread stacks**: unoptimised code needs the 32 MB stacks the tests have, so its images set `RUST_MIN_STACK`
  (`light_stacks`); the next full release's images do not have it.
- Fast and full releases never share a merged build. Nothing builds the optimised app by itself afterwards (planned,
  `docs/roadmap/full-release-when-quiet.md`):
  the next full release does, or `buildctl rebuild --mode stable --request-id ID`.

What it was built for, its trials and why it is off: `docs/fast-builds.md`.

Tests: `tests/test_fast_lane.py`.

### Live before the last tests

A release may go live while its last tests are still running, and keeps its place only if all of them pass. It is one run
of the suite, the usual one; nothing is tested less or a second time. `fast_lane.full_ahead` (on) allows it for ordinary
optimised releases, `gate_seconds` 0 stops it for every release, and a fast release always may.

Which ones: `finish` decides once (`_fast_lane_mark`) with the rules of "Full route all the same" above, and the job gets
`tests_ahead` or, when it has to wait for every test, `tests_ahead_reason`. A checkout rebuild, a stable release and a merged
build always wait, and so does every release while `concurrent_ui_preparation` is off, as it could not be taken back. Its audit starts
early, beside the tests ("When the audit runs"); only a fast release waits for it before it builds.

1. The suite starts with the tests of the top-level program whose names contain a part in `always_tests` (sign-in, access,
   data safety), beside all other test programs; that program's other tests follow, and the doctests come after the other
   programs (they took about 130 s of a 410 s wait when they came first). It reports results and failures while it
   runs (`LANE_MARK` lines), and `SuiteWatch` follows them.
2. Images, page tests and the preparation of the deployment go on meanwhile (`Runner.build`, `tests_pending`), once the
   comparison with the linked program and the linker proof passed and the built files are unchanged (`prove` in `_engine`).
3. **The gate** (`_tests_gate`), before the publication lock and again just before the new containers are made: the
   `always_tests`, every other test program and the core-features check passed, the suite ran `gate_seconds`, and no test
   failed. It does not wait for the doctests and the rest of the top-level program. After a failure, or when the run
   cannot be followed (kept test programs, a sidekick that dropped out, one suite lane), the release waits for every test.
   An audit that has not decided is waited for at the same gate, until every test has passed; then the release parks as usual.
4. Live and healthy, it is `confirming_tests` with `unconfirmed` set. Its source is promoted, committed and the base of
   other releases only after every test passed (`_confirm_tests`).
5. **A failure takes it back**: a failed test, any other failed step or a stop while `unconfirmed` lets agent runs finish and
   brings the version before back (`_auto_restore`); the release ends failed and its source was never promoted. After a broker
   that stopped meanwhile, `uncertain_watch` does the same, whatever `uncertain_auto_resolve` says; adopting such a release
   is refused. When the restore is refused before it changed anything (a file of the release was edited in the checkout
   meanwhile), the live version's agent loop starts again and the operator settles it once with the named `recover` request.
6. An audit switched on after the gate parks the release only once every test has passed (`_audit_deploy_allowed`).

A merged build always waits for every test, as one failure would take all its members back. `tests_ahead` on the job keeps
`live_at`, `tests_passed_at_live` and `confirmed_at`.

Tests: `tests/test_fast_lane_ahead.py`.

## Rebuild current checkout and stable releases

`v3_build_rebuild_checkout {mode, request_id}` (app build socket as the signed-in
administrator, or `buildctl rebuild --mode dev|stable --request-id ID` as the local
operator) releases the live checkout as it is. The broker begins an ordinary isolated
task (whose baseline is the deployed release), gives its tree the checkout's bytes and
finishes it, so the changes are exactly the checkout's drift and every normal gate
applies: claims, the release lane, tests, health checks, promotion and receipts. A
synchronization prompt is answered `proceed` only while the checkout still equals the
built tree and nothing conflicts at promotion. `dev` lets the release plan choose the
lane (ability-only drift publishes packages without a restart) and refuses when there
is no drift; `stable` always runs a full build whose live binary adds the root
`stable-abilities` feature to link ability crates, and is refused until the root
package declares that feature. Engine artifact reuse never crosses modes
(`release_mode` in the job and cache receipt). One rebuild runs at a time and a retried
`request_id` returns the same job. After success the broker commits exactly the
released paths (refusing if another writer has staged work) and releases the task's
claims with that commit through the normal verification; the outcome is
`rebuild_closeout` in the job.

`build_work action=rebuild_checkout {request_id, expected_sync_digest}` is the same
rebuild for an administrator session: it must quote the drift digest a `preflight`
reported, so the source it releases is the one it has read, and it runs the identical
lane, tests, health checks and promotion. `scheduler.session_reconcile` (below) decides
whether sessions may use it at all.

## Web cache stamps

Nobody bumps `?v=` stamps by hand. When `stage_assets` freezes a UI release
(`release.stamp_web_assets`), every `/web/<file>?v=<anything>` in `web/index.html` and
`web/embed/embed.html` becomes `?v=` plus the first 12 hex digits of that file's SHA-256,
so a release refetches only files whose bytes changed; a reference to a file the release
lacks keeps its source stamp. `WEB_ASSET_VERSION` in `web/shell/version.js` (also used for
the chat partial in `web/chat/chat.js`) becomes the first 12 hex digits of a SHA-256 over
every `web/` file's path and content hash, taken before stamping. Source keeps a
placeholder stamp for development and draft previews. Every literal module path in
`import … from '…'`, `import '…'` and `import(…)` inside `web/` JavaScript (`vendor/` aside)
that names a release file also gets `?v=` plus `WEB_ASSET_VERSION`, so the server serves
modules as immutable and a warm load revalidates none of them; one stamp for every module
keeps a module reached along two paths a single instance. Module URLs built at run time
use `stampedModule()` from `web/shell/version.js` to carry the same stamp. Only the frozen copy is stamped, and
the shell check below compares `/app` with that stamped copy. Page tests run on a copy with every one of these
stamps undone, in the scripts and in the two pages (`release.ui_test_mount`), and their saved passes compare the same
plain bytes. A pass from early in a build therefore still counts at its last page test step when only stamps moved.

The page stamps are taken last, from the bytes actually served (after the import stamps and
`WEB_ASSET_VERSION`). A JavaScript file whose source is unchanged still gets new import stamps
in every release that changes any `web/` file, so its page stamp moves too; before 2026-12-20
the page stamp came from the source, `web/shell/shell.js` kept the same URL across releases,
and a browser that had loaded the app once kept the immutable old `shell.js`, and through it
every old module, until its cache expired.

## Served app shell verification

After a UI switch the broker requests `/app` and each changed `/web/` asset and
compares them with the frozen asset release. Assets must match byte for byte;
administrator pages (`web/admin/`) must answer this signed-out request with 404. The
`/app` shell must equal the frozen `web/index.html`, except that one server-rendered
SEO block may follow the first `</title>` as `</title>\n` + block: at most 16 KiB,
starting with `<meta name="description"`, holding only `<meta>`/`<link>` tags and
ending with one `<script type="application/ld+json">` whose content has no `<`.
Anything else fails as before. `buildctl adopt JOB_ID` continues an isolated
build release that stopped uncertain at this check: with fresh local operator
authority it re-verifies the running release (active assets, healthy images,
stopped rollback containers, frozen candidate), then performs only the checked
source promotion. Nothing is rebuilt, recreated or restarted.

## Workspace snapshots

After the dependency snapshot, a trusted phase reuses module crate objects across
builds. It copies the newest snapshot for the same dependency key (or seeds from
the dependency snapshot), copies the current source with only the root package's
targets stubbed (its build script included, so no task code runs; a module crate
with a build script or proc-macro refuses the snapshot), compiles the engine's
test, debug and live profiles, cleans the root package and publishes the result
under `build-jobs/compiled-workspace/<dependency key>/<key>`. Freshness uses
Cargo's mtime rule: files whose bytes match the snapshot's record get a fixed old
mtime in the stub and in the job's source, changed and new files keep their newer
extraction time, so only changed module crates and their dependents rebuild (the
root crate always does). The job's target is replaced only after the copy matches
the receipt's inventory; any failure keeps the dependency snapshot. Two snapshots
per dependency key are kept; the cache is rebuildable and safe to delete.

## Previous-execution target seeding

Before the snapshots, an engine job copies the private target of the newest
compatible earlier execution (same compiler recipe; source digest, phase evidence
and symlink checks as before (the source check compares the execution's
source folder with what it compiled, `output/compiled-inputs.json` or else
`verified.json`, and only without either with its job folder's `candidate.tar`,
which a publication rebase rewrites and pruning removes after two hours: 12-21,
every release from 05:54 seeded from one old release, 80 inputs behind); copy proven by file snapshots, below; skipped when free disk would
fall below `disk_min_free_bytes` plus the target's size). Identical Rust inputs may
seed from a failed or completed execution as before. A Rust (or embedded input)
change seeds only from a completed execution of the same release mode whose
third-party inputs match (`third_party_binding`; identical manifests, lock and Cargo
configuration with no deleted Rust input, the earlier rule, always qualify), so
third-party unit names stay stable; an identical-input candidate is preferred.
Since 12-20 moved or deleted Rust inputs and member-only manifest or lock changes
(root-split releases) seed too: after the verified copy `drop_stale_units` removes,
for each `deps/*.d` naming a local source this job's captured files lack, that
dep-info, its `.fingerprint/<pkg>-<hash>` folder and `incremental/<crate>-*` state,
so Cargo rebuilds those units and attestation never reads an orphaned dep-info.
An orphaned rlib of a removed unit may remain in the copied target; it is harmless,
since nothing selects it (no dep-info or fingerprint names it). Every source file
byte-identical to that execution's source takes its mtime; changed and new files
are made newer than every seeded object, so Cargo rebuilds only changed crates
and their dependents (the root is cleaned and always rebuilds). Seeding supplies
starting objects only: all compiles, tests and smokes run on the captured inputs.
`cargo_cache_seed` in the job records the source job, decision, Rust inputs
differing, target size, restored/newer file counts and `stale_units_removed`; on a miss it records
`decision: miss` with `no_compatible_execution` or `insufficient_disk`.
`cargo_cache_rejections` lists (at most 65) content-free reasons for every
candidate execution skipped, newest first: for example `compiler_recipe_differs`,
`compile_test_suite_or_release_not_completed`, `third_party_dependencies_differ`,
`target_pruned`, `previous_execution_source_differs_from_candidate`. Recording
only: it never changes which candidate seeds.

Dev engine jobs compile incrementally (`cargo_incremental` in the job): every
`engine:rust1.90:*` phase of the job runs `CARGO_INCREMENTAL=1`, because Cargo
rebuilds every workspace crate when a shared target switches from 0 to 1, and the
dev live compile and seeded jobs keep the root's incremental state instead of
`cargo clean -p webagent-v3`. Stable releases, checks, dependency/workspace
snapshots, engine components and plugins stay `CARGO_INCREMENTAL=0` (registry
crates are never incremental, so the shared snapshot stays valid). Seeding never
crosses release modes; it copies `target/<profile>/incremental` when free disk
covers `disk_min_free_bytes` plus the whole target, drops only that state when
just the rest fits (`incremental: dropped_insufficient_disk`), and otherwise
starts cold. A stable release copies no incremental state at all
(`incremental: not_read_stable`): it compiles with `CARGO_INCREMENTAL=0` and never
reads it. Reuse and proofs never relied on byte-reproducible binaries: cache
receipts hash what was built and smokes compare results. The compiler recipe
token `incremental-dev-v1` invalidated earlier caches once.

Seed copy light (12-21). Each change of a crate's dependencies or features gives its
unit a new `-C metadata`, so rustc starts a new `incremental/<crate>-<id>` folder and
never reads the old one again; the root's bins change identity with almost every
root split, so a kept target carried four `webagent_v3-*` folders of ~1.7 GB each
(job 52680418: 18 such folders, 5.59 GB of 12.8 GB). `stale_incremental` decides
exactly which folders no build reads again: a private execution target is written
only by its own job, so a folder holding a session written at or after that job's
`started_at` is one its compile used, and for a crate it compiled every other folder
of that crate is dropped. Kept: every folder of a crate it did not compile (a fresh
unit's folder is untouched and may be older than a stale one), of a host crate
(`host_crates`: proc-macros and workspace packages that are build dependencies,
which can have two units at once) and everything when the job's start or its
`dependency-metadata.json` is unreadable. The worst case of a wrongly dropped folder
is a slower compile of that crate (rustc starts its incremental state afresh), never a
wrong binary. Dropped folders are deleted from the kept
target (under the execution-targets lock) before the copy, so the 5.59 GB is freed
at once and never copied (`stale_incremental_removed`, `stale_incremental_bytes`).
The copy itself (`seed_copy`) no longer reads every file three more times: the
(size, mtime_ns, inode) of every file in the kept target before and after the copy
must match (nothing wrote it meanwhile) and the copy must hold exactly those paths
with those sizes (nothing missing, short or empty); any difference fails the seed with
the same "Previous compiler cache changed during copy" as the hashes did, and a link
anywhere is refused as before. None of the release's proofs read those hashes:
compiled inputs come from dep-info after the compile and the deployed binaries are
hashed after it.

## Warm compile target (off by default)

`scheduler.warm_target_in_place` (default `false`) keeps one Cargo target per
compiler recipe for dev releases under `<state_root>/warm-targets/<key>/` and
compiles in it instead of in a seeded copy. Off, nothing below runs: every
release seeds a private copy exactly as in the section above. Stable releases
never use it (`warm_target.decision: unavailable, reason: stable_mode`): they are
rare and stay compiled exactly as before. The setting
changes where the target folder lives between jobs, never how the app is built:
the compile commands, profiles, features, flags and environment are the same
recipes (`live_recipe`, `COMPILE_TEST_ARGV`, `CORE_CHECK`), so the deployed
binaries are built exactly as before.

- **Take** (where seeding runs): the slot's `target/` is renamed into the job's
  `output/target` (no copy, no hash passes; `warm_target.decision: used`). Every
  source file whose bytes equal the slot's `sources.json` record takes the mtime
  recorded there; changed and new files become newer than every object (the
  seeding rule), so Cargo rebuilds only changed crates and their dependents.
  `drop_stale_units` then runs as for a changed-input seed.
- **Crash marker**: `in-use.json` names the job that owns the slot; it is written
  (fsynced) before the target moves and removed last. A marker naming a job this
  broker process is still running means the slot is busy: that job seeds a copy as
  usual (`unavailable`, `in_use_by_other_job`). A marker naming anything else is a
  build that never finished (crash, power loss, broker restart): the slot's target
  is deleted and the job starts cold (`cold`, `interrupted_previous_build`).
- **Periodic cold rebuild**: a slot older than
  `scheduler.warm_target_cold_rebuild_days` (default 7, 1–90) is deleted and the
  job starts cold (`periodic_cold_rebuild`). A cold job seeds as usual; its target
  becomes the new slot. Slots of other compiler recipes are deleted at take.
- **Proof of compiled inputs**: the warm job's release compile (and the rare
  linked fallback build) also write Cargo's JSON messages to
  `output/cargo-messages/<phase>.json` (`--message-format=json-render-diagnostics`,
  stdout only; reporting, like `--timings`: Cargo passes rustc the same arguments for
  every message format). `compiler_dependencies` and `core_dependencies` then read
  only the dep-info of the units those messages name (built or fresh; an uplifted
  release/stable file maps to its `deps/` unit by inode, while an uplifted debug
  file or a name listed twice, whose link a later build may have replaced, reads
  every dep-info of that crate in the profile), of the local test compile's
  `test-artifacts.json` (not one fetched from the sidekick), and every `deps/*.d`
  written during the job (units a command without JSON rebuilt, such as the core
  check). Units older builds left in the folder never reach the proof
  (`warm_target.proof: cargo_messages`, `proof_units`). A message that cannot be
  mapped reads every dep-info instead (`fallback_all_dep_info`): after
  `drop_stale_units` each names an existing file, so the proof is stricter, never
  missing an input.
- **Backup and damage** (fallback order: warm target, backup, today's seed copy):
  when a target is handed back, the incremental folders its compile replaced are
  deleted (`stale_incremental`, as in seeding) and a (path, size) `inventory.json`
  is written. A background copy (`warm_backup_start`, written aside, checked against that inventory, renamed to `slot/backup`
  with the slot's state and sources) runs after the hand-back; the next take
  cancels a copy still running and keeps the previous complete backup, so it never
  delays a release. At take, before any compile, damage is: a leftover marker
  (crash, power loss, restart), no target (the last job discarded it) or files
  that no longer match the inventory (missing, short or empty, as after the 11-02
  power cut). Then a complete backup (its own inventory checked, not older than
  `warm_target_cold_rebuild_days`) is renamed in (`decision: used_backup`) and
  remade after the next success; otherwise the job starts cold. The periodic cold
  rebuild drops the backup too. A release never fails because of the warm target:
  any error in take or prepare gives up the slot and the job seeds a copy as
  before, recording why. Damage that only shows during the compile fails that one
  release; its target is discarded and the retry starts from the backup. Disk:
  target plus backup (about 26 GB each on 12-23), and a third folder while a copy is made. The copy keeps to 60 MB/s and 1,000 files a second,
  rests at least as long as each step took, and writes each 4 MB to the disk
  before the next (`warm_copy`): unpaced, it held the apps' database commits for
  minutes (#537). It takes about 8 to 15 minutes, so a release that starts sooner
  cancels it and the previous complete backup stays. An old backup costs only
  compile time: sources are compared by content, so all that changed since is
  compiled again, and past `warm_target_cold_rebuild_days` it is dropped. A
  cancelled copy deletes its partial folder. Old and partial copies are deleted
  at the copy's pace too, about 7 minutes for 26 GB (`warm_delete`, #582), outside
  every lock and under names no build reads (`backup.old-*`, `backup.new-*`), so
  one or more extra folders may exist for a while. With less than 100 GiB free above
  `disk_min_free_bytes` they are deleted at full speed, and before a new copy
  starts. What a broker restart cuts off, the end of the next copy deletes. `ionice` has no effect here:
  the disk has no I/O scheduler.
- **Return**: after the tests settle (or the job fails), the target goes back to
  the slot (`returned: adopted`) only after success, failed tests, or a Rust code
  error (Cargo exit 101 "could not compile"), with no engine phase still running.
  A 101 whose log also shows a killed, crashed or starved compiler or linker
  (`WARM_UNTRUSTED_COMPILE`: `signal:`, `SIGKILL`, `SIGSEGV`, `internal compiler
  error`, `No space left`, `Cannot allocate memory`, `error: linking with`) is not
  a code error and discards the target.
  Files are synced to disk, `sources.json` and `state.json` (created_at, builds,
  last_job_id) written, the folder renamed, then the marker removed. Any other end
  (cancellation, out of memory, a timeout, an attestation or broker error) deletes
  the target (`discarded`, `return_reason`) and the next job starts cold.
- Binaries and test executables still leave the folder as before (copied into the
  job's `artifacts/` and hashed), so packaging and images never point into the slot.
  Completed executions no longer keep `output/target` while the setting is on, so
  turning it off seeds cold once; `warm-targets/` is then unused and may be deleted
  while no engine job runs.
- **Timings**: `warm_target` records `take_seconds`, `prepare_seconds` (source
  hashing, the target walk for the newest object and `drop_stale_units`),
  `sync_seconds` (the system-wide `os.sync()` before the folder goes back) and
  `return_seconds`, against the roughly 80 s the seeded copy costs.
- **Manifest changes**: unlike a changed-input seed, the slot is not keyed on the
  dependency binding and allows deleted Rust inputs. Cargo itself decides: a
  changed `Cargo.toml`, lock entry or feature set gives the affected units new
  hashes or stale fingerprints and they rebuild, as in any long-lived target;
  units whose sources are gone lose their dep-info and fingerprint to
  `drop_stale_units`; and the proof reads only this job's units, so leftovers of
  older dependency sets never reach it. A third-party change only leaves unused
  objects behind until the periodic cold rebuild.

## Warm check folders (off by default)

`scheduler.warm_check_targets` (default `0`, at most 32) keeps up to that
many Cargo targets for checks under `<state_root>/check-targets/<recipe key>/<n>/`.
With `0` every check compiles cold in its own empty target, as it always has (197 registry
and 83 workspace crates, 210-374 s on the server, 12-21). Used by the server compiles of
combined checks (`buildctl check --part ...`: the test build, compile:default's own command, and compile:live,
compile:core and compile:stable when the sidekick does not take them), of filtered test checks and of
`--check check`. A full `--check test` (its doctests write into the target), lints, the sidekick (already warm) and
releases do not use them. Set it to about the number of tasks that check Rust in a day, so each keeps its own.

- **Take** (`warm_check_take`): a free folder is renamed into the check's
  `output/target`. The same task's last folder is preferred. A task without one gets an
  empty place, filled with a copy of the most recently returned folder (`warm_check_seed`, at the disk pace of the
  warm target's copy: `copied_from`, `copy_seconds`; a failed copy, `copy_error`, compiles cold), so the task that
  owns that folder keeps it. With every place taken it gets the folder unused longest. Test build measured 12-30:
  2.9 min in the task's own folder, 5.5 in another task's, 11.6 cold. A check never waits: with every folder busy it compiles cold
  (`warm_check_target.decision: unavailable, reason: no_folder_free`).
- **Same rules as the release's warm target**: source mtimes follow the folder's own
  record of the last build there (`warm_sources`: byte-identical files keep their mtime,
  every other file becomes newer than every object, so Cargo rebuilds exactly what
  changed), units of deleted files are dropped (`drop_stale_units`), and a leftover
  `in-use.json` marker, an inventory mismatch or an age past
  `warm_target_cold_rebuild_days` starts cold. There is no backup copy: a doubtful folder
  costs one cold check, never a release.
- **Freshness audit (mandatory)**: every warm compile writes Cargo's JSON messages
  (`/output/cargo-messages/<name>.json`, reporting only). No unit Cargo reported fresh may
  name, in its dep-info, a file whose bytes differ from the folder's record (the false-pass
  case: a changed file with an old mtime), except a unit an earlier compile of the same check
  built itself: that one read the new bytes (12-21 f1a9834c: `compile:core` built a unit that
  `compile:stable` then reported fresh, a false alarm that cost the check about 260 s). One such unit, or messages that cannot be read or
  mapped, deletes the folder and reruns that compile cold in an empty target
  (`audit: stale_fresh_unit` or `unreadable`, `reran_cold: true`). A certificate from a
  warm check therefore always carries `audit: passed`, or comes from the cold rerun.
- **Back before any test**: after the last compile, the test executables and the service
  binaries integration tests spawn are copied out of the target (`retain_test_manifest`,
  from the test build's own messages), the folder goes back, and the filters run the copies
  from each package's directory with the same filter and harness arguments `cargo test`
  passes (`warm_check_test_argv`). The check's `output/target` then holds only those
  service binaries (`target/debug`) and `target/tmp`, as the sidekick's replay has them.
  No test process can reach the kept folder. When the copies cannot be made, the tests run
  as before against the target and that folder is not kept (`return_reason: seen_by_tests`).
- **Return** (`warm_check_return`): kept after a sound end or a Rust compile error; deleted
  after any other failure (cancellation, a killed compiler, a timeout), a failed audit, or
  when keeping it would leave less than `disk_min_free_bytes` free. The size is recorded
  (`size_bytes`). Kept folders count toward that disk floor: before a take, idle folders
  are deleted, least recently used first, until a folder fits
  (`dropped_for_disk`); otherwise the check compiles cold (`reason: disk_below_floor`).
- **Receipt**: `warm_check_target` with `decision` (used, cold, unavailable), `reason`,
  `folder`, `builds`, `last_job_id`, `last_task_id`, `same_task`, `age_seconds`,
  `copied_from`, `copy_seconds`, `copy_error`, `take_seconds`, `prepare_seconds`, `mtimes_restored`, `files_newer`,
  `stale_units_removed`, `audit`, `audited` (fresh units per compile), `tests`
  (copied_executables or in_target), `returned` (adopted or discarded), `return_reason`,
  `size_bytes`, `return_seconds`.
- **Disk**: about 2.5 GB per folder, at most 4.1 GB seen (12-30; debug deps, no incremental state; checks stay
  non-incremental).
- **Tests**: `tests/test_warm_check_target.py` (real folders, a fake Cargo that decides
  freshness by file times as Cargo does, the real `combined_check`).

## Execution output pruning

After an engine build passes its compile, suite and smokes (its cache receipt is
retained and its warm target handed back), the broker removes, beside the rest of
the release, execution output no future build can select (`execution_target_prune` in the job lists job IDs and bytes). Protected
entirely: the current job, the pinned recovery job and any execution whose receipt
is missing or not completed, failed or cancelled. Otherwise `output/target` stays
only for the newest completed execution per (current compiler recipe, release
mode, `dependency_binding`), the one seeding selects. `output/artifacts` and
`verified.json` stay only when an engine-artifacts receipt `cached_engine` can still
select references them (current recipe, newest 64 valid receipts), when a protected
job's packaging-resume or legacy-image proof names them, or for a failed
pre-activation `build_deploy` newer than the newest completed job (packaging-only
retry). Unselectable receipts are deleted before their artifacts, and
`cached_engine` skips (rather than fails on) a receipt whose artifacts are absent.
`output/cargo`, `previous-cargo-*` and `workspace-target` are never read after a job
ends and are always removed. Symlinks are refused, the work holds the seeding lock
(also taken by `cached_engine`), and errors never fail the build.

A release that reuses kept output checks and copies it in a separate process (`take_kept_output`, 12-21): every file
against its recorded hash, then the test manifest, then the copy. As a broker thread this took about 41 s beside other
broker work, alone about 4 s. A changed, added, missing or linked file fails the release as before. When the process
fails, is killed or takes over 600 s, its partial copy is deleted and the release compiles and tests itself.

### Components and plugins beside the compile

With `scheduler.early_confined` (on since 2026-12-31, live) a `build_deploy` builds its engine components and ability
plugins beside the release compile instead of after the main tests. They take a place only when one is free; without one
the step itself waits and asks again every 15 s (`Executor.early`), so nothing prepared for it is copied again. They get a
small processor share while their own release's compile runs and a release's share after it. A download still missing is
left to the release's own dependency step. When the release reaches `preparing_plugins`, unfinished work goes on as the
release's ordinary steps; work that failed or used other source is built there anew. A component's own tests run with
`/tmp` in memory, like the main suite: waiting for the disk took them 6 to 8 minutes at a third of one processor.

## Engine component reuse keys

Each engine component's artifact is keyed by its crate closure plus digests of
only the root settings that can reach it: workspace settings except member
lists, patch/replace, and profiles with per-package overrides limited to the
closure's packages (`Cargo.toml#component`), and the `Cargo.lock` entries
reachable from the closure's packages (`Cargo.lock#component`; an ambiguous lock
reference falls back to the whole file). Root-package edits, new workspace
members and other packages' profile overrides no longer rebuild components.
Source-stability and compiled-input checks still use raw file hashes.

When that key has no artifact, the broker reuses an earlier artifact of the same
recipe (`precise_previous`) if the component manifests are equal, every file in
that build's `compiled_inputs` (Cargo dep-info of its test and release compiles)
is unchanged, and every other differing input is a Rust file the compiler never
read (for example a module's `host/` files, which the root package compiles) or
the raw root `Cargo.toml`/`Cargo.lock` with equal component digests. Any other
change, including an unread non-Rust file a test may read at run time, compiles
as before. The new receipt records `reuse_rule: compiled_inputs` and
`reused_from`. Replayed over the recorded builds (12-20), 160 rebuilds across
seven components would have been reuses, every one byte-identical to the
earlier artifact.

A change of settings files alone is the other exception (`settings_previous`, #735: one number in
`storage-settings.json` ran every crate's tests and a release build, 6 to 11 minutes, and once passed the
600 s limit). When the only differences are `config/` files the earlier build's release compile did not read
(`release_inputs` in its receipt), the earlier program is used again and only the tests that can read those files
run (`settings_crates`): those of each crate whose source mentions the file's name or lists source folders, and,
when it is mentioned outside a test module, of every crate that uses that crate. So a models setting leaves out the
accounts, notifications and storage tests, while a storage setting still runs nearly all and saves only the release
build. A file that is compiled in, any other change beside it or a receipt without that list builds and tests
everything. The new
receipt records `reuse_rule: settings_only` and `tested_packages`.

## Failing UI fixtures: one rerun, then operator judgement

A failed UI fixture run reruns only its failing files once. If they fail again, a `build_deploy` or `ui_deploy` pauses before any deployment effect (`needs_decision`, phase `awaiting_ui_test_decision`, `ui_test_failure` with the files, output tail and recent pass/fail history); unparseable failures and other lanes still fail. The job view's `next_step` names the files and any that failed in two or more recent releases.
The local operator may resume it with `buildctl decide JOB_ID --accept-ui-failure FILE [...] --reason "10-300 chars"`, naming exactly the failing files. The job's own agent may resume it with `build_work action=accept_ui_failure` (`job_id`, `paths`, `reason`) only when its changed paths include no file in a failing test file's own folder; the record then has `self_accepted: true` and the agent's user as `by`. The `ui_test_override` record stays in the receipt and binds to the job's `inputs_sha256`; any changed candidate reruns every fixture.
Rust tests, compilation, health checks, promotion and every other decision cannot be overridden.

`check --check ui_test` follows the same rule, so it predicts the release stage: failing files
run once more alone, and a pass on that rerun is a pass whose log ends with `FLAKY: failed once,
passed when rerun alone: <files>` (`ui_test_result` carries `rerun`, `rerun_files` and the
scrubbed `first_failure`). After a rerun, `executed`/`files` list only the rerun files. A
published-source probe never reruns. The job view's `passed_on_rerun` counts, per fixture, how
many of the last 30 releases (`build_deploy`, `ui_deploy`, `plugin_deploy`) needed the rerun.
Files the time limit left without any run (below) run after that rerun, in a check and in a release, each group with its
own time limit and its own single rerun; so do the other files when a retry's "failed last time" files needed the rerun.
A rerun extends the check's lease by its own time limit when it starts; a check that reruns nothing keeps the lease it started with (32 minutes). An attempt on
the sidekick that does not count is not taken off that time.

## Per-test UI waivers

For one known failing test unrelated to the change, the task owner (local operator or the
in-app agent that owns the task) records a waiver on the task before `check --check ui_test`
or `finish`: `buildctl ui-waive TASK --test "web/x.test.mjs::exact test name" --reason "10-300 chars"`
(API: `action=ui_waivers`, `ui_waivers=[{test, reason}]`, at most 8; an empty list or no
`--test` clears them). The waived test still runs every time:

- A run whose only failures are exactly the waived tests (file and full name, as node's
  failing-tests summary prints them) passes with status `passed_with_waivers`; each waiver
  reports `failed`, `passed` or `not_run`. A check's log says `PASSED WITH WAIVERS` and names
  each waived test and reason; a release's `ui_test_evidence` carries the same `waived` list.
- Any other failure, or a summary that cannot be parsed, fails as before (and a release can
  still pause for `--accept-ui-failure`).
- A fixture file with a waived failure is not recorded for reuse, so the next run executes it.
- A waived suite (`describe`) that node also lists as failed needs its own waiver.

## Cross-release UI fixture reuse

A frontend fixture runs with no network, credentials or API, against a scratch
copy of only the candidate's UI trees (`v3/ui/`, `v3/web/`, `v3/brand/` and `ui/`), removed afterwards.
Its result therefore depends on those files, the pinned test image, the runner
recipe and identity. A resolved fixture's input proof lists its import closure;
an unresolved one (dynamic loads or file reads) covers every file in the UI
trees, never backend sources. Its pass is recorded under
`build-jobs/ui-test-evidence/<reuse key>.json` and a later release with the
same key reuses it, whatever runtime images it ships, so a backend-only
release reuses every fixture. The runtime images stay in each fixture's
provenance binding. A change of a file the test depends on, of the test image or of the recipe invalidates
the affected records. The recipe in the key is the container command of a serial run (`release.ui_test_command`), the
read tracer and `UI_RECIPE_VERSION`, which is raised by hand when what the container sees or what counts as a pass
changes; `ui_policy.VERSION` does the same for the input proofs. Files at once is not in it, since each file has its own
process, and neither is the text of the broker's code (until 12-30 any edit there ran every page test again). The most
recent 4096 records are kept; the store is rebuildable and safe to delete.

**Traced passes.** For an unresolved fixture the run also records what it read (`UI_TRACER`): every file with its digest
and every folder it listed; a listing with everything below a folder (`recursive`) counts each folder below too,
so a new nested file ends the reuse. The pass is reused while all of these are identical. `build-jobs/ui-test-traces/` keeps the
newest 12 such passes of each test (`UI_TRACES_PER_TEST`; 6144 in all, `UI_TRACE_KEEP`), one per version of those files. Until
12-30 there was one, so each draft's check replaced the pass the live source's next release needed.

**Runs of 40 files.** The files to run go to the container in groups of 40 (`UI_TEST_BATCH`), one run after the other, each
offered to the sidekick first. A finished run's passes are recorded before the next starts, so a time-out loses at most
the run it stopped, and the next attempt starts from there: the time-out says how many files passed and how many are left. All
runs together keep the one time limit (`Runner.ui_test_timeout`, at most `time_limits.page_test_minutes`, 30 by default); waiting for room and a sidekick
attempt that did not count are not taken off it. Between two runs another waiting page test may take the slot. Failing
tests do not stop the later runs; all of them are named together at the end. When the time runs out after a failure, the
failure is reported, not the time-out, and the files left run after its rerun.

**Lanes.** With `scheduler.page_test_lanes` above 1 (default 1, up to 4, live) one check or release runs that many groups at
the same time (`Runner.validate_selected_tests`, `lane`). Each lane takes the next group and offers it to the sidekick; without a
place there it runs here when memory, processor floors and `max_phases` allow it; `page_tests_max` and `page_tests_free_bytes`
limit only page tests of different jobs. A lane that finds no room leaves its group to the lanes still working. The groups then take about equal time, the slowest first
(`Runner.ui_groups`), from the seconds each file took in its last run (`build-jobs/ui-test-seconds/seconds.json`,
`Runner.record_ui_seconds`; safe to delete, a file never timed counts as a usual one). Each lane has the whole time limit. When
one runs out of time, or a fault ends one, the others finish the group they are in and start no new one. Cause (12-30, job `4ee38d69`): four merged
releases ran their groups in a row for 19 minutes while the sidekick had a second place free.

**Again after another release.** A release that goes live while this one builds can make its early page tests stale.
`Broker._follow_live_ui` looks every 15 seconds until the release reaches its page test step and runs the changed ones
again beside the build (`scheduler.page_tests_follow_live`, default on, live; the job's `early_work.ui_follow`, phase
`early_ui_again`). A failure there is only recorded: the page test step decides. In `4ee38d69` that repeat came after the build, 11 minutes.

A run that ends with failures still records the files that passed: when node ran every
file to its summary with nothing cancelled (`ℹ cancelled 0`), each file outside the failing list is
recorded as passed with its read trace, so a repeat (a rerun, a base move, an accepted failure) runs
only the failing files and whatever read a changed file. A run stopped by a timeout, kill or memory limit, a probe or a
name-filtered run records nothing. The failure is still raised as before.

## Suite and live compile overlap

After the focused tests and the linked reference smoke, the full workspace suite and the live release compile
run at the same time. Tests mount the application writable, so the compile reads
a private copy of the captured sources, verified against the same digest and
mounted by no test container; the copy is removed afterwards and the post-suite
digest check is unchanged. A suite failure is reported before a compile failure.
Admission lets phases of one job share their component; other jobs still
serialize per component. Each phase records its own execution history; the live
`execution_observation` shows whichever phase reported last.
Cargo holds its home's package-cache lock for a whole build, so the compile
mounts its own copy of the job's offline Cargo home at the same `/output/cargo`
path (identical registry paths keep its fingerprints); with one shared home the
two took turns.

When compiled artifacts are reused, the retained-test replay runs beside
packaging instead of before it. On a dev release that compiles, packaging also
starts before the tests end: once the release compile and the linked proof are
done, the live smoke, artifact collection, metadata and linker proof run on the
compile's private source and Cargo copies (still mounted by no test container),
and packaging starts while the test half runs on (`early_packaging` in the job:
`beside_tests`, `after_tests` when the test half ended without the linked proof,
or `failed`, reported after the tests in the usual order). After the tests the
captured sources must still match their digest and the collected artifacts their
hashes. Stable releases keep the old order. The API build packages the loop
image too, one image after the other on the one BuildKit daemon that owns the
package cache (built at the same time they lost their BuildKit session on the
shared dependency read; see `_build_packaged`). In every case `verified.json`, the
compiler cache entry, the compiler checkpoint and both image receipts are written
only after the tests pass (`after_tests` in the job: `engine_seconds` from the last test to `verified.json`,
`receipts_seconds` for the checkpoint and image receipts), so a test failure leaves images no release can deploy
and a compile kept only without a test proof, as before (a packaging failure after
passing tests keeps the checkpoint for a resumed retry).

The suite itself runs in lanes (`suite_side_threads`, default 3; 0 runs one
lane): the top-level package's test executable (about 145 s, most of the suite,
and not CPU-bound) starts first with `test_threads` and its output in a file,
while the doctests and every other executable run one after another beside it
with `suite_side_threads`. Its step is the script's last: its output and pass
marker print when it ends, a failing step stops the script and the lane with it,
so the markers, the kept steps after a disconnect and the one re-run of failing
tests (alone, at `test_threads`) work as before. Sidekick and server suites both
use lanes; a re-run's remaining steps and replays of retained tests run in one lane.

## Test-skip shadow mode

Why it is off and what was measured: `docs/switched-off-build-features.md`, "Test-skip recording".

Record only (user decision 12-20): nothing is skipped by it, the full suite runs as before, and the existing
skip (the test-pass ledger, keyed by every workspace file) is unchanged. It collects the evidence
for a narrower key before anyone trusts one.

- **Trace.** On a fresh dev or stable compile with the mode on (below), the suite script compiles a small `LD_PRELOAD` shim
  (`TRACE_SHIM` in `executor.py`; the compiler image has gcc but no strace, and adding strace would change the
  image ID and every compile key) and runs each test executable with it and its own log,
  `/output/test-trace/<executable>.log`: `r` opened, `s` checked (stat, access), `d` listed, workspace (`/build`)
  paths only. The variables are set for that one step and unset after it, so the doctests, markers and
  other steps never run with the shim. Steps, markers, threads and the exit status are unchanged; a shim that
  does not compile leaves the run untraced. Child processes inherit the shim; a failing test is re-run alone
  without it (the one-rerun rule), so a failure caused only by tracing shows as passed on re-run. Measured cost: about 0.5 µs per traced call. After the last step the logs are packed into
  `/output/test-trace.tar` (fetched from the sidekick). Gaps: helper programs started with a cleared
  environment, and statically linked ones, are not traced; doctests, re-runs, remainders and replays of
  retained tests are not traced.
- **Narrow key.** The executable's bytes, its helper programs and the environment proof without the source
  digest and without the executor's own hash (`SHADOW_ENV_VERSION` stands in for it; raise it with any change
  to how a test executable runs), plus, per traced path, its current bytes, its listing when it was opened or
  listed as a folder (`openat` + `fdopendir`, as walkdir and glob read folders, logs `r`), or that it is absent. A fully passing traced run stores each executable's paths in
  `<state_root>/test-skip-shadow/index/<identity>.json` (newest 2000 kept).
- **Record.** Each fresh-compile release then records in the job (`test_skip_shadow`) and one line of
  `<state_root>/test-skip-shadow/ledger.jsonl`: per executable `would_skip`, the reason, its outcome (`passed`,
  `failed`, `failed_then_passed_on_rerun`, `not_run`) and its seconds; the totals; and every **wrong skip** — an
  executable the narrow key would have skipped that then failed — with the job.
- **Summary.** `buildctl test-skip-shadow [--last N]`: releases seen, traced releases, executables run, would
  have been skipped, seconds that would have been saved, wrong skips with their jobs.
- **On and off.** Off by default (`scheduler.test_skip_shadow`, a live setting). The live switch, read at
  each job start with no restart, wins: `buildctl test-skip-shadow on` (every job), `task TASK` (only that
  task's jobs), `off` (no job), `clear` (back to the installed setting), `status`; it is the file
  `<state_root>/coordination/test-skip-shadow.json`. A job decides once, so its suite and record agree.

At deployment the browser container moves to the new API image beside the API
and loop health checks (readiness does not read the browser); it is joined before
a failed check goes on. An automatic restore puts back the browser container this release moved
aside, starts it and keeps the release's own one as `-failed-build-<job>` (`browser_sync` `restored`). The worker
container comes back the same way (`worker_sync` `restored`); if it does not get healthy, a new one is made from the
restored API's image, and if that one fails too, the earlier one is started again.
`automatic_rollback` in the job record is `restored` only when the app's containers then run. With one
of them stopped it is `incomplete`: the API and loop are back and the release is settled, `not_running` and the
job's reason name what is down, and `browser_sync` or `worker_sync` says why. The next release that builds
images replaces a stopped browser or worker container.

`/health/ready` reads neither of the two: pages and chat work without them, and a release waits for that answer before it
replaces them. The broker looks at both every minute instead (`Runner.followers_down`). One that is stopped, missing or not healthy
for 2 minutes opens the Steward problem `container_down` on the Builds page, which closes when it is healthy again. Not
counted: a worker container while the API runs its own, a browser container that does not exist, and the moments a release
swaps containers.

A `build_deploy` also starts two pieces of work the build does not feed: saving
the live images for rollback and running the candidate's selected UI fixtures.
At deployment the early rollback archive is used only if the live images are
unchanged; otherwise they are saved again. The publication-time fixture run
stays the gate and reuses the early passes by exact input hash, rerunning any
fixture a rebase changed. A failure in either early piece is recorded in
`early_work` and only costs the time it would have saved.

## Broker sidekick

A second machine (the sidekick, today the NUC `ar-NUCi7`) can take a dev `build_deploy`'s
Rust test half so it runs at the same time as the release compile, and the server keeps
its CPU for the app. Installation JSON (validation in `config.py`; the old name
`remote_tests` is still accepted):

    "sidekick": {"enabled": true, "host": "100.126.37.96", "user": "ar",
                 "key": "/etc/webagent/broker-sidekick/id_ed25519",
                 "known_hosts": "/etc/webagent/broker-sidekick/known_hosts",
                 "pause_seconds": 1800, "max_failures": 3, "trust_test_failures": true}

**Live switch.** `buildctl sidekick status|on|off [--reason TEXT]` (on/off: local operator
or administrator) writes `<state_root>/coordination/sidekick/state.json` (never a top-level `*.json`, which the broker reads as job receipts), read at every job start: no restart.
`status` also probes the sidekick (reachable, accepting, busy, program current, free disk).
The NUC's console dashboard has its own switch (`accepting.json` on the sidekick); while it
is off the sidekick declines jobs and the server tests them, without counting a failure.
A release already running keeps its choice; switching off cancels nothing.

**Failures.** A connection, timeout, transfer, disk or integrity problem pauses the sidekick
for `pause_seconds`; after `max_failures` in a row it switches itself off with the reason
(`status` shows it; `on` clears it). Busy or switched-off declines, real compile or
test failures and another job taking the sidekick change nothing. **After a lost connection** (ssh's exit code 255, or a control
call without an answer) the broker asks every `return_probe_seconds` (15, 0-3600; 0 never) whether the sidekick answers again and
ends the pause as soon as it does (`sidekick_watch_return`; page tests' own pause too). That happens once per `pause_seconds`: a
further loss within that time counts as the same failure, and its pause runs in full, so a shaky connection does
not cost every job its test run and is not switched off sooner. The job's `sidekick` record has the decision and reason (for a test
failure, the failing test names and first panic line, and `failing_tests`, plus `panic_excerpt`: up to 2 KB from each panic line on, 8 KB in all, from the already
scrubbed log; and `container_pids`: the test container's cgroup `pids.events` max count (forks refused at
`--pids-limit`) and `pids.peak`, read while it ran, when the sidekick could read them).

**The hold.** `begin` writes the sidekick's `job.lock` (`buildctl sidekick status` shows it as `busy`; its
`status.json` says `running`); `end` or `cancel` from the same job frees it, and every end of the test half
sends one. When that call does not get through (the sidekick stopped answering), a background thread
retries it every `release_retry_seconds` (default 60, 10-3600) up to `release_retry_attempts` times (default
120, 1-1000). Every status read (`buildctl sidekick status`, each job's claim, production releases) also
repairs a hold whose job's receipt here is no longer queued or running: it sends that job's `cancel`, which
frees only a hold that job still owns, and reports `repaired_hold`. A hold of a queued, running or unknown
job (no receipt here, e.g. a production release) stays; the sidekick itself still lets a new job take a hold
older than `stale_lock_seconds` (2 h). While held, other jobs test on the server; none waits.

**Per job.** Before the release compile starts, the server checks the sidekick's
program hash (pushing this release's `sidekick.py` when it differs) and takes the job lock
(`begin`); if that fails the job keeps the usual server order (test compile, then the suite
beside the release compile). After that it copies the compiler image by
ID if missing, mirrors the captured application tree (only changed files are rewritten, so
the warm Cargo target rebuilds only what changed) and checks its digest, sends the locked
crate store once per dependency key and runs `compile_test` there. The suite then starts there at once,
with a marker after each step, while the test executables are copied into this job's target and the
manifest and the linked smoke are made here. The suite's result counts only when the executables it ran have
the manifest's hashes and its script is the one made here. Phase timings keep their usual names and recipes.

**Integrity.** Same image ID, same source digest, hash-checked binaries; passing steps are
accepted. Anything the sidekick did not finish runs here at once, beside the
release compile if it is still running: steps it passed before a disconnect or failure are
kept, and the rest run here. A test that fails in the sidekick's suite is re-run here at once,
alone: only the failing tests, in the same test executable (`--exact`, the usual thread count). If any
fails again the job fails (decision `failed`, `recheck: failed`); if they all pass it was a false alarm
(decision `fallback`, `recheck: passed`): that executable counts as passed and the rest of the suite runs
here. Failures in the doctests, or with 10 or more failing tests, are not re-run (`recheck:
not_possible`) and fail the job. Set `trust_test_failures` to false to rerun the whole remaining suite
here instead. Compile failures and disconnects still finish here. Control replies
are read raw (the log scrubber masks hash-like values); phase output is scrubbed as usual. Focused tests are skipped on the sidekick path (the release compile has
already started; the full suite still gates). Stable releases always test here.

A suite run on this server gets the same one re-run: its script marks each executable that passed, and
when tests fail only those tests run again, alone, then the executables after that one
(`job.test_rerun`: `failing_tests`, `first_failure`, `recheck`, `remainder`). Anything that fails
again fails the job; doctest failures, 10 or more failing tests, and a failure whose output does not name every
failing test (its result line counts another number, or is missing after a crash) are not re-run. The job view's
`passed_on_rerun` names every test that passed only on its re-run (here or after the sidekick), with
how many of the last 30 releases needed that (`counts`), so frequent flakes get reported and fixed.
A replay of retained tests on this server gets the same one re-run, for the first executable whose tests fail. A
retained executable passes by its exit code; it need not print a `test result:` line.

**Replays.** A release that reuses a verified compile replays its retained test executables on the
sidekick too (beside packaging, as before). The sidekick keeps executables it has staged or received
by sha256 (`binaries/`, capped by `binaries_max_bytes`, oldest use first), so the server sends only
missing ones; they run in a per-job replay folder, never the warm compile target. Staged hashes must
equal the retained manifest's; executables it passed are kept after a disconnect and the rest replay
here. A test failure in a replay is re-run and judged the same way.

**Checks on the sidekick** (design: control project `work/broker-monitoring/design-sidekick-checks.md`). Off
by default: `buildctl sidekick checks-on|checks-off` (live, in `state.json` as `checks`), or `checks-task TASK`
for only that task's checks (measurements before it goes on; `checks-off` clears them). On, a full `check=test`
runs the release's test half there (see `evidence_test`) and a compile check (`check=check`, every feature
profile) runs `cargo check` on its warm target, under the same integrity rules (image by ID, source digest,
hash-checked executables; only the log of a compile check comes back). Priority (`Executor.sidekick_rank`):
a release's test half, then compile ahead, then checks, then the ahead-of-time merged check (`sidekick_priority` 2). A claim that
finds a lower-priority job holding the sidekick pre-empts it: its `cancel` must complete within
`SIDEKICK_PREEMPT_SECONDS` (60 s), then the claim is retried once; otherwise the claimant tests here as before
and records why. The pre-empted check is a decline (no failure count or pause), keeps the suite steps it
passed after its executables were verified, and finishes here at once (`sidekick.preempted`). A check that
finds another check holding it waits up to `SIDEKICK_CHECK_WAIT_SECONDS` (600 s) when that check has started its suite and the check compile slot
here is busy, shown as "waiting for the sidekick behind job X (a check)"; otherwise it runs here at once, as it does
when a release holds the sidekick (except as the next paragraph says). Off or unreachable, a check runs here and never fails for that reason.

**Checks wait for the sidekick** (user request 12-30; `scheduler.checks_wait_for_sidekick`, default on, and
`checks_sidekick_wait_minutes`, default 20; both live). While a release compiles on this server
(`Broker._release_compile_pending(started_too=True)`: from its start until its release compile has finished), a check
that can run on the sidekick waits for it behind any holder, a release's test half included, instead of compiling
here beside that release (`Executor.leave_server_to_release`). It looks again every 15 s: the wait ends when the
sidekick is free, when no release compiles any more (the rules above then decide), when the sidekick is switched off
or paused, or after `checks_sidekick_wait_minutes` in all for that check; then it runs here. A sidekick that is
unreachable, or refuses for another reason than being busy, is never waited for. The wait
costs the check none of its own time limit (`sidekick_wait_seconds` on the job, also counted in
`admission_wait_seconds`). A waiting check keeps its place in the Rust check pool (`max_rust_checks`). Format
checks always run here.

**Filtered tests on the sidekick** (`scheduler.filtered_tests_on_sidekick`, default on, live; needs `checks-on`).
A filtered `check=test` makes its test build on the sidekick's warm build folder and runs the same `cargo test`
command there (`Executor.sidekick_filtered`); `clippy` and `crate` checks compile there too. A combined check sends
its test build and filters there only while a release compiles here or another check has the check compile slot;
on a free server its test build stays here with the compile parts beside it on the sidekick. A failed test is run
again alone there and counts when it fails again (with `trust_test_failures` off, this server decides instead). A
compile error counts at once. When the sidekick is busy, pre-empted or faulty, whatever it had not decided runs
here. A check that uses up its own time limit there (a compile check too) fails as timed out, naming the last test
that began: that is not a sidekick fault, so it neither pauses the sidekick nor starts again here.

**Page tests on the sidekick.** Off by default: `buildctl sidekick ui-on|ui-off` (live, in `state.json` as `ui`). On,
each page test run (`Runner.index_command`, for a check or a release) is first offered to the sidekick
(`Executor.sidekick_ui`; its verbs `load-ui-image`, `ui` and `ui-result`): the same image by ID, the UI trees checked by digest, the same
isolation and limits (`release.ui_test_command`). It needs no hold: page tests have slots of their own (each with its own
lock and source folder), so they run beside a Rust test half. Live values of `scheduler.sidekick`: `page_tests_max` (runs
at once, 1–3, default 1), `page_test_files` (files at once in each, 1–8, default as here) and `page_tests_wait_seconds`
(0–900, default 120: how long a run waits for a taken slot, only while this server works on another job; else it runs
here at once). A clean pass counts. After failing tests the files that passed there count too (each with its own trace)
and only the rest run here, so the sidekick never fails a page test. After a taken slot, low disk or any fault the whole run is
done here, except when the tests were still making progress at their time limit: that is a time-out and isn't run again. A fault pauses only its page tests, for `pause_seconds` or until it answers again ("After a lost connection"; `ui_paused_until` and `ui_last_error` in `buildctl
sidekick status`; `ui-on` clears the pause). The job's `ui_test_usage` says where each run went and why one came back,
with the files whose tests failed there (`failed_files`).

**Sync.** `sidekick.py` ships in the broker release (install list) and reaches the sidekick
automatically at its next job or `sidekick on`, so a broker install covers both machines.
The sidekick keeps the last three programs. Kept by hand, rarely changed:
`sidekick_bootstrap.py` (root-owned at `/usr/local/lib/broker-sidekick/`, the key's forced
command: `restrict,from="<server>",command="/usr/bin/python3 -I
/usr/local/lib/broker-sidekick/sidekick_bootstrap.py serve"`), `/etc/broker-sidekick.json`
(`uid`, `gid`, `cargo_build_jobs`, `memory_bytes`, `min_free_bytes`, `target_max_bytes`,
`cargo_keep`, `pids_limit`: the compile and test containers' task cap, default 1024 like the server's
`phase_pids_limit`, 256-16384), the `broker-sidekick-prune` timer (`sidekick_bootstrap.py prune`: compile
cache cap, old crate stores and images), and the NUC's console dashboard.

## Compile ahead (off by default)

What was measured so far: `docs/switched-off-build-features.md`, "Compile ahead".

`scheduler.sidekick.compile_ahead` is `"off"` (default), `"observe"` or `"on"`
(a live setting; the watcher and the adoption step read the same value, so they always agree;
needs the sidekick on, and isn't run while `early_release_work` is `stacked`). It compiles the
release that would start next, optimised, on the sidekick while the current build
is still running. `"off"`: no watcher thread exists and no release looks for a
result; every release compiles on this server as before. `"observe"`: the sidekick
compiles ahead, the release still compiles here exactly as today, and the two
results are compared and recorded; nothing built on the sidekick is deployed.
`"on"`: a release whose inputs match adopts the sidekick's binaries and skips its
own compile. Switch with `buildctl settings --set sidekick.compile_ahead=observe` (or `on`,
`off`), without a restart; switching back to `"off"` stops the watcher and adoption together, and stored results
are then simply never read.

- **When**: a watcher (`_ahead_tick`, every 30 s) acts only while a `build_deploy`
  holds the slot and that build's own test half has left the sidekick (its claim
  ended, or it never used one). A stable release is never compiled ahead and never
  adopts. The next queued Rust release, or the set the merge selection would start,
  is composed exactly as the merged precheck does: each member's draft onto the
  running build's `candidate.tar`, or onto today's published source when they conflict with
  that build. A merged group is compiled as its merged
  candidate; if the group splits after a failure, its members' sources differ from
  that candidate and nothing is adopted.
- **Rank** on the sidekick (`Executor.sidekick_rank`): a release's test half 0,
  compile ahead 0.5, checks 1, the ahead-of-time merged check 2. A release's test
  half pre-empts compile ahead, and compile ahead pre-empts checks, through the usual cancel; the pre-empted job is
  `cancelled` and a later tick compiles again on the sidekick's warm ahead target.
- **Compile** (`Executor.compile_ahead`, a check-type job `check_task:
  compile_ahead`): the application blob as `_engine` makes it, the dependency step
  (a cache miss downloads the locked crates when resource admission is on, else the
  compile is skipped), then phase `compile_release` on the sidekick with the
  exact deployed recipe (`live_recipe` dev, incremental, dev boundaries), the same
  image by id, in the sidekick's own warm target `output/ahead` (so the main binary
  keeps its own incremental history there). It runs only when the sidekick reports
  the very program this broker ships (`code_sha256`). `ahead_script` adds only
  Cargo's JSON messages (stdout) and lists the build's own files and units
  (uplifted files map to their `deps/` unit by hard link). The binaries and the
  dep-info of those units come back in one tar stream (measured 12-20: 215 MB, 15
  binaries and 600 dep-info files, 9-10 s between the machines) and are stored with
  their sha256 under `<state_root>/compile-ahead/<key>/` (the newest 4 kept).
- **Binding** (`ahead_key`): sha256 of the application source digest (the root
  `Cargo.toml` profiles included; without the paths the Rust build never reads,
  `AHEAD_UNREAD`: broker, tests, docs, pages, tools, brand, so a release of only those
  changes nothing here), the compiler recipe (the image id: rustc, the
  target triple, Mold), the release mode, the recipe argv (packages, profile,
  `--no-default-features`, the root's feature set incl. `dev-boundaries`), the
  offline dependency key, `AHEAD_ENVIRONMENT` (`RUSTFLAGS`, `CARGO_INCREMENTAL`,
  `CARGO_PROFILE_{DEV,TEST,RELEASE}_DEBUG`, `CARGO_HOME`, `CARGO_TARGET_DIR`, work
  dir `/build`; tests hold it equal to what `_phase_workload` and `sidekick.py` set)
  and the sidekick program's sha256. Left out because they cannot change the
  output: `CARGO_BUILD_JOBS` (the server uses 10, the sidekick 12; codegen units are
  fixed by the profile) and the memory cap. No path remapping is used; both machines
  compile at `/build` into `/output`.
- **Adoption** (`"on"`, `Executor.ahead_adopt`, at a dev release's compile step):
  the same key from the release's own captured source; a stored result whose receipt
  binds the same inputs and whose every file still has its recorded hash is copied
  into `output/target/release` (each file to a temporary name, hash-checked, then
  renamed) and the server compile is skipped. If any copy fails, every file it
  replaced is removed, so Cargo finds those outputs missing and rebuilds them as
  for any missing output, and the release compiles here as usual. Everything after
  the compile runs unchanged on those files: the live smoke, artifact collection,
  the dep-info input proof, the Mold and linker proof, metadata. One byte of
  different source that the Rust build reads (a running build that failed, another release landing first, a
  re-applied draft, a changed set), another recipe, environment, program or
  dependency key, or a changed stored byte: no adoption. The job records
  `compile_ahead` (`decision`, `reason`, `key`, `reused_from`, `sidekick_seconds`,
  `copy_seconds`, `compile_seconds_saved_estimate`) and a `compile_release` stage
  row with `where: "sidekick (compiled ahead)"`.
- **Observe** (`"observe"`, `Executor.ahead_observe`, after the release's own
  compile): each stored binary against the one compiled here: `identical` (same
  bytes), `expected_difference` (every loaded section identical: only the root's
  local symbol suffixes and the build-id differ, as measured) or `different`. The job
  records `compile_ahead` (`decision: observed`, `identical`, `binaries`,
  `sidekick_seconds`, `server_seconds`, `would_have_saved`). Never adopts, never fails
  the release.
- A failed compile ahead (a code error on top of the running build) is recorded on
  its job and never repeated for the same running build and set; the release then
  compiles on the server as usual and reports its own errors.
- Measured (work notes 12-20): sidekick cold 334 s, root-only change 63 s, medium
  change ~190 s; binaries byte-identical to the server's except the root's local
  symbol suffixes and build-id (all loaded sections identical).

## Audit gate and progress notes

A release waiting on the pre-build auditor's revise verdict is refused, without launching a second auditor, when its inputs digest is the one that verdict judged. `AuditStore.bind_inputs` in `build-service/audit.py` raises "No changes since the send-back. Fix what the findings name, or dispute a finding you can prove wrong: HOW. Then finish again." (while a dispute is checked: until when, and to wait; after a dispute without the dispute part). Recorded evidence is not a change. Only the latest revise fingerprint is refused; a different one reruns the pre-build auditor. A release that goes live without a pre-build verdict is audited afterwards and never held; its job's `late_audit` says `waiting`, `running`, `passed`, `faults`, `never` or `handed` (`docs/build-audit/late-audit.md`).

`progress_note` in `build-service/host.py` returns the status label of a finished job (completed, failed, cancelled and so on) before any stored note, so a finished job never shows a stale in-progress line such as "Promoting source...".

### Report-only audits

While a report-only auditor is assigned, each finished release is also judged on the side, without any effect on it.
`buildctl audit report --hours 24` shows what it would have done. None is assigned by default (`report` in `config/system/build-audit.json`). Details: `docs/build-audit/records.md` "Report-only auditor".

### Audits of local operator releases

Releases by local operators (Claude Code, Codex, OpenCode; `LOCAL_OPERATORS`) are audited like in-app
ones while an auditor is assigned. They have no app chat, so `buildctl audit TASK` carries everything:
`buildctl audit TASK --decision "..."` (repeatable, before finish) tells the auditors what was already decided:
`docs/build-audit/send-backs.md` "Decisions already made".

- **Before finish:** `--request "TEXT"` (repeatable) records the user's own words, which become the
  criteria. When the user picked an option, include the question: an auditor cannot tell what a bare
  "Yes" or option label asked for. Without it the audit judges the task summary and tells the auditor it is not the user's words.
- **After a send-back:** fix what the findings name, or contest one you can prove wrong: --dispute N "reason and proof" (repeatable, all in one call, once per send-back). The answer comes within 15 minutes. Contesting a finding that already stood asks the user.
- **A question** is posted once on the task's blocker board. Ask the user, then
  send their answer: `--answer CARD --choice "..."` or `--text "..."`. Never answer for them.
- **After a release that nobody judged, or that passed with follow-ups**, the board says so once. A late audit of a release nobody judged posts nothing on the board; a proven fault becomes an issue-tracker entry and a Steward problem.
- **After the release:** `docs_follow_ups` in the same output lists small docs corrections with their issue numbers
  (`state: filed`, usually within a minute). Correct those pages in a docs-only release, then close the issues:
  `docs/build-audit/records.md` "Feedback filing".
- `--wait` (run it in the background) exits 0 complete, 1 sent back or stopped, 2 undecided at the timeout,
  3 a question for the user, 5 the audit no longer holds the release (finish again unchanged). A broker that is silent or restarting is asked again
  until the timeout and never gives 1. Without options the command prints state and findings.

### When the audit runs

`finish` opens the pre-build audit (`_audit_begin`) for the fingerprint of the task's own change
(`change_fingerprint`; other releases do not move it, and finishing a changed draft closes the questions about
the old one). The auditor of a release that compiles starts early or late (`scheduler.audit_timing`, below), or while it waits with
others that may share its build (`_audit_start_for_merge`). A release that fails or
is cancelled before the verdict ends its auditor (`_audit_end_stopped`), and `audit TASK --wait` then ends with exit 2 and `release_ended`.

**Early or late** (`scheduler.audit_timing`, every value live, for example
`buildctl settings --set audit_timing.mode=early`). Early costs an audit session for a change whose tests may still
fail, but no build time; late is the other way round.

- **Late**: once the release has compiled and its Rust tests passed (`_audit_start_waiting`). No check starts an audit.
- **Early**: as soon as its test build has compiled (`Executor.phase` tells `_audit_compiled`), while the tests run. The
  core-features check and the optimized compile may still be running then. A queued release starts its auditor while it
  waits when its change already compiled: a compile or test check is its evidence, or an earlier job of the task
  compiled the same inputs (`_audit_start_proven`). A failed test build never starts one.
- **A fast release** that waits for its audit before it builds ("Fast releases") always starts it early, and so does any
  release that may go live before its last tests: late would make it wait for them.
- **`mode`** `auto` picks early while the broker is backed up: `busy_waiting_jobs` queued jobs need the build slot or a
  Rust check place, or one of them has waited `busy_wait_minutes` (`audit_load`, `audit_busy` in `scheduler.py`; a job
  that waits only for its audit does not count). It goes back to late once neither was true for `calm_minutes`. `early`
  and `late` ignore the load. A broker restart forgets when it was last backed up.
- The choice is made once per job and kept on it as `audit_timing` (`when`, `why`, `at`); the monitor's status line,
  `buildctl progress` and `buildctl audit TASK` show it.
- **Checks** (`audit_checks`): in early mode a full check may start the audit before the finish (`_audit_check_start`).
  Only one that compiles and that finish --if-checked takes as evidence (`audit_check` in `host.py`): `check=test` without
  a filter, `check=check` (default or live) and `check=combined` with a `compile:default` or `compile:live` part and
  `compile:core`; never a `ui_test`, a filtered check or a probe. One with tests starts it when its test build has compiled,
  one without when it has passed. The user's request must be known: a local task's from `buildctl audit TASK
  --request`, sent before the check (`--decision` too); an in-app one's from the `intent` sent with the check
  (`requests`, `part` and `decisions` may go along, as with finish; without an `intent` they are refused). The app sends
  the intent only with a `then_release` check today, so any other in-app check leaves the audit to the finish.
- The finish keeps that audit: an unchanged change keeps its auditor or verdict, a changed one is judged again in the
  same chat. The finish raises the tier when the paths now ask for it, and asks again when the auditor gave no verdict. An
  edit of the draft (`_audit_draft_edited`), a check that ends without passing, or a task that ends without a finish ends an
  auditor that has not decided. New `--request` texts replace the audit unless it has sent something back.
- **A send-back** (`stop_on_send_back`) stops the tests still running (`_audit_stop_sent_back`): the compiling release ends
  as failed with the findings as its reason and keeps its queue place, a check ends as cancelled, because nothing in
  it failed. Only before the audit gate and any deployment effect (`_lease` refuses the first effect too). The warm compile
  folder is kept unless a compile was cut off (`stopped_after_compiles`). A question for the user stops nothing. Members
  of a merged build passed their audits before they joined, and page and ability releases wait for theirs in the queue, so
  none of them is stopped this way.
A page or ability release starts its auditor at the finish. The app's `pending` poll also gets `ended_chats` (chats of auditors
whose verdict no longer counts, listed for `STOP_CHAT_SECONDS`, for the app to stop) and, on a repeat audit's launch, `resume_session_id` and
`resume_model`: the chat of the audit's previous auditor, left out when that one crashed, ran out of time or was another agent. A live-asset release (`HOT_OPERATIONS`) stays queued until the
verdict (`_audit_queue_wait`) instead of waiting under the publication lock. A broker change is judged
before its install goes live: `lifecycle.py trial` asks `buildctl.py audit TASK --install-gate`
(`_audit_install_gate`) before anything stops or drains. While the audit is undecided the install waits outside the
install queue and the helper tries again; a revise or stop verdict refuses it with the findings; an answered error refuses it
too, and a busy broker is asked again. Only a broker that is down (no connection for a minute) lets it go on, with a
line on the board, or no install could repair that broker. Reverts and `MANUAL_INSTALL=1` ask nothing. The
`host_service_deploy` afterwards is never held, because its broker is already live. One that changes only tests or this README
has no install, so it is audited like a page release and waits for the verdict in the queue (`installs_broker`, #995). An auditor chat whose run ended without a verdict is reported
by the app (`launch_failed`) and starts again after 1 and then 5 minutes (`AUDITOR_RETRY_DELAYS`); one that ran out of time without working any more starts again at once. A run that still works when its extra time ends
counts as lost too, and the app then stops its chat (`AuditStore.ended_chats`). Each run has its own time, so with the defaults a release waits at most 3 times 25 minutes
(`audit_minutes` and `audit_extra_minutes`) for its audit. Its release waits for it (`AuditStore.waits_until`). After `audit_tries` runs in a row without a verdict (3; "Time limits"; one build's own number: "Settings for one build"), or when it could not start at all, it is settled under the timeout policy: the release goes on marked `not audited` with the reason, except a high-tier change (access, payment,
deletion, tool permission or broker authority; `HIGH_RULES`) and a release this audit sent back before, which wait for the user with the same question (`AuditStore.needs_verdict`). `buildctl.py audit TASK --rerun` starts it once more,
with its own retries, without answering that question; once the release has ended it only closes that question, and the next finish starts the auditor; it no longer runs once that stage went without a verdict more than
`scheduler.audit_timing.auditor_restarts` (2, live: `buildctl settings --set audit_timing.auditor_restarts=3`) times. An auditor that never started is not counted there. The broker takes the same from a builder in the app (`v3_build_audit` action `rerun`, own chat's
task only); the chat's Broker card has the button "Run the auditor again" for it. A verdict (pass, revise, stopped) is never asked for again, and a question the auditor asked itself stays the user's. The third send-back of one release asks the user ("Proceed anyway", "Fix it first",
"Stop this change"); a question about a finding never answers itself. Any number of auditors work at once: every release gets its own as
soon as it is due (user, 2027-01-01). Only late audits, of releases that are already live, go one at a time, and report-only ones
have `REPORT_AUDITORS`. A launch the app never acknowledged is an ordinary no-verdict ("the auditor could not be started"). Once an auditor answers again, these unanswered audits run again by themselves, one per
poll. Each launch names its `mode`.
An auditor's first `pass` is not recorded: the broker names cited files that are not in the task's source and asks
it to check its evidence, then takes the second one (`_audit_confirm_pass`; a pass once came in the same step as
the reads, before any result). A broker restart in between only makes it ask once more. Until the release is live
the newest pre-build auditor may take its pass back.
Finishing again with changed inputs ends the running auditor (`superseded`; its late verdict is refused)
and starts another. A continued task's next release closes the earlier audit (`supersede`) and opens its
own. `retry_verified_failed_release` keeps the failed job's audit, so a revise or stop verdict still holds.

What a verdict does to the queue:

- **Only real harm sends a release back.** Each finding may name its `harm` (`HARMS`). When every required change of a
  pre-build revise says `none`, the release passes and the changes are its follow-ups. A finding without `harm` counts
  as harmful.
- **A release sent back keeps its place.** The broker ends a queued release as soon as its audit asks for a change
  (`ended_by_audit`), so its builder need not cancel it. Finished again within `failed_release_hold.audit_hold_minutes` (4 h), its new job
  takes over the old one's queue place, as after a failure ("A failed release keeps its place"), without costing a try.
  A release that its builder cancelled starts at the back.
- **A second audit is short.** Its brief lists what the last one asked for and the files changed since the version
  that was judged (`audit_judged` on the task), and asks for nothing new about unchanged parts unless it is harm.
- **A question for the user holds only its own release.** It waits in the queue without a time limit, not in a build
  slot; a parked release goes back to its place and builds again after the answer.
- **The off switch.** When the last `audit_pause_failures` audits (3; "Time limits") were all given up without a verdict within an hour (any verdict
  starts the count again), or, while no auditor has answered for `audit_minutes`, that many
  releases still wait past the deadline of their first auditor (`AuditStore.overdue`; slow is not overdue), pre-build audits stop holding releases for
  `AUDIT_PAUSE_SECONDS` (one hour; `AuditStore.check_pause`) and then start again by themselves. High-tier changes, questions,
  recorded revise verdicts and releases sent back before still hold: a pause never releases a sent-back change, disputed or not, nor its unchecked fix. The Builds page's Steward card shows it (`audit_paused`).

### Parked releases

A built release whose pre-build audit has not decided when it reaches deploy parks instead of
holding its build slot (`_audit_deploy_allowed(park=True)` and `_park_job` in `host.py`). It gets
status `parked` and phase `parked_for_audit`, keeps its built images and its task's claims, and
the slot serves other queued work. Merged batches and hot UI releases cannot park; if one starts
undecided it polls the gate every `AUDIT_HOLD_POLL_SECONDS` (10 s) until `audit_minutes` after its finish.

The audit store (`audit.sqlite`) holds one SQLite connection that every broker thread shares,
so `Broker.audit` returns it wrapped in `LockedAudit`: each store call runs under one lock
(`_audit_lock`). The gate's poll runs on a job thread outside the broker lock, and before the
wrapper it could meet a request thread on the same connection. That race is the likely cause
of a release failing with "bad parameter or other API misuse" at admission, or with "unknown
audit" after a hot or host-only release had installed its prepared assets, which left the
release uncertain and holding the queue.

`_resume_parked` runs from `_start_next` and from a timer thread (`_parked_watch`, every
`PARK_WATCH_SECONDS`, started by `_watch_parked` only while a release is parked). Once the gate
is no longer `hold`, the release rejoins the queue at `RESUME_POSITION` (`"next"`: before other
queued work; `"end"`: after it), skips the build and the audit start, and `_rebase_resumed`
rebases it onto current source if the live release moved. Changed inputs go back to the
pre-build auditor and the release parks again; a rebase that would change compiled inputs drops
the parked build, and the release goes back to its queue place and builds again. A parked release
with a question for the user returns to the queue at once and builds again after the answer. Either
way the new build and its tests use the source that is live by then, in a release folder of their own
when that moved (the earlier build's `execution/<job id>` folder goes first, `build_leftovers`, unless its images were already built from this source), and the verdict and the user's answer count only while the release's own change is
the same (`_audit_rebuilt`); a changed one is audited again. Parked releases survive a broker restart: while an
install drains none of them resumes, whatever its audit decided, until the drain ends.

`audit_minutes` ("Time limits") is how long a release may stay parked, how long a release that cannot park
waits, and every tier's auditor timeout (set by `_audit_enqueue_launch`). A pre-build auditor that still works at that
limit gets `audit_extra_minutes` more, once, and its release waits as long (`docs/build-audit/send-backs.md` "Extra time"). `scheduler.park_after_minutes`
(5–60, default 15) is how long an ordinary failed release keeps its claims, and the install queue's limit. It
replaced `failure_grace_seconds` (still accepted in config, ignored; the broker logs one startup
warning per accepted-but-unread key: `config.ignored_keys` lists `gate_container`,
`code_index_ledger_max_bytes`, `scheduler.failure_grace_seconds`, `note_ttl_seconds`,
`orphan_release_seconds`, `documentation_review_order`, `post_deployment_indexing` and `docs_daily`) and the old 5-minute hold
grace. A broker install leaves these keys out of the config it writes (`lifecycle.install`), so a
later broker can stop accepting them. A release still parked at its deadline fails as "Parked release expired, not deployed"
(`park_expired`); its build stays on disk and `Scheduler.settle` frees its claims at once. The
broker request `v3_build_extend_park` (`_extend_park`, owner or administrator) adds
`PARK_EXTENSION_SECONDS` (5 min), up to `PARK_MAX_SECONDS` (60 min) after parking. A parked
release can be cancelled like a queued one.

## Production releases

`production.py` publishes the app to the public repository `botboss3000/webagent`. Any agent
(build_work `production_request`) or the operator (`buildctl production request [--bump
patch|minor|major] [--notes TEXT]`) asks; only an administrator's Approve on the Builds page
starts it (the app's `v3_production_decide`; the operator cannot approve). One release runs at a
time and is not a queue job: dev releases keep building beside it. While one runs, the host
helper counts it as busy, so a `broker_install` drains and waits for it like a running job.

Stages: export the allowlisted files of the requested dev commit (no broker, tests, Host Admin
ability or dev documents) and set the version; run the credential guard over every file; then,
in one sidekick hold, build the stable app and its tests (`--profile stable --features
stable-abilities`) and the Linux, Windows and Android installers (image
`crates/app-shell/installer/Dockerfile`); push one "Release vX.Y.Z" commit and tag; tag the
dev commit `production-vX.Y.Z`; sign the APK here; upload the installers to the GitHub release.
The production repository's own workflow adds the macOS `.dmg`. A build failure publishes
nothing; an installer failure is recorded on the published release. Records and logs:
`<state_root>/production/<id>.json` and `<state_root>/production/<id>/` (`build.log`,
`installers.log`).

**Following a release.** Each release keeps a list of events: approved, denied, slow (a stage
past its limit: build 45 min, installers 60 min, upload 20 min, others 10 min, or 1.5× its
longest earlier published run when that is longer), fallback (built on the main server instead of
the sidekick), installers_failed, published (with the release link and installer files), failed
(the stage and error, and whether anything was published) and interrupted. The app delivers each
one to the chat that requested the release as a background notice; releases the operator
requests have no requesting chat. Operators follow one with `buildctl production watch <id>`
(local: `tools/broker-monitor.py --production <id>`): it prints new stages and events and exits
0 when published, 1 when failed, denied or interrupted, and 4 on an alert (relaunch to go on
following). The Builds page shows every release's stage table. The tag is pushed on its
own, after `main`, so the production repository's macOS workflow starts on it.

**Where it builds, and limits.** The installation JSON's `scheduler` may set:

    "production": {"sidekick": true, "server_cpus": 4, "server_memory_bytes": 10737418240}

`sidekick: false` makes releases host-only: the stable build runs on the main server in the
pinned Rust image at low priority with at most `server_cpus` CPUs and `server_memory_bytes`
memory (raise them to build faster, at the cost of slowing dev builds beside it), and no
installers are built (the release says so). The same fallback applies when the sidekick is
not configured, is switched off (`buildctl sidekick off`, which also stops dev test halves
there) or stays busy for 30 minutes. The switch stops only new starts; `buildctl sidekick off --wait`
(or `checks-off --wait`) returns once no broker job holds the sidekick any more (exit 0), or after
`--timeout` seconds (default 1800) with exit 1 and the job still running named. `production` is a live setting (README "Live settings").

On the sidekick a release gets every CPU and no memory cap. If the sidekick changes (fewer
cores, less memory, other work on it), set these in the sidekick's `/etc/broker-sidekick.json`
(no restart; read at each phase): `production_build_jobs` (Cargo jobs; 0 = every CPU) and
`production_memory_bytes` (container memory cap; 0 = none). `installer_cache_max_bytes`
(default 60 GiB) caps its installer caches.

**Credentials** (broker-only, created by the administrator, never by an agent; owner `ar`,
folder 0700, files 0600): `/etc/webagent/production/github-token` (fine-grained, this
repository only: Contents and Workflows read and write), and for the APK
`android-keystore.jks` (key alias `webagent`) and `android-keystore-pass`. Without the key
pair a release ships no APK and says so.

## Stale-tree install guard

`lifecycle.py install --install-tree HASH` compares each broker file in the tree
with the installed release. A file that differs while the task's `baseline.tar`
also differs from the installed bytes means the tree was cut before that release
and would silently revert it; the install is refused and names the files. Begin
a fresh task from checkout HEAD and re-apply, or pass `--allow-stale-tree` for a
deliberate rollback.
Each tree install also records what it changed against its tree's base
(`install-lineage.json` under the install root: per file, the installed blob and the
lines it added; the last 20 installs). When an installed release never committed
(its finish failed or was cancelled), a later tree counts as moving forward from it
only if it carries every line that install added; otherwise the file is named as
stale as before.
Each record also keeps the installing tree hash, and the guard looks that tree up
in the broker's task list (`coordination/items.json`). Uncommitted bytes whose
installing task is now `closed` or `abandoned` are dead: they never block, the
install replaces them, and the new record lists them under `replaced` (file, tree,
task, status). Uncommitted bytes of a task that is still open are merged in (the
install stacks on them, see "Install trial, stacking and automatic rollback"). When an open
holder changed the same lines, a requested install waits behind it; a direct
`lifecycle.py install` refuses.
A reinstall of the same tree supersedes its own earlier bytes file by file, and only when no tree
merged into that earlier install is still open or releasing; such a tree is named as the holder
instead (`carried_holder`, Night S, 12-23). The same holds when another task's install went over that earlier
install and has closed since, if the tree starts from the file's newest commit. An older tree is refused with "apply
again to rebase" for a file whose running bytes are uncommitted; on a same-lines conflict it used to wait behind its own
task, which never ended (2027-01-01). A file whose running bytes are a commit still merges in when that is clean.
Committed bytes block too when the tree is older: when both the installed bytes and the
tree's base bytes of a file are in the checkout's history and the base is the older
commit, the file is stale, even if the installing task has since closed (12-19: a tree
approved before commit 2acec2fe installed after it and put older broker files back).
The check reads the checkout's git history when the install runs, after the drain,
so an install approved before another task's commit is judged against that commit. The refusal
lists every holder first, compactly (`file=task ID (status)`, `file=tree HASH`
or `file=unrecorded`), then says that each clears when its task's finish is admitted,
or to begin a fresh task from checkout HEAD and re-apply. `build_work preflight` runs the same check
for a task that needs a broker install and reports it as `install_conflict`
(`stale` and `replaced` rows), so the conflict shows before an install request. It is advice read from
lifecycle's own files, so it runs after the broker lock is released (`Broker._install_conflict`, 12-23: it held
the lock up to 2.9 s).

## Install check warning (step 2 of the install gate)

After staging (see "Staged install: the host helper's side") and the trial, the host helper's `install_broker` looks for a passed check on exactly
the bytes it is about to install: `install_root/front-checks/<tree>.json` (written by `lifecycle.front_check`, task `install-front-check`): it must
have `passed`, and the code part of its `code_sha256` (before the `:`) must equal `lifecycle.code_digest` of the bytes
being installed: `install_root/merged/<tree>` for a stacked install (the receipt lists `merged`), else the staged
copy's `build-service/` folder. Missing (its check did not run), failed, unreadable or on other bytes, the helper logs
`broker_install_unchecked`, adds `unchecked` (the reason) to the install result and appends the warning to the
"is live" board note for the task. It never refuses or delays an install.
Separately, `Helper.approved_record` refuses up front, before the trial or any copy, an install request whose approval
holds no per-file or merge-base digests (requests made before 12-23): make a fresh request.

Rescue path when the broker is broken and cannot run checks: no check is needed, the warning is expected. Install the
fixing tree through the Host Admin `broker_install` (the warning is recorded and the install proceeds), or, if the broker
cannot serve requests at all, with the direct lifecycle install (`lifecycle.py install --install-tree HASH`, adding
`--allow-stale-tree` only for a deliberate rollback; see "Stale-tree install guard"). Run the check on the fixed broker
afterwards and finish the task as usual.

## Staged install: the host helper's side

Every approved `broker_install` runs only the
approved bytes. Root copies the task's broker files once into a folder only root can write, checks the copy
against these approved files, and installs only that copy:

1. A request without per-file, merge-base or content digests (made before 12-23) is refused first.
2. `Helper.stage`: the request's leftover copy is removed, then the tree's `v3/build-service` is read once
   through folder handles: no link followed at any component; a link, fifo, socket or device refused by name;
   each file a single link owned by the broker's service account; at most 16 MiB a file, 64 MiB and 4,096
   files and folders, 32 folders deep. Its digest (computed as `tree_content` always did, in the order of
   sorted paths, `__pycache__` included) and per-file map must equal the request's. `baseline.tar` is read
   the same way, as one plain tar of at most 1 GiB parsed in memory (mode `r|`, never extracted; duplicate
   names, `./` or `..` names and a non-regular member under `v3/build-service` are refused); its top-level
   `build-service` members must equal the request's `base_files`, names and bytes (a missing member is not
   an empty one). The copy is `<install_root>/staged/<request id>/<tree>/`, root:root, folders 0755, files
   0644: `v3/build-service` without `__pycache__` or `.pyc` (digested, never copied, so never run), and a
   small `baseline.tar` with the base's top-level `build-service` members and its `v3/tests` members.
3. The copy itself must carry the staged install (the line `STAGED_INSTALL = 1` in its `lifecycle.py` and an
   installer whose `install()` takes `staged`), whatever the running release has; otherwise nothing runs, and
   the refusal says to rebase the task and request the install again; neither a `host_revert` nor a
   `supervisor_update` back to the running release's helper makes such a tree installable. The running release's
   `lifecycle.py` runs when it carries both; else the copy's own (approved bytes only root can write: how a
   release reverted below the staged install installs a tree that carries it again).
4. `lifecycle.py trial --install-tree H --staged DIR`, hold, gap, drain; right before the stop the tree
   and the copy are hashed again (a session that changed its tree after approval is refused: its release
   would publish other bytes than were installed); stop; `lifecycle.py install --install-tree H --staged
   DIR`; `check_installed`; start. Every refusal after a passed trial runs `lifecycle.py leave-queue
   --install-tree H` (best effort, logged as `broker_install_left_queue`), so a refused install never holds
   the front of the install queue.
5. `check_installed`: each installed file equals its approved digest or the helper's own `git merge-file`
   of the staged copy's file (ours), the staged base (base) and the running release's file (theirs); the
   running release's bytes alone no longer pass. The base must pass rule A3: for some release P in the
   running release's ancestry (`service_dir`, then the `previous` chain in
   `<install_root>/install-lineage.json`), `git merge-file` with ours = the base, base = P's file and theirs =
   the running file gives the running file unchanged without conflict; a base without the file matches only a
   release without it, and a release folder that is gone is skipped (as lifecycle's rule decides, so a merge
   lifecycle makes is never refused after the stop). git runs as `/usr/bin/git merge-file -p ours base theirs` with a
   fixed environment (`PATH=/usr/bin:/bin`, `HOME=/nonexistent`, no system or global config, `LC_ALL=C`)
   from a scratch folder in the helper's state.
6. Staged copies are removed only while no install holds `install.lock`, at helper start and after each
   supervised request; never by request state alone.

A pending request whose task folder moved (a reopen or rebase with the same broker files) takes the new
folder's digests, merge base included. One moved by an older helper kept the old base and is refused before
the hold: request the install again.

## Install trial, stacking and automatic rollback

12-19 incident: task module-stamps-tests changed `release.py` and `host.py`. Its broker install
went live for every session before any of its own release stages ran; its UI-test mount copy
wrote into the frozen release's read-only files, so every session's UI stage failed with
Errno 13, and the refusal of installs over an uncommitted install then blocked other
sessions until its owner committed. Three rules now keep one session's broker change from
breaking or blocking the others. Settings are `scheduler.install_safety` (defaults in
`scheduler-defaults.json`; the installed `build-service.json` may override single keys;
`config.py` checks them, readers merge the defaults with `lifecycle.install_safety`):

```json
"install_safety": {
  "trial_ui_fixture": "web/shell/signed-out.browser.test.mjs",
  "trial_timeout_seconds": 600,
  "rollback_window_seconds": 7200,
  "rollback_min_tasks": 2,
  "unreleased_limit_seconds": 3600,
  "decision_hold_seconds": 300,
  "front_check_timeout_seconds": 1200
}
```

Installs freeze these defaults into `build-service.json`, so a reviewed default that changes is listed in
`lifecycle.SUPERSEDED_SAFETY_DEFAULTS` (key: old, new): a live value equal to the old default reads as the
new one and the next install writes the new one (`lifecycle.superseded_written`). 12-21:
`unreleased_limit_seconds` 10800 (3 h) became 3600, since other releases stop waiting for an unreleased
install after its grace and run on its untested bytes; a value an operator chose stays.

**Scheduler keys of another release.** The installer writes the running release's own defaults, so a new
release's scheduler key reaches the file one install later, and a revert restores the settings file saved
before the install (host helper `restore_broker`: config, unit and boot pin together). Still, no broker may
fail to start on a key it does not know (12-21): `config.validate` refuses an unknown scheduler key by name
("Invalid scheduler policy: unknown KEY") unless the caller tolerates it as another release's
(`newer_keys`), and then it passes through unread, so an installer that rewrites the file keeps it.
`config.load` (the broker, buildctl and every tool at start) tolerates all of them and prints once which
keys this release ignores. A key inside a group of settings (`fast_lane.full_ahead`) counts the same, named
`GROUP.KEY` (`config.GROUP_KEYS` lists what this release reads in each group; 2027-01-01, #1024: until then the checkout's
buildctl refused every command from such an install until its release). The install checks (`lifecycle.validate_beside`, in `config_dry_run` and
`install`) tolerate only keys the other release knows (`config.SCHEDULER_KEYS`), so a key neither release
reads (a typo) is still refused before anything changes. A release older than this rule validates
strictly, as before. That tolerance is only for starting: an operator's hand edit of the settings file is
checked with `lifecycle.py validate --config FILE` before a restart, which loads it strictly
(`config.load(newer_keys=())`) and refuses any key this release does not read, a typo included.

**Trial before the swap.** Before `broker_install` drains anything, the host helper runs
`lifecycle.py trial --install-tree HASH` from the running release: the running broker keeps
building meanwhile. The trial first asks the build audit (`audit_gate`): while its verdict is open the
install waits outside the install queue, a send-back refuses it with a board note, and with the broker
down it goes on unaudited. Then it checks the holders and the install queue (`install_turn` with
`peek`, which changes nothing): when another task is ahead in the queue, or an open task's
uncommitted install changes the same lines, the tree joins the queue behind it and the trial exits
75 with `{"waiting": "..."}` naming that task and its session (from the task's provenance, or the
`session=` in its summary). The helper then keeps the request `approved` with `waiting_for` and
`retry_at`, posts one board note on the installing task, and tries again every 30 s
(`watch_rollbacks` -> `start_waiting`); nothing is drained meanwhile, so a held install never holds
the release queue, and `buildctl host withdraw ID --task TASK --session ID` drops it. It starts by itself once the holder commits or is
abandoned; a holder that is not open (committed bytes the tree predates) refuses instead, since only
a rebase clears that. At the front, a same-lines conflict gives the turn to the next install
(`yield_turn`, board note to that task) instead of holding it.

**Front check (12-23).** When the trial finds the install at the front of the line (or the line
empty), the tree joins the line at the front, so nothing else installs during its turn, and
`front_turn` runs the task's own release gate ("Broker test gate" above) before the install, on the source that
release will publish with the install bytes as its broker (`host.front_tree`): the draft merged onto the live
source and the checkout's live files, so tests other releases committed meanwhile fit the code; the tree's broker
files, or the stacked copy that merged other open tasks' uncommitted installs (a clean three-way merge only; the
merged files are named in the result and in a failure's board note); and, with a stacked copy, those tasks' other changed
files (tests, docs, settings, ability files), merged the same way (#725; where both changed the same lines this task's stay). A task that changed its draft's
broker code again after its install keeps its changed test files out of the check, because they need not fit the
installed code; the release then runs them. A draft that clashes with the
live source is refused with the advice to apply again. Root starts the check as the service account
(`lifecycle.py front-run`, `host.front_gate`, limits and containers in `front_run`) and reads nothing of the task tree
for it (#480); root alone writes its answer to `install_root/front-checks/<tree>.json`, with the gate's choice of
files, failures the published source has too (`known`), chance failures (`by_chance`, also an event for the Steward)
and `gate_proof`. The release after the install then counts that record as it counts a passed gate check
(`_front_gate_record`; only root's file, and only when every file the tests can read is the same) and runs just the
whole-tree part, 20 to 40 s: until 2027-01-02 it ran the whole gate again, 7 to 9 min in which every other release
waited (#723). A passed gate check of the task on the same source is reused the other way round (#492), and an
earlier pass for the same code, source and staged copy is not run again. While
the check runs, the entry's `checking_since` pauses the 15-minute front timeout (`front_check_mark`
moves `front_since` on by the check's length); the check has its own upper limit for all its test runs together,
`install_safety.front_check_timeout_seconds` (1200 s), after which it is stopped and fails, and a
`checking_since` older than that no longer protects the front (a broker restart mid-check). If the
install bytes change during the check (a holder committed or was reverted, so the stack differs) the
check repeats on the new bytes, keeping the place, at most three times. A failure, a hung check or
bytes that keep changing take the tree out of the line (`leave_install_queue`), post a board note
to the task naming the failing tests and one to the next task that its turn started, and refuse the
install with nothing changed. The check runs before the helper's `maintenance hold`, so other
sessions' checks and releases keep starting meanwhile; the helper's trial timeout allows for it.
`lifecycle.py install` refuses a stacked install unless that receipt passed on exactly the merged
copy it is about to install (`front_checked`): merged bytes have no approver's digest of their own,
so the passed check on them, with the helper's `check_installed` tying each file to the approved files
and the running release, is what lets them go live.
Preflight's `release_plan.warning` flags a task that changes both broker code and app files: its
install holds every other release and check until the full app build is done, so release the broker
part in its own task first (warning only).
Then `config_dry_run` checks that both the running and the new release accept the settings file, and
the stages run as the service account with the new broker's own `release.py` (the staged copy's broker
files, or the stacked copy below), against the live release (the newest completed release's
`candidate.tar`):
- `startup`: the files the running installer copies must include every broker module they load, and
  `scheduler.py` must load from them (`startup_check`; see "New broker files need two installs");
- `stage_assets`: freeze that release with the new `release.stage_assets`, then set serve modes
  (files 0444, or 0555 when executable; folders 0555, the strictest copy a stage may meet);
- `ui_mount`: prepare the UI-test mount from that read-only copy with the new
  `release.ui_test_mount` (the same function a release's UI stage calls) and run one real
  fixture (`trial_ui_fixture`) in the pinned UI-test image with the same container arguments
  (`release.ui_test_command`);
- `deploy_dry_run`: merge the live release onto itself with the new `release.candidate`, freeze
  it twice into one folder (a retried release's path), set serve modes and write its source receipt.

Which stages run follows the changed broker files (`lifecycle.TRIAL_FILES`): docs alone run none, every
code change runs `startup` and `stage_assets`, and broker code that no stage list names runs all four. A failure refuses the install before any
drain: the request fails with `Install trial failed, nothing installed; the running broker is
unchanged: <stage>: <error>`, and the installing task gets a board note. A pass leaves a root-owned
receipt (`<install_root>/trials/<tree>.json`, keyed by the exact code bytes and the running installer,
and by the staged copy when there is one; valid 6 h); `lifecycle.py install` reuses it, or runs the trial
itself when there is none (`MANUAL_INSTALL`), then with the broker stopped. The host helper always runs
the trial, with `--staged` (see "Staged install: the host helper's side").

**Stacking instead of refusing.** An install whose tree lacks another open task's uncommitted
installed bytes no longer waits for that task to commit: `lifecycle.stack` three-way merges the
holder's installed bytes into a root-owned copy (`<install_root>/merged/<tree>`), the trial runs on
that copy, and the installer installs it. Behind an open holder that changed the same lines the install
waits; a direct `lifecycle.py install` refuses, naming every holder. The lineage entry lists the stacked trees
(`merged_trees`): their bytes stay protected while any of those tasks is open or releasing, even
after the stacking task commits. Each stacked task's own `host_service_deploy` still passes the
installed-bytes check: a file that differs from its candidate passes when applying the candidate's
change (published file to candidate) to the installed bytes changes nothing (`_stacked_carries`,
`git merge-file`), so it publishes only code the broker already runs. `build_work preflight`
names the install a task would stack on as `install_conflict.stacks_on`.

**Merge base must be live (rule A3, Night S, 12-23).** Before it merges, `lifecycle.base_refusals` checks each
stacked file's merge base (the tree's `baseline.tar` member). The base counts only when, for some release P in
the running release's ancestry (the running release, then the `previous` chain in `install-lineage.json`),
`git merge-file` with ours = the base's file, base = P's file and theirs = the running file gives the running
file back unchanged: the base's own changes are live already. A base without the file matches only a release
without it; a release folder that is gone is skipped. Otherwise the install refuses before anything holds or
drains (`StackBase`, spooled as `install_refused`, the tree leaves the install queue): "the task's base for F
matches no installed broker release, so a merge could undo a change; apply again to rebase, or install after
task ID (session NAME) commits". It never waits. This refuses a base holding lines no release had (a crafted
base, or a fix committed but never installed), which a clean merge would otherwise drop. Every merge root runs
is `/usr/bin/git merge-file -p ours base theirs` in a fresh root-only folder with only `GIT_ENV`
(`PATH=/usr/bin:/bin`, `HOME=/nonexistent`, no system or global git config, `LC_ALL=C`), so the host helper's
own check repeats it byte for byte (release B1, `Helper.base_live` and `Helper.merge_file`).

**Front of the queue.** While a task's install is the running broker and uncommitted, that task's
`host_service_deploy` and those of every other uncommitted install in the running broker's chain sort
ahead of every other queued job, so the installs commit (the broker's ordinary closeout commits a
completed release and releases its claims) as soon as they can run. An install's release waits while a
release of an install below it in the chain is queued or running (`waiting_reason`), so the lower one
commits first; it does not wait on one that has no release in flight.

**Automatic rollback.** A broker thread (`_install_watch`, every minute) asks
`lifecycle.rollback_due` about every uncommitted install of the running broker's chain
(`lifecycle.install_chain`: the lineage entry whose release is running, then each install it went
over, following each entry's `previous` release past reverted installs, back to the first whose task
committed or is unknown). Each install carries the bytes of those below it, so a revert always undoes
the running (newest) install; when an install further down is due, the installs above it are reverted
one per request, each running one in turn, until it is gone (their tasks are told why and must
install again). An install whose task committed is never reverted, and nothing below it either. Due when:
- *own release*: an install's task's release after that install failed or was cancelled after
  starting effects or with its broker test gate failed (`lifecycle.broken_release`), the task
  was abandoned, or nothing released it within `unreleased_limit_seconds` (a queued, running,
  parked or decision-paused release counts as on its way); the oldest such install is named as the cause.
  A release that ended before any effect for another reason (admission, a parallel release, its
  owner's cancel) judges nothing about the installed bytes: the task reopens and releases again,
  and only the limit reverts an install no release followed (12-20: release cf27852c lost
  admission to a parallel UI release and reverted a healthy install);
- *cross task*: the newest install is uncommitted and, within `rollback_window_seconds` after it, releases of at least
  `rollback_min_tasks` different tasks failed in the same stage (a failed phase other than
  admission and waiting, or twice-failed UI tests paused for a decision, counted as
  `frontend_tests`) with the same failure signature (`lifecycle.failure_signature`: the last
  error line, else the first failing test or compiler error, with quoted text, paths, ids and
  numbers removed), no release failed that way in the same window before the install, and the
  newest release of the same operation that ran that stage before the install passed it.

The broker writes the request once per install, its release and `installed_at` (`<state_root>/coordination/broker-rollback.json`,
with per-task `advice`) and notes those tasks. The host helper looks every 30 s
(`Helper.auto_revert`): only when the request names the running broker and a supervised
`broker_install` installed it, and still so after it takes the install lock (an install that finished
meanwhile cancels the revert), it writes a mark (`revert-drain.json` in its state), drains with the label
`broker-auto-revert` (no release starts), waits for running release work (never kills it; releases
paused on a decision do not hold it; once none runs, running checks are put back in the queue within a minute,
`Broker._install_frees_checks`, and start over after it: 12-27 one check held an undo and the whole queue for 20 min), restores that install's last-known-good release with the health
test (`host_revert`, recorded with `decided_by: auto-rollback`), resumes, and removes the mark. A mark
left behind (a failed resume, or the helper stopped in between) is resumed on every pass, the first at
helper start. The answer goes to `broker-rollback.done.json`, owned like its folder so the broker reads it; the
helper reaches that folder without following a link, writes the answer under a fresh name and renames it into place,
and answers a request that is not one regular file of the folder's owner (a link or a pipe) as invalid and removes it:
the broker never asks again for the same install (a later install of the same broker files, same release id, is a
new install and is asked for again, #789), so a revert that cannot run (for example an
install not made by the helper, `MANUAL_INSTALL`) is reported once and left to an operator. The helper's
notes give the real outcome: reverted with the health test passed or failed, not reverted and why, and a
broker still drained when the resume failed. The install it reverts is the one that brought the running
release in over another release (`Helper.revert_target`): a reinstall of the running release saved that
same release as its last-known-good, so restoring it reverted nothing (12-21, after 77077f27) and is
skipped; with only reinstalls on record nothing is reverted and an operator decides. A failed
`systemctl start` after the install restores the saved release like a failed health test. The
staged-install helper (Night S) never reverts automatically to a release whose `lifecycle.py` lacks
`STAGED_INSTALL = 1`: a request the broker account writes could otherwise step back one install every
30 s until installs refuse. The answer says why and an operator decides; a manual `host_revert` still can,
and its card says that installs then run only from trees that carry the staged install.

**Truthful install requests.** One `broker_install` request per task, tree and stale-tree choice: a repeat request
for the same `task_id`, `tree_hash` and `allow_stale_tree` while one is pending, approved (waiting or queued), running,
or done and still the running broker gets that request back (`repeat: true`) instead of a new one;
a failed, denied, cancelled or reverted one does not count. So a caller stopped while it waited (12-19:
a harness limit killed the local install command after 30 min while the server finished the install)
reruns and reads where the install stands: waiting for approval, queued and why (`waiting_for`),
installing, installed but not released, or refused and why (`error`). When the install goes live,
the installing task gets a board note: with a release order (the default of the local `broker-cycle.py
install`, see "Release when live") the broker sends the release itself, else finish now. Its release goes
first, and a failed or missing release reverts it. Its release also rebases onto live releases that landed meanwhile: its own paths are
installed host-only source (`host_source_only`), so the admission rebase takes the other releases instead
of failing with "parallel UI release changed runtime inputs". A queued job's `queued_behind` lists only
running jobs and queued ones that start before it in `_start_next`'s order (`Broker._start_order`), so this
release is no longer shown behind older queued work it passes.

**Releases paused on a decision.** A release paused for a decision before any deployment effect
(UI tests failed twice, or a source synchronization) holds its queue place and broker installs for
`decision_hold_seconds` (default 300) from when it paused (`lifecycle.decision_parked`; the host
helper's drain and `lifecycle.py install` use the same rule). After that it no longer counts as
busy for an install, and queue views (`queued_behind`, preflight peers) stop listing it ahead of
other jobs. Its receipt survives a broker restart; once decided it is requeued with its first
`created_at`, so it gets its place back.

**Install queue file.** `coordination/install-queue.json` is owned by the state root's owner (0600)
even when `lifecycle.py` writes it as root, so the broker reads it; abandoning a task takes its
entry out at once (`leave_install_queue`) and the next entry's turn starts. An entry may carry
`checking_since` while its front check runs; the tree name is the task's own and stays the same
across a rebase, so the task keeps its entry.

**Root never follows a link the broker account controls (Night S, 12-23).** The task trees, the state root and
the checkout belong to the service account, so `lifecycle.py` as root reaches them only through folder handles
opened from `/` without following a link (`open_folder`, `open_entry`): the install queue file is written under
a fresh name in its folder and renamed (`write_in`, never a fixed `.tmp` or a chown by path); the state root
(0700) and the runtime folder (0751) get their owner and mode through a handle (`set_folder_owner`); the install
trial's scratch folder is made and removed by a child process running as the service account (`trial_folder`);
`setfacl` runs with `-P` after each folder on its way is checked; the stale-tree guard's `git log` runs as
`/usr/bin/git` with `GIT_ENV` from `/`, as the checkout's owner when root starts it; the front check runs as the
service account (`run_front_tests`); and a stacked copy is made through handles (`copy_folder`): a link, fifo, socket, device, a file with
a second link or of another owner refuses, naming its path (16 MiB a file, 4 GiB and 200,000 entries in all).
`lifecycle.py effects --config C` lists every path an install writes outside its release folder and whether a
restore puts it back (`install_effects`); `lifecycle.py leave-queue --config C --install-tree H` takes a refused
tree out of the install queue and prints `{"left": true|false}` (the host helper calls it under its install lock).

**Staged install (Night S, 12-23).** `lifecycle.py trial|install --install-tree H --staged DIR` installs a copy
only root can write instead of the task tree: DIR must be exactly `<install_root>/staged/<id>`, every folder from
`/` through `DIR/H/v3/build-service` owned by root and not writable by group or others, every entry in it and
`DIR/H/baseline.tar` root's, no link (`staged_tree`, checked first: a refusal comes before the tree joins the
queue, anything is spooled, held, drained or stopped). From then on the conflict check, stacking (a stacked copy
stays root's), the trial, both config imports, the release digest, the lineage and the installer read only the
copy. The installer is the running release's when its `install()` takes `staged`, else the copy's own (approved
bytes only root can write), else the install refuses; `install.py` accepts only
`<install_root>/staged/<id>/<tree>/v3/build-service` or `<install_root>/merged/<tree>`, every folder on the way
root's. Trial and front-check receipts record the copy's digest (`staged_sha256`) and a pass is reused only for
that copy. The front check takes the draft's tests and other files from the task tree, as the service account.
Its answer is that account's word, like the trial stages': which bytes may go live still rests on the approved files
alone (`check_installed`). `lifecycle.py` carries the line `STAGED_INSTALL = 1` so the host helper knows it can. The
host helper makes that copy for every approved `broker_install`.

**Rescue by hand when the broker is down (Night S, 12-23).** There is no rescue command. First stop the helper
(`sudo systemctl stop webagent-host-helper.service`) until the rescue ends: a starting helper, and one whose request
ends, removes every folder under `staged/`, the rescue copy too. `systemctl list-units 'webagent-supervisor-*' --all
--no-pager` must then list 0 units; else wait. An operator with sudo
installs one tree H whose approved request record they trust (`/var/lib/webagent-host/requests/ID.json`), from a
copy only root can write:

1. `I=/var/lib/webagent/development/build-service; S=$I/staged/rescue-$(date +%s); T=/home/ar/webagent-dev3/build-jobs/coordination/trees/H`,
   then `sudo install -d -o root -g root -m 0755 "$I/staged" "$S" "$S/H"`.
2. `sudo tar -C "$T" --exclude=__pycache__ --exclude='*.pyc' -cf - v3/build-service | sudo tar -C "$S/H" --no-same-owner --no-same-permissions -xf -`,
   `sudo chmod -R go-w "$S"`, and `sudo find "$S" -type l` must print nothing.
3. The copy must hold exactly the approved files (bytecode aside), and the small baseline (the base's top-level
   `build-service` files and its `v3/tests` files) must hold the approved merge base (`base_files`):

```bash
sudo python3 -I - /var/lib/webagent-host/requests/ID.json "$S/H" "$T/baseline.tar" <<'EOF'
import hashlib, io, json, pathlib, sys, tarfile
record, copy, P = json.load(open(sys.argv[1])), pathlib.Path(sys.argv[2]), "v3/build-service/"
want = {k: v for k, v in record["files"].items() if "__pycache__" not in k.split("/") and not k.endswith(".pyc")}
code = copy / "v3/build-service"
got = {str(p.relative_to(code)): hashlib.sha256(p.read_bytes()).hexdigest() for p in code.rglob("*") if p.is_file()}
if got != want: sys.exit("the copy differs from the approved files")
base = {}
with tarfile.open(sys.argv[3]) as src, tarfile.open(copy / "baseline.tar", "w") as out:
    for m in src.getmembers():
        top = m.name.startswith(P) and "/" not in m.name[len(P):]
        if m.isfile() and (top or m.name.startswith("v3/tests/")):
            body = src.extractfile(m).read()
            out.addfile(m, io.BytesIO(body))
            if top: base[m.name[len(P):]] = hashlib.sha256(body).hexdigest()
if base != record["base_files"]: sys.exit("the merge base differs from the approved one")
print("copy and base match the approved request")
EOF
```

4. Check the record is the approved `broker_install` of tree H (`"action"`, `"state"` and `"args"` in the same
   file), then `sudo find "$S" -type l` once more: it must print nothing.
5. With the service stopped (`sudo systemctl stop webagent-build-development.service`), run the installed
   release's `lifecycle.py` (`service_dir` in `/etc/webagent/development/build-service.json`, never the tree's own):
   `sudo WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B SERVICE_DIR/lifecycle.py install --config /etc/webagent/development/build-service.json --install-tree H --staged "$S"`.
   When that release predates `--staged`, run the copy's own `"$S/H/v3/build-service/lifecycle.py"` the same way.
6. `sudo systemctl start webagent-build-development.service`; once it answers, `buildctl.py maintenance resume
   --task-id TASK` and check that `maintenance.json` shows `"drained": false`.
7. `sudo rm -r -- "$S"`, then `sudo systemctl start webagent-host-helper.service`.

**When the host helper itself is faulty (12-25).** Tried in a stand-in root namespace with stand-in
`sudo`, `systemctl` and `systemd-run`: A, B, and D's restore and settle steps. Not tried: `host_files.py`,
`boot-pin.conf`, `maintenance resume`, E. Never run on this server: every command here that changes something. They need
`ar`'s sudo, and so does looking into `/var/lib/webagent-host`: without it a folder there seems to be missing.
A `supervisor_update` does not use the staged install, so it works through a helper that refuses every broker install,
and it returns to the old helper by itself only when the new one stays silent for 30 s: a helper that answers every
request with an error counts as healthy. It keeps the previous helper in `/var/lib/webagent-host/snapshots/ID/`, ID being
the update's request id, so write down ID and the old file's checksum (`sudo sha256sum
/usr/local/lib/webagent-host/host_helper.py`) before the update. On the server:

```bash
C=/etc/webagent/development/build-service.json; export WEBAGENT_BUILD_CONFIG=$C
R=$(python3 -c "import json;print(json.load(open('$C'))['service_dir'])")
H=/var/lib/webagent-host; L=/usr/local/lib/webagent-host
# The newest updates: id, state, installed checksum.
sudo python3 -I -c "import glob,json
r=[json.load(open(f)) for f in glob.glob('$H/requests/*.json')]
for x in sorted((x for x in r if x['action']=='supervisor_update'),key=lambda x:x['created_at'])[-3:]:
    print(x['id'],x['state'],(x.get('result') or {}).get('sha256'))"
U=ID                                          # the update to undo
sudo sha256sum $H/snapshots/$U/host_helper.py # the old helper's checksum; anything else: stop
```

- **A. It answers but refuses installs.** Ask to undo the update; the user approves it on the Builds page or with `sudo
  buildctl host approve NEW_ID` (inside an open allow-all window it runs at once):

```bash
python3 -B $R/buildctl.py host request host_revert --args "{\"request_id\":\"$U\"}"   # prints the new request's id
python3 -B $R/buildctl.py host wait NEW_ID   # "Connection refused": the helper restarts, run it again in a few seconds
sudo sha256sum $L/host_helper.py             # the old checksum, once the state is "done"
```

  State `approved` with `waiting_for`: another request runs or is stuck, see D. State `failed`: B.
- **B. It does not start or answer, or A failed.** `systemctl list-units 'webagent-supervisor-*' --all --no-pager` must
  list 0 units; else wait. Then:

  ```bash
  sudo install -o root -g root -m 0600 $L/host_helper.py $H/host_helper.py.faulty
  sudo install -o root -g root -m 0644 $H/snapshots/$U/host_helper.py $L/host_helper.py.new
  sudo sha256sum $L/host_helper.py.new        # the old checksum; anything else: stop
  sudo mv -f $L/host_helper.py.new $L/host_helper.py; sync
  sudo systemctl reset-failed webagent-host-helper.service
  sudo systemctl restart webagent-host-helper.service; sleep 3
  systemctl is-active webagent-host-helper.service   # active
  sudo buildctl host pending                         # "N waiting. Windows: ..."
  ```

  When `sudo ls $H/snapshots/$U` shows a `host_files.py`, put it back the same way and restart `webagent-host-files.service`. The
  helper's restart touches neither the broker nor the app nor running builds.
- **C. Afterwards** fix `host_helper.py` in a broker task, `broker_install` it through the restored helper, and only then
  request a `supervisor_update`: an earlier one would put the faulty helper back.
- **D. An install was cut off halfway** (its supervisor was killed, or the power failed). Sign: a `broker_install`,
  `supervisor_update` or its `host_revert`, id J, stays `running` while B's first command lists no supervisor; every later
  install and helper update waits for it. For a helper update or its revert do B first, then only the settle step below.
  For an install with the broker down, first put back what it saved. When `sudo ls $H/snapshots/$J` finds no folder, the
  install never reached the stop: skip this. The boot pin lines are only for a snapshot that has a `boot-pin.conf`:

  ```bash
  J=REQUEST_ID; S=$H/snapshots/$J; sudo cat $S/broker.json   # "release": the version you return to
  sudo install -o root -g root -m 0644 $S/build-service.json $C
  sudo install -o root -g root -m 0644 $S/unit /etc/systemd/system/webagent-build-development.service
  # B=/etc/systemd/system/webagent-boot-development.service.d/50-reviewed-broker-release.conf; sudo cmp $S/boot-pin.conf $B
  # They differ: sudo install -o root -g root -m 0644 $S/boot-pin.conf $B
  sudo systemctl daemon-reload; sudo systemctl reset-failed webagent-build-development.service
  sudo systemctl restart webagent-build-development.service
  # Only after putting the boot pin back: sudo systemctl restart webagent-boot-development.service
  ```

  Then settle the request, which lets the
  waiting ones start:

```bash
J=REQUEST_ID; sudo python3 -I - "$J" <<'EOF'
import fcntl, json, os, sys, time
root = "/var/lib/webagent-host"
path = root + "/requests/" + sys.argv[1] + ".json"
with open(root + "/install.lock", "a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)  # BlockingIOError: a supervisor still runs, stop here
    record = json.load(open(path))
    if record["state"] != "running": sys.exit("this request is " + record["state"] + "; nothing changed")
    record.update(state="failed", finished_at=time.time(), error="supervisor stopped before it finished; settled by hand")
    with os.fdopen(os.open(path + ".new", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as stream:
        stream.write(json.dumps(record, sort_keys=True)); stream.flush(); os.fsync(stream.fileno())
    os.replace(path + ".new", path)
print("settled", sys.argv[1])
EOF
```

  Last, read `R` again and run `python3 -B $R/buildctl.py maintenance resume --task-id TASK` (the install's task) until
  it answers `"drained": false`; the broker can need 90 s to come up.
- **E. No helper works and the broker must be replaced:** the rescue by hand above, with the helper stopped.

**Read-only release copies in tests.** `tests/test_release_frozen_copy.py` runs `stamp_web_assets`,
`unstamp_web_tree`, `ui_test_mount` and `stage_assets` against a real frozen copy (files 0444, folders
0555; skipped as root, where modes prove nothing). It found that re-staging a job over its own
served folder was refused on modes alone; `stage_assets` now compares only the executable bit.

## Operator release from any SSH session

Every step of an operator release runs on the server with the installed `buildctl`
(`WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B <service_dir>/buildctl.py ...`),
so a machine needs only SSH access:

1. `begin TASK "summary [origin=...; session=...; chat=...]"` (`chat=` is optional, see
   "One release, step by step"), then `heartbeat TASK start`.
2. `inputs --task TASK` for the digest; `apply TASK --patch FILE --expected DIGEST --request-id ID` (a unified diff).
3. `check TASK --check check|test|fmt|clippy|crate|ui_test|python_test|dependencies|combined|plugin
   [--test-filter NAME] [--feature-profile default|live|core|stable|light] --expected DIGEST --request-id ID`.
4. `preflight TASK`. A broker change is installed first, normally with the Host Admin `broker_install`
   (`broker-cycle.py install TASK`), which orders its own release: then skip step 5. By hand, while idle:
   `install-broker TASK`, without a health test or a release order. It drains, stops the
   service, runs the installed release's `lifecycle.py install --install-tree` on the task tree (the stale-tree
   guard applies; never the tree's own `lifecycle.py`, since root must not run code the broker account can still
   change, 12-23) and always starts the service again. The drain stays: only this task's release starts until
   `close TASK` or `maintenance resume --task-id TASK`.
5. `finish TASK --expected DIGEST`, then `monitor --task TASK` in the background (see "Agent guide" for its
   exit codes); `watch JOB --step` is the older follower and `progress JOB --table` prints the tables once.
   `workcopy TASK DIR` and `patch TASK DIR` make the patch for step 2 on the server.
6. `close TASK --message-file FILE` verifies the completed job and container health, commits exactly the
   paths the task changed against its baseline (refusing checkout drift or another writer's staged changes),
   releases every claim with that commit and stops the heartbeat once the task is complete. Bytecode
   (`__pycache__/`) is never a task change. When the checkout already holds the released bytes committed
   (a broker install's release commits itself), close makes no empty commit: it uses that commit (the
   task's `release_commit`, else `HEAD`), releases the claims, or reports `already_committed` when the
   task is already complete. The install trial runs its stages with `-B` and `PYTHONDONTWRITEBYTECODE=1`,
   so it leaves no bytecode in the task tree (12-20, uncertain-hold-reach).

The heartbeat runs detached under `~/.cache/webagent-buildctl/TASK/` and renews ownership every 20 seconds
until `heartbeat TASK stop`, a completing `close`, or the broker's refusal of an idle task's heartbeat ("Stale tasks").

## Finished jobs in memory

The broker keeps only unfinished jobs (queued, running, paused, uncertain, interrupted) whole in memory. A job that
completed, failed, was cancelled or went stale more than an hour ago keeps its small fields; its bulk (`ownership.BULK`:
log, test evidence and history, compiled inputs, last observation) stays in its receipt `build-jobs/<id>.json` and is
read from there when asked, not kept (`ownership.StoredJob`, #568; before 12-24 all 7,650 records held about 3 GB).
Never copy many jobs with `dict(job)` or `{**job}`: that reads every receipt. `dict(dict.items(job))` copies only what is
in memory (#563: the install watcher read 2.1 GB a minute under the broker lock).
At start such records are loaded without their bulk; `Broker.lean_memory_tick` (once a minute) puts away jobs that
ended since, only when the receipt holds exactly the same values. A save fills the record from its receipt first and
fails rather than write an incomplete one. Every minute the broker also drops parsed source archives when no job
runs and returns freed memory to the system (`return_freed_memory`); it uses at most four heaps (`fewer_arenas`). Receipts themselves are never deleted.

## Scheduler request journal and its pending index

Every journaled scheduler action (acquire, release_claims and the rest; not a heartbeat) writes
an intent record and then a done or rejected record to
`coordination/scheduler-requests/<sha256>.json` (`Scheduler.write_record`), so a retried
request ID returns its first result. Before acting, the scheduler checks whether an earlier
transition of the same task is still `pending` (it then needs exact-request recovery).
That check answers from an in-memory index of pending records shared by every Scheduler
object in the broker process (`JOURNAL_INDEX`): one full scan fills it and
`write_record`, the only code that writes this folder, keeps it current. The index
trusts that: a record written or changed by anything else is seen at the next full
rescan, at most 60 s later (`JournalIndex.RESCAN_SECONDS`). No request scans once the index is filled: the rescan (`Scheduler.journal_rescan`) runs on the
broker's 60 s tick and once at start (thread `journal-fill`), outside the broker lock, and
`write_record` calls made while it reads are replayed onto its result, so a request written
between its folder listing and its refill is still seen. Only a `pending()` before the first
fill completes scans inside the request. Each full scan also saves the index beside the journal
(`coordination/scheduler-requests.index.json`, with the scan's start time); after a restart that first
`pending()` loads it and re-reads only the records changed since (a stat pass), and a missing, unreadable or
other-folder file falls back to the scan (~207,000 records; it held the lock 30 s after a restart).

Faults and restarts (#409). An unexpected exception (not a refusal) no longer leaves its record
`pending`: it is written `failed` with the error type and first line, and a replay of the same
request (same `request_id` and arguments) runs it again. Only a rebase whose draft swap may be partial
stays `pending`. A rebase saves its target in the work item (`rebase_pending`) before the swap and the
new base before removing the old tree; a failed removal of the old tree is logged and not fatal. At
startup `Scheduler.reconcile_pending` settles the pending records the journal index names (never a full
journal read; with no saved index it waits for the out-of-lock `journal_rescan`):
heartbeat -> abandoned; rebase -> done when the draft was swapped (finishing the work item), interrupted
when nothing was swapped, kept pending when unclear; any other store action -> done only when its store
receipt exists, otherwise kept pending. A pending record of a task that ended (abandoned or complete, no
claims left) is marked `closed` ("task ended, outcome unknown", all fields kept) at startup and when the task
ends; it no longer fences the key, and a replay of its request_id is refused, never answered as done. A rebase
refuses while its draft tree is missing or an old `.premerge` copy its item cannot prove finished is left. The read-only schedule action `{"action":"pending_requests"}`
(administrator; `"backlog":true` reads every record, ~207,000 files and about a minute, outside the broker
lock) lists what it would do. A request refused because an
earlier one is pending names it: request_id, action, age and the fence it was sent with, and says to replay
it unchanged. `broker-cycle.py` replays only its own pending `<task>-rebase-<n>` once. `serve()` logs
unexpected exceptions with type and code location to broker-error.log, without request content.

The Builds dashboard (`v3_build_dashboard`) is built outside the broker lock by one caller
at a time and shared for `READ_CACHE_SECONDS`; it takes the broker lock only while it
copies broker state (job views, work items, leftovers, queue hold, parked jobs, the
scheduler rows, the steward card and the release it compares). Scheduler housekeeping
runs on the broker's 60 s tick instead of on every dashboard read.

The answer carries only what the Builds page draws (`dashboard_selection`): every queued,
running or decision-waiting job, up to `DASHBOARD_TASK_JOBS` (10) jobs of each task that has
one, the newest job of each other open task, releases parked for their audit, the uncertain release that
holds the queue, and the newest `DASHBOARD_RECENT_RELEASES` (3)
finished releases of other tasks (a check alone is not a release). `older` is a light index of
the next `DASHBOARD_OLDER_INDEX` (30) finished releases (identity, state, times, names, first
reason line) for the Older chip of the Recent lane; any job stays readable by ID through `v3_build_result`.
Job rows carry a log excerpt only while live, and check rows name their `check_task`,
`feature_profile` and `test_filter` (true/false). `resources` leaves out the per-phase rows and
profiles (`phase_count` remains; the scheduler `resources` action returns them), and the steward
card keeps only the fields the page shows. A finished job's `v3_build_progress` read by the
Builds page (session `ADMIN_WORKSPACE`) is kept for `FINAL_PROGRESS_SECONDS` (60) and answered
before any broker lock; every other caller's read takes the lock as before.

The shared answer is rebuilt only when the page could show something new: a job's status, phase, reason,
waiting reason, phase count, finish time, stop request, effects, queue place, bump or late audit changed (`dashboard_mark`, counted on every job
save), or a work item changed (`_save_work`); never more often than `READ_CACHE_SECONDS`. Otherwise it is reused
for up to `DASHBOARD_MAX_AGE` (30 s), which bounds how stale container health, Git status, scheduler rows and the
steward card can be; each reused answer carries its own `now`. The checkout drift report is reused for
`DASHBOARD_SYNC_SECONDS` (60 s) while the published release (`_release_id`) stays the same, and rows without a
log excerpt are projected without the log scrub. Scheduler rows here and in the page's `reservations` pages carry the work item's `last_activity_at` and `summary`, and `audit` (state, prebuild and postbuild verdict of the task's newest audit, or null).

Preflight parses its archives (base, task, live release, merged candidate) before it takes the broker
lock (`Broker._preflight_prewarm`, best effort); `release.entries` and `context_digest` cache them by the
bytes' hash (4 archives of ~35 MB, 32 digests), so the locked preflight reuses the parse and anything that
changed meanwhile is parsed again under the lock (12-21: `release.entries` under the lock held it 2-10 s). The regenerated
`docs/index.md` candidate is cached the same way (`_docs_index_candidate`, per candidate bytes and changed list,
4 kept), so start passes and preflights of a queued release rebuild it once (group L: 6-11 s finish holds).
Since 12-23 the warm-up also computes the release plan, with its slow reads (docker exec for compiler inputs and
engine modes) outside the lock, and preflight and finish read it from `Broker.plan_results` (in memory, per broker, 32 small plan
dicts, 10 minutes, deep copies in and out; archives are never stored there) under the lock. A plan
(`_cached_release_plan`) is keyed by the sha256 of the candidate and base archives, both changed-path lists, the
caller's administrator and local-caller rights, and `_plan_context()`: the published release id, the API and loop
containers' ids and start times, the installed broker release and a digest of the broker config (docker inspect
only, no exec). Anything changed meanwhile misses and is computed under the lock as before, once, never a retry. A
plan is stored only when that context read without error and was the same before and after, and no read inside the
plan silently fell back (`plan_fallback`: compiler inputs or engine modes unavailable), so a transient docker
failure never pins the slower lane. A plan that compared a stacked install with the checkout, or that
changes an engine (it asks the boot supervisor), is not stored either: that context covers neither. The candidates themselves and base-behind are still computed under the lock. Since 12-24 a preflight's synchronization
report and checkout drift share one read of the checkout, taken just before the lock (`_preflight_checkout`, step `checkout_read_ahead`) and
dropped with the request, and since 12-25 are worked out there too (`_preflight_sync`): under the lock a report is
taken only for the same live release, checkout, candidate, base and changed paths, byte for byte. Only preflight uses it, because its reports are advice: finish, decide, admission, promotion
and the checks before a deployment always read the checkout themselves, so a file that changed after a preflight's read
is still seen there. A copy kept between requests was considered and left out for that reason.

Task trees are read before the broker lock too (#474). A request whose locked step reads a whole task tree reads it
first (`Broker._tree_prewarm` in `handle`, then `_tree_read_ahead`), for the caller's own task only: the release
closeout's `release_claims` with its commit (`scheduler.verified`), `rebase` and `reopen` (`rebase_draft`,
`scheduler_preserve_inspection`) and the install gate, at most four such requests at a time (`_TREE_AHEAD_SLOTS`, about 40 MB each); preflight, finish, and source `apply` with `check` do the same with slots of their own; a check reads its tree the same way before its end-of-check comparison
(`_execute_check`). A `take_over` (another owner's task) reads under the lock as before.
Under the lock `_tree_snapshot` takes only the tree's stat fingerprint (`_draft_fingerprint`: path, device, inode,
size, mtime, ctime and mode of the tree folder and of everything in it) and uses the bytes read ahead only while that
equals the fingerprint taken before they were read; otherwise it reads the tree again, as before. A tree in which
anything changed in the last `TREE_SETTLE_SECONDS` (2 s), or one that is gone or being swapped, gets no read-ahead:
two same-size writes within one clock tick share their times, so such a tree cannot be told apart from a later edit.
A changed tree is never accepted; an edit that sets its mtime back still changes ctime, and a swapped folder changes
inodes. The reuse relies on ctime at nanosecond resolution, as ext4 on the server keeps it; on a filesystem with coarse
timestamps the settle window is what keeps a later edit from sharing the fingerprint. `performance.json` records the
steps `tree_read_ahead`, `tree_snapshot.reused`, `tree_snapshot.read_again` and `tree_snapshot.prewarm_unused` (a
read-ahead no locked step used, such as a rebase of a draft that was current, with the read's own cost), and the
closeout's claim release holds the lock under its own label,
`closeout.release_claims` (12-23: a closeout held the lock 70.8 s reading its tree in `verified`; a 3,991-entry tree
took 17 ms to fingerprint and 0.2-0.8 s to read while the server was idle).

## Explicit owner claim release

Operators may use `buildctl schedule --input request.json` with action
`release_claims`, task_id, an explicit scopes array copied from `takeover_preview`
or from `reservations` with that task_id (the unfiltered listing caps each scope
list at 32 and marks it `scopes_truncated` with a notice),
a bounded reason, stable request_id and current expected_revision/expected_epoch.
The authenticated owner can release some or all exactly held claims without
completing or deleting the draft. Active, interrupted or uncertain task execution
must be reconciled first; active index maintenance must finish. Releasing claims
clears acceptance and pending requests and advances the ownership epoch. Later
writes/builds must reacquire their derived claims and pass normal merge checks.
Exact-request retry repairs the registry after interrupted persistence. This is
not task completion, an administrator takeover, or authorization to deploy.

## Replacing an open task (`buildctl successor`)

`buildctl successor NEW --from OLD --expected <NEW digest>` hands an open task's unreleased draft and
every claim it holds (including `module:broker` when its files derive it) to a fresh, empty replacement
task in one step (`successor_task` with `source_task_id` and `transfer_claims`). It is accepted only when:
both tasks belong to the same operator and workspace and were begun by the same chat (provenance
`session_id`, which both must carry: a task begun without one cannot be replaced this way); the replacement is open, isolated and empty; the old task holds claims that its changed
files need; and the old task has no queued, running, uncertain or decision-waiting job (the refusal names
that job). The draft is merged onto current source, paths the release also changed since the old task
began are reported as `overlaps`, the old task's folder keeps its bytes, and the old task ends
`abandoned` with `transfer_to`. If the draft changes during the handover, or any check fails, nothing is
moved and the old task stays open with its claims. A failed or cancelled proposal still uses
`source_job_id` as before.

## Failed releases, reopen and abandon

A task whose latest release failed, was cancelled or went stale before any
deployment effect keeps its claims for `scheduler.park_after_minutes`
(default 15, range 5–60) so its owner can fix it on the same task. Send
`buildctl schedule` action `reopen` with task_id, request_id and the current
expected_revision/expected_epoch: the task becomes open again with its tree,
baseline and held claims, and the failed job is listed under `failed_jobs`.
Apply the correction and finish as usual; unchanged Rust inputs reuse the
verified compiler artifacts. When the window ends without a reopen, or the
heartbeat lapses and the task orphans, housekeeping drops every claim and queued
request (the task returns to `waiting`; a later reopen reacquires on apply).

### A failed release keeps its place

A release that failed, or that its audit sent back, before any deployment effect gives up its build slot at once but
keeps its place in the queue for the fix (`held_place`, `Broker._kept_place`). Finished again on the same task (`reopen`,
edit, `finish`) while the hold lasts, the new job gets the old queue key: whatever was ahead of the old job is still
ahead, and nobody waits for a kept place meanwhile. It is the broker's own order, not a queue move. The new job runs
every gate and the audit again; what did not change is reused only by the existing proofs (kept compile, recorded page
test passes, a check on the same inputs). A cancelled, uncertain or interrupted release keeps nothing, unless
its owner withdrew it ("Withdraw for edits").

`scheduler.failed_release_hold` (live): `hold_minutes` (30, 0-480; 0 turns it off), `audit_hold_minutes` (240, 0-480, for a
send-back), `reminder_minutes` (5, 0-480; 0 sends none), `tries` (3, 0-20: how many failures in a row may keep the place;
send-backs do not count). No place is kept past `PLACE_LIMIT` (8 h) after the release first queued.

The owner gets a waking board note (`Broker._place_holds`, as the release ends and on the 60 s tick): the failure line, up
to five failing tests and how long the place is kept (a send-back's findings come by the audit's own note); one reminder
while nobody has reopened the task; and one when the place is lost, after which the fix queues normally. The failed job
carries `place_hold` (`until`, `tries_left`, `reminded_at`, `ended`), so a restart repeats nothing; the new job carries
`kept_place` (`from`, `tries`).

### Withdraw for edits

A queued release is sealed: its task takes no edits until it ends. `buildctl withdraw TASK --request-id ID` (`build_work
action=withdraw`, the task's owner) takes it back in one step (`Broker.withdraw_release`): the job ends as `cancelled` with
`withdrawn`, the task opens again with its draft and claims, and other builds go ahead. Finished again within
`failed_release_hold.audit_hold_minutes` (4 h), the new job takes the old queue key, as after a send-back; it uses up no
try, and `PLACE_LIMIT` does not shorten those 4 hours. Later it queues normally. A repeat gives the same answer. A release
that already runs is refused: cancel it and reopen the task, which queues it anew. The new release runs every gate and its
audit again.

### Who made a build

Every build should say which session made it: `computer`, `harness`, session `name`, `id` and `link` (its https address).
For a chat of the app the broker knows them and asks nothing. An operator gives them, or corrects them at any time, also
after the finish, with `buildctl session-details TASK [--computer C] [--harness H] [--name N] [--id I] [--link URL]`
(`build_work action=session_details`); `none` says there is none. What was not given is read from the bracketed part of the
summary. Nothing is refused or held for a missing detail: the replies to `begin`, `check` and `finish` then carry
`session_missing` with the names and the command that adds them. A takeover forgets the earlier owner's details. The
Builds page reads them as `session_details` on a job row; a merged build or a shared check has `session_members`, one row
for each build in it.

### Settings for one build

`buildctl build-settings TASK --reason TEXT [--more-minutes N] [--check-minutes N] [--extra-tries N] [--early-audit yes|no]
[--audit-tries N] [--build-alone yes|no]` (`build_work action=build_settings`) lets a session adjust its own task's build only:

- `more_minutes`: added to the time limits of its checks, page tests, broker tests and release steps.
- `check_minutes`: how long each of its checks may take in all, whatever its kind and number of parts; not for a check whose
  request asked for a shorter limit, nor for page tests.
- `page_test_minutes`, `page_test_file_seconds`, `step_minutes`, `quiet_seconds`, `more_time_percent`, `more_time_times`: its own
  value of the setting of that name ("Time limits"), longer or shorter, with an option of the same name (`--step-minutes N`).
  `page_test_minutes` is then the limit itself, not only the most a run may get.
- `extra_tries`: more failures that keep the queue place, also after the tries ran out while the hold lasts.
- `audit_tries`: how many auditor runs in a row without a verdict its audit takes before it is given up, instead of everyone's
  `audit_tries` ("Time limits"). It also counts for an audit that is under way.
- `early_audit`: its audit starts once the code compiled, whatever `audit_timing` would say. A check whose audit cannot
  start yet (no user request stored, or `audit_checks` off) still waits.
- `build_alone`: its release never joins a merged build. A merged build uses the normal limits.

They hold for the task's queued and next jobs until its release is done, not for a job that already runs; `0` or `no`
takes one back. None skips a test or an audit, moves the queue, or changes memory or CPU. The most each may be is
`scheduler.build_settings_max` (live, changed only in the settings; the values are in the settings table); a higher value is refused, and a maximum lowered later cuts the next job's. The
job record, the progress view and the Builds dashboard row carry `build_settings` with the reason; the monitor line
names them. The Builds page does not draw them yet, and agents in the app can set only `audit_tries` (`build_release` `action=build_settings`).

A completed release whose closeout (commit the released files, then
`release_claims` with that commit) failed keeps its claims so `abandon` can
retry the closeout. One that a broker restart cut off (no result on the receipt) is finished once at the next start
(`unfinished_closeouts`, `resume_closeouts`): same checks, files already committed are not committed again, files left
staged by the cut-off commit are unstaged first when they are exactly this release's (`unstage_cut_commit`), and its claims
are not settled meanwhile. A stop of the broker during a closeout records no failure.
When a failed try already committed exactly the release's files (`release_commit_made`), the next one makes no new commit and
compares nothing with today's checkout or dependencies: other releases changing those files later cannot undo the commit (#698:
release 4929c322 was refused 223 times in three days for that). Open drafts are then re-merged onto what is live now, not onto that older release. The commit's own bytes, the draft and the deployment's health are still checked.
The broker also runs a failed closeout again by itself, once after its start and once after each completed release
(`retry_closeouts`: releases of the last 7 days, at most 5 a round, the longest untried first, the same checks, never
beside a release's own publication; files a stopped try left staged are unstaged first). The receipt's `rebuild_closeout` then has `status: failed`, `reason`, `claims: held` while
reservations are held, `tries`, `tried_at`, `retry: automatic` while the broker still tries, and `commit` when the released files are
committed all the same (`released_commit`: a commit naming this job and holding exactly its bytes). No `commit`
means the files are not known to be committed.
Each retry sends a new request ID, so it checks again
instead of replaying the first refusal. An administrator's `abandon` with a
`reason` frees the claims when the retry still fails (for example the release
files were pruned and the bytes are already committed); the reason is recorded
as `closeout_waived` on the task. After `scheduler.closeout_grace_seconds`
(default 604800, 7 days; range 1–30 days) housekeeping frees the claims itself
and records `closeout_waived` with `by: broker`. Until then the artifact pruner
keeps that release's job folder and task tree (its report lists them under
`held_for_closeout`), so a retry still has `candidate.tar` and `base.tar`.

A closed task whose release was cancelled can be reopened, so the artifact pruner keeps its draft (the task tree, not
the job folder) for `scheduler.cancelled_draft_keep_seconds` (default 691200, 8 days from the cancel; 2 hours to 30
days). That is a day longer than the stale-task deletion (#398) waits, so that pass still finds the draft and can log its files. When a draft
is gone, `reopen` says so and leaves the task closed (#561). A failed release's job folder is kept for the same time and
until its task is abandoned, forgotten, or completed by a later release whose closeout is settled; uncertain and interrupted releases are never removed by age. A completed release whose late audit waits or runs
(`late_audit` on its job) keeps its draft too, at most 26 hours after it finished (`docs/build-audit/late-audit.md`).

A release that promoted its source but whose closeout never finished (the job ended before
the closeout ran, or it stopped part-way) cannot be retried by `abandon`. Once that task is
orphaned, or `scheduler.park_after_minutes` ends, housekeeping frees its claims and records
`closeout_waived` with `by: broker`; the task keeps its draft and tree. The reason names the
release whose commit was never verified, so the served bytes can be checked against it.

When live source and a task both changed the same file, the broker merges the two
line by line (`release.merge_lines`, `git merge-file`): changes to different lines
merge cleanly. The executable bit merges the same way: live's stays unless the task changed it.
Only overlapping hunks (and binary or oversized files) are a
source conflict, reported as a
decision object, not a bare error and not a doomed release. `finish` and
`preflight` answer `status: "conflict"`, `promoted: false`, and a
`synchronization` report whose `conflicts` rows carry `path`, `kind`,
`base_sha256`, `task_sha256` and `live_sha256` (never source bytes), plus
`unblock` and `can`. For an open task, `unblock` is `"rebase"` and
`can: {rebase: true, reopen: false, abandon: true}`: the task keeps its draft and claims.
Run the `rebase` action naming each listed file in `take_live` (the file becomes the live
version; redo your change on it), `keep_draft` (the draft already holds the live version
plus your change) or `revert` (drop your change), then finish again; or `abandon` to free
every claim and queued request in one call. A closed or failed task gets
`unblock: "reopen"` and `can.reopen: true`: reopen it, then rebase the same way. An admission-time conflict is recorded the same way
in `promotion_conflict` and `synchronization`; a failed release that promoted
nothing is shown by `status` as `promoted: false` and `unpromoted`, never
`"synchronized"`.

`take_over` and `reopen` rebase the draft onto current source (`rebase_draft` in
`host.py`, the same merge and tree swap `_remerge_open_drafts` runs after each
release), even when no release changed the draft's files, so a resumed fix never
reverts later releases. Their reply carries `rebase`: `current` (already on live
source), `rebased` (with `rebased_onto`; earlier check results are stale and the
task's carried checks are dropped, so check again), or `conflict` with the `files`
whose same lines changed; the draft is then left unchanged on its old base and the
action still succeeds, so a task is never locked out. A task that deletes a file live source changed
after the draft began is a `deleted` conflict row at `finish` (a delete cannot be
line-merged), and editing the draft cannot clear it. `reopen` (or `take_over`) is the
confirmation: its rebase keeps the delete, moves the draft onto current source and lists
the files in `rebase.deleted_changed` with a `message`; restore any of them in the draft
whose new content should stay, then finish. The automatic re-merge after other releases
never drops a changed file this way; it leaves such a draft on its old base. The `base_behind_release`
warning counts a newer file as read only when a non-Markdown, non-`build-service/`
file the task changed contains its full path or full filename.

`take_over` also moves the task to the taking chat: it records that chat's user and
workspace (and `provenance`) on the task, so the new owner's `broker_id`, `review`,
`check` and `finish` find it by label and its new jobs report there. The task keeps its
key, so its draft folder (`trees/<key>`) and ownership record do not move: `WorkTable` in
`host.py` maps the key the taking chat rebuilds to the real key, derived from the saved
tasks so a restarted broker rebuilds it. Every path that reaches the draft (`_task_lookup`,
file reads, lists, searches and edits, check and test-group requests, performance runs) uses
the task's own `key`, never the key the caller rebuilds. The creating chat is then refused with "was taken
over by another chat" and can take the task back with its own `take_over`.

`status` accepts the task label or the 64-hex `id` it returns, and that same
`id` (also shown by `takeover_preview` and `reservations`) is accepted as
`task_id` by `takeover_preview`, `takeover`, `recover`, `reservations` and the
work actions, always within the caller/workspace namespace. A `conflict` report
is not a synchronization choice: `synchronize` still means "resolve the checkout
first", and `proceed` is only for drift that neither the build nor a promotion
conflict covers.

An uncertain release holds the queue until it is reconciled, and the releasing session
can now do that itself as an administrator: `build_work action=reconcile` with
`{job_id, reconcile: "adopt", reason}` verifies the release already serving and promotes
its exact checked source (or accepts it as the queue base while the checkout still
conflicts), and `{job_id, reconcile: "mark_not_installed", reason}` closes a hot UI
release whose assets never went live, or a host-only broker release (`host_service_deploy`)
whose assets are not the active snapshot when the running broker started before the job was
created (`broker_started_at`, so no broker install took effect after it). Both are bounded to a release whose effects
started and to an idle queue; they never rebuild, restore or roll back, so backend
recovery and a checkout the caller does not own stay with the local operator. Another
session's release can be reconciled by any administrator only with that call's bounded
host-authorization lease (its approval in the app); the broker then leaves a blocker-board
note on the release's task naming the reconciling session and its reason.
`scheduler.session_reconcile` is `off` (operator-only), `own` (default) or `confirm`,
which demands the lease for the caller's own release too.

While the queue is held, every queued job's `waiting_reason` names the holding release
(job, task, owning session) and the reconcile call; the reason is dropped once the hold
clears. `finish` and `check` replies, and `status` of a queued job (whose `next` then says it
cannot start, and whose `detail=phases` row shows the reason), carry the same detail as
`queue_held_by`; reconcile refusals name the holding or newer release and the next step; and
`maintenance` `status` returns it as `held_by` with `serving`: whether that release's
images are the ones running now (the adopt check, read-only). A hot UI release interrupted in `checking_ui` is adoptable too when its asset
snapshot is the active one and its changed files are served as recorded. `serving: true` means
`adopt`; for a hot UI or host-only release with `serving: false`, `mark_not_installed`. The Builds
page gets the same block as `queue_hold` in `v3_build_dashboard` (plus `hot` and the count
of `waiting` jobs, and each queued job's `waiting_reason`), and its reconcile button calls
`v3_build_reconcile` `{job_id, reconcile, reason, request_id}`, which applies the same
bounds as `build_work` `reconcile`.

### Uncertain release check

A release that ends uncertain is never a quiet blocker. Once a minute while one holds the
queue (started from the broker's minute loop on its own thread, `Broker.uncertain_watch_start`,
since a health probe can wait 90 s on an unhealthy container; skipped while a release runs, since
probes would read a half-switched state, but not for a running check), the broker runs the checks the
reconcile actions already run and decides from what they prove:

- **adopt** — this build is served and healthy (`_runtime_release_matches`: candidate digest
  equals `inputs_sha256`; for a hot release its asset snapshot is the active one, both app
  containers are healthy on the recorded images and the changed files are served as
  recorded; for a build release the new images run healthy with the rollback containers
  stopped, and one that stopped in `checking_ui` also needs its own asset snapshot active, the
  changed files served and both engines on this release), and its checkout promotion would complete (`Runner.promotion_preview`, the
  promotion's own checks without writing, on the inputs adopt would use).
- **not_installed** — the release before it is served and healthy: the active asset snapshot
  is exactly this job's `asset_previous` and that job's record exists, both containers are
  healthy on the recorded images, every changed file is served as the active snapshot holds
  it (`verify_ui`), and the checkout does not already hold this release's files. A
  host-only broker release also needs the running broker to have started before the job was
  created, as `not-installed` does. A build release (`build_deploy`) never gets this
  decision: there is no not-installed path for it (container replacement failures are
  restored automatically by `_auto_restore`, and so is one cut off before its last tests
  passed, "Live before the last tests").
- **hold** — anything else: neither matches, both match, the app is unhealthy, the
  predecessor's record is missing, a probe raises, the promotion would conflict, a newer
  uncertain release exists, or it ended inside a merged build. Nothing is guessed. A release that
  stopped in a phase with no comparison says so (`evidence.not_compared`), apart from one compared
  and found different.

While maintenance is drained, adopt and not-installed are refused with the draining task's name:
the restart would cut the promotion short. An install waits only for running jobs, never for an
uncertain release, and always resumes, so repeat the call when the drain ends.

Why it only records today: `docs/switched-off-build-features.md`, "Automatic settling of uncertain releases".

`scheduler.uncertain_auto_resolve` (read live from the installed settings at each check,
like the merge settings) is one of:

- `off`: no check; alerts only.
- `observe` (default): records "would adopt" / "would mark not installed" and changes nothing.
- `on`: also carries out adopt or not-installed through the operator's own paths
  (`_adopt_verified_release(strict=True)`, `_mark_not_installed`). With strict, a promotion
  conflict raises and keeps the hold instead of accepting the release as the queue base.
- `on_conflict_adopt`: as `on`, and when this build is served and healthy (not mixed) and the
  only obstacle is a checkout promotion conflict (`evidence.conflict_only`), it adopts the
  release as the queue base exactly as the operator path does (non-strict): the conflicting
  paths stay on the receipt as `unpromoted_paths` and the owner's note lists every one to
  merge by hand. Never for an unhealthy, mixed or unproven state.

Before acting, the broker compares again under its lock with fresh probes and acts only when
that proves the same decision (the record keeps the fresh evidence, and the earlier unlocked
one as `evidence_unlocked`). It never decides or acts while the broker is stopping, while
`coordination/maintenance.json` says drained (an install draining or installing, or a
revert), or while a `lifecycle.py trial|install|rollback` process runs (the host helper's
request records are root-only, so the process list is what the broker can see).
Not-installed also waits for a minute with no running check, as the operator command does.

Each decision is appended to the job receipt as `uncertain_auto` (time, mode, decision,
`would`, `needs_mode`: the least acting mode that would act on it, why, and the evidence:
candidate and recorded digests, active and previous asset snapshot, health per container,
served-file and promotion results, and `acted` with its `action` in an acting mode). An
unchanged decision (same mode, decision, why, evidence and act outcome) only bumps
`checks`/`checked_at`; three identical failed acts set `act_paused` and stop acting on that
job until its decision or evidence changes, said once in the record and the owner's note.
A changed decision posts a board note to the release's task (at most one per 10 minutes per
job; an act's outcome is always noted) saying what was decided and the command that clears
the hold. A release cleared this way also carries `uncertain_auto_resolved` and a reason
starting "automatic uncertain check:", and the tasks with queued work get the usual
hold-cleared note.

Alerts: once a hold has lasted `scheduler.uncertain_alert_minutes` (default 5), the broker
posts a board note to the holding release's task and to every task with queued work. Every
`scheduler.uncertain_alert_repeat_minutes` (default 30) while it lasts it notes the holding
task again, and once any task that queued work since (`uncertain_alerts.told` keeps who heard),
naming
the release, its operation, task and owning session, how many builds wait, what the check
found and the exact clearing command (`buildctl.py adopt JOB` / `not-installed JOB`, or
`build_work action=reconcile`). The receipt keeps `uncertain_alerts` (`first_at`, `last_at`,
`count`, `told`), so a broker restart neither repeats an alert early nor forgets one. For the
administrator, the same hold opens a Steward incident `uncertain_hold` (waiting on the
user) on the Builds page Steward card until it clears.

`buildctl.py uncertain-check [JOB]` prints the decision the check would take, read-only
(local operator or administrator; request `v3_build_uncertain_check`). Without `JOB` it
checks every release holding the queue; with a job id or unique prefix it also checks a
release that no longer holds anything (adopted, or older than a completed release): its
`decision` is then `none` with why, and `if_held` gives what the comparison finds now.

An orphaned task of an in-app chat gets a board note. When nobody answers, housekeeping frees its claims
(`Scheduler.release_orphan_claims`): 5 minutes after delivery those another task waits for; all of them at once when
the chat is deleted or archived, or after 15 minutes when it is stopped or inactive. Never while a job is active or an
approval card is open. Any other orphaned task keeps its claims until "Stale tasks" below frees them (mode `on`),
or its owner or an administrator
runs `take_over` (any time, no stall wait; the reply carries `warning` when the
task had a heartbeat in the last two minutes) or `abandon`. A waiting task's `reservations` row lists `blocked_by` (holder task,
session, state, `idle_seconds`, `clear_with`) so whoever looks can clear it. A
claim row with no work record can never resume and is freed at once. The retired
`scheduler.orphan_release_seconds` is still accepted in installed configs and ignored (the stale-task policy has a
current key of the same name).
A closed task never keeps queued requests, so it cannot block other writers.

A heartbeat that changes nothing but the time (the state stays as it is) keeps the ownership row's CAS `revision`, as
`touch` does (#404); every real change (claims, requests, owner, epoch, state, evidence) still advances it. So an
administrator's Builds page Take over, which fences on the revision its preview showed, goes through while the owner
keeps beating, and is refused when the task really changed after the preview, with the plain answer "This task
changed after you opened it ... Open its Controls again". Taking over from a live owner is allowed for administrators.

## Task registry trimming

The ownership registry (`coordination/ownership.sqlite`) and the work registry
(`coordination/items.json`) each refuse new tasks at 1,000 entries. Housekeeping
trims them hourly, or immediately once either holds `scheduler.registry_high_water`
entries (default 800). A task is forgotten, with its audit events, only when it holds no claim or queued request, its work item
is closed or abandoned with every job settled, and its source tree and job
artifact folders are already pruned; the recovery-pinned job's task always stays.
Ownership rows with no work item that never claimed anything go the same way.
The newest `scheduler.registry_keep_finished` finished tasks (default 200) stay
for history, and below the high-water mark a task must also be idle for
`scheduler.registry_retention_seconds` (default 604800, 7 days). Job receipts
in `build-jobs/*.json` are never removed by this trim. It reads the job records once per pass (`jobs_by_task`).
A task whose build audit still has an open question is not forgotten in that pass: the question closes by itself, with the
reason, and the task goes at a later trim (`docs/build-audit.md` 8.3).

## Stale tasks (#398)

A heartbeat only says that a process runs, so it cannot keep an abandoned task looking busy: once nobody has edited or
checked an open task for `stale_after_seconds`, none of its jobs is queued, running or unreconciled and it queues for no claims, its heartbeats are
refused (`Scheduler.idle_refusal`) and the sending loop ends. The task then lapses like one whose session is gone, with its
draft kept; `recover` (or `take_over`) counts as work and continues it; start its heartbeat again then. What the broker itself writes
(a release moving an open draft onto the new source, a suspend, the notices of a session that is gone) leaves the task's
`last_activity_at` as it was (`BROKER_FIELDS`), so the waits below count from real work.
A paused draft can be marked with `suspend`: the Builds page then shows it as Paused (`suspended` on its row). It is
deleted after `delete_after_seconds` without work like any other.

Every 10 minutes the leftover loop (`reconcile_leftovers`, `prune_stale_tasks`) looks at each ownership row
`waiting` or `orphaned` with no heartbeat for `stale_after_seconds` (leftover policy, default 1 day) and decides:

- no work item, an already abandoned item, a working copy that is gone, no edits, or edits already identical in the
  published checkout: **close** (row abandoned, work item abandoned when it was open or its release failed) and record why;
- a released task whose commit-and-release close-out failed or never finished: **close** when every file the release
  published (its `candidate.tar` and `changed_paths`) is in a commit on the checkout's branch made after the release
  started, with the released bytes (a deleted file: absent in such a commit; a later change to the file is fine, an
  identical older version does not count), recording the commits. A published path that differs is at risk only while
  the checkout holds it uncommitted (`git status --ignored --untracked-files=all`): when every such path is clean the
  released bytes were replaced by later commits, so the task closes, recording each path's last commit; otherwise it
  stays with its claims and names the paths. A released task whose files were pruned and that holds no claims closes. When the release's files were already pruned, its claims go after
  `orphan_release_seconds` without a session if `git status --ignored` shows nothing uncommitted in the folders they
  protect (a path claim's file; a module claim's folder: `module:backend:X` crates/modules/X, `module:crate:P` P,
  `module:asset:P` P, `module:ability:A` abilities/A, `module:general` src, `module:broker` build-service); a claim
  whose folder cannot be named keeps them all, and says so;
- unpublished edits idle for `delete_after_seconds` (7 days): **delete** the working copy and close the task (user decision
  12-26: nothing stays for ever and nothing is archived). One line in `coordination/deleted-tasks.jsonl` is all that
  stays: time, task, summary with its session, reason, number of files and the first 50 paths. A draft that cannot be read
  safely (a path outside the build allowlist, a symlink, no baseline) goes the same way, without its file list;
- otherwise, claims held with no heartbeat for `orphan_release_seconds` (1 day): **release the claims**, keep the draft.

Before closing, under the broker lock, the working copy's stat fingerprint must equal the one taken before it was
read; an edit in between makes the task wait for the next pass, and the close in that locked step refuses later edits.
A task kept with no end in sight (a reason other than keep, pinned, suspended, a job in flight or a wait still running)
becomes a leftover notice with status `kept` and its reason, on the Builds page and in `buildctl leftovers`.

Left alone: any queued, running, parked, needs-decision or uncertain job; a task suspended for less than
`delete_after_seconds`; a label in the policy's
`keep` list (or `keep: true` on the work item); the pinned recovery job; a closed task whose release ended any other
way; anything whose check fails. The owner's chat gets a passive note. Policy keys, all in
`coordination/leftover-notice-policy.json`: `stale_after_seconds` (required when the file exists), `mode`
(`report`, the default: decide and report only, or `on`), `orphan_release_seconds`, `delete_after_seconds`, `keep`.
Each pass writes `coordination/stale-task-report.json`; `buildctl leftovers` shows it (`stale_tasks`) with the
archives made by hand (`archived_tasks`, also on the dashboard answer). `buildctl archive-task TASK` saves one open (or
failed-release) task's draft as a verified archive and leaves the task as it is; nothing makes archives by itself.
`buildctl restore-task ID` opens a new task `<task>-rN` holding that patch when it still fits the current source, else it
opens none and names the saved patch (`patch_path`).

## Heartbeats and the ownership database's write-ahead log

A heartbeat only renews a task's liveness, so it writes no `coordination/scheduler-requests/`
intent and completion records: the ownership store's own receipt returns the first result for
a retried request with the same fence, and its revision and epoch check still refuses a stale
pair. Every other ownership action keeps its records. (Until 12-21 each heartbeat made about
seven disk syncs under the broker lock and held it up to 35 s.)

Each housekeeping pass renews the lease of every running or queued job's task in one transaction
(`Ownership.touch_many`) committed with `synchronous=NORMAL`, like a same-state heartbeat (12-21 group J:
one FULL-sync transaction per job held the broker lock 2-3.5 s in start passes under compile load).

Guarded requests (finish, apply) and listings run only the light housekeeping pass: leases, lapsed owners,
settled and contested orphan claims. The rest (registry trim, wait-cycle log, retention, board, queued patch
fits) runs at most once per `scheduler.housekeeping_full_seconds` (integer 10–600, default 30) and always on
the 60 s tick.

`ownership.sqlite` runs in write-ahead-log mode (set on the broker's first open of an older
rollback-journal file; it stays set in the file). A heartbeat that leaves the task's state as
it is commits with `synchronous=NORMAL`, an append with no disk sync, so a power cut can lose
only the last renewals, which the next heartbeat restores. Claims, releases, installs and a
heartbeat that changes the state (an orphaned task revived) commit with `synchronous=FULL`.
Each transaction opens its own connection, so the level never carries over. One further connection stays
open and idle until a clean stop (12-24, #563): without it the last close wrote the log back and deleted it after
every transaction, four disk syncs per heartbeat under the broker lock. SQLite writes the log back about every 1,000 pages
and reuses the file once no reader is in the way; one grown past 16 MB shrinks then (`journal_size_limit`); after a crash the log is applied at the next open. A copy of the
database must use SQLite's backup API, or take `ownership.sqlite` together with its `-wal` and
`-shm` files.

Job file saves (`Broker._save`, `_job_snapshot`, `_write_job`): a save serializes the job (a state change holds
the broker lock, so this is a whole state) and takes the next number of one write order; it writes and fsyncs
its temporary file with no lock held, then renames it over the job file only if no later snapshot is there
already (`_SAVE_ORDER_LOCK`, a rename, microseconds). State saves (phase, status, results) also fsync the
directory and finish before their reply. Progress-only saves (`_resource_progress`: admission details,
resource and test progress) take the broker lock just for the snapshot (milliseconds), write after
releasing it, and run at most once per `Broker.PROGRESS_SAVE_SECONDS` (5) per job and never for a final
job; skipped progress goes out with the job's next save. A state save never waits on a progress save's
disk sync, and an older snapshot can never replace a newer file. The stall check, the Builds page and
`buildctl` read jobs from memory, so a coalesced file never makes a live job look stalled (12-21: progress
saves, two fsyncs each under the lock, held it up to 20.8 s while compiles loaded the disk).

Check-cache pruning (`prune_check_caches`, on the broker tick) runs in full only while no job is queued, running or
waiting for a decision and no compiler runs. Otherwise it removes only the `checks/` and `execution/` folders of ended
jobs, at most two a pass, and leaves an `execution/` folder that still holds output a build may reuse (`output/target`,
`output/artifacts`, `verified.json`) to the releases' own trimming. It takes the `execution-targets` lock for each
`execution/` folder and skips the folder while a release holds it, because a starting release reads the source of ended
executions. A pass during builds ends after two sizing timeouts; those folders are tried last from then on. An ended job is a completed or cancelled one, or a
failed or stale one after `scheduler.failed_scratch_retention_seconds` (1 day). It used to wait for an empty queue, and
a queue that never emptied stopped it for 22 hours (12-25).

A replaced page release (`ui-assets/releases`) is deleted `scheduler.page_release_keep_seconds` (1 day) after the release that
replaced it finished: a tool call waiting for approval, at most a day, still runs from the release it was made on.

It holds the broker lock only for its idle check and
for each folder's last step: under the lock it rechecks that no job started since a full pass began and that the folder was not
written since it was listed, records its intent and renames the folder to a hidden trash name; listing, walking,
sizing and deleting the renamed folder run without the lock (12-21 group L: up to 4.7 s per tick under the lock). The recheck
also compares the owning task and job records with the state that made the folder eligible (a reopen or an apply
since the listing keeps it), and each run first removes `.NAME.pruning-ID` folders a stopped run left renamed.

## Broker record retention

Why it is off and what was measured: `docs/switched-off-build-features.md`, "Trimming old broker records".

`scheduler.retention_days` (default `0`, off; otherwise 7–365) trims old records of finished tasks:
ownership receipts and events in `coordination/ownership.sqlite` and request records in
`coordination/scheduler-requests/`. Kept always: every record of a task that is not complete or
abandoned, of a task tied to a job receipt that is uncertain, failed, interrupted or
needs_decision, every pending request record and its task, every record younger than the
setting, and anything whose task or age cannot be read. Job receipts (`build-jobs/*.json`) are
never touched. Housekeeping starts at most one run a day on its own thread, outside the broker
lock; it deletes in SQLite transactions of 2,000 rows and unlinks 1,000 files per batch, so a
stop between batches leaves a consistent state and the next run continues. The first run first
writes a SQLite backup of the database and an archive of the request files it removes to
`coordination/retention-backup/<date>/`; backups older than 14 days go with later runs, and each
run's counts land in `retention-backup/last-run.json`. A read-only dry run prints the counts per
category on the live data: `WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json
python3 -B build-service/retention.py --days 14`.

`abandon` accepts an open task or such a failed closed task and, in the same
call, drops every claim and queued request (ownership `abandoned`). It reports
`released_scopes` and `cleared_requests`. A task with a live job is refused or,
for an open task's running check, cleaned up by housekeeping once that job ends.

On a completed release whose closeout failed (see above), `abandon` reruns the closeout first.
If the closeout still fails, the owner's `abandon` only reports the reason. An
administrator's `abandon` with a `reason` then drops the claims anyway and
records `closeout_waived` (administrator, reason, last closeout result) on the
task; use it only when the closeout cannot succeed, for example when the
release's artifact folder was pruned, and name the commit that holds the
released files in the reason.

Closeout re-verifies every release dependency against live source (`Scheduler.verified`,
`dependency_moves` in `scheduler.py`), unless an earlier try already committed the release's exact files (above). A `docs/` path that a later completed broker release
(`host_service_deploy`) changed is excused, also when this release changed the same doc (seen
12-16: both changed `docs/build-audit.md`): such a release changes only broker files and docs,
and the released bytes are already built, so a doc cannot alter what this release built. Any other moved path still refuses with "Release dependency
changed; revalidate a current generation", followed by the moved paths, the owner's next step
(`abandon` on the task retries the closeout) and the administrator fallback above.

Blockers in conflict errors, `reservations` rows and `takeover_preview` carry
`session`: the owning session's name from `session=<name>` in the task summary
provenance (for example `[origin=claude; session=Broker updates]`), or null.

## Concurrent preparation and settled-component indexing

These features are opt-in protected installation policy. Source defaults keep
`ui_file_reservations`, `component_indexing` and `concurrent_ui_preparation`
false, with `max_ui_preparations=1`. Concurrent preparation requires enforced
scheduling and measured component indexing. Enable at most two UI preparations.
Existing held module claims remain exclusive against new file claims; no legacy
parallel-UI flag bypasses enforcement. File reservations cover normalized paths,
with subtree reservations, compiler-attested overlaps and same-file conflicts
remaining conservative. A rename reserves its old and new paths.

The host prepares immutable candidates and private indexes outside publication.
Preparation captures the published base, ownership generation/epoch, source,
metadata dependencies, protected parser recipe, runtime identity and test recipe.
Unchanged hashes reuse parser output and completed matching reviews. Source,
configuration, dependency and descriptor changes invalidate only matching
bindings. Artifact sealing precedes final descriptor-dependent review binding.

Publication admits one exact candidate at a time, with the same coordinator for
UI and full backend releases. Stale bases/runtime bindings cause preparation
outside the lock. From the third attempt on the other releases let that job publish first (`UIPublication.turn`), so it
is not overtaken again; after ten attempts (`MAX_ATTEMPTS`) it stops in `waiting_publication_base` for a decision. Passed page
tests whose inputs did not change are not run again. Until 2027-01-02 it stopped after three (#938).
A running release that another release's same-line change will make fail is told so at once, as a queued one is
(`_check_queued_releases`, #761); reopened and rebased, it uses its finished compile again when no compiled file changed.
The winning snapshot is installed on the asset filesystem only after durable
intent. Activation, served-byte/health checks and checked promotion are serialized.
Full backend releases incorporate intervening compatible UI changes; compiled
inputs or Rust fixture changes invalidate backend evidence. Eligible UI jobs
retain application images and processes.

Frontend dependency policy is versioned in protected `ui_policy.py`. Unknown
imports/dynamic loading conservatively select all frontend fixtures. The protected
`scheduler.ui_test_image` must be an immutable `sha256:` image ID when tests are
selected. `ui-test.Dockerfile` is the reviewed ancillary test-runtime recipe;
its browser image and Playwright package versions agree. Provision it through operator `build_work` action `prepare_ui_test_runtime`,
with the owning broker `task_id` and stable `request_id`, during a task-owned idle
drain. The fixed protected recipe runs in the existing measured packaging lane
with a 4,026,531,840-byte memory cap, zero swap and retained peak/OOM evidence.
The durable check receipt returns its immutable image ID and recipe hash; no
application image is built or deployed. The operator receipt also retains the
image through a fixed, networkless, read-only sleep holder with no application
mounts, a 32 MiB memory cap, zero swap, 0.01 CPU and eight PIDs. It runs no
browser or tests. At most two runtime versions are retained; reconcile and retire
an unused predecessor before provisioning a third. A running holder survives the host guard's stopped-container
and unused-image pruning; a tag or stopped holder does not. Reconcile that exact job after a client
timeout, and retry only the identical request to retrieve its receipt. Configure
the verified image through supported lifecycle reconfiguration. Fixtures run
read-only with no external network, application data, credentials or Docker
socket; profiles and local fixture servers live only in their container. Node
uses experimental VM modules and test concurrency one. One measured browser
worker admits globally; index scans have measured independent admission. Tests
are reused only when their inputs, test image and verification recipe match;
within one job the binding also includes runtime images, and across releases a
fully resolved fixture reuses its record whatever runtime images ship (see
Cross-release UI fixture reuse). A selection manifest alone never reports tests passed.

### Recovery and compensating rollback

Operator `build_work` recovery actions require exact `task_id`, `job_id`, and a
stable `request_id`. `discard_prepared_release` reconciles an uncertain intent
only when the predecessor pointer, runtime identities and checkout prove no
publication effects remain. It retains candidate/index material. For an activated
UI-only failure, `complete_activated_release` finishes a page release that is already live (health check and checkout
promotion, no second activation), and `restore_failed_ui` restores its verified predecessor only if
the failed release is still current. It reconciles partial source promotion and
supports exact retry. Newer active pointers or changed runtime bindings refuse
recovery; they must not be overwritten. Revocation and ownership remain enforced.

For an interrupted version-1 backend build/deploy whose original API and loop
containers have already been restored, operator action
`restore_backend_predecessor` reconciles that exact failed release. Both
container IDs, immutable image IDs, Config and HostConfig must equal the private
pre-effect capture, and both consumers must be healthy. Restored process IDs may
initially differ; durable recovery intent pins their current generations for
subsequent exact-request retries. The checkout must still match the predecessor,
and only the failed asset pointer or its verified predecessor is eligible.
Recovery restores the paired source/index pointer, retains the failed candidate
and build evidence, and records a reconciled failed release. It does not adopt
the candidate or replay container replacement. Revocation, task ownership,
maintenance drains, newer-release fences and the shared lifecycle lease still
apply. Use the original task ID, job ID and one stable recovery request ID.
When only the new API container failed to get its port, `recover_backend_api_bind`
recreates it from the release's own image and completes that release.

When the captured predecessor was restored but cannot become healthy because of
a fault it shares with the candidate (for example stored data both releases
reject), `accept_unhealthy_predecessor` settles the job as a reconciled failed
release with `predecessor_unhealthy`, so the queue can admit the repairing
release. It may follow that job's unfinished `restore_captured_backend` request.
It applies every identity, configuration, pointer, checkout and ownership check
above except consumer health and process generation, and performs no container
effects. While consumers stay unhealthy, a host-only (`host_service_deploy`)
release also ends uncertain at its health check; `complete_unhealthy_host_release`
completes that exact activated release (active pointer, verified publication,
checkout promotion, consumer identities) without consumer health, marking it
`consumers_unhealthy`. It replaces no container.

To undo an older successful UI release, begin a fresh empty isolated task and
request `ui_rollback_preview` with its `task_id` and the original
`release_job_id`. The host returns a checked-patch draft plus its exact source
binding, using the receipt-bound publication predecessor. Apply it through normal
`v3_source_apply`, acquire normal claims, review, test, publish, commit and accept.
The preview performs no source or runtime mutation. Binary/oversized patches are
rejected. Later independent changes survive; divergent same-file changes produce
an explicit conflict. There is no automatic hunk merge or historical pointer
switch.

Install exact reviewed broker bytes only during a task-owned idle drain with an
empty queue, through lifecycle installation. Publish source using the classifier's
supported lane; parser, policy and new protected modules do not automatically
qualify for host-only publication. Enable concurrency only after isolated and
live acceptance. Setting `max_ui_preparations=1` (live) restores serial preparation
without dropping claims, evidence or recovery state. Commit receipt-bound promoted
paths with fresh checkout/index checks, preserving unrelated staged work; do not
push without separate authorization.

### Bounded RAM packaging

Protected scheduler settings `package_ram_bytes` and `package_tmpfs_bytes` are
opt-in and default to zero. Nonzero byte budgets must align to the host memory
page size so Docker and kernel limit readback agree exactly. They select the total packaging-container ceiling
(up to 10,000,000,000 bytes) and its disposable `/var/lib/buildkit` tmpfs (up to
8,000,000,000 bytes, with at least 1 GiB left for process overhead). Enforced
scheduling and at least 15 percent host reserve are mandatory. Reserve the full
ceiling despite earlier small measured peaks; other phases belonging to the
same task wait until packaging finishes. Kernel memory.max covers BuildKit,
its descendants, cache and tmpfs together, with swap disabled. A separate recipe
profile prevents RAM and disk measurements from polluting each other.

The mount is verified before any build workload. Scratch exhaustion or OOM
fails the job without automatic disk fallback or publication retry. Normal
exact-container cleanup removes the tmpfs. Source snapshots, tested outputs,
release receipts, imported images and rollback material remain durable. Adopt
through idle protected lifecycle installation/reconfiguration; changing a live
container is unsupported. Compare the same frozen recipe and inputs before
claiming a speedup; disk import/export and network transfers still remain.

### Protected compiler limits and live growth

New enforced jobs pin the protected compiler_memory_default_bytes (default 12 GiB).
compiler_memory_min_bytes and compiler_memory_max_bytes bound operator overrides
through the existing compiler_memory_cap finish/check argument. All values use
bytes and must be memory-page aligned; the absolute supported range is 1–16 GiB.
Already durable jobs retain their recorded ceiling, including legacy uncapped
and 3.75 GiB jobs. Compiler admission reserves the largest of the last 12 measured peaks
plus `release_priority.compiler_margin_percent` (20), never more than the ceiling; with fewer
than 5 peaks, or a margin of 0, it reserves the full ceiling. The kernel limit stays the ceiling.

Live growth is off by default (`scheduler.allow_live_memory_increase`, false; it needs enforce mode
and a host reserve of at least 15%). Operator build_work action increase_memory requires job_id, phase_id,
expected_revision, memory_bytes and request_id. It only increases an active
capped compiler; it never shrinks a running process or changes RAM packaging
scratch. The host validates live authority and source epoch, reserves complete
growth, records intent, and requests the protected helper's exact Docker update.
The helper validates current policy, identity, zero swap, authorization deadline,
host headroom and aggregate ancestor capacity, then confirms kernel memory.max.
Receipts and final compiler evidence retain the requested/observed limits,
growth history, peak RAM and OOM counters. OOM fails; it does not retry a build.

Insufficient growth headroom returns waiting_headroom while compilation retains
its old ceiling. An identical request returns its original result; after capacity
changes use a new request ID with the current phase revision. Uncertain responses
retain the larger reservation and block admission until exact kernel evidence
or stopped-phase cleanup reconciles the outcome. Restart never replays a resize
or thaws an unknown phase. Existing pause/resume/reconcile controls still apply.
Per-phase growth history is bounded; source permissions never expand.

The root lifecycle resource-policy command accepts --config, --candidate-config
and --task-id, plus optional --dry-run. The candidate must already be protected,
root-owned JSON. Only the four memory fields, `cpu_budget_millis` and `cpu_priority` may differ. It persists installation
intent, atomically updates protected JSON, and reloads broker/helper policy with
matching digests without restarting the broker or application. An uncertain
adoption leaves an explicit reconciliation receipt; retry the same desired policy.
New defaults affect new jobs; existing ceilings are never silently decreased.
`buildctl settings --set` changes the same fields, and most other scheduler settings, live ("Live settings");
only settings it reports as needing a restart, and topology changes, retain idle lifecycle reconfiguration.

For bounded operator acceptance, build_work check with check=resource_probe
uses a fixed rustc --version plus 30-second idle command in an attributable
compiler container. It mounts an empty private source directory, no application
state, and has no network. It uses broker ownership rather than engine claims,
normal full-ceiling admission and the same kernel/cleanup evidence. It builds
or deploys no application artifact. New controls use the operator channel;
native application tool schemas are unchanged.

### Standalone Rust feature checks

Use standalone checks to catch feature-specific imports and cfg errors before a
full optimized build. The canonical decision rule and agent workflow are in
[Codebase Admin: Early Rust feature checks](../abilities/Administrator/codebase_admin/skills/codebase_admin.skill.md#early-rust-feature-checks).

| feature_profile | Fixed compile recipe |
| --- | --- |
| omitted or default | cargo check --locked --offline --tests |
| live | cargo check --locked --offline --tests --no-default-features --features live-context |
| core | cargo check --locked --offline -p webagent-v3 --bin webagent-v3 --no-default-features --features linked-context,stable-abilities |
| stable | cargo check --locked --offline --workspace --no-default-features --features webagent-v3/live-context,webagent-v3/stable-abilities |
| light | cargo build --locked --offline --workspace --no-default-features --features webagent-v3/live-context,webagent-v3/dev-boundaries |

The default profile preserves existing workspace defaults. Nondefault profiles
apply only to check=check. core is the release's core-features compile (no
administrator or local worker): run it when a change uses an optional crate, so an
unguarded import fails here instead of in the release. stable type-checks what `rebuild --mode stable`
compiles. light really builds the live development app with its own code unoptimised (Cargo's dev profile; libraries keep
level 2), to time that build: it is no part of a combined check and never release evidence. Other profile names and arbitrary Cargo flags are unsupported. Every nondefault profile
requires enforced resource admission.

From the v3 checkout on the server, replace the uppercase placeholders with the
owned task ID, its fresh input digest, and a unique stable request ID:

~~~sh
WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json \
python3 -B /home/ar/webagent-dev3/code/build-service/buildctl.py check TASK_ID \
  --expected INPUT_SHA256 --request-id LIVE_CHECK_ID \
  --feature-profile live --timeout 600
~~~

Run the companion check with --feature-profile default and a different request
ID against the same unchanged inputs. The operator broker API accepts the same
selection as feature_profile on build_work action=check. The in-app tools take
default, live and core; stable and light are for operators.

The selected profile is recorded in job status and check results and binds the
durable request signature. Reusing a request ID for another profile is rejected.
A queued/running receipt is not success: inspect its existing job until completed
with the expected profile and input digest. Reconcile uncertain calls before
retrying; edits or stale inputs require fresh affected checks.

Checks retain isolated source capture, ownership, input-integrity validation,
compiler ceilings and resource admission. They do not deploy, promote source or
start documentation/index maintenance. They supplement applicable tests and
optimized linked/live equivalence; release gates still apply.

### Named tests that do not exist

A check that names tests (`test_filter`, a `test:` part, `ui_tests`, `python_tests`) and a UI waiver look each name up in the
task's own draft before anything is queued (`executor.missing_tests`, called outside the broker lock). It reads source
files only, about half a second for all Rust files, and compiles nothing.

- **Refused:** a file that is not there, or a name no test can have. The reply starts with `Not in this task's source:` and
  gives up to 3 nearest real names for each. One wrong name in a list refuses the whole request: the run would leave it out unseen.
- **Only said in the reply's `note`:** a name that is not found but may be made while the tests run. For Rust that is a word
  found elsewhere in the code (a macro may use it); for a page test, a file with a computed test name, a name written with a code such as `\u2019`, or a shared test
  helper; for Python, a class with a parent from another file, a decorator or code that adds tests.
- A Rust filter counts as present when each of its words is part of a function, module, file or folder name. So a filter
  can pass this and still match no test; the run then fails as before.
- Not looked up: a check of the published source, `gate`, and a draft or test file that cannot be read.

### Speed hints and reused check results

A check request is answered from what the broker already knows (`scheduler.check_reactions`, live):

- **Reused result** (`reuse_passed`): when the task's newest finished check with the same source, kind, selection and options
  passed, its result is returned with `reused: true` and that job's id, and nothing runs. A check that carries `then_release`
  or `fmt_write`, a published-source probe, a dependency step and a failed or cancelled check always run. `intent`,
  `requests`, `part` and `decisions` sent with a check answered this way are not kept; the `note` says to send them with finish.
- **Speed hints** (`hints`): at most two sentences added to the reply's `note`: the same code already failed this check, a
  filter that names nothing but "tests" (`broad_test_filter`), Rust changed and the task has no finished compile yet, or the
  change touches `split_areas` or more separate module crates, page folders or abilities. The last two are shown once per
  task. A hint never changes, delays or refuses the check. The wording is in `host.py`; the user approves each change to it.
- **More time** (`more_time_percent`, `Runner.more_time`): a check, or a release's page test run, that reaches its time limit
  and printed something in the last `quiet_seconds` (180) goes on for that share of the limit, at most `more_time_times` (1) times
  per job ("Time limits"). The job keeps it in `more_time` (`seconds` in all, `times`). A silent run stops at its limit.
  A run on the sidekick is told the longest it could get, and this server ends it at its real limit by closing the connection,
  which stops the container there. Page tests that still went on there when their time was up end as out of time: they do not
  start over on this server and do not pause the sidekick. A silent run there still counts as a fault.

### Tests kept after a time-out

When a filtered test check (`check=test` with a filter, or a `test:` part of a combined check) runs out of time or is cut
off, the tests that passed are kept (`Executor.keep_tests`, `build-jobs/kept-tests/`, one week; the reason says how many). The next run with the same
filter on exactly the same inputs, recipe and broker (the key of the check's certificate) runs only the others, by exact name, and
says so in its log. The test build still runs. Each test program prints its name first (`ONE_TEST_PROGRAM`), so a pass counts only for the program it ran
in. A failed, ignored or unreadable result is never kept, and any changed file runs everything. After failing tests nothing is
kept. `check_reactions.reuse_passed` false turns it off. Full suites are not covered: they run every test program again.

A combined check that failed or ran out of time also keeps every part that passed (`verified_parts` in the job): the next check
of the same inputs reports those as `reused`. A cancelled or revoked check keeps no part.

### Affected tests

An unfiltered `check=test` runs only the test programs its change can affect (`scheduler.check_reactions.affected_tests`,
default `true`, live; `false` runs the full suite). A release, a merged build and the ahead-of-time checks always run
the full suite, so nothing is released for good untested. The whole workspace's test build, the documentation tests and the
core-features and live compile checks still run in the check. How the packages are found (`Executor.affected_packages`, from Cargo's
own metadata and the captured source):

- A changed `.rs` file or crate `Cargo.toml` under `crates/`, `src/` or `tests/`: its package and every package that depends on
  it, directly or not, through normal, development or build dependencies, or that names one of its programs.
- Any other file (docs, configuration, pages, abilities): its own package, every package whose source (whole-line comments left out)
  names the file or its top folder, every package that lists folders and knows where the source tree is, and everything that
  depends on those.
- The full suite runs when that cannot be shown: a shared build file (root `Cargo.toml`, `Cargo.lock`, root `build.rs`,
  `Dockerfile`, `.cargo/`), a file nothing names, unreadable metadata, unknown changed files.

On the 12-30 source (95 packages): a change in `engine` runs 24, in `storage` 53, in root `src/` 1; a documentation file adds up to about
60. The top-level package depends on nearly everything and is the longest test program, so it runs almost every time.

The job and the check result carry `affected_tests`: `scope` (`affected` or `full`), `packages`, `left_for_release`,
`file_readers` (which packages can read a changed other file) or the `reason` for a full run, and the log says it in one sentence.
Such a pass is release evidence of the compile route (`check_evidence.route: compile`, `affected_tests_only`), it is preferred
only after a full suite, never outweighs a failure of a wider run, does not lift a `merge_strike`, and is reused only
for the same source and the same changed files. The job that reuses it carries the first job's `affected_tests` (when that receipt
has none, it counts as `affected`). The release's record of passed test programs never learns from it.

### Combined checks

One request runs a change's checks as ONE job (planner-approved 12-21; measured on task root-split-p2a: 8 separate
check jobs in 99 minutes, each filtered test check rebuilding the test executables from scratch in 316-811 s to run
26-122 s of tests). `buildctl.py check TASK --expected SHA --request-id ID --part dependencies --part compile:default
--part compile:live --part compile:core --part compile:stable --part test:storage --part test:attachment` (`--part` implies `--check combined`),
or build_work `check` with `check=combined` and `parts=[...]`. Parts: `dependencies`, `compile:default`, `compile:live`,
`compile:core` (the release's core-features check: `-p webagent-v3 --bin webagent-v3 --no-default-features --features
linked-context,stable-abilities`, the root without server-bins), `compile:stable` (what `rebuild --mode stable` compiles: `--workspace
--no-default-features --features webagent-v3/live-context,webagent-v3/stable-abilities`, no `dev-boundaries`, type-checked without
the stable profile's optimization and thin LTO), `test:<filter>` (a bounded filter as `check=test` takes it), 1-16, each once. An unfiltered suite stays its own
`check=test` ("Affected tests"). Needs enforced resource admission; each compile
or test part gets the budget a single check of its kind gets (`check_compile_minutes`, or a shorter `timeout_seconds`, x parts, at most 3600 s).

Inside the job (`Executor.combined_check`): the dependency step once; ONE `cargo test --locked --offline --no-run`
(the build a filtered check uses: every test target of the workspace, so a test module no filter selects that does not
compile fails the check); every filter run against that build, one after another, with the same rerun-alone rule as
a filtered check; `compile:live`, then `compile:core`, then `compile:stable` beside the build on the sidekick when checks may use it
(`sidekick_compile_check`), each else here after it. `compile:default` is passed by the test build only when that build covers every target a default
compile check does (`test_build_covers_default`: the whole-workspace default-features build, never one narrowed by
package, feature or target); then it records `covered_by: "test build"` and `tests_compiled: true`. Otherwise it runs
its own `check_argv` command and `tests_compiled` says whether that command built test targets. While this server is busy the
test build and the filters run on the sidekick instead ("Filtered tests on the sidekick").

Each part keeps the certificate binding of the single check of its kind (task, profile, filter, executor hash), so a
part already passed on these inputs, by a single or a combined check, is skipped as `reused` (`reused_from`), and a
combined job whose parts are all reused compiles nothing. A failed part names itself; a failed test build marks the
test parts `not_run` (and a covered `compile:default` `failed`) while independent parts still finish, so one job
reports everything wrong at once. A failed combined check's log excerpt (at most 8,000 characters) leads with the
first `error[...]`/`error:` block (up to 2,000 characters) and a marker before the end of the log, each piece
masked on its own (`failure_log_excerpt`, 12-22), so a first compiler error far from the end stays visible. The receipt (`check_parts_result`, and `parts` in `check_result`) is a list in the
request's order of `{part, status: passed|failed|not_run|reused, seconds, reason?, failing_tests?, reused_from?,
covered_by?, tests_compiled? (compile parts), where? (sidekick|server; compile:live, compile:core, compile:stable always, compile:default and test parts only when the sidekick ran them), rerun_passed_alone?}`, plus
`combined_test_build {status, seconds, covers_default, where?}`; the log ends with one `Part <part>: <status> in <s> s` line
per part. `finish --if-checked` takes a combined check as compile-route evidence when a `compile:default` or
`compile:live` part passed (or was reused) with `tests_compiled: true`, and, for a combined check created since
`compile:core` existed (`core_part_required` on the check job), a `compile:core` part passed or was reused (12-21: AA1's
combined check passed and its release failed in the core-features check); older combined checks stay valid and the
release runs the core check itself either way. `compile:stable` is never required: no development release compiles that
feature set, so a break there cannot reach one; it is there to find the break before the next stable release does. `compile:live` and
`compile:core` leave `dev-boundaries` off as well; what `compile:stable` adds is the linked ability crates together with the
Administrator pack, the local worker and the helper binaries. Test parts are filtered, so never release evidence on their own. A newer queued combined check supersedes an older one only with the same parts.

### Checks of several sessions together

`scheduler.check_merge_max_members` (default 3, 1 to 6, read live; 1 is off). When a Rust check's turn comes after a
wait and no other check could start beside it (the `max_rust_checks` or `max_phases` places are full with it), it takes
the next waiting checks of other tasks along. A group job (`check_task: check_group`) lays the captured drafts over the
current source one after another (`_merge_candidate`, as merged releases do), builds once, and runs each check's own
test filters and compile parts on that build (`Executor.combined_check`). Nobody waits for a group to form.

- **Who joins**: filtered `check=test`, `check=check` and `check=combined`, one per task, in queue order, 16 parts in all,
  with the same compiler memory cap. Never: a full suite or a filter as broad as one, a `light` build, lints, page and Python checks, a
  published-source check, a check held by a pause or an install, one that already failed in a group. A draft that
  does not fit onto the others is left out for its own turn. A filtered test check that finds the sidekick free runs
  there alone at once.
- **Places**: every check in it stays `queued` at its own place, with `waiting_reason` "is being checked together with ...". Cancelling
  or superseding one stops only that one; the group stops when none is left. A stop (a release needs the memory, a
  broker install, a restart) gives all of them back to the queue and they may be grouped again. Stopped for a release, each gets
  that stop in its own `preemptions` and waits, like a check stopped alone, until the release switches or has ended.
- **Passed**: a check whose own parts all passed ends `completed`, after its draft and authority are compared as at the end of any check.
  Its record says with whom: `check_group {job_id, with, inputs_sha256, parts}`, `checked_together` in the result and
  "passed together with" in `reason`. `finish` takes it as check evidence (`check_evidence.passed_together_with`). It gets no
  certificate for its own inputs, and the release still runs its own full tests.
- **Failed**: a check whose parts passed still passes. A compile error ends one check only when it is certain: everything the failing
  crates are built from is the same in the shared source as in that one draft. Every other check whose parts did not
  pass runs alone at its own place (`check_alone`), a failed test always. `check_group_history` keeps why.
- **Numbers**: the group is its own kind of check in the usual times. A check that ended in it counts from the group's start;
  that is written with its final status, so its own time limit and `then_release` never see the group's longer run.

Tests: `tests/test_check_groups.py`, `tests/test_check_order.py`.

### Edited-waiter acquisition reconciliation

An edited task waiting for claims is rejected before a new acquisition commits.
Preserve its implementation and replan in a fresh task; acquisition never discards
unpublished source to refresh the task.

For a legacy reserve that committed ownership and then failed before refreshing
an edited, previously empty waiter, the authenticated local operator may use
build_work action reconcile_acquisition. Supply task_id, reserve_request containing
the exact original reserve JSON, expected_inputs_sha256 from the preserved task,
fresh expected_revision and expected_epoch, and a new stable request_id.
Save that entire request before dispatch and reuse it exactly after uncertainty.

Recovery requires the original pending request and committed receipt, matching
owner/epoch/generation/scopes, an unpublished open draft, no unsettled execution
or active reviews, and no refresh filesystem effects. It uses the normal audited
claim-release transition to release exactly that acquisition and advance its epoch,
then explicitly rejects replay of the obsolete reserve. It retains all source,
the sealed baseline, and original acquisition evidence. The returned proof binds
the preserved hashes and released scopes. A completed exact retry returns its
original result and never releases subsequent claims. Changed inputs, ownership
or partial refresh effects require separate reconciliation; this action neither
refreshes the old draft nor transfers edits into a fresh task.

### Task-aware Docker retention and disk admission

The installed docker_retention.py replaces host-wide container/image/builder
prune calls. The host guard keeps its 80 percent trigger and 70 percent best-effort
target, but deletes only a bounded batch of registered expired V3 artifacts.
Unknown/foreign images, shared builder caches and referenced images remain
untouched. Root-owned exact-image/phase records share a short
cleanup lock with registration and deletion; missing or inconsistent evidence
defers deletion. Job receipts retain queued, running, review-waiting and unresolved
work. Completed/cancelled jobs retain a minimum two-hour grace period. A failed job keeps its images for
`scheduler.cancelled_draft_keep_seconds` (8 days) and until its task is complete or abandoned. An image also
stays while its job's task is not complete. The broker forgets settled tasks after
registry_retention_seconds, so a task missing from the registry counts as complete.

The guard remembers the few fields it needs of finished job records in `docker-retention/receipts.json` (root only)
and reads a record again when its size, times or inode change; queued and running records are read in every run. The
file is only a cache: when it is missing, damaged or written by another version of the guard, every record is read
(#656: each run read about 1.8 GB).

A guard pass below 80 percent also removes images of finished tasks older than
disk_image_max_age_seconds (default 86400, one day; 0 turns it off), up to
disk_cleanup_batch a pass, with the same checks. It also runs during builds: a build
reuses only its own images, those of the failed release it retries, or those of a
container, and all of these stay. A build that needs the cleanup lock waits for it
up to two minutes (`resource_request`).

Rollback retention runs on every guard pass, whatever the disk usage. Each
deploy leaves stopped `-pre-build-`/`-failed-build-` containers and a
`rollback/administrator/<job>/` image archive. The stopped containers are the
rollback; an archive only covers loss of Docker's image store. The guard keeps the
containers of the newest rollback_keep_releases jobs (by finish time; a job without a
receipt counts as newest) and the newest rollback_keep_archives archives by the time of
their image export, the rule the build service copies them by (#652: two different rules
made it copy and delete the same old 2 GB archive every 15 minutes; the copy keeps to
60 MB/s and writes each 4 MB to the disk before the next, about 35 seconds for 2 GB, in
the supervisor process, where no release waits for it, #582; before each pass it deletes
the `.archive-<32 hex digits>` files a killed copy or a power cut left behind),
and removes the rest once their job is completed, cancelled or failed and past the
grace period, up to 24 jobs of each a pass. It then removes each removed
container's image if the image carries only canonical V3 job tags, no container
uses it, no unfinished job names it and no build is queued or running. An archive
folder holding anything besides its three known files is kept.

Config: scheduler-defaults.json -> task_aware_cleanup, disk_min_free_bytes,
disk_grace_seconds, disk_cleanup_batch, disk_image_max_age_seconds,
rollback_keep_releases, rollback_keep_archives, merged with protected installation JSON.
Disk admission preserves 8 GiB free plus outstanding phase reservations. Cold
compiler/package floors are 6/8 GiB; other phases reserve 1 GiB. Recipe-bound
measured output footprints may raise these estimates. Resource waits identify
disk capacity and resume through existing cancellable admission, without
duplicating builds. Root helper failure is not permission to bypass admission.

Run the installed guard without --apply for a preview; --force only bypasses
the disk-pressure trigger, never retention or age checks. --apply deletes exact
eligible IDs without force. Last cleanup results remain in protected metadata.
No shared Docker cache pruning is supported. Installation uses the normal idle
broker lifecycle; the host timer remains enabled and runs the protected version.
The drop-in `/etc/systemd/system/docker-disk-guard.timer.d/calendar.conf` adds
`OnCalendar=*:0/15` to the host timer, so it fires on a fixed 15-minute calendar and
not only on its relative `OnBootSec`/`OnUnitActiveSec` triggers: after the 2026-12-07
reboot the relative-only timer showed "elapsed" with no next run and skipped
retention for 10 days.


Cleanup defaults disabled for staged rollout. The dispatcher defers until the
protected task_aware_cleanup flag is enabled through supported idle scheduler
reconfiguration. Preview the installed docker_retention.py directly without
--apply before enabling. --acceptance-probe uses two tiny disposable Docker
imports and isolated synthetic job/ownership/retention records; only that private
fixture clock advances. It proves expired deletion and queued-image retention,
then removes its own images through the same eligibility checks. Real release
metadata and application containers are not changed.


### Steward event log

The broker keeps an append-only log of coordination events for the broker steward
(`docs/broker-steward.md`) in `coordination/events.sqlite` (service account, mode 0600, WAL).
Each row holds the time, kind, task label, owning session name and id, job, and a JSON
detail of at most 16 KB (a longer one keeps a bounded head). Rows older than 30 days are
deleted hourly. The code lives in `ownership.py` (`EventLog`, `job_events`), not a new
module, because a broker install runs the previously installed installer, which copies only
the modules it already lists. A failure to write the log never fails the operation that
logged it; if the file cannot be opened at start the broker runs without it.

Writers:

- Jobs: `Broker._save` compares each saved job with the status, phase, waiting reason and
  revocation it last logged (seeded at start, so a restart logs only what recovery changes):
  `job_created`, `job_queued` (with `waiting_reason`), `stage_start`, `stage_end`,
  `job_terminal`, `job_status` (parked, needs_decision) and `job_revoked`.
- Claims: the scheduler wraps the claim store's acquire and release calls:
  `claim_requested`, `claim_granted`, `claim_waited` (each holder's task, session and
  scopes) and `claim_released`.
- Board: every note the broker posts or removes through `BoardClient` (`note_posted`,
  `note_cleared`). Notes posted straight to the board service while the broker is down are
  not logged.
- Wait cycles: housekeeping logs `wait_cycle` when a queued task's cycle appears or changes.
- `maintenance_drain`, `maintenance_resume`, and `broker_restart` at start.
- Root-run scripts never open the SQLite file (a root-owned journal would lock the broker
  out). The installer (`lifecycle.py`: `install_requested`, `install_refused` naming every
  holder, `install_merged`, `install_done`), `docker_retention.py` and `artifact_prune.py`
  (`timer_heartbeat`) each write one JSON file into `coordination/events-spool/`, which the
  broker creates; the writer opens each folder without following links and gives the file
  the folder's owner. The broker records and deletes the files each minute, beside
  `stall_watch`. Install events start with the install after the one that ships them,
  because `broker_install` runs the previously installed `lifecycle.py`.
- The app: the broker accepts `steward_event` from any app caller (kinds
  `approval_opened`, `approval_decided`, `turn_needs_input`, `provider_error_stop`; detail
  at most 4 KB). It names the caller's session from its trusted identity and attaches its
  open task; turn and provider-error events from a session that owns no open task are
  dropped.

Reading: `broker_events` (administrators only; `since`, `kind`, `task_id`, `job_id`,
`session_id`, `limit` 1-200 default 50, `offset`) returns newest-first `events`,
`next_offset`, `has_more` and `retention_days`. Both requests work while the broker is
drained. In the app the `broker_events` tool of the `broker_steward` ability calls it; `buildctl`
has no command for it. Not logged yet: keepalive-type units other than the two cleanup timers, and the supply-chain scan timer.

### Steward detector and incidents

`Broker.steward_detect` checks the steward rules once a minute (after the spool ingest in
`steward_tick`) and after each recorded app `steward_event`, never under the broker lock
for longer than copying the open jobs and live tasks. The rules (`ownership.detect`) read
queued, running and revoked jobs plus the last two days of events (seven for timer
heartbeats). Thresholds are the scheduler JSON `steward` section
(`scheduler-defaults.json`; an installation may override single keys, each bounded in
`config.STEWARD_LIMITS`).
The rules, their thresholds and which of them start the Steward agent: `docs/broker-steward.md` sections 2 and 4.

Incidents live in the same
`events.sqlite` (`incidents` table), keyed by rule plus task (or timer, or session for an
approval without a task): a finding for an open key updates it, one for a key closed within
`reopen_window_seconds` (86400) reopens it and counts a repeat, otherwise a new incident
opens; an open incident with no finding closes. `steward_dismiss` (administrators only;
`incident_ids`, 1-100) takes open incidents off the open list and the Builds page: a dismissed
one closes when its finding ends and shows again if a later occurrence of its key begins. A job
that ended `stale` is finished, so a revoked one is not an incident. Closed incidents are deleted with the
events after 30 days. `max_runs` limits the Steward agent's runs at once.

Requests (administrators only, both work while drained): `broker_incidents` (`state`
open, closed or all, `since`, `limit` 1-100, `offset`, optional `rule` and `task_id`
filters) returns `incidents` and a `summary` (`open`, `longest_wait_seconds`, `runs_active`,
`waiting_on_user`, `repeats_by_rule`); a closed or all page also returns `history`, one row
per rule over the same filters (`incidents`, `repeats`, `time_lost_seconds`,
`with_fix_task`), most time lost first. Each incident carries `waited_seconds` (its current
occurrence) and `time_lost_seconds` (every occurrence, kept in the `lost_seconds` column as
it closes), plus `fix_task`, `fix_task_state` and `fix_commit` (the commit of the fix task's
latest completed release). `steward_action` (`incident_id`, `action` `note_owner`, `record`,
`resubmit_check`, `kick_queue` or `link_fix`, `reason` 1-500, optional `target_task_id`)
records what the steward did on the incident and logs a `steward_action` event; `note_owner`
also posts a board note on the incident's task (or the target task). `link_fix` ties the
incident to the broker task that fixes its cause (`target_task_id`, required, a known task
label); a reopened repeat keeps the link, so a repeat after the fix released shows the fix
did not hold. An older `events.sqlite` gains the fix and time-lost columns in place when the
broker opens it. The two broker-level unblock actions each act only on an open incident of
their own rule:

- `resubmit_check` (`check_dropped`): queues a fresh copy of the dropped check (same task,
  check kind, selection and inputs; new job id, `resubmitted_from` naming the old one) only
  while the task's draft still has the check's inputs and nothing else is pending for it, then
  runs the normal queue (`_start_next`, which rebuilds it from the draft as it does a check
  queued across a restart) and posts a board note to the task's owner. A changed draft is
  refused: use `note_owner` so the owner runs the check again.
- `kick_queue` (`queued_idle`): runs `_start_next` once for a job still queued and returns
  where it stands (`status`, and `waiting_reason` when a hold keeps it queued).

A stopped root timer is not a broker action: the steward asks for it with Host Admin
`unit_restart`, decided by the user's Host Admin approval window. The Builds dashboard (`v3_build_dashboard`) carries the Steward card as
`steward`: `summary`, `open`, `recent_closed` (last 24 hours) and `repeats` per rule, each
incident with its fix task fields.


## Cargo module source reservations

Known Cargo package directories receive their own source scopes:
`crates/modules/<name>/` uses `module:backend:<name>`, Diagnostics retains its
actual package path with `module:backend:diagnostics`, and other independent
packages registered as workspace members or local Cargo dependencies use
`module:crate:<source-directory>`. An unregistered nested manifest cannot take
ownership away from its parent. Root application Rust uses
`module:general`. Exact path claims remain mandatory. New extractions must
include a real Cargo manifest and verify their actual derived scope; a folder
name or a ledger entry alone is not an independent package.

Claims cover only the owners of the edited files; consumers are protected by the
build, synchronization and promotion gates, which rebuild and retest against the
current source before anything is promoted. Cargo manifests are read as the
checked patch leaves them, so a crate registered by the same patch reserves its
own module scope at the first apply. When Cargo metadata is missing, invalid or
cannot be reconstructed, the owner comes from the source layout instead
(`crates/modules/<name>/`, component crates, `crates/<name>/`, `src/`), never from
a global fence. Only the shared build files in `WORKSPACE_FILES` (`build.rs`,
`Dockerfile`, ...) and binary files reserve `module:workspace`,
which conflicts only with other `module:workspace` claims; any other text path holds the
advisory `module:asset:<path>` claim (see "Code claims are advisory"). Compiler attestations decide
the release lane, not write claims, so no claim, apply, finish or check request reads the installed
compiler list (12-23: that unused read ran a `docker exec` inside the broker lock and refused the request
whenever the list could not be read). No path derives `module:engine` any more,
and a stored legacy `module:engine` claim or request is an ordinary token that
conflicts only with itself; acquisition always derives scopes from the paths being
edited and never replays stored requests.
No manifest field can declare itself exempt from conflicts.

This changes source editing reservations, not execution concurrency, resource
ceilings, promotion freshness, source attestation, acceptance or deployment gates.
Rust builds serialize through the `execution:rust-build` execution token. Checks
reserve no module, path or token: each reads a captured snapshot and compiles in its
own output folder (resource component `engine-check`, which phases of different checks share side by side:
`Resources.SHARED_COMPONENTS`, 12-21, after a 9 s dependency step waited 521 s behind another task's
check compile). Rust checks (`check`, `test`,
Clippy and crate checks, opt-in test groups) share a counted pool of
`scheduler.max_rust_checks` slots (default 2 since 12-24: a third compile side by side added about 3 % finished compile work and slowed every one) beside the release, and Python, UI
and format checks (`fmt`, since 12-30: rustfmt compiles nothing) take no slot, so a short check never waits behind Rust checks. All of
them stay under `scheduler.max_phases` (default 8) and normal memory and CPU
admission. No execution limit blocks source edits.
For each future module separation record: actual Cargo root and scope, dependency
contracts/consumers, independent-edit and contract-conflict tests, legacy overlap,
and the release/commit proving the installed classifier recognizes the boundary.

Unsplit backend application source uses General (`module:general`). These module
claims, like the UI, asset, ability, broker and service claims, are advisory: they are
shown for coordination but never block (see "Code claims are advisory"). Only the shared
build files and binary files use the exclusive `module:workspace`; there is no global
source fence. Cargo ownership does not replace
explicit runtime/IPC component contracts or deployment lifecycle coordination.

## Build leases and revocation

An admitted job carries a lease and an access fingerprint. The app's lease watcher
(`renew_jobs`) renews it while the fingerprint is unchanged and revokes it otherwise. For
`build_work` the fingerprint covers only what decides building: caller, session, agent,
admission, administrator flag, the build_work permission, the deploy gate, and whether
Codebase Admin stays active, unsuppressed and loaded. Model choice, other mode settings,
unrelated policy revisions and other abilities never revoke a build, and a session mode
change keeps admitted builds.

Every revoke records a `revoke_reason` on the job (`revoked: build permission changed`,
`revoked: build access refused`, `revoked: session access restricted`, or the default
`revoked: host job authorization withdrawn`); the job's failure shows it, and an expired
lease says `host job authorization expired`. A trusted `revoke_reason` is accepted only
with the `revoked: ` prefix and is cut to 120 characters. A cancelled workspace operation
revokes only its own `workspace_leases` entry, never the session's build jobs.

### Time limits

For every build, live: `buildctl settings --set time_limits.KEY=VALUE` (`more_time_percent`: `check_reactions.more_time_percent`).
For one task: "Settings for one build", up to `build_settings_max`. A run that already started keeps its limit.
A Rust test run on the sidekick that lasts longer than `stale_lock_seconds` (2 h, the
sidekick's own setting) can lose its place there to another job ("Broker sidekick").

| `scheduler.time_limits` | Default | What it limits |
| --- | --- | --- |
| `page_test_minutes` | 30 | The most one page test run gets; it gets 45 s per file (at least 300 s) plus `page_test_file_seconds` |
| `page_test_file_seconds` | 240 | One page test file; it is stopped and named, and the other files go on |
| `step_minutes` | 60 | One step of a release or of a full test check (the compile, the test suite) without a shorter limit of its own |
| `quiet_seconds` | 180 | How long a run may be silent and still count as working ("More time") |
| `more_time_times` | 1 | How many times one job may get more time |

`config/system/build-limits.json` in the checkout holds the limits an administrator edits on the Builds page. The
broker reads it at each use (`build_limit`), so a change needs no install; a missing file or a value outside
its range means the default.

| Key | Default | Range | What it limits |
| --- | --- | --- | --- |
| `check_compile_minutes` | 20 | 10-60 | A check that compiles Rust, when its caller asked for no shorter limit |
| `audit_minutes` | `scheduler.park_after_minutes` (15) | 5-60 | One auditor or dispute check, and how long a built release waits for the verdict |
| `audit_extra_minutes` | 10 | 0-30 | More time, once, for a pre-build auditor that still works at its limit; 0 gives none ("Parked releases") |
| `audit_tries` | 3 | 1-10 | How many auditor runs in a row may end without a verdict before one build's audit is given up ("When the audit runs"); a number, not minutes. A build may set its own |
| `audit_pause_failures` | 3 | 2-100 | How many audits in a row may be given up without a verdict, or releases wait past their auditor's deadline, before the audits stop holding releases for an hour ("The off switch"); a number, not minutes |

`audit_tries` and `audit_pause_failures` have their fields on the Builds page under Time Limits.

`scheduler.park_after_minutes` still limits the install queue's front, and how long a failed release keeps its claims.

### Time limit of waiting jobs

A job's lease (`lease_until`) limits running work and ends forgotten jobs; waiting in the queue
does not use it up (#541: release cbace84f waited 4 h 7 min and failed unrun with `host job
authorization expired`).

- **Local callers** (releases and checks): the broker renews a queued job's lease itself
  (`_renew_queued`, before every start decision and on the 60 s tick), also one that ran out
  while the job still waits. It stops `QUEUE_RENEW_SECONDS` (48 h) after the job was handed in,
  or after the last decision (`proceed`, accepted UI test failure) that queued it again. When the
  last lease then runs out (within 4 h; a test group's also covers its repetitions), the job is
  cancelled with a reason that says so, so it no longer holds up later jobs.
- **In-app sessions**: the app renews the lease while the session's authority holds and revokes
  the job when it changed. A job whose session is gone ends when its lease runs out (a release:
  up to 4 h after its hand-in, or after its start). The broker does not renew
  these while they wait; only a check queued again after a restart or a pre-emption gets a new run window.
- **At its start** a release that passes every check gets `RELEASE_LEASE_SECONDS` (4 h) from
  then (`_running_lease`), as does each member of a merged build. A check gets its run window (a test
  group keeps the lease that covers every repetition).

Renewal grants nothing else. A revoked job, a changed permission, a cancelled job and a task that
was abandoned, orphaned or taken over (`assert_job`) are refused as before, however much time is left. A queued job that is revoked or expired is refused
at its turn even when its task was orphaned meanwhile; it no longer waits there and holds up later releases.

## Code claims are advisory

Any number of tasks may edit the same source files at once, each in its own draft. Path
claims and the module claims derived for ordinary code (`path:`, `module:backend:`,
`module:crate:`, `module:general`, `module:ui:`, `module:web:`, `module:asset:`,
`module:ability:`, `module:engine-component:`, `module:service:`, `module:broker`; see
`ADVISORY_PREFIXES`, `advisory` in `ownership.py`) are still recorded and shown on the board and
in path awareness (`scope_overlap`), but `blockers` uses `blocking_overlap`, so they never make
an edit or apply wait and cannot form a wait cycle (`wait_cycles` reads the same blockers).
What stays exclusive: the build slot, the `execution:rust-build` token, the Rust check
pool (`scheduler.max_rust_checks`), `module:workspace` and any unrecognised claim token.
A broker-only `host_service_deploy` takes none of them (`job_scopes` returns no scopes): it publishes
bytes `broker_install` already installed and health-tested and compiles nothing, so it starts beside
running app builds and checks; only the deploy lock orders its publication, and its byte check,
health check and commit stay.
`module:workspace` is held only by the root build and deploy files in `WORKSPACE_FILES`
(`build.rs`, `Dockerfile`, `Dockerfile.dockerignore`,
`compose.yaml`, `deploy.sh`) and binary files (`BINARY_SUFFIXES`) outside the folders with
their own claims (`source_path` refuses `.git/`, `build-jobs/`, `v2_ref/` and runtime folders
outright). Every other text path, including new files under
`tests/`, root Markdown, `.github/`, scripts, non-JSON `config/`, `plugins/` and `services/`,
holds the advisory `module:asset:<path>` claim, so two sessions adding test files never wait
on each other. At release
`release.candidate` merges every file both the draft and live source changed three-way on the
task's stored base (`merge_lines`): non-overlapping edits land even when lines shifted; an
overlapping edit raises `SourceConflict` with `base_lines` and the task keeps the rest of its
draft. `Cargo.toml` and `Cargo.lock` hold only advisory claims since 12-20 (`Cargo.toml` its
package's owner, root `module:general`; `Cargo.lock` `module:asset:Cargo.lock`), so two tasks
adding crates both apply (root-split-1/2 had waited on `module:workspace`). `Cargo.toml` merges
as text like any other file. `Cargo.lock` merges per `[[package]]` block (`release.merge_cargo_lock`):
a block changed on one side takes that side's text, one changed on both merges only when its other
fields agree and then unions both sides' dependency additions and removals, and blocks are written
in Cargo's own order. A crate name whose versions both sides changed differently, a header
changed on both, or any other table raises `SourceConflict`. Nothing regenerates the lock: for
additive changes the result is the lock Cargo writes for the merged manifests, and every compile
runs `--locked`, which refuses (never rewrites) a lock that does not match.
`new_cargo_crates` still refuses unpinned crates at edit time. Wait notes (`announce_wait`) name
only the claims that block (`ownership.blocking_overlap`), never advisory ones. Live files (`live-files.json`) merge the same way, but their live side is the
checkout's current bytes (`checkout=`, passed by admission, `_remerge_open_drafts` and
`_rebase_after_ui`), since the release snapshot keeps stale bytes for files the app saves in
place; a caller without `checkout` lets the task's bytes win. A merged draft whose base moved is built and tested as the merged candidate by the
build, synchronization and promotion gates, as queued-rebase releases are; checks run on the
old base do not stand in for that build.

At job start (not at an edit) a release still waits for a running release that holds the same `module:` scope or
an overlapping `path:` claim (`Scheduler.job_scopes`, `execution_eligible`); the docs claim, checks and
`host_service_deploy` are left out.

Queue order (refinement 7): `_start_next` grants these scopes in one order (the
release of a live uncommitted broker install first, then queue place: hot releases ahead, then
oldest first, unless moved by hand, see "Manual queue order"). A queued job that cannot start reserves its scopes
(`Scheduler.queue_eligible`), so no later job takes them first and no wait cycle can form.
`wait_cycles` is a diagnostic only; nothing breaks cycles.

Rebase and preflight before the lock (12-24, #563): a rebase or reopen of the caller's own draft merges it and builds
the new draft folder (`<tree>.ahead-<id>`) before the broker lock (`_rebase_ahead`, step `rebase_ahead`). Under the lock
it reads the live release, the checkout and the draft's base again, takes the draft's fingerprint, and swaps the folder
in only if all of them and the named files are the ones it was built from; otherwise it does the whole rebase there as
before. For a draft written less than `TREE_SETTLE_SECONDS` (2) ago a rebase first waits that time, and when a release
goes live while the folder is built it is built once more, both without the lock. A preflight takes the draft through the
same read-ahead (#474), with slots of its own; a draft written that recently is still read under the lock. A request that will be refused builds nothing. Folders left by a stop are removed at start-up.

Auditor views before the lock (12-24, #563): `task_view` works out a task's file list or one file's diff before the
broker lock (`_audit_view_ahead`, step `audit_view_ahead`), at most two at once. The lock is taken only to find the
auditor's own launch and task, before and again after. The last `AUDIT_VIEWS_KEPT` (16) results are kept by the bytes
they were made from, so the next page of a diff compares nothing again. A result is used only when the draft's
fingerprint is still the same under the lock; a draft being written is tried once more after `TREE_SETTLE_SECONDS`, then
read under the lock as before. A draft that cannot be read is answered with `unreadable` instead of `files` or `diff`.

Auditor briefs (12-25, #563): a finish and a broker install's gate write the pre-build auditor's brief under the lock
(`_audit_enqueue_launch`). Its brief needs the changed files and the diff; each read the whole draft again. Both now come
from one comparison, made from the draft as read before the lock (#474) while its fingerprint is unchanged.

Finishes before the lock (12-24, #563): a finish, also one sent by release-when-passed, reads its draft (#474), merges it
onto its base and onto the live release and works out the release plan before the broker lock (`_finish_ahead`, step
`finish_ahead`), at most two at once, with slots of their own. Under the lock it makes every check as before, reads the draft's fingerprint, its base,
the live release and the checkout itself, and takes a merge only for exactly the same bytes; otherwise it merges there.
Since 12-25 the comparison with the checkout (`_sync_report`, 5.2 s once) is made there too: the locked finish still reads
the checkout, and takes that report only when the live release, checkout, candidate, base and changed paths are the same
bytes. Which test files its gate runs (`broker_gate_tests`, 10.5 s once, worked out per earlier check) is still worked out
under the lock from the files as they are then, but the references in a text seen before are remembered (`test_file_refs`).

Source applies, checks and statuses before the lock (12-24, #563): a direct source apply (`v3_source_apply`) read the whole draft twice under the lock
(held 15.3 s once while the disk was busy), a new check and a task status once each. An apply and a check now read it
before the lock (#474, `_EDIT_TREE_SLOTS`, at most four at once). A draft written in the last 2 s, or while it was being
read, is read again there after a 2 s wait, at most twice; after that it is read under the lock as before. So an edit sent right
after another on the same draft answers 2 to 4 s later, without holding anybody else up. The app's `file_edit` and
`file_write`, and `v3_source_prepare`, still read the draft under the lock. Everything
that decides stays under the lock: the open task, the receipt of a repeated request, the draft's fingerprint, the expected digest, the claims, and whether the
patch fits. The apply's second look, after the claims were taken, reads the draft again when taking them moved it. A
status digests the caller's settled open drafts first (`_status_ahead`); under the lock their stat stamp decides, as before.

Prepared starts (12-24, #468): starting one release alone (its candidate, drift report and about 3,000 unpacked, synced
files) took 6-9 s under the broker lock, inside whichever call ran the queue (a finish or a closeout, up to 15.6 s). The
pass that reaches a release now hands that work to a `start-prepare` thread (`_prepare_start`) and leaves it queued with
"is being prepared to start", its scopes kept for it. The thread then runs one queue pass, which applies every rule again
(cancel, lost claims, holds, slots), reads the live release and the checkout itself, and uses the preparation only if
those and the release's base and task archives are byte for byte the ones it was made from. When they changed
(`start_prepare.stale`) the release is prepared again, twice at most. After that, after an error, or when a preparation
takes over `PREPARE_SECONDS` (120), the pass does the work under the lock and the release builds alone. One release is
prepared at a time, so normally one candidate (about 40 MB) and one merged build are kept, until that pass ends.
Resuming a release after a decision still runs under the lock. Step `start_prepare` in `performance.json` is the
preparation.

A merged build is prepared in the same thread (`_prepare_group`, #563: one of 2 releases held the lock 19.1 s on
12-24). It chooses the members, merges them, checks that no member's change is lost and unpacks the result into
`prepared-*-group`. The pass that follows chooses the members again with every rule, from those the preparation knew (a
release queued since joins a later build), and takes the group only for exactly these members, their unchanged archives,
the same live source and the same checkout. Otherwise it drops it and has the release prepared again without the lock,
twice at most (`start_prepare.again`); then the head builds alone. The pass itself never works out a merged build; when
the head builds alone although a group was prepared (merging switched off meanwhile, a UI waiver added), it unpacks the
head's own files under the lock.

Waiting reasons (12-20): a queued release that `_start_next` skips carries why on its record
(`waiting_reason`, `waiting_since`), saved only when the text changes and cleared at admission; every queue
pass stamps `waiting_checked_at` (also on the job's status view), so a reason is never read as current after
the pass that judged it (12-21). The install release grace names its end time rather than counting down, so
its text changes only when the hold does
(`Broker._waiting`), in plain words naming the holder so the Builds card can show it as it is: the
maintenance drain of which task's broker install, which session and since when (`_drain_reason`, the
drain file's time); the running or earlier queued job that holds or is first in line for what it needs,
with task, session and since when (`_scope_reason`; the Rust build token reads "the Rust build slot");
all execution slots in use; or the uncertain release holding the queue (`_show_queue_hold`).

### Merged releases

Settings: `scheduler.merge_queued_releases` (default `false`) and `scheduler.merge_max_members`
(1-6, default 4; 1 turns merging off). The broker reads both from the installed
`build-service.json` at each start decision (`Broker._merge_policy`), so editing that file
switches merging on or off without an install; an unreadable file reads as off. With the switch
off nothing below happens and every release builds as before. Only enforce mode merges.

Forming a group (`_merge_form`, called from `_start_next` when the build slot frees): the first
startable queued `build_deploy` in queue order heads it and releases queued at that moment join in queue order
(`scheduler.merge_select`); nothing waits to collect more and a later job never joins a running
group. A bumped job ("Manual queue order", `bump_hold`) joins only as head, or with the members of
its own bumped build (a shared cohort), until it has started once as head or alone; a job moved by
hand otherwise merges as usual. A member must be a plain isolated `build_deploy` with passing `check_evidence` (`finish
--if-checked`) or none at all ("Releases without a passed check" below), no retry, rebuild, resume, acknowledged-drift or build-alone field
(`MERGE_BLOCKERS`), a passed pre-build audit when it is audited (`audit_passed`, refreshed by
`_audit_mark_passed` at each queue pass), changed paths disjoint from every other member's (`docs/index.md` aside) or
changed in different lines ("Same files" below), no
synchronization decision due, the same publication policy, at most two per owning session, and
pass its own queue, drain, lease and task-authority checks. Fewer than two members: the head
builds alone. The merged source is each member's draft applied in queue order onto live source
(`release.candidate`; live files such as docs and config start from the checkout, and each later member builds on the
merge so far, #558; `_merge_complete` then checks that every member's changed files hold exactly what its own
release would ship, and refuses the group otherwise; both also apply when another release lands during the merged build
and it is put together again, `_rebase_after_ui`, which keeps the release it merged onto as
`candidate_base.tar`, so a job resumed after a decision compares only its own changes, #938); the group gets its own broker-owned job record (`merge_members`, owner
`broker-merge`, no task) with a synthesized draft whose base holds, for each member's paths, that
member's own base, so promotion's live-file checks compare each path with its own task's base.

Running: one compile, one test run, one deploy for the merged source. The group holds every
member's module scopes and the Rust build token (`Scheduler.job_scopes`). Every member's own lease
and task authority are checked at each phase (`_merge_lease`), and each member's own
synchronization before the first effect (`_merge_sync`). Members wait as `status: running,
phase: batched_waiting` with a `merge` record (`group`, `size`, later `cohort`, `round`,
`alone`) and nothing else from the group: never its log, phase history, paths or findings
(`_mirror_batch` does nothing for a group). Their progress shows the group's shared stage
timings only; `buildctl monitor` and progress treat `batched_waiting` and
`rebuilding_after_merge` as quiet (no stage, queue, late or stall wake).

Success (`_merge_settle`): every member becomes `completed` with the group's images, rollback
point (the release before the group) and merged `candidate.tar`, but only its own
`changed_paths`; then each member is closed in queue order (`_rebuild_closeout`: its own commit
of its own paths and its own claim release).

Failure before any deployment effect (`_merge_failed`): a member that cancelled or lost its own
lease or authority ends on its own and the rest rebuild together; a member paused for its own
synchronization decision keeps that pause. A compile or test failure is attributed by crate
(`merge_failed_packages`: `could not compile` lines, the source file of each compiler error,
the failing test executable recorded as `failed_step` by the executor's recheck) to the member
whose changed paths are in that crate, else to the member whose changed crates it depends on,
only when exactly one member qualifies (`merge_attribute`). The pinned member fails with its own
reason, failing tests and only its own share of the output (`merge_excerpt`); the others return
to `queued, rebuilding_after_merge` without a cohort (the culprit is known, 12-23): they build next, silently, topped up
with whatever else waits. When the crate rule names nobody, a test failure is pinned on the one member that adds or
rewrites every failing test (`merge_attribute_tests`, compared function by function), and a compile failure on the one
member that alone changed every file with a compiler error (`merge_attribute_files`). Not
pinned: the members split into halves in queue order (bisect); the older half builds first and
the other on top of it. Other failures (packaging, checks, input drift) send each member back to
build alone (12-22: a same-group retry let one bad change fail the group again). After `MERGE_MAX_ROUNDS` (3) merged attempts the remaining members build alone. A
resubmitted fix joins the queue like any release. Failure after effects began: every member
shares the release outcome; an uncertain group holds the queue once and members refuse their
own reconcile (reconcile the group; members follow it).

Cleared again (`_merge_clear`, at each start decision, 12-23): a waiting release held to its half or to building alone
merges with anyone once another member of that failed build has failed or was withdrawn, or when the build failed only
because live source changed under it (`input-drift`) or its page tests ran out of time and its log shows no failed one
(12-30); at the round limit it stays alone.

Cancel: a member's cancel before effects stops the group and the others rebuild without it;
after effects it is refused. Broker restart: a group that had not started effects is marked
`interrupted` and its members return to the queue from their own stored drafts; one that had
is reconciled like any release. Rebuilds seed from the latest completed build as before
(warm-target reuse is separate work).

Evidence choice (12-22): finish takes the strongest valid check of the task on its current inputs, not only
the latest: `check=test`, then a full `ui_test`, then compile checks, newest first within each; with none valid the
latest check's own refusal is the reason. A failed result on the same inputs always refuses an older pass: a failed
test, ui_test or part row, or a check job whose status is failed, unless its reason names a stop before any work
(`CHECK_STOPPED_BEFORE_WORK`: Cleanup busy, resource admission timeout, offline dependency cache miss, a test filter
that matched nothing). That exemption is for the whole job's reason only; a failed part row always refuses. A passed `ui_test` is no merge evidence when the release changes Rust
files (`.rs`, `src/`, `crates/`, Cargo files, `build.rs`); the release still runs every test, alone. A combined check
request without `compile:core` or a compile part that builds test code gets a `merge_note` in its reply. Check
results are still discarded when the base moves (a provably safe carry-over for Rust needs dependency analysis; not
done).

Lighter route (user decision 12-20): `finish --if-checked` (and build_work `finish` with `if_checked`) also
accepts a passed default or live compile check (`check=check`) on the exact inputs; its `check_evidence.route` is
`compile` (a full-suite `check=test` or `ui_test` gives `test`; one that ran only the affected tests gives `compile`) and the finish reply says `check_route`. Default and live
compile checks also type-check test targets (`cargo check --tests`, about +55 s on the server; the core check is
unchanged) and record `tests_compiled: true`; only such a check gives the compile route, and its evidence carries the
flag. An older compile check is refused with a request to run `check=check` again (FIRST MERGE 12-20: a compile
check passed while a `#[cfg(test)]` module did not compile, failing a merged build). A group that holds
any compile-route member has at most `scheduler.merge_light_max_members` members (default 2, 1-4, read live; 1 keeps
compile-route releases out of merged builds). The merged build still runs the whole suite, and a failure takes the
usual attribution and split path. Each member's `merge.route` and the group's `merge_route` record the route;
`<state_root>/coordination/merge-stats.json` counts per route `groups`, `failed` and `extra_builds` (the builds a
failure adds), so the limit can be raised on evidence.

Releases without a passed check (`scheduler.merge_unchecked_max_members`, default 2, 1-6, read live; user request
12-23, 4 until that evening): a queued release with no `check_evidence` also merges, as head or member, in a group of at most that many
members (never over `merge_max_members`), or of the full `merge_max_members` when exactly that set passed its
ahead-of-time check on this live source; 1 makes such releases build alone, the rule before 12-23. Cause: on 12-23 17 of 20 queued releases had
no passed check (checks cancelled, pre-empted or outdated by another release's re-merge), an unchecked head built
alone, and nothing merged. Nothing goes live untested: the merged build runs the whole suite, as a lone build does, and
a failure takes the usual attribution and split path. A release whose own check failed on exactly these inputs
(`evidence_choice.failed_check`, set by finish) still builds alone. A compile check never allows fewer members than no
check, so the compile-route limit is the larger of the two settings. Such a member's `merge.route`, and the
group's `merge_route` when it holds one, is `unchecked`, counted on its own in `merge-stats.json`.

One strike (user request 12-25): when a merged build's failure is pinned on one release (`merge_blamed` on its receipt),
the next release of the same task carries `merge_strike` and builds alone unless a full-suite `check=test` (not only the affected tests) passed on its exact
inputs; a compile check is not enough. Cause: on 12-25 `designer-server`, untested on its final inputs, failed two merged
builds in a row and delayed an innocent release each time.

Same files (`scheduler.merge_same_files`, default `true`, read live; user request 12-24): a release that changes a file
another member changes joins when both changes apply without a conflict, line by line as for releases that follow each
other. `_merge_complete` then requires that merging each member's change into the shared file again alters nothing. Such
a file compares with the live file, not with one member's base, at promotion; each member lists it, and the second
closeout finds it committed. `false` brings back the rule that a shared file keeps releases apart.

Guard tests (`scheduler.GUARD_TESTS`): preflight's `release_plan.guard_tests` names the tests that compare the source
with a fixed list or count and that the changed paths can break, with what to check. Run them before handing in
(`check=test` with a filter). A combined check whose only failed parts are filters that matched no test
(`empty_filters_only`) counts as neither passed nor failed.

An ahead-of-time verdict is bound to the source without documents and pages (`_precheck_base`), so a small release that
changes only those does not discard it.

Shared build files (`scheduler.merge_shared_build_files`, default `false`, read live; planner decision 12-20):
`v3/Cargo.lock` and the root `v3/Cargo.toml` leave the disjoint-path test (`scheduler.MERGE_SHARED_PATHS`). A release
that changes one that a member already changes joins only if its draft applies onto the merged candidate built so far
without a SourceConflict (`release.candidate`: the lock merges per package, the manifest by lines, and changes on
neighbouring lines conflict); a conflict leaves out only that release, which keeps its queue place. Crate manifests
(`crates/*/Cargo.toml`) and every other path stay strictly disjoint. Each member keeps the shared file in its own
changed paths, so each closeout commits its own share (the second finds the bytes already committed). A merged lock
that Cargo would write differently fails the `--locked` compile without naming a crate: `_merge_failed` treats it as
an unattributed compile failure and splits the group.

While the sidekick is off, the ahead-of-time check runs on this server instead (`scheduler.merge_precheck_here`, default
`true`, read live; `Executor.merge_precheck_here`): one full release-grade test check of the merged source under ordinary
check admission, so it waits for memory, a release stops it, and it then starts again. It tests the set at full size;
`precheck_where` on its record says where it ran.

What the ahead-of-time check achieved so far: `docs/switched-off-build-features.md`.

Ahead-of-time check (`scheduler.merge_precheck`, default `false`, read live; only while merging is on):
while a Rust build holds the slot, a broker thread (`_precheck_watch`, every 30 s) takes the set that would start
next (the same selection as a merged build, on current live source, also a release that would build alone) and
checks its merged source on the sidekick (`Executor.merge_precheck`; while the sidekick is off, on this server as above: dependency step here, then
`compile_test`, the whole suite, the core-features and live-profile compile checks there; on a dependency cache
miss it runs the locked download step as operator checks do, `dependency_fetch_allowed`, while it holds the sidekick). It is a broker-owned
`check` job (`check_task: merge_precheck`, no task, no scopes, never the Rust build token). Its verdict is bound to
live source plus the exact set and kept in memory: a pass is recorded on the group that starts with that set
(`merge_precheck`) and its executables enter the test-pass ledger; a compile error or a test failure confirmed by
the re-run alone is attributed as in a merged build, and the one member it is pinned on fails at once, still
queued, with only its own output; an unattributed failure checks the older half next, and a passing half starts
alone while the rest wait. Anything else (sidekick busy, a disconnect, a false alarm) is inconclusive and
changes nobody. A start never waits for it: a build that starts cancels the running check, and so do a changed
set and a broker restart. Design: control project `work/broker-monitoring/design-merge-precheck.md`.

Combined checks carry across an independent re-merge like `check` and `test` (`_carry_checks` kinds; 12-21 they were
missing, so a combined check never survived one).

### Release when passed

A check may carry `then_release: true` (`buildctl check --then-release`; build_work `check` argument
`then_release`, plus the app's server-side `intent` and the optional `requests`, `part` and `decisions` a finish would send;
a full check may carry these without it too, for an early build audit: "When the audit runs").
It is a release request made early, so:

- Only a check finish --if-checked takes as evidence may carry it: `check=test`, `check=check` (default or live),
  `check=combined` with a `compile:default` or `compile:live` part, or a full `check=ui_test` on the draft.
- From the request the task's draft is frozen (`_then_release_frozen`): source applies (file edits and writes), a
  rebase and a new check are refused with the way out named. `build_work action=check_release_cancel` (`buildctl
  check-release-cancel TASK`) drops the intent; the check keeps running.
- When the check ends, and every 30 s while any intent is pending (`_then_release_watch`), `_then_release_pass`
  acts: on a pass with unchanged inputs it sends the task's own `finish` with `if_checked` and the stored finish
  arguments through `handle()` (the app entry `build_work` for an app requester, `v3_build_work` for the local
  operator), under the identity the check was requested with: its user, session, administrator flag and access
  fingerprint, and the check job's lease, which the app renews only while the requester's build and deploy authority
  holds (it revokes the job otherwise). Finish then makes every check an external finish makes. Finish on the
  closed task is idempotent, so a pass repeated after a restart mid-submit returns the same job.
- Nothing is sent when the check failed, went stale or was cancelled, a later check replaced it, the task was
  closed, abandoned or taken over (owner or ownership epoch changed), the check was revoked, or by the clock: its
  lease lapsed or it ran `THEN_RELEASE_GRACE_SECONDS` (300) past its own time limit, its waits for memory or the sidekick not counted (a `ui_test` check: only its lease). The outcome is on the check
  (`then_release_outcome`, `then_release_job`), the release says `submitted_by: then_release` and
  `then_release_check`, and an ended intent posts one board line on the task.
- In the app (live since 21c1937b): build_work admits `then_release` under its own authority, which
  passes only where a finish would run without asking for approval (the deploy gate is Auto for the session's
  mode); otherwise the check is refused with that reason. The app's renewal pass re-checks that authority, so a
  change revokes the check and nothing is released.

- #427 (12-23): every end of an intent posts exactly one board line with its true cause, the owner's
  `check_release_cancel` included; a revoked check names the app's revoke reason. A check the broker itself put back
  in the queue (set aside for a release: `preemptions`/`preempt_requeue`, or `requeued_after_restart`) keeps its
  intent across a broker stop (`request_shutdown` marks it `shutdown_requeue`, not `revoked`) and releases on its
  pass; a check ended by its owner, a takeover, an abandon or lost rights stays ended with that reason. Rights are
  checked again when the release is sent (`_then_release_due` under the lock, then finish itself in `handle()`).

#### Which check finish --if-checked relies on (#420)

Per check kind (`check_task`): a red result on these inputs blocks the finish only when it is newer than that kind's
newest pass; a newer red still wins. A `ui_test` pass counts only as a full selection; kinds never outweigh each other.
A pass outweighs a red check only when it covers at least what the red one ran: same feature profile, the same or
more `check_parts`, and for `test_filter`, `python_test_selection` and `ui_test_selection` a full run, a superset
list or an equal value; a lighter pass never hides a failure. Cancelled, stale and interrupted checks count as
neither, and so does a setup or infrastructure failure that named no failing test (`failure_kind` input-drift or
authority with `failing_tests` empty), older or newer than the pass. `contract` (the catch-all, where a clippy or
unmarked compile error lands) and `dependency` (a change's own new crate can cause it) stay red. `evidence_choice`
names the check relied on (`job_id`) and any older red checks a newer pass outweighed (`outweighed_failed`).
A pass that is no release evidence because of what it ran still clears an older failure of the same check (#1023, #1033,
`clears_only`): `crate`, `fmt`, `clippy`, `python_test`, `plugin`, `dependencies` and the other operator checks, a `check` of
another profile (core, stable, light) and every `combined` check, also one without `compile:core`. The release then still
needs a check that is evidence. An opt-in test group's pass clears only the same group, run at least as often.
Only a `test`, `ui_test` and default or live `check` pass must be evidence itself to clear one.
A passed `python_test` check counts only when the release is nothing but installed broker files (`host_service_deploy`)
and the check ran every file of the broker test gate on these exact inputs (#618), or no broker test reaches the changed
files, on the check (`not_applicable`) and on the release alike (#813). A refusal for such a release names the gate check as the next step.
Docs pages (#1018, 2027-01-01): a `test`, `check`, `combined` or `ui_test` result also counts when only `docs/**/*.md` pages
differ between the inputs it ran on and the draft now; those checks read no docs page. `check_counts` compares the check's
`code_sha256` (`code_digest`: the inputs without those pages, recorded when it starts) with the draft's, and through
`checks_carried` also after one re-merge that reaches no check of that kind. It works both ways: a check that failed, a
`crate`, `fmt` or `clippy` one included, still refuses the release after a docs edit, until a newer pass outweighs it. `evidence_choice.docs_changed_since` marks a pass kept
this way. Every other file needs a new check, ability skills and `README.md` included, and a `python_test` check always needs
the exact inputs, because a broker test may read a page. A docs edit while the check still runs ends it as before. The
release runs its own tests and docs checks in any case.
All of this is `Broker._check_evidence`, which finish and the release-when-live order both ask.

### Release when live

An install-release order lets a broker task's release follow its Host Admin broker_install by itself, also when the session
or the laptop is gone during the install (`tools/broker-cycle.py install TASK` sends it since 12-31, `--no-release` leaves
it out; or `buildctl
install-release-order TASK --tree TREE_HASH [--request TEXT ...]` right before your own `host request
broker_install`). Local operator only (build_work `install_release_order`, `install_release_confirm`,
`install_release_withdraw`). The manual installs (`buildctl install-broker`, broker-cycle `MANUAL_INSTALL=1`) have
no health test and refuse `--release-when-live`.

- The order keeps the tree, its input digest, the owner (user, session, access fingerprint), ownership epoch,
  `state: pending`, `at` and a `deadline`. The user's own words (`request_texts`, from work/TASK/request.txt) go to
  the build audit at once, as `buildctl audit --request` does. The draft is frozen (`_then_release_frozen`).
- `_check_evidence` is asked with the task's broker files counted as installed. A check that failed on these inputs
  refuses the order: nothing is stored and the draft stays editable (request texts sent with it are kept). Without a usable
  check the order stands and its release runs its tests itself (`runs_own_tests`, 12-31), as after a finish by hand; this
  covers a task that also changes docs. A check of these inputs that is still queued or running and would count once it
  passes (`_evidence_on_its_way`) is named in the reply and the order (`waits_for_check`); once the install is live the
  release waits for it, at most `INSTALL_RELEASE_CHECK_SECONDS` (20 min). An order that relies on a passed check never waits.
- The client withdraws it when the request is refused, cancelled, fails its trial, or was never sent. When `host
  wait` reports the request done, broker-cycle sends `install_release_confirm` with the helper's `installed_release`:
  an optional speed-up, never required.
- Every `_install_watch` pass (60 s) runs `_install_release_pass`. The install counts as live when this tree's lineage
  entry (written by lifecycle.py install after the order) is in the running broker's install chain
  (`lifecycle.install_chain`; an install stacked on top keeps it, and the queue keeps the chain's order) and the
  broker is not drained (the helper resumes it only after its health test passed; a failed test restores the old
  broker). Unconfirmed, the same conditions must hold again `INSTALL_RELEASE_SETTLE_SECONDS` (60 s) later
  (`live_seen_at`, kept across restarts); confirmed, the confirmed release must be that entry's and no wait applies.
  Then, with the task open, owner and epoch unchanged and the tree digest equal to the order's, the order is set
  `submitting` and saved under the lock, and the ordinary `finish` is sent through `handle()` as
  the owner (request id `install-release-<tree>`), with `if_checked` and, when no check counts, once more without it; every finish gate applies. The finish job carries
  `release_order`. A job: `state: done`, `release_job`.
- The order ends (draft unfrozen, `install_release_ended` with the outcome, exactly one board line with the true
  reason) when the install is refused for good (an `install_refused` event for the tree; an install that only waits
  behind another task's same lines writes none), restored or reverted (a revert
  request or answer for its release asked after the order, or its entry left the running chain), the finish is
  refused (never retried), the task was finished by hand (closed by a job without this order's `release_order`), the
  tree changed, the task was taken over, suspended or abandoned, or the deadline passed. The deadline counts from the
  later of the order and this tree's newest `install_requested` event: 2 x `park_after_minutes` (gap wait and
  install-queue front timeout) + `INSTALL_RELEASE_WORK_SECONDS` (3600 s: drain, running checks up to 30 min, install,
  health test), 90 min with the defaults. Its note says the install may still go live and must then be finished by
  hand, or the unreleased-limit revert undoes it.
- Restarts: `pending` is evaluated again; `submitting` resends the same finish, which on the closed task returns the
  same job; `done` and ended orders are final.
- The running broker must carry this feature: the first install of the change itself cannot use the option.

### Early release work (trial, off by default)

Why it is off and what was measured: `docs/switched-off-build-features.md`, "Early release work beside a check".

**Safety rule.** Early work counts only when the full Rust suite passed, and the binaries were compiled, on exactly the
inputs being released: same source digest, dependencies, compiler recipe, feature set and sidekick program. Any
mismatch or doubt means the release compiles and tests itself as it always does. Early work never changes what a
release requires, only where the evidence comes from.

`scheduler.early_release_work` (`off` by default, `on` or `stacked`; read live). `stacked` is described below.

With `on`, when a check sent with `then_release` starts,
the broker also runs that release's own compile-and-test step (`Executor._engine`, unchanged recipe) as a separate job
(`check_task: early_release`): the optimized compile on this server, the full suite and the core-features check on the
sidekick. The check's own compiles then run here.

- **Source** (`_early_source`): the task's draft on the current release and checkout, built by the functions a release
  start uses.
- **Evidence**: the job only writes the `engine-artifacts` record (`retain_engine`). The release looks it up as any
  other (`_cached_engine`, `test_proof`): the compile needs the same recipe and every compiled file identical, the
  tests also the same whole source, toolchain, kernel, executor, identities, thread counts and sidekick program.
- **Test proof change, with the setting on or off**: `test_proof` now contains the sidekick program's sha256, so the
  first release after this broker install that reuses a kept compile replays its tests once.
- **Waiting**: a release on the same inputs waits for a running early job at most
  `scheduler.early_release_wait_seconds` (default 300, 0 to 1800, read live; 0 never waits). An early failure ends the
  wait at once. A release on other inputs does not wait.
- **It gives way**: it holds no build slot and passes normal memory admission. It is cancelled within about 2 s when
  its check fails, its release-when-passed ends, another release is queued or running, or a broker install waits. It
  does not start in those cases either, nor while the sidekick is off, paused or busy. It never runs the suite here.
- **The warm release folder is never at stake**: the job works on that folder's backup copy (`early_target_take`).
  Stopped in mid compile, only the copy is lost and is made again in the background (about 8 to 15 minutes at its limited pace), so the
  next release still finds the warm folder. After a sound end its folder becomes the warm one and the previous one its
  backup, until a fresh background copy replaces that. Without a backup copy of the current warm folder it does not
  start, and starts that copy if none runs.
- **Failed early suite**: nothing is kept, one board line names the tests, the check goes on and the release runs the
  full suite itself.
- **Broker restart**: the job ends cancelled and is never replayed.

What a person sees: on the check, `early_release {state, job_id, reason, failing_tests}`; on the release,
`early_release {decision: used|compile_used|not_used, compile, tests, waited_seconds, job_id, reason}`. `reason` is in
plain words whenever something was not used. (`early_work` on a release is something else: its background UI tests and
rollback save.) Releases that compile nothing have no such field. Design: control project
`work/broker-monitoring/design-early-release-work.md`.

**`stacked`: the next release in line (trial).** Only this, not the job beside a check. While a Rust release runs, the
release that would start next (or the merged set, `_stack_members`) is compiled and tested on the running release's
`candidate.tar`, which becomes the live source when that release finishes. Direct and checked releases alike; a merged
set gets one run. The record, the evidence checks, the bounded wait and the `early_release` field are the ones above.

- **Source** (`_stack_source`): `_merge_candidate` on the front release's candidate. Live files (settings, ability
  JSON, skills) come from the checkout at a release start, so the front release's own changed files are laid over the
  checkout snapshot first. If anything else goes live in between, the source differs and the tests are not used.
- **Start**: the suite half once the front release's compile and suite are settled (its warm folder is handed back);
  the compile only after its last image is built. Every server step of the job runs at the lowest CPU shares
  (`release_cpu_shares`). A release's own path is unchanged.
- **Stop**: another release would start next or the merged set changed (then a new run for the new target), the front
  release does not complete, a target leaves the queue, a broker install waits, the setting changes, a restart. Its own
  target starting is no reason to stop: that release waits for it.
- **Folder**: a backup copy one build older than the warm folder will do, since the front release has just returned that
  folder and its fresh copy takes about 8 to 15 minutes; until then only a stacked job can start early, from an older backup. The result replaces the warm folder it started beside, never one a build
  returned later. A third release in a row then finds this job's folder as the warm one, with a backup.
- **While `stacked` is set, `merge_precheck` and `compile_ahead` start nothing**: all three want the sidekick at the same
  moment. The cost: a merged set that fails is found out in its own build instead of ahead of it, and no verdict splits
  it beforehand. With any other value both work as configured.

Design: `work/broker-monitoring/design-early-release-stage2.md`.

### Merge wait

Why it is off and what was measured: `docs/switched-off-build-features.md`, "Merge wait".

`scheduler.merge_wait_seconds` (default 0 = off, at most 900, read live). In `_start_next`, a merge-eligible
release A about to start on a free slot waits only when merging is on, no release runs, no other release is
queued, no broker install is pending, and another open task B has a running check with release-when-passed
(`_merge_wait_reason`) whose:

- estimated remaining time (`job_progress` p50 sum, class with at least 5 jobs) is at most the setting;
- changed paths are disjoint from A's (shared build files aside when `merge_shared_build_files` is on);
- total (elapsed plus remaining) is at most A's own evidence check's duration plus 300 s (size guard: a small
  release never waits on a big one; release classes are the same for both, so the checks stand in for them).

A release with nobody declared never waits. The wait is one per release with its own fixed deadline,
`min(1.5 × estimate, setting)`; A stays queued with the waiting reason
`waits up to 4m for <B> (session "<name>"): its check ends in about 3m and its release would build with this one`,
and both tasks get a board line inviting "go without me". The wait ends when B's release is queued (the merge then
forms as usual), at the deadline, when B's intent ends, on a "go without me" note on either task, or when any
condition above stops holding. `_merge_wait_settle` records `merge_wait` on A (seconds, with: task, check, session;
estimate, sizes, outcome `merged` or `went alone: <reason>`) and on B's release (`role: waited for`), and an A that
went alone gets `merge_note: not merged: waited Ns for <B>; <reason>`. A queued release passed over by another head
also gets `merge_note` (`not merged: <reason>`); when the release starts or joins a group, the note moves to
`merge_note_history` on its receipt (newest last, at most 5) instead of being deleted. Design: control project
`work/combined-check/design-merge-wait.md`.

### Manual queue order

Operators, administrators and in-app agents can change the queue (user request 2026-12-20):
`buildctl queue move|bump JOB front|back` or `buildctl queue move|bump JOB before|after OTHER
[--reason TEXT]`, `build_work` actions `queue_move` (a queued job) and `queue_bump` (a running
release), each with `job_id`, `place`, `target_job_id` for before and after, and `reason`, and the
broker request `v3_build_queue_move` (the same arguments and actions) for the Builds page. Job IDs
may be abbreviated to a unique 8-character prefix.

Order. A job's place is its `queue_key` (`scheduler.queue_key`): unmoved jobs use their age, with
hot UI operations `QUEUE_HOT_LEAD` seconds ahead, which is exactly the order before this feature.
A move stores a key between the new neighbours (`scheduler.queue_keys`; front, back, before or after
another queued job; back also goes behind jobs queued later) on the job receipt, so it survives
broker restarts; when two neighbours' keys leave no room, only a window of jobs around them is
respaced evenly between the nearest keys outside it (`scheduler.queue_spread`), so no job passes
another or crosses into the hot tier. `Broker._start_order` sorts by (not a live install's release, queue place, age), so
`_start_next`, its `Scheduler.queue_eligible` reservations, merged-group formation, `queued_behind`,
the queue block and preflight peers all follow the new order. The release of a live uncommitted
broker install still goes first and cannot be moved or used as a target. Only queued jobs move.

Bump. `queue_bump` (buildctl `queue bump`) on a running `build_deploy` stops it and returns it to the
queue at the chosen place, never after a deployment effect: the request sets `bump_request` and the
job's stop event; `_lease` then refuses the job at its next phase boundary, at the latest the lease
check made under the same lock that sets `effects_started`, so a bump either lands before the first
effect or is refused ("deployment has started"). Executor phases (dependency and workspace
snapshots, compile, focused and sidekick tests, packaging beside tests) all re-raise the stop as
`PermissionError`, and background work carries the job's stop event and is joined (`_join_early`)
before anything is removed; the handler still treats any error as the bump when the stop event is set
and the request stands, so a bumped build never ends failed. The run handler marks it queued and `_bump_back`
removes its containers, phase rows, scratch folder and prepared release and restores the record saved at
its admission (`state/<job>/queued.json`, `_queued_snapshot`), keeping its lease, ownership and
moves; its own partial work is not kept, and the next build reuses what the shared compile cache
holds. A bump that loses the race (the build failed or deployed first) is dropped and recorded
(`_bump_dropped`); a queued job still carrying a request at admission drops it (`_bump_drop`). A
broker stopped between the handler and `_bump_back` finishes it at startup. A release admitted from
its own stored candidate (`sync_resume`, after a decision) gets no queued record and cannot be bumped.
Releases with their own parked, retry, rebuild or decision path (`MERGE_BLOCKERS`) cannot be bumped;
cancel them instead. In a merged build, bumping one member stops the group before any effect
through the member-cancel path (`_merge_failed`): the member returns at its place with no cohort and
the rest rebuild without it; bumping the group job bumps every waiting member, which return
together in their order with a shared cohort (`<group>:bumped`) and rebuild together.

Who may move what. A session moves its own jobs freely as long as no other session's job is passed
(moving back, or ahead of only its own jobs), and bumps its own running build. Passing another
session's job, moving another session's job or bumping another session's build needs an
administrator (local operators are) and a `reason` from every caller (buildctl `--reason`). Each
passed job of another session counts it (`passed_count`, shown in its note); an in-app agent (any
`build_work` caller that is not the local operator) may not pass a job already passed
`QUEUE_PASS_LIMIT` (3) times, while the local operator and the Builds page still may. Every move is
appended to the job's `queue_moves` (who, session, agent or not, place, target, reason, passed job
IDs, outcome; newest 20 kept). Each other session whose jobs were passed gets one board note naming
who moved which job where and why, and the owning task of a job someone else moved or bumped gets
one note too. Both notes are passive: on the board, never a wake (user, 12-27). `wait_cycles` counts a queued job as ahead in the same start order.

On the Builds page an open build card has the buttons First, Up, Down and Last for a waiting job and
"Send back to the queue" for a running release (`web/admin/pages/builds/queue-order.js`, app route
`POST /api/v3/admin/builds/{job_id}/queue`). `v3_build_dashboard` tells it what is possible: a queued
job's `queue_place` (1 starts first; none for the release of a live broker install), and a running
`build_deploy`'s `bump`: `available` (the checks of `queue_bump` pass now) and `requested`.

### Resource history

The Builds page draws CPU use, available RAM, memory pressure and disk over time, and what each lane
worked on (`resources.History`, `host.activity_lanes`).

- Last half hour: one reading per 15 s, 120 at most, kept in memory. `v3_build_dashboard` sends it as
  `resources.host_history`: `step_seconds`, `until` (the newest reading) and the lists `cpu`,
  `available`, `memory` and `disk`, oldest first, null for a missed reading. `resources.host.cpu_percent`
  is the use of all CPUs together over the last 15 s, from `/proc/stat`.
- Saved: one line a minute with the average, lowest and highest of each, in
  `<state_root>/scheduler/history/<UTC day>.jsonl` (about 150 KB a day), kept for 30 days
  (`History.KEEP_DAYS`). A restart fills the half hour from it. A failure to save never stops the
  resource controller.
- Scheduler action `resource_history` with `from` and `to` (whole epoch seconds; administrators only)
  answers `from`, `step_seconds`, `earliest` and, for each measure, `avg`, `low` and `high` lists of at
  most about 290 steps, null where nothing was saved, plus `activity`. It is answered before the broker
  lock.
- Lane times: `resources.broker_activity` (the last 24 hours) and `activity` hold `since` (the oldest
  record) and `lanes` with `[start, end]` pairs for `production`, `full`, `ui`, `plugins`, `broker` and
  `checks`, end null while the work goes on. They come from the job and production release records, so
  time before this shipped shows too. Time parked for an audit does not count, and a merged build counts
  once.

### Re-merge after each release

After a release commits (`_rebuild_closeout` in `host.py`), `_remerge_open_drafts` merges the
released source into every open isolated draft that changed a released file, using the same
`release.candidate` three-way merge. A clean merge rewrites the draft tree and its
`baseline.tar` to the new source silently (built beside the tree and swapped in by rename;
inspection snapshots are kept). A same-line conflict leaves the draft untouched and posts one
board notice to that task naming each path and its base line ranges. A draft whose own release
is queued or running is not rewritten; it merges again at its own turn. Nor is a draft with a pending
release-when-live order (#611): it is frozen, and its finish merges it. Nor is a draft whose broker
install is under way (`_install_under_way`, #790), because its approval names the draft's exact files:
the install asked its audit gate in the last 15 min (a send-back ends that), waits in the install
queue, holds or drains the build queue, or is live and uncommitted. A request that waits for another
Host Admin update has not asked yet, so its draft can still change; it is then refused before
anything is held or drained. A closeout that runs
inside the publication lock (`_closeout_in_publication`) commits and frees its claims there and
leaves the re-merge to `_after_publication_work`, called once the lock is released (12-20: the
re-merge held the slot about 129 s of a 192 s wait). The members of a merged build do the same
(`_merge_close`), each re-merging onto what is live by then (#1059). A release waits for that lock without a limit and
goes on by itself when it is free. The lock goes to whoever came first (`UIPublication.acquire`, #1065); only a Rust release
that is ready to publish counts as 150 s earlier than it came, so it passes page releases that came shortly before it and never one that waited longer; the wait ends early only with a cancel, a revoke, its lease or a broker stop. The
Builds page names the release it waits for, and past 15 minutes (`STALL_SECONDS`) the monitor and the
Steward's `stage_stalled` report it with that holder. The snapshots, merges and the merged tree
(`_stage_draft_base`, built beside the draft in a `.ahead-*` folder of its own, so a rebase sent meanwhile never
meets it, #719) all run outside the broker lock; each draft is then
re-checked and swapped in one short broker-lock hold (`_remerge_still_open`: still open, no order, no
install under way, no queued or running release, still the bytes merged; then two renames). A finish, which snapshots and seals
under that lock, so either seals the swapped tree or makes the swap skip, and a sealed draft never
differs from its `task.tar` at closeout (12-20: "Source generation changed after submission").
Afterwards every pair
of open drafts that change the same file each get one overlap notice naming the other task and
the shared files. Notices go through `_draft_notice`, which skips text the task already
received; they are information only and never pause a build.

Scoped re-checks: after a clean re-merge, `_carry_checks` keeps the draft's earlier checks
(`checks_carried`, accepted by `finish --if-checked` through `checked_digests`) for every
check kind the released paths cannot reach. `remerge_affected` names the crates whose Rust
checks no longer count (the released and draft crates when one depends on the other), plus
`ui` when the release changed `web/` or `ui/` files. Only shared build files (`Cargo.toml`,
`Cargo.lock`, `build.rs`, `Dockerfile`, `.cargo/`) count as the whole workspace; `config/`,
`abilities/`, plugins, broker files and tests reach no check, and docs never count. So a UI-only
release keeps the Rust checks (`checks_carried.kinds`) and asks for `check=ui_test`; a crate
release keeps `ui_test` and sends one notice naming the crates to `check=crate`; both drop
everything. The broker does not run that check itself:
checks need a caller's credentials, and a re-merge has none.

## Overlap brief and wake

Advice only, never a wait (broker task `task-overlap-brief`, 2026-12-28). Claims are advisory, so two sessions can
change related code without knowing. The broker tells each side:

- **Brief.** `begin` with `paths`, and a task's first successful apply (operator `buildctl apply` and in-app
  `build_work` edits alike), reply with `overlaps`: other open tasks whose work meets this one
  (`ownership.task_overlaps`, called by `overlap_brief` in `host.py`). They meet when both changed the same file, when
  a changed `web/` or `ui/` JS or CSS file imports (relative `import`, `import()` or `@import`) a file the other side
  changed, or when a changed crate is, or depends through Cargo path dependencies on, the other side's changed crate
  (`Components.package_graph`). A task's work is the paths of its successful applies, its `path:` claims, queued requests and queued patch. Docs never
  count (they merge as text). At most 5 tasks, at most 4 reasons each; no `overlaps` field when none meet. Each entry
  carries the task, its session and its purpose.
- **Purpose.** `begin` takes an optional `purpose` (1–4000 characters: the user's request in their own words);
  `buildctl begin --purpose-file FILE|-` sends it, in-app `build_work` accepts it on `begin`, also on a new labelled
  `begin` (a retry with a newer purpose keeps its request ID), and
  the local `broker-cycle.py` sends `work/TASK/request.txt`
  at begin and again at the first apply (a repeated `begin` with the same summary updates it). Without one the brief
  shows the task's summary. It is kept on the task record only while the task is open: closing or abandoning the task
  removes it.
- **Wake.** Housekeeping (`overlap_wake_notes`, every full pass) looks at each completed `build_deploy`, `ui_deploy` or
  `plugin_deploy` job of the last day once: when its task's claims are released (or 30 minutes after the release, if
  they are still held) it leaves one board note on each open task whose work meets the landed files. It wakes a task that changed the same
  file or crate, or a page file importing one; a crate that only depends on a landed one gets it without a wake (12-31). It names
  the files, the commit when known and the reasons, and marks the job `overlap_woken`. A failed or cancelled release
  wakes nobody; neither does a release that finished before the feature was first active (no burst after its
  install; the time is kept in `overlap-wake-since` beside the work registry, so a restart skips nothing newer), and a
  task begun after the release is skipped (it started on the new source). Housekeeping's one `tasks_snapshot()` read
  serves every job of the pass. The wake has no 5-task limit: every overlapping open task gets its note.

## Issue work attempts

A task that names tracker entries claims them for as long as it is open and marks them fixed by its release
(`docs/issue-reporting.md` "Work attempts"). It names them with `begin` `issues` (a list of entry numbers;
`buildctl.py begin --issues 12,34`, `tools/broker-cycle.py begin --issues 12,34`, or the in-app `build_work` begin),
or with "issue #12" / "issues #12, #13" / "issues=12,13" in its summary or purpose (request.txt). A bare number
names nothing.

The app's build audit poll asks `issue_attempts` (administrator only) once a minute with the tasks its attempts name,
takeover notes for the tasks that lost one, and the events it applied (`acked`). The answer says per task whether it
is alive (open, not suspended and its session still renewing its claims, or its release queued or running: the
attempts renew) and whether it applied, queued or released
anything (`had_effect`), and lists the events tasks begun since 2027-01-01 still owe (`task:begin` with the issues
and session, `task:released` with the release commit, `task:ended` for an abandoned task), each until it is acked. A repeated begin that names new numbers sends `begin` again with all of them, and so does a
reopen after a failed or withdrawn release. The `begin` reply lists the numbers as `issues.claiming`; the app sends a
note for each one it could not claim. A number added while an earlier `begin` awaits its ack (`begin_sent` keeps what
that one named) makes it go out again.
The app's notes go to the board like other broker notes; `noted` lists the attempts whose note was posted (or whose
task is gone), and the app sends the others again. Issue numbers named only in the purpose are kept on the task
when the purpose ends at finish or abandon. A failed release sends no event: its task is no longer
open, so the attempts lapse by the lapse rules (to review, since it applied) unless it is reopened first; a reopen
claims lapsed ones again within about a minute.

## Open docs issues

Advice only: it never holds, wakes or refuses anything (broker task `known-issues-broker`, 2026-12-31). When a docs page
that describes a task's files (its `covers` front matter), or is one of them, has an open issue, these replies carry
`docs_issues`: `begin` with `paths`, the task's first successful apply, and `preflight` (`docs_issue_brief` in `host.py`).

- `issues`: at most 5, newest first, each with `entry` (the issue number), `page`, `task` (the broker task already on it,
  or empty) and `detail`. `more` counts the rest.
- `advice`: don't rely on the part the issue names, and correct it only if the change touches that part.

The app reports the open issues with the signature `docs-page:PAGE` through the `v3_build_audit` action `docs_issues`; each
report replaces the last one (table `open_docs_issues` in the audit store). Without a matching open issue the field is
absent. The auditor's brief marks the same pages with `open issue #N`.

## Stacked tasks

Broker task `task-stacking` (2026-12-28). A task can build on another task's unreleased work instead of redoing it:
`begin B --on A` (`buildctl begin --on A`, `build_work` `on`) starts B's tree from A's current draft, so B's draft holds
only B's own change on top of A, and B's checks run on A plus B.

- **One level.** `on` is refused when A is itself stacked, has no draft yet, or B already exists (only a new task
  stacks). A must be an isolated task the caller may read that is open or already handed in: closed, with its release
  queued, running, parked or waiting for a decision. Its draft no longer changes then, unless that release fails and A is
  reopened; that reaches B as any change of A's draft does while B is still stacked (**Unstack** below). A task that is
  being released alone is refused: its draft still holds the work of the task it was stacked on. The task records
  `stacked_on`.
- **Re-fit.** Housekeeping watches A's tree (a stat-only fingerprint). When A's draft changes, B is rebased onto it
  (`rebase_draft` with A's draft as the new base, for live files such as docs and ability files too); earlier check results are stale. Same-line misfits leave B unchanged
  and name the files once. A clean re-fit leaves B a board note without a wake; a misfit wakes B. Other tasks' releases never merge into B
  directly (`_remerge_open_drafts` skips stacked drafts): they reach B through A's re-merged draft. A plain rebase of B
  (rebase action, take-over, reopen) puts B on published source, and the next pass re-fits it onto A.
- **Unstack.** When A releases, is abandoned, or failed and stayed closed past `scheduler.park_after_minutes`, B is
  rebased onto current published source, `stacked_on` is cleared, and B gets a board note, which wakes it only when its changes no longer fit. Nothing changes B's draft
  while its own release is queued or running: that release merges from the base it sealed at finish.
- **Release.** B keeps its own queue place. A finish of B merges only B's own changes (base: A's draft) onto current
  source; when B changes A's own lines, that finish reports a conflict until A releases. If B's turn comes while A has not
  released, B waits with `waiting_on_base` in its reason and job (`_stack_hold`, beside the other start holds; nothing in
  the queue moves). Only when A has no release queued, running or parked does B's chat get one waking note asking
  "release B alone?"; while A's release is on its way B just waits. A waiting B keeps no release slot from checks
  (`_release_wants_slot`). B joins a merged build only when A heads it.
- **Release alone.** `build_work action=stack_alone` (`buildctl stack-alone B`, B's owner) answers yes: B's release stops
  waiting, its candidate holds only B's changes on current source and the release runs its full test gate on them; the
  next housekeeping pass moves B's draft onto published source. An administrator can answer for the owner from the
  Builds page (`stack_alone` with `task_key` and a `reason`, named in B's note); a waiting job's dashboard view carries
  `waiting_on_base` and `task_key` for that button. No answer means B starts after A's release.

## Live preview and versions

`v3_build_preview` serves the administrators' live preview of all open page edits (`live_preview.py`, broker task
`live-preview-broker`): `docs/live-preview.md`. `begin` takes `alternative_of` and `version` (`--alternative-of`, `--version`)
to mark a task as one of several versions of the same thing. Neither changes how a task is claimed, checked or released.

## Docs never claim or block

Claims come from `Components.scopes` in `ownership.py`. Markdown under `docs/` (except
`docs/index.md`) and under `abilities/` (`mergeable_doc`) claims no path: it holds only the
advisory claim `module:advisory:docs` (`ADVISORY_DOCS`), which satisfies the ownership checks
but never overlaps any scope, itself included, and is ignored in the waiting-queue order and at job start (`Scheduler.job_scopes` leaves it out, 12-21: a
docs-only release had waited a whole build behind a build_deploy that also changed a doc). So
editing a doc or ability skill never waits on, or blocks, another task. At release
`release.candidate` merges each such file three-way on the task's stored base
(`merge_lines`, `git merge-file`): edits in different places of one doc both land. A
same-line conflict raises `SourceConflict`; each conflict row names the overlapping base line
ranges in `base_lines` (also for other text files), and the task keeps the rest of its draft
to fix those lines and finish again. `docs/index.md` is never merged: when live changed it,
live wins and the broker regenerates it (below).

One exception to starting at once (12-26): a page or plugin release (`HOT_OPERATIONS`) whose edits
change the same lines as a running `build_deploy` waits until that build ends (`Broker._build_clash`,
kept on the receipt as `build_clash`; its waiting reason names the build and the files). Published
first, it would make the finished build fail its re-merge: 7218a5ce lost 37 minutes to a one-page docs
release. A merged build is asked for every member. Edits of one doc or ability Markdown file that merge cleanly still
start at once (other files wait for their claims, "Code claims are advisory"), and so does a broker release, whose bytes are already installed. Once the build is live, the
waiting release meets the conflict at its own admission, before anything is built.

## Release-time docs index

At release the broker regenerates `docs/index.md` from the candidate's documents. The
candidate starts from the live release plus the task's changes, so docs added by releases
after the task's base keep their rows. Because the broker writes the index itself, a
checkout difference in `docs/index.md` alone never pauses a release as `needs_decision`.
 `docs/index.md` is
never part of a draft (task writes to it are refused), never listed as drift, and promotion
always writes the regenerated copy over the checkout's, so a checkout change to it during a
release never stops promotion or leaves the release `uncertain`.

## Drift judged on content

`release.checkout_drift` lists every checkout file that differs from the deployed release
(for a held live file, from the task's base). A listed file needs a decision only when the
release changes it and a line-based three-way merge (`release.merge3`: base, checkout,
draft) conflicts. A draft that already holds the checkout's text plus its own change, or
merges cleanly with it, is reported with `merges_cleanly: true` and does not pause; at
promotion `promote_checkout` writes the merged text instead of stopping.

The report `digest` covers only the files that need a decision and their checkout and draft
bytes. A `proceed` with the reported digest therefore stays valid while unrelated files or
the regenerated index change, and the job does not pause again on the same drift.

## Dropping a file from a draft

`file_write` with `delete: true` on a file the draft changed restores the live checkout
text, dropping the change (the result's `edit_notes` says so). On a file that already
matches the live text, or that the draft added, it deletes the file as before; to delete a
changed file, delete it twice.

## Draft writes: when the task digest is needed

An in-app task write (`file_edit`, `file_write`) needs `expected_inputs_sha256` only when
it is built from the agent's view of an existing draft file: a whole-file `file_write` over
an existing file (no mode or `replace`), a `delete`, or a `file_edit` with
`start_line`/`end_line` and no `expected_sha256`. A `file_edit` with `old_text`, a
`file_write` to a new path or with mode `create` or `append`, and the write that creates the
task need none: they are anchored to the current bytes, and the apply compares the task's
current digest itself. A digest that is passed and stale is still refused ("stale task
inputs"). Code: `unified_files` in `host.py` (#149).

## Broker IDs of other chats

`broker_id` selects only this chat's tasks (the key is user, workspace and label). A
`broker_id` naming another chat's task is refused with "Unknown Broker ID in this caller
session: <label> is another chat's task (session "<name>", <status>)", which names the
read (`build_work status task_id <label>`) and `take_over`; a label no task has says so and
points to `status` with no arguments. The refusal's `error_kind` is `other_chat_task` for another
chat's task and `not_found` for an unknown label (#371). `status` itself with such a `broker_id` returns the
same read-only `other` row as `status task_id` (#308). The refusal keeps its "Unknown
Broker ID" prefix: App Default Save reads it as "task gone". Code:
`broker_arguments` and `unknown_broker_id` in `host.py` (#94).

## Broker failures

What the app's issue intake files about the broker itself (brief 11, 12-22). Both are in the `v3_build_dashboard`
answer as `broker_failures`, the read the app's alert watch already makes; no message text is kept.

- `starts`: start failures. The root supervisor (`install.py` `_supervisor`) counts every start that fails before
  readiness, except a requested stop, in `runtime/build/start-failures.json` (root-owned, 0644). The count, first and last
  time, and kinds go there: `"<ExceptionType> at <file>:<line> (broker|supervisor)"`, at most 8, the rest as `other`.
  For "broker exited during startup" the kind comes from the child's last traceback in `broker-error.log`, read
  before the next start truncates it. At the next good start the pending count becomes one row of `recovered`
  (newest 20, `id` = first failure time in whole seconds). The dashboard shows the recovered rows.
- `releases`: the newest 20 release jobs (not checks) that failed on the broker's own side, except audit holds: those
  whose `failure_line` names the exception and the broker's own code line that stopped them, and those whose `failure_kind` is
  missing or unknown (`kind: "unknown"`; the broker cannot say why). Known outcomes without an exception (input-drift,
  policy refusals, authority, the task's own compile and test results) are not listed: the task's session sees them. A
  `ValueError` is how the broker refuses a request in words, so a release whose location starts with `ValueError at` is not
  listed either, although its `failure_line` names it. The same holds for `ReplacementUnhealthy`: the released app did not become
  healthy in its new container. Its `failure_line` gives the container's state, exit code and restarts, and names the
  set-aside container that keeps the app's log (never the log's text). Each row is `job_id`, `operation`, `phase`,
  `kind`, `finished_at` and `task`, taken from the job registry, plus `reason` (#421): the `<ExceptionType> at <file>.py:<line>`
  that starts the job's `failure_line`, when it has that form, without the message after it. Compile and test failures are the author's own and are not listed.

`buildctl monitor` shows the board notes already open when it first follows a job ("already open: ...") and does not
wake on them. A note wake says that the job is still running and that the wake is not its outcome (12-22: three monitors
exited on old install notices while their releases ran). A check with `then_release` and `check=combined` must have a
`compile:core` part. It is refused at request time (#399), so it never runs to the end and is refused afterwards.

## Re-merge folders of ended tasks (#414)

A rebase builds in `coordination/trees/<key>.remerge` and holds the old draft in `.premerge` during the swap; an interrupted
one can leave them behind (36 MB each). A re-merge after a release uses `<key>.ahead-*` folders, which the broker removes
when it starts. `artifact_prune.py --merge-folders` also removes those of ended tasks (abandoned, or closed with
a finished release) past the same grace age. It removes a folder only when every file is generated `__pycache__`
output (`.pyc`/`.pyo` in `__pycache__`) or a blob that the checkout's Git object store already holds (known to Git, not necessarily reachable from a commit). Special files (FIFOs, devices) keep the folder and are never opened in a blocking way. A folder with any other file, a link or an unreadable file is
kept, and listed with the reason (`kept_merge_folders`). Without `--apply` it only prints `would remove` lines.

**Not active on the host.** Every broker install copies `artifact_prune.py` to `/usr/local/sbin/v3-artifact-prune`
(lifecycle.py), but `webagent-dev-artifact-prune.service` runs only `--apply`. The rule stays off until the user adds
`--merge-folders` to that unit, which is a host change.

## Failing tests the change did not cause (#476)

A finished job with `failing_tests` also gets two lists when they were measured, in its record and
in every job view (the agent view drops them like other fields, before the reason head, when it
runs over its size budget): `failing_on_published`, the failing tests that also fail
on the published base (`rust_test_base`), and `passed_alone`, those that passed when rerun on their
own (`rust_test_rerun`, likely flaky). Each name is byte-identical to its entry in `failing_tests`
and in the same order, and both are cut at 20 like it (`test_fault_lists`); in practice at most 10, as the base comparison and
rerun measure the first `BASE_TEST_COMPARE_LIMIT` names. An empty or absent list
means not measured. The comparison (`compare_failed_tests_to_base`) runs the failing tests on this
release's frozen source without its own changes: the published release it was merged onto plus every
settings or guidance file edited live since (`source_without_the_change`, #689). A live file that both
this change and somebody else edited gives no answer. "Caused by this task" also needs the test to have failed
a second time when run alone; one that then passed is not compared. It never compiles: only
an earlier build's kept tests of exactly that source answer, and all of it, waiting included, takes at
most `BASE_TEST_COMPARE_SECONDS` (90 s). When it cannot answer, `failure_line` says why. A settings file
edited live and compiled into the tests is named as the possible cause (`suspect_live`), because the kept
tests still hold its old value; live edits that were measured are named too (`live_changed`). A refused request's `error_kind` is set by its raise site when it knows it:
a private draft edit whose `old_text` matched nothing is `old_text_not_found`, one that matched
several times `ambiguous_match` (the Rust worker's own `file_edit` still names a zero match
`ambiguous_match`). Otherwise the kind is read from the message and the answer carries
`kind_guessed: true`, so readers may count it but should not key repeated errors on it.

## Ability builds as a check (#417)

`check=plugin` compiles and tests the abilities that have their own Cargo workspace (`abilities/*/*/plugin.json` with
an executable entrypoint, for example `abilities/Core/automation`) on the task draft. It uses the release's own phases:
`plugin_test` (`cargo test --locked --offline`) and `plugin_compile` (`cargo build --release`). It works on a copy of the
draft in the check's folder and publishes nothing. An unchanged ability reuses its verified build, as a release does, and
the log says which. It needs enforced resource admission. A `crate` or `test` check that reaches such a package is
refused with the name of this check, instead of Cargo's "did not match any packages".

## A build container that does not start (#527)

`docker create` for a phase container is tried up to three times (30, 90 and 90 s). After a failed try the broker
removes the name and waits, at most `NAME_FREE_SECONDS` (60 s), until Docker no longer lists it: a create that timed
out may still finish, and its name made the next tries fail at once (job 722ab49b). Each try is kept in
`container_create_retries` with a safe `reason` (`create timed out`, `name in use` or `docker create failed`), never
Docker's own text. When no container ever started, the check is queued again once (`container_requeued`, reason "the
build container did not start; check queued again once"); a second time it fails.

## A check the build server has no room for (#567)

A check whose compile or tests are not admitted within its time limit (memory, a release compile ahead) proves
nothing about the change. It is not a failure: a combined check marks those parts `not_run`, keeps the parts that
passed (they are `reused` next time), and the check is queued again, up to `ADMISSION_REQUEUES` (3) times
(`admission_requeues`; the reason names what it waited for). After that it ends `cancelled` with a reason that begins
its last line with "Not run". A real failure stands whatever else had no turn, also when only its repeat alone had none.

## Build lessons

Short hints from earlier mistakes, shown by the broker in its ordinary reply at `edit` (begin with `paths`,
every successful apply, `preflight`) and at `failure` (matching failing test names, or the error line when no test is known).
The live file is `config/system/build-lessons.json` (`enabled` turns all hints on or off); the full terms, file format, limits (`scheduler.lesson_hints`; one per task per moment),
flags, candidates and numbers are in [docs/build-lessons.md](../docs/build-lessons.md). Matching runs outside the broker
lock under 200 ms; a broken or slow lesson file or store only logs and replies without hints. A task's apply,
`preflight` and `begin` replies can carry `lessons` and `lessons_note`; a failed job view and the in-app agent view keep those keys.

The `build_work` actions (local operator and administrators) are:

- `lessons {paths?, tests?, error?, moment?}`: look up matching hints without showing them to a task; the same limits
  as in replies.
- `lesson_answer {task_id, answers?, missing?}`: the task owner says which shown lessons helped, did not apply or were wrong;
  the reply lists what is unanswered. After each release the broker retires noise by these answers (`scheduler.lesson_pruning`).
- `lesson_flag {task_id?, lesson_id, reason, proof}`: the task owner flags a lesson the task was shown, for an open or
  recently closed task (up to 90 days), once per lesson and task; `proof` is `job:<id>` (that task's job),
  `file:<path>:<line>` or `error:<text>`. Secrets are removed; the reason is only shown to administrators.
- `lesson_admin {op}`: administrators only. `op: list` returns active and retired lessons with `shown`, `helped`,
  open flags and risk names, suggested candidates and `candidate_tasks`; `flag_decide {flag_id, decision, reply?}`
  decides retire/change/keep after the file was saved accordingly; `candidate_state {key, state, note?}` marks a
  candidate lesson/fixed/ignored; `collect` runs the candidate scan on request.

`buildctl lessons [--paths ... | --tests ... | --error TEXT] [--flag ID --reason ... --proof ...] [--collect]` calls those
actions; `lessons_tick` runs the candidate scan and retention daily on the broker tick, outside the lock. The auditor's
opening message lists matching edit lessons (at most 5) under "Known mistakes in these files" and is unchanged when none
match (`docs/build-audit/records.md`).
