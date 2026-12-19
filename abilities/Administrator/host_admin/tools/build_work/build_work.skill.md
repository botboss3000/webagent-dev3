# build_work

Isolated broker work: begin a task, check it, release it, and manage its jobs.
Broker ID selects one independently deployable outcome (omit it to continue your
current work, or reuse a returned ID); Broker Job ID identifies an execution;
Broker Release ID identifies a publication. Begin every new piece of work
explicitly; file tools then continue it but cannot create a task. Creating or
editing a task never builds or deploys.

## Arguments

Send only the arguments an action takes; any other is refused by name, and the
refusal explains that action's arguments. The schema lists the field names; this
is what each action takes besides `broker_id`.

| Action | Takes |
| --- | --- |
| `begin` | `label` (lowercase hyphenated slug naming the outcome, unique), `summary` (one plain sentence), with `broker_id` `new` |
| `status` | optional `job_id` (optional `detail` = tests, artifacts, preparation, phases, log or record, plus `offset`, pages that part; for a log pass `detail=log` with `focus` rather than paging), or `task_id` (label or 64-hex id) to read another task |
| `review`, `reservations` | none |
| `preflight` | none (`offset` pages a long result) |
| `check` | `check` (check, test, fmt, clippy, crate, ui_test, python_test), `expected_inputs_sha256` (edit nothing until it ends: an edit makes it stale); optional `test_filter` (test only), `feature_profile` (check only), `ui_tests` (ui_test only; partial run), `python_tests` (python_test only, required), `timeout_seconds` (1–600) |
| `finish` | `expected_inputs_sha256` and `requests` (the task list's `u` labels of the user messages this task delivers, 1–16); optional `part` (≤ 200 characters naming this task's stage of a staged plan, e.g. "R2 of 3: the expiry notice"). A label that is not a user request in this chat refuses finish; without `requests` every request since the chat's last released task is used. `summary` is refused (the begin summary is the release note); when it answers `needs_decision` for checkout drift, send it again with `sync_decision` and the `expected_sync_digest` from that reply |
| `ui_waivers` | `ui_waivers`: list of `{test: "web/x.test.mjs::exact test name", reason}` (≤ 8, reason 10–300 characters); `[]` clears |
| `decide` | `sync_decision` (synchronize, proceed, cancel), `expected_sync_digest`; only for a paused job |
| `reconcile` | `job_id` (your own uncertain release), `reconcile` (adopt, mark_not_installed), `reason` |
| `rebuild_checkout` | `request_id`, `expected_sync_digest` (preflight's `checkout_drift.digest`, not its task `synchronization` digest) |
| `wait` | `job_id`, or none to follow your queued claim request (after any refused edit, check or finish) |
| `cancel` | `job_id` |
| `accept_ui_failure` | `job_id`, `paths` (exactly the failing UI test files), `reason`; only for a release paused on UI tests |
| `evidence` | `criterion` (one frozen intent criterion id), `evidence` (1–4000 characters), optional `checks` (list of strings or object); only when a release result's `next_step` asks for it |
| `receipt` | `request_id` |
| `reopen` | `expected_revision`, `expected_epoch`, `request_id` (all from status), nothing else; `broker_id` only when the task is not your current work |
| `rebase` | `expected_revision`, `expected_epoch`, `request_id` (from status); optional path lists `keep_draft`, `take_live`, `revert` |
| `reserve` | `paths`, `expected_revision`, `expected_epoch` (from `reservations`) (a Cargo.toml edit may add only crates already pinned in Cargo.lock; new crates are refused at edit time) |
| `abandon`, `suspend` | none for your own task; admin may also target another task with `task_id` and `reason` |
| `heartbeat` | rarely needed: every call naming your task renews it. Optional `expected_revision`, `expected_epoch` (default: the task's current values); to answer a lost-heartbeat note, `take_over` needs neither |
| `pause`, `resume` | `job_id` (one of your queued or running jobs), not a task |
| `recover` | `task_id`, `expected_revision`, `expected_epoch` (from `reservations`); `take_over` needs neither. Its `effect` says whether it revived a lapsed task or only renewed activity |
| `take_over` | `task_id`; optional `reason` (recorded for an administrator takeover) |
| `note` | `target_task_id` (the blocking task), `reason` (what you need and can give up) |
| `notes`, `note_remove` | see Blocker board |
| `production_request`, `production_status`, `production_list` | see Production releases |

`check` and `finish` both need `expected_inputs_sha256`: the `workspace_inputs_sha256`
of your latest file write. `finish` never takes `acceptance` or `notes` and refuses `summary`: a completed
release closes the task itself, so never call the `acceptance` or `complete` actions (local-operator
close-out steps); record verification with `evidence` when a release result asks. `source="published"` (`ui_test` only) overlays the task's changed test files onto published source as a check-only probe; it is never release evidence and never finishable.

Administrator-only: `takeover_preview`, `maintenance`, `reconcile`, `rebuild_checkout`,
and `abandon` or `suspend` or `take_over` on another caller's task. `take_over` is also
the no-guesswork recovery path for your own task (same owner or admin), at any time with no
stall wait: it preserves the draft, claims, revision and epoch, renews heartbeat, reconciles
the base against current source, and reports any promotion conflict before `check`/`finish`.
A `warning` in its reply means the task was active minutes ago in another session: tell the
user you interrupted that work. The broker never frees a stalled task's claims by itself; a
queued task's `reservations` row (also one that already holds other claims) lists
`blocked_by` with each holder's session, state, idle time and `clear_with`, and
`queued_patch` for your stored edit. That list, not a board note, says who blocks you.
While `wait` runs no user action is needed: it retries as soon as nothing blocks you.

`expected_inputs_sha256` is the 64-hex input digest from a fresh review, status or
file read. Use a distinct stable `request_id` per call that takes one; reuse it to
reconcile a lost response instead of starting another. When a provider requires
optional fields, pass null for unused task_id, request_id and digest fields; never
invent placeholder values.

Group changes into as few releases as the risk allows. Each release waits about 30
minutes in the queue and build, so a run of small releases makes a change slower and
harder to follow, not safer. Split only when combining is truly risky. UI and docs
changes ship in a separate lane: release them apart from back-end work when they do
not depend on it, so they do not complicate the back-end release.

Every result has `status` at the top. On success `output` is an object with the
action's fields (`inputs_sha256`, `job_id`, ...). When a call failed, was held
(`error_kind`) or is running in the background, `output` is a message string: read
`status` first, and for a running release take `job_id`, `broker_task_id` and
`inputs_sha256` from the top level (`call_id` there is the background call).

A `status` result for one job is compact: `summary`, `counts` (tests, artifacts,
phases, log bytes) and a short reason and log excerpt. A field too big for it is named in
`omitted_fields` with its size; read it with `detail=record` (the whole record as JSON
text, paged by `offset`). Page a long list with `detail` and `offset`; the user sees the whole report on the Builds page, so do not try to print
it in chat.

## Checks before finish

Source writes (`file_edit`, `file_write`) never start work: `begin` comes first. A task
that changes `web/` files passes `check` `ui_test` before `finish`; otherwise the release
is the first UI run, and a failure there closes the task (reopen it, as below).

Get the order right the first time: a refused call held for a repeat stays held. The
repeat guard holds an identical retry of an earlier call even when that call was refused,
so do the step it was missing first:
- New work: `begin` before the first `file_edit`/`file_write`; the first write quotes
  `workspace_inputs_sha256` from `begin` as `expected_inputs_sha256`.
- A closed task (failed release): `reopen` before `ui_waivers` or any edit.
If a retry is still held as `possible_duplicate`, check the earlier call's result: repeat
with `_repeat_of` only when it was refused and changed nothing.

Finish every edit before you start a check. An edit made while a check runs changes
the task inputs and makes that check stale; cancel the running check if you still need
to edit.

A full build takes about 25 minutes and fails late, so prove a Rust change first
on the same unchanged input digest (from a fresh review, list or read):

0. check=crate after each round of Rust edits: it compiles only the packages your
   changed files belong to, with their tests, in about a minute, and names the
   first compile error with its file and line. Fix errors there before check=check.
1. check=check with feature_profile=default.
2. check=check with feature_profile=live when you changed shared host code,
   engine integration, service wrappers, feature-gated paths or
   implementation-crate dependencies. The live build deliberately leaves out
   replaceable implementation crates; never add a dependency to make it compile.
   Also check=check with feature_profile=core when you use an optional crate
   (administration, worker): the release compiles without them and fails on an
   unguarded import.
3. check=test with test_filter (a test-name substring such as
   runtime::recovery) for each changed module's tests and any new test by name;
   it reaches every workspace crate, crates/modules/* included. Several tests:
   comma-separate bare function names (each matches as a substring); names that
   all contain `::` must be whole test paths (tests::name). check=crate only
   compiles tests and takes no filter.
   An unfiltered check=test gets the release suite time limit and is still slower
   than filtered checks. check=check skips `#[cfg(test)]`, so a test-only change
   needs check=test.
   After a failed release, rerun its `failing_tests` in one check: pass them as
   test_filter, comma-separated (up to 16; as full paths they match exactly).
4. check=fmt and check=clippy. They report only on the Rust files your task
   changed; fmt never rewrites: it returns the rustfmt diff and ends by telling you to apply it with your own file_edit.
   clippy reports every warning in those files, including old ones: fix findings
   in your own lines; older warnings do not block a release, so name them in your
   report.
5. check=ui_test for UI changes: it runs the browser fixtures the changed paths
   select and its log excerpt carries page errors a failed release may cut off.
   A known failing test unrelated to your change: set `ui_waivers` on the task first.
   The test still runs; only a failure of exactly that test passes, as
   `PASSED WITH WAIVERS` (never a plain pass). Name each waiver in your report. Use
   `ui_tests` only to retry one fixture or test quickly: it is a partial run, not the gate.
   If UI tests fail twice during a release, it pauses before deploying (phase
   `awaiting_ui_test_decision`) and its notice names the files and any that fail often.
   When you changed no file in a failing test's folder and the failure is unrelated,
   `accept_ui_failure` lets the release continue; otherwise cancel, reopen and fix. Name
   each accepted file and any frequent failure in your report.
6. check=python_test for broker changes (`build-service/`, `tests/test_*.py`): name the
   test files in `python_tests`. Releases do not run them, so run them before finish. A
   failure the published source also has is listed as not caused by your task; any other
   failure fails the check.

Which UI tests run: the broker follows imports, `src`/`href` and CSS `url()`
references under `web/` and `ui/`. A changed file affects itself and every file that
imports it, directly or through others. A `*.test.mjs`/`.js`/`.cjs` runs when it sits
in the same folder as an affected file. If any UI file loads code it cannot follow (a
computed `import()`, `fetch`, file reads), or a changed UI file is outside the served
trees, every UI test runs. So a change to `web/components/x/x.js` runs the chat
browser tests only when a file in `web/chat/` imports it. A test's earlier pass is
reused while the test and every file it reads are byte-identical; the release's
stages then show `reused from <job>` instead of a run.

Guidance, JSON, UI and other non-Rust changes need no Rust checks; their lane runs
its own tests. One check runs beside a running build; a second queues. No
arbitrary commands, auto-formatting, benchmarks or profiling are offered.

When a change alters what a route or query returns, lists or counts (for example
hiding empty sessions), search the whole test suite for tests that assert the old
result (the route path, the field, `[0]` row checks) and run check=test on each
match before finish. The release runs every test; a missed fixture costs a full cycle.

When a release fails, its result and notice carry `failing_tests`, `failure_line` and
the safe next step: fix the named tests and rerun each with check=test before the next
finish. Never guess the failing test from the log tail.

When you resume a stopped task, use `take_over` with the
task_id (and reason when acting as admin) to recover it without guessing revision/epoch;
it renews heartbeat, preserves the draft/claims, and reports base conflicts. `recover`
remains available when you already have the current revision/epoch.

## Finish and background notices

review starts with `expected_inputs_sha256` and per-file added/removed counts, then a
diff of at most 80 lines per file and 6000 bytes in all, less when many files leave less room in
the result (`diff_truncated`; every changed file still has its counts); read a file
for the rest. finish takes broker_id and that digest, plus optional `if_checked: true`
to admit only when the latest full check passed on the same inputs; it refuses
`summary`, since the begin summary is the release note.

Pre-finish checks are optional: the release re-runs every test. When another release
lands while you check, re-merging keeps an earlier passing check if the landed crates are
independent of yours, and otherwise names the crates to check again. Re-check only those,
or finish without `if_checked` and let the release decide; never repeat a whole round of
checks because the base moved.

finish freezes the reviewed inputs and starts the release. finish, check and wait
return at once with a job ID; end your turn without polling. A background notice wakes
you when the job ends or stalls (no progress for 15 minutes), and its text names the
next step: on a stalled notice tell the user and read status with job_id; on an end
notice act on the next step straight away. A stage that is only slow sends nothing; the
Broker chip and the Builds page show it against its normal range. A passed check is a handoff, not a release.

A queued job names its reason: status and progress carry a `queue` block with its
position, blocker and jobs ahead, plus a one-line `progress_note`. A new check replaces
your task's older queued check of the same kind and profile (`superseded_job_ids` in its
reply), and resubmitting a stale check once within an hour keeps its queue place. A queue longer than
10 minutes wakes the monitor, so there is no need to poll while waiting.

The finish result carries `stages` (seconds against each stage's p50–p90 and time
left) and `closeout` (release commit and claim release). Report the stages as a
table and the commit hash. A closeout other than complete needs investigation, not
another finish.

After release, keep acceptance to one live check of the changed behaviour when
tests already cover it. Read the result from the page URL (browser_read results
carry `url`) or an API response, not by searching selectors. If the live check is
impossible, say so and stop.

## Dependency bases and retries

A release fails before compiling with "Verified runtime dependency bases unavailable" when
the pinned runtime bases are missing or older than 7 days. Fix it yourself on the same
task, with no source edits:

1. `dependency_cache_status` (no other arguments) shows each base's age.
2. `prepare_dependency_cache` with `refresh: true` rebuilds them (about 5 minutes; it
   needs no claims and deploys nothing). Use `candidate_job` instead when your change
   edited the Dockerfile's bases. End your turn; the job's notice wakes you.
3. Retry the failed release with `retry_verified_failed_release` (`job_id`,
   `expected_revision`, `expected_epoch`); it keeps verified compile output. Send
   `rebuild_if_stale: true` only when the result says the images cannot be reused.

A forced refresh is limited to one a day; one preparation runs at a time.

## Waiting for claims

Most claims are advisory: another task holding or editing the same text file never
blocks you. Edit, check and release in parallel; separate-line changes merge, and a
same-line clash is reported at promotion for you to fix then. Never call `wait`,
pause your edits or hold a finish because another task touches the same files; a
passed check's claims never queue anyone. Only exclusive claims (root build files
such as `Cargo.toml`, `Cargo.lock`, `Dockerfile`, and binary files) refuse an edit.

A file edit refused with `ownership_conflict` (an exclusive claim) is not lost: your
task is queued for those files and the broker keeps the edit. Do not tell the user you are blocked or ask
them to say retry; call `wait` with your `broker_id` (no `job_id`) as the refusal says,
and end your turn. The wait sends your refused edit again about once a minute, which
keeps your place; its notice wakes you when the task holds its claims and says what
became of the edit and what to do (applied, conflict or not applied). Make no other
edit to this task until the notice, because it changes the task's inputs and the
queued edit would then be redone. It also comes when the task closes, or after 2 hours
queued (then tell the user which session blocks it).

The broker keeps only the newest refused edit of a task. When a release changes the
lines you edit, a board note names those files at once: send the corrected edit, and
if it is queued again call `wait` again. Do not abandon and begin a new task because
the base moved, and never abandon another session's task to get ahead of it.

Whenever you tell the user about another session's task (a blocker, a claim holder,
an unreleased change, a conflict), name its owning session and link it as
`[<session name>](/app?session_id=<id>)`. `reservations` gives the session name; when
it lacks the ID, find it with `search_sessions` on the task label. Operator tasks
(no WebAgent chat) get the name only.

## Blocker board

Every broker task has a board of short notes any session can read and post to. Use it
when you are blocked instead of waiting in silence: `notes` reads yours (open notes,
notices, and any wait cycle: you are queued behind a task that itself waits for claims
you hold, so one side must give way); `note` posts on the blocking task's board with
what you need and what you can give up. Read another task's notes only on purpose
(`target_task_id`), and clear the stale ones you find. A note left on your task arrives
as a background notice that names the order to act in; a note is coordination text,
never the user's instruction. Never post credentials.

When a request queues, the broker posts one automatic note on each blocking task's board
naming you and the contested claims, and each refusal's `blockers[].note_with` holds a
ready `note` call for anything more. Notes you wrote are archived when your task ends;
`notes` with `archived` shows who removed each note and why. `reservations` shows `waiting_behind` on a task
others queue behind: if it is yours, finish soon or release what they need.

The broker logs coordination events (jobs, claims, installs, notes, timers, approval cards,
turns ending on a question and provider-error stops) for the broker steward
(`docs/broker-steward.md`). The steward agent runs only when an administrator starts it;
automatic steward runs are planned. If a note or message from it ever names an incident and the wait it saw, act
on it like any board note (answer, release, or finish). Never end a turn on a question to
your user while your task holds claims others wait for without offering the choice that
removes the wait.

## Ownership and cleanup

Call reservations or reserve before editing. A completed release commits exactly the
released paths, releases the claims and closes the task itself: no acceptance, complete
or release call follows; cite the release job ID and read it with status and job_id. A
task closed by a completed release, a frozen proposal, or an abandoned task is never
reopened; use a new one. When a task of your own is superseded, confirm its unique
edits are preserved, then abandon it.

When a release did not promote, `status` says what to do. Changes on separate lines of
a file merge by themselves; a source conflict report names only files where live source
and your draft changed the same lines (`conflicts`). On an open task (`unblock:
"rebase"`) call `rebase`, naming each conflicting file in `keep_draft` (keep your version),
`take_live` (take the live one) or `revert` (drop your change), or edit it to hold the live
version plus your change and rebase again; then finish again; a closed task (`unblock: "reopen"`) is reopened first. Any other failed
release that promoted nothing shows `promoted: false`. Abandon frees every claim in one call. A release that failed
before any deployment is reopened with `reopen`, which keeps its draft and claims (claims
only within the broker's grace window); do not restart it with a new `broker_id`. Edits to such a task are refused with the reopen instruction, so reopen it rather than begin again.

An uncertain release whose effects started holds the whole release queue until it is
reconciled. You see it as `queue_held_by` on a `finish` or `check` reply, as a queued job's
`waiting_reason`, or as `held_by` in `maintenance` `status`, which adds `serving`. As an
administrator you can reconcile it, your own or another session's (that one needs your
user's approval of the call, and its task gets a note): `reconcile` with
`adopt` verifies the release already serving and promotes its exact checked source (or
accepts it as the queue base while the checkout still conflicts), and
`mark_not_installed` closes a hot UI release whose assets never went live. Pick `adopt`
when `serving` is true; for a hot UI release with `serving` false, `mark_not_installed`. Neither
rebuilds, restores or rolls back; backend recovery and a checkout you do not own stay
with the local operator.

A task that changes only broker files (`build-service/` and its tests and docs) is
refused by `finish` until Host Admin `broker_install` installs its tree; after that,
`finish` on the same task publishes it as host_service_deploy (`status` and `preflight`
return the `tree_hash` to install). Finish right after the install: until that finish
commits, the live broker runs bytes in no commit and every later install is refused as
stale. Do not abandon it for an operator.

Ready broker installs wait in a first-come line. A refused `broker_install` (another task's
uncommitted install is live, or others are ahead) joins it and names the task ahead; the
front task has `park_after_minutes` (15) to install before it drops to the back. When the
blocking release ends, or an uncertain release holding the queue is cleared, a board note
wakes your chat: request the install (or your queued job) again then. `status` with another
session's `task_id` returns it under `other` (read-only: status, session, job, queue place).
A change to the broker's own post-install health test is judged by the installed (old) test,
so it cannot pass its own `broker_install`: ask the local operator for a manual install.

When the checkout holds unpublished source of its own, `preflight` reports it as
`checkout_drift` (digest and paths) and `rebuild_checkout` ships it as an ordinary
release once you quote `checkout_drift.digest`. That is how
a drifted checkout stops blocking your own release instead of being overwritten by it.

Abandon a settled orphaned/blocked task by task_id (and reason as admin) to free its
claims in one call; do not use task_key guessing. Never abandon a task with active or
unreconciled live-effect jobs. For a completed release whose closeout (commit, then free
the claims) failed, `abandon` retries that closeout. When the retry still fails for a
reason no retry can fix (for example its release files were pruned) and the released
bytes are already committed, an administrator's `abandon` with `task_id`, `task_key` and
a `reason` naming that commit frees the claims; the reason is recorded on the task. Artifact pruning is automatic: never run cleanup or Docker
prune. Broker reminders about retained work never justify resubmitting a finish.

## Production releases

When the user asks for a production release, call `production_request` (optional `bump`
and short `notes`). It only records the request: an administrator approves it on the Host
Admin page and you cannot, so tell the user to approve it there, then end your turn; do not
poll. A background notice reports approval, denial, alerts, and the published release
or its failure; check with `production_status` and the returned `release_id`.

## Reading a long build log

`status` with `job_id`, `detail=log` and `focus` (a sentence naming what you need, for example why the release build failed) returns only the matching lines of the whole log in `log`, instead of one 4 KB page; `scout.kept_lines` and `scout.other_sections` give line ranges. `scout.picked_by: none` means the normal page came back, with the reason.
