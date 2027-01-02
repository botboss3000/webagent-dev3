---
status: runbook
summary: Host-side build/prune/opt-in procedures
covers: build-service/buildctl.py, build-service/artifact_prune.py, build-service/scheduler.py, build-service/scheduler-defaults.json
---

# V3 Build runbook (operator material)

Host- and broker-side material for operators and for tasks that explicitly call for host or broker work. In-app agents use Codebase Admin's `build_work` guidance instead.

## Storage checks and artifact prune

Check development storage after each terminal build, including UI releases.
Use df -h /, docker system df, and sudo /usr/local/sbin/v3-artifact-prune
for a dry run. The v3-only webagent-dev-artifact-prune.service runs about
every ten minutes from its timer (lock overlap, an unhealthy runtime, an unreadable job
record, or a build in a release step or waiting for a decision defers it). Before each deletion it plans again from the current
records, rereading only the changed ones, and it starts no deletion after 200 s, so it ends with its
report before the unit's 300 s limit; the rest waits for the next run. Its apply mode retains open tasks,
uncertain/interrupted work, failed releases for 8 days
(`scheduler.cancelled_draft_keep_seconds`) and until their task has ended, the pinned recovery task, active compilers,
mounted releases, runtime data and stopped rollback containers. It deletes
eligible aged completed/cancelled/failed or abandoned task artifacts while preserving
receipts. Inspect its bounded operator-pruning deletion reports, written only
when it removed something.
Do not substitute the historical v2 prune script or host-wide Docker prune.

Inspect the service result if cleanup fails. Retained rollback containers and
protected rollback material need a separate reviewed cleanup decision.


## Broker internals

Merged releases (`scheduler.merge_queued_releases`, off by default): queued Rust releases of any sessions, at most two per session, whose changes do not conflict line by line build as one, up to `scheduler.merge_max_members` per image build (1–6, default 4). Each retains its own durable job ID, commit and claim release (`build-service/README.md` "Merged releases"). A started image build stays frozen. If a UI release finishes during it, the broker checks that non-UI inputs are identical, then rebases its candidate onto the new UI snapshot before deployment. Files merge three-way, so only a same-line overlap conflicts. The conflicting task keeps its draft: run the `rebase` action naming each listed file in `take_live` (then redo your change), `keep_draft` (the draft already holds the live version plus your change) or `revert`, and finish again (a closed or failed task is reopened first). A task ID is single use.

The API serves UI assets and seeds new coding workspaces from a broker-owned, versioned source snapshot behind a stable read-only mount. The broker atomically selects the complete snapshot and verifies the served UI; a release whose changed paths are all `docs/*.md` skips that served-UI check (the container health check still runs), since docs pages have nothing for it to verify. Runtime code, config and abilities stay pinned to their tested container release. Edits in another task workspace or the writable File Manager checkout cannot change mounted release assets. Only the broker chooses development targets; production is never a target of a development release (production releases are requested apart with `buildctl production` and approved by the user, `build-service/README.md` "Production releases"). An uncertain external effect blocks subsequent releases until reconciliation. While one holds the queue the broker checks it every minute against what is served (`buildctl.py uncertain-check` shows the same decision read-only), records the result on its receipt, alerts after `scheduler.uncertain_alert_minutes`, and, when `scheduler.uncertain_auto_resolve` is `on` or `on_conflict_adopt`, adopts or marks not installed only what it proves (`build-service/README.md` "Uncertain release check"; the shipped default `observe` only records).

After both replacements are healthy, the broker promotes changed release files
into the shared checkout if those paths still match the prior or new release.
A conflicting direct checkout edit holds subsequent releases for reconciliation.

Codex uses the same broker through server-side `buildctl.py`: `begin` defaults to an isolated workspace (`--purpose-file FILE|-` adds the user's request, shown to overlapping tasks; build-service/README.md "Overlap brief and wake"; `--on TASK` stacks it on another open or handed-in task's draft, and `stack-alone ID` releases a stacked task without waiting, README "Stacked tasks"), `inputs --task ID` reads its digest, `finish ID --expected DIGEST` queues one release, and `wait ID` polls without creating a job. Legacy shared-checkout work must not overlap isolated tasks.

Local operator sessions can run from the T480 laptop or from the sidekick (ar-NUCi7), both over SSH (`ar`, and `webagent-ops` for routine broker commands). Tasks from either show as the same local operator (`t480`), so the summary's session name tells them apart. Sessions on either computer never run Rust checks or tests locally. They go through the broker, which runs them on the server or, when its sidekick lane is switched on, may run them on ar-NUCi7 (`buildctl sidekick status`; `build-service/README.md` "Broker sidekick").

## Early release work (trial, off by default)

Why it is off: `docs/switched-off-build-features.md`.

`scheduler.early_release_work` (`off`, `on`: beside a then_release check, or `stacked`: for the release queued
behind a running one; `stacked` also pauses `merge_precheck` and `compile_ahead`) and `scheduler.early_release_wait_seconds` (default 300) are read live
from the installed settings file. Look at `early_release` on the check and on the release (`buildctl job JOB`): it
says whether the early compile and tests were used, how long the release waited, and otherwise why not. To stop using
it set `off`: a running early job is cancelled and releases build as before. Expect one replay of the tests in the
first release after the install that brought it. Details: `build-service/README.md` "Early release work".

## Targeted cancellation

Use `buildctl.py cancel <job-id> [--request-id <stable-id>]` or the administrator
Builds stop button. Read the same durable job after a timeout; never resubmit
finish or create a replacement build to discover its outcome. Open source tasks
still use abandon. A queued job becomes cancelled immediately. An active build
requests termination of its subprocess group; Buildx backend cleanup can outlive
the client. Admitted batch members share one tested candidate and stop together.
After UI activation or container stop intent, cancellation only stops at a safe
phase boundary and yields uncertain until reconciliation. No automatic rollback
or retry is performed. Receipts, frozen source, and rollback material remain.

CLI cancellation of an admitted shared build requires `--include-batch` after
reviewing its affected job IDs. Both clients bind their request to the observed
batch membership; if admission changed it, refresh and confirm the new scope.


## Source synchronization decisions

Run `buildctl preflight TASK` (in the app: `build_work` with action="preflight") before finish. The content-free
report compares all allowlisted V3 checkout source with the deployed release,
lists missing/modified/checkout-only paths and flags paths touched by this build
and promotion conflicts. Runtime data and file contents are excluded. Page with
offset when next_offset is present. Status and the Builds dashboard also flag drift.

With drift, finish keeps the task open and returns needs_decision. Choose
sync_decision="synchronize", "proceed" or "cancel" and pass expected_sync_digest
from the current report alongside the normal expected_inputs_sha256. Synchronize
copies deployed files the checkout is missing back into it and never overwrites a file
that differs. When files this release changes still differ, it returns needs_synchronization
with `left_for_merge`: merge those into the draft, then preflight/finish again. Proceed uses the frozen deployed
release and preserves its changes, but does not repair checkout drift or authorize
overwriting source conflicts. Cancel abandons the open task.

Admission and pre-deployment checks can pause an already queued job with
needs_decision. Use action="decide" with the same task_id, choice and fresh digest;
this resumes or cancels that same durable job, never submits another finish.
Changes to checkout, release or candidate invalidate the decision. A decision
never overrides live deployment authorization or uncertainty reconciliation.
After deployment, a promotion failure remains uncertain and includes a refreshed
synchronization report; never replay its external effects. Legacy direct-checkout
builds require synchronization or migration to an isolated task before proceeding.

## Queue compatibility preview

Pending job projections include an advisory `queue_preflight` report before
compilation. Builds cards link peer jobs and show conflicting or overlapping
source paths, same-caller eligibility, already-started builds, separate UI
releases and pending source decisions. Identical edits are compatible; sequential
edits are checked in queue order. The preview does not start, cancel or combine
jobs. Admission decides the real merge, up to `scheduler.merge_max_members`.
Reports show bounded examples with an explicit partial flag. Owner-scoped
status never reveals other callers' jobs; administrator Builds views may compare
all callers. Only path names and fingerprints are examined, never credentials
or runtime databases. Behavioral conflicts across different files still need tests.

## Retained task reminder post-process

The protected broker reconciles reminders every 60 seconds, with a default
inactivity window of 86400 seconds. Operators may create the single-link
regular JSON file build-jobs/coordination/leftover-notice-policy.json with
"stale_after_seconds" (60 seconds through 30 days) and the optional keys listed in
build-service/README.md "Stale tasks"; malformed policy fails closed and defers
reconciliation.

With "mode":"on", the same loop deletes unpublished edits idle for 7 days
(`delete_after_seconds`), suspended tasks included, and closes the task. Nothing is
archived: one line in build-jobs/coordination/deleted-tasks.jsonl stays. Tasks with a
queued, running, waiting or uncertain job, and tasks marked keep, are left alone.

GET /api/v3/sessions/{sid}/administrator/notices projects private reminders
with current Codebase Admin access and user/session ownership.
POST /api/v3/sessions/{sid}/administrator/notices/{id}/review requires browser
CSRF protection and acknowledges only that revision. Administrator Builds
shows up to 50 unreviewed reminders with available source, conversation,
build receipt and retained-space evidence; session reads show up to 20.
Reviewing entries reveals later entries on refresh.

Operator CLI commands buildctl.py leftovers and buildctl.py review-leftover
<exact-notice-id> operate within their own caller namespace. Codex tasks have
no actual Codex conversation ID; Administrator Builds is their fallback.
The broker does not send messages into Codex chats or start WebAgent model runs.
Reminders are UI metadata and do not change tool permission. Reviewing one
does not make artifacts eligible for pruning. Investigate unique edits,
ownership and uncertain effects before using the existing abandon or operator
reconciliation workflow.


### Automatic rebuildable check-cache retention

The protected broker expires direct `target` and `cargo` directories under
`build-jobs/checks/<task-key>` and legacy `build-jobs/coordination/checks/<task-id>`
after two hours without cache writes or broker-recorded task activity. Open,
failed and uncertain tasks can retain their source and evidence while losing
rebuildable outputs. The minute post-process removes at most four cache folders
per cycle, shares the host artifact-prune lock, leaves these caches alone while builds or external
compilers run (then only ended jobs' own scratch goes, two folders per cycle), and pins running-container mounts. Symlinks and overly large inspection
trees fail closed. Receipts under `build-jobs/cache-pruning` record intended and
completed removal. Source snapshots, logs, experiment scratch directories, job
receipts, runtime data and rollback releases are outside this cache policy. The pass lists, sizes and deletes
without the broker lock; under it, just before each folder goes, it rechecks that no job started and that the folder
and its task's records are unchanged, and renames the folder aside (a stopped pass's renamed folders are removed by
the next one).
Operator checks must start Cargo before writing these caches and must mount any
cache used by a disposable container; prefer broker Cargo checks for admission
coordination. Expired caches rebuild on the next check.


### Checkout caches and reconciled terminal artifacts

The same broker minute pass expires fixed checkout `target/debug`,
`target/release`, `target/cargo-home` and `target/session-naming-check/debug`
after two idle hours. Adjacent logs and evidence remain. Specific V3 container
mounts, including stopped rollback mounts, are preserved; the broad live checkout
mount does not pin rebuildable caches.

Interrupted and uncertain task source/job artifacts are never deleted by age: they require an
explicit local operator investigation. A failed release's job folder goes after 8 days once its task
has ended (see "Storage checks and artifact prune"). The working
copy of an open or failed-release task idle for 7 days is deleted by the pass under "Retained task reminder
post-process" when its mode is `on`, but never one with an uncertain job or marked keep. Preserve unique
edits elsewhere and reconcile external effects first. Read the current reminder
identity and use `buildctl.py clear-retention NOTICE_ID --unique-work-preserved
--effects-reconciled` only when both assertions are true. This records exact source
and job digests, then starts a two-hour grace period. A changed source or job
invalidates eligibility. The pinned `4f605f3b-4444-4447-a511-3a9d4b9677df` job is
excluded. Job JSON receipts and task metadata remain, including original uncertain
status; clearance is not a build replay or outcome rewrite. Reminder review alone
does not authorize deletion. No live database or session workspace is eligible.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
