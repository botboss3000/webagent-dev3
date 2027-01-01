---
status: living
covers: build-service/audit.py, web/admin/pages/builds/auditor-setting.js, abilities/Administrator/prebuild_audit/**, crates/modules/configuration/src/build_audit.rs, config/system/build-audit.json, config/system/build-audit.settings.json
summary: Broker-owned build audit pipeline — one Build Auditor (modes prebuild, dispute, postbuild) on a frontier model, versioned intent, test reviews, audit cards, tier rules, parked releases and the audit time limit, feedback, shadow controls, send-backs and dispute results delivered to the builder chat, the late audit of a release no pre-build verdict judged, the report-only auditor and the performance tracker; the audit judges the requests the task list cites, later chat messages re-judge ask cards, the audit judges a fingerprint of the task's own change, the third send-back asks the user, and a builder may dispute numbered findings of a send-back
---

# Build audit pipeline

The broker owns the audit record and this repository owns its rules. A builder session
talks only to the user; auditors read and judge, never edit source or builder prompts.
Every verdict names a criterion in a frozen, versioned intent record.

Two pages hold the rest:

| Page | Sections |
| --- | --- |
| `docs/build-audit/send-backs.md` | Revise verdicts, repeat audits and ask cards; Decisions already made; Disputes; Messages in the builder chat |
| `docs/build-audit/records.md` | Intent record; Audit cards; Shadow deterministic controls; Tier log, feedback groups and accuracy; Verification and feedback; Feedback filing (with "Small docs corrections"); Report-only auditor; Performance tracker |

## Parked releases

A built release whose pre-build audit has not decided when it reaches the deploy step parks instead of holding its build slot (`_audit_deploy_allowed(park=True)` and `_park_job` in `build-service/host.py`). It gets status `parked`, phase `parked_for_audit`, keeps its built images and its task's claims, and frees the slot for other queued work. Merged batches and hot UI releases cannot park: a hot release stays queued until the verdict (`_audit_queue_wait`), and one that starts undecided waits in place. Both kinds wait for each auditor run (`audit_tries`, 3 in a row by default), each with its own `audit_minutes` and extra time: with the defaults at most 3 times 25 minutes. The auditor of a page or ability release starts at finish (see "When the auditor starts and ends"), so a queued one usually has its verdict before its turn.

`_resume_parked`, run from `_start_next` and every `PARK_WATCH_SECONDS` (15 s) by a broker thread that `_watch_parked` starts only while a release is parked, restarts a parked release once the audit gate is no longer `hold`, but not while a broker install drains: the release stays parked until the drain ends. `RESUME_POSITION` (`"next"` by default) puts it ahead of other queued work; `"end"` starts it only after them. A resumed release skips the build and the audit start. Before it deploys, `_rebase_resumed` compares its base with the live release. On unmoved source it deploys as built; otherwise `_rebase_after_ui` rebases it, and changed inputs go back to the auditor while the release parks again. A rebase that would change compiled inputs puts the release back in the queue (`rebuild_on_resume`) and it builds again on current source ("Building again" below). A sent-back release resumes without a new audit, and its gate ends it with its findings. A rebased resume compares the task's own files, live files included, so only a rebase that changes the task's own change runs the auditor again. Parked releases survive a broker restart.

`audit_minutes` (5–60) in `config/system/build-limits.json` is the audit's time limit (an auditor that still works then gets extra time once: `docs/build-audit/send-backs.md` "Extra time"), read live (`build_limit_seconds` in `build-service/host.py`): how long a release may stay parked, how long a release that cannot park waits for the audit, and every tier's auditor timeout (`AUDITOR_TIMEOUT_SECONDS`, set by `_audit_enqueue_launch` before each launch; card timeouts follow it). Without that file or value it is `scheduler.park_after_minutes` (5–60, default 15, in `build-service/scheduler-defaults.json`), which also is how long an ordinary failed release keeps its claims (`Scheduler.failure_grace`).

A release parked for a question to the user does not fail at its deadline: it returns to its place in the queue at once, waits there without a time limit (`_audit_queue_wait`), and builds again after the answer. Any other release still parked at its deadline fails as "Parked release expired, not deployed" (`park_expired`): its build stays on disk, `Scheduler.settle` frees its claims at once, and the failure reason reaches the builder through the usual failed-release notice and the job's status on the Builds page. The broker request `v3_build_extend_park` (`_extend_park`, owner or administrator) adds `PARK_EXTENSION_SECONDS` (5 min) to the deadline, up to `PARK_MAX_SECONDS` (60 min) after parking. A parked release can be cancelled like a queued one. The Builds page shows a parked release as a yellow chip in its own lane, with a card (`web/admin/pages/builds/parked.js`). It reads the dashboard's `parked` list (`_parked_views`), counts each down to its deadline against the broker's clock (`now`), and offers +5 min through `POST /api/v3/admin/builds/{job_id}/extend-park` until the 60-minute limit.

**Building again.** A release that builds again under its own job, after a question to the user or after compiled source moved, uses a new release folder (`release-<digest>`) when the source differs from its first one. Its earlier build's `execution/<job id>` folder is removed first (`build_leftovers`), unless its images were already built from that source. It builds alone, never in a merged build. Before the audit gate, `_audit_rebuilt` compares the release's own change with the one the audit judged: the same change keeps its verdict or the user's answer, a different one is audited again.

### Unattended and Permanently parked tasks

When an app-owned task loses its heartbeat, the broker posts a note on its board and the app reports what became of the builder chat when it delivers it (`follow_board` and `inactive_outcome` in `crates/modules/engine/src/runtime/recovery.rs`; outcomes in `Board.REPLIES`, `build-service/board_host.py`). `Scheduler.release_orphan_claims` acts on that outcome:

- `deleted`, `archived` or `gone` (the chat no longer exists): the task becomes **Permanently parked** at once.
- `stopped` or `inactive`: the task becomes **unattended** once `park_after_minutes` has passed since delivery.
- `delivered`: only claims another task waits for are freed, 5 minutes after delivery.

None of these apply while the task, or its owning session, has an approval card open (its newest `approval_opened` steward event is newer than its newest `approval_decided`, and under four hours old): a chat waiting on the user, often for the task's own finish, is not orphaned (`Scheduler.approval_open`).

Both states free every claim the task holds and keep its build, and its files until 7 days without work (`build-service/README.md` "Stale tasks"); the state is stored as `builder_state` on the task and cleared when the task is recovered, taken over or reopened. A task with a parked release keeps its claims until that release's own deadline decides it. Not detected yet: a chat whose last run failed with a provider error, one waiting on an approval while its user is away, or one that ended without acting (all report `delivered`). Showing these states with Reopen and Abandon on the Builds page: Not built. Tests: `tests/test_builder_state.py`.

Tests: `tests/test_build_audit_wiring.py` `DeployHoldTests` (parking, resume, rebase on resume, expiry, freed claims, +5 min, one auditor timeout) and `tests/test_waiting_reasons.py` (drain, building again).

## Unassigned stages

Which stages are off today and what was measured: `docs/switched-off-build-features.md`, "Build auditors".

One stage is read from the live config `config/system/build-audit.json`: `prebuild` (`AUDIT_STAGES` in `build-service/audit.py`). It runs only while an agent is assigned to it; choosing **Off** under Auditors on the Builds page turns the build audit off. One build can differ from it: the switches on its card (`docs/build-audit/per-build.md`). There is no separate on/off switch (the validator in `crates/modules/configuration/src/build_audit.rs` rejects the removed `enabled` key). The broker derives the stages with `stage_switches` from `assignments` (`Broker._audit_stages` in `build-service/host.py`) at each audit step, so a change applies to the next release without a broker restart. `_audit_applies` audits a build only while a pre-build auditor is assigned.

An unassigned pre-build stage launches no auditor and leaves no verdict row, job mark or worker message: `AuditStore.skip_stage` only sets `prebuild_verdict` to `skipped`, and `_audit_deploy_allowed` lets the release deploy without waiting. Its record then says `not audited`, never that the audit passed. The builder chat hears from the audit only when it must act: a send-back, a dispute result or the answer to a question about a finding (`builder_notes`, `docs/build-audit/send-backs.md` "Messages in the builder chat"), and audit cards. A pass sends nothing. Older chats still draw a passed audit's notice as a "From the build auditor" card (`audit_notice` in `web/chat/messages/row-kinds.js`, `notice-rows.js`). Tests: `tests/test_build_audit_switches.py`, `tests/test_build_audit_wiring.py`, `web/chat/messages/row-kinds.test.mjs`, `web/admin/pages/builds/builds.browser.test.mjs`.

## Late audit

A release that went live without a pre-build verdict is audited afterwards, and an administrator can have any release audited with
**Audit now**. Neither holds or changes the release: [build-audit/late-audit.md](build-audit/late-audit.md).

## Local operator releases

Releases by local operators (Claude Code, Codex, OpenCode, owner `t480`) are audited like in-app ones.
They have no app chat, so the operator uses `buildctl audit TASK` instead: `--request` records the
user's own words before finish (request source `operator`; without it the task summary is judged,
source `summary`), questions and send-backs are posted once on the task's blocker board
(`_audit_note_operator`), `--answer` sends the user's answer and `--wait` returns when someone must act. The app is never offered an operator's cards,
verdicts or later messages. A broker-only release is never held: its
pre-build audit ran before the install went live. One that changes only tests or the broker README has no install and waits for its audit. After a send-back, `--dispute N "reason and proof"` contests
findings (see "Disputes"), and `--wait` exits 5 when the audit no longer holds the release: change nothing and finish
again. Steps and exit codes: `build-service/README.md` "Audits of local operator releases".

Tests: `tests/test_build_audit_wiring.py` (`OperatorAuditTests`).

## Roles

- **Builder**: the user's session agent. It snapshots the raw request and task list. After a pre-build revise its failed release names the
  auditor's findings and required changes; otherwise it sees the outcome
  and the criteria being held.
- **Build Auditor**: the built-in agent `build_auditor` ([build-audit-modes.md](build-audit-modes.md)) with the `prebuild_audit` ability on a frontier
  model, in the mode each launch names: `prebuild` validates the frozen intent and the change
  against the user's raw request (the raw request wins), `dispute` checks contested findings,
  `postbuild` runs the late audit.
- **Late audit** (role `postbuild`): the Build Auditor in its `postbuild` mode, for a release no pre-build
  verdict judged, or for any finished release when an administrator presses **Audit now** (see "Late audit"). A release with a pre-build verdict completes when it deploys (`postbuild_verdict` `skipped`).
- **Broker**: owns state, timing, gates, card delivery, feedback and shadow agreement.
  The broker orchestrates and never calls a model itself.

Auditor tools are read/run only, enforced by the ability permission profile; auditors have no file-write or host-write tools.

## Starting tier

Deterministic path rules choose the starting tier in the broker reservation scope:

- **low**: documentation, copy and styling paths.
- **high**: permissions, tool scopes, role gates, payments and data-deletion paths, and
  broker authority code.
- **normal**: every other path.

A change touching any high path starts high, even when it also touches low paths. Every
decision records its reasons and files. A task's tier only ever goes up between its
check and its finish (`finish_after_check`). The store can also take a raise with a reason from an auditor
(`raise_tier`), but no auditor tool calls it yet.

## Pipeline and verdicts

Build work starts only after intent v1 is frozen. No deploy or promotion stage may run before a
pre-build `pass`.
A `stop` cancels the job; a `revise` ends it too (see below), and the
fixed release compiles from the warm folder a finished compile left.

### When the auditor starts and ends

- **A release that compiles** (`build_deploy`): finish only queues the auditor (`waits_build` on its launch). It starts when
  its test build has compiled (early) or once its Rust tests passed too (late), at the latest at the deploy gate. Its time
  limit counts from there. `scheduler.audit_timing` decides: by default early while the broker is backed up, because an
  early send-back saves test time, and late while it is not, because a release whose tests fail then costs no audit
  session. The choice and its reason are kept on the job (`audit_timing`). Settings and rules: `build-service/README.md`
  "When the audit runs".
- **A queued release whose change already compiled** (its check evidence, or an earlier job on the same inputs) starts
  its auditor while it waits, in early mode (`_audit_start_proven`).
- **A full check before the finish** (`audit_timing.audit_checks`, on by default) may start the audit in early mode (`_audit_check_start`) when the user's request is
  known: a local operator stored it, or the app sent it with the check, which today it does only for a check with
  `then_release`; any other in-app check leaves the audit to the finish. The finish keeps the auditor and its
  verdict while the change is the same; an edit ends an auditor that has not decided.
- **A fast release** (`scheduler.fast_lane`, off by default) is audited before it builds: it waits in the queue without a
  build slot while other releases pass it (`build-service/README.md` "Fast releases").
- **A release that may go live before its last tests** (`build-service/README.md` "Live before the last tests") starts its
  auditor early whatever the mode says, so the verdict comes while the tests run. It never goes live without one.
- **Releases waiting together** in the queue may share one merged build, which takes only passed ones, so theirs
  start there (`_audit_start_for_merge`).
- **Page and ability releases** start theirs at finish: their tests run under the publication lock, where waiting for an
  auditor would hold up every release. A broker install's auditor starts at its install gate.
- **A release that fails or is cancelled before the verdict** ends its auditor (`_audit_end_stopped`, on every app poll). The
  next finish is judged, also when the change is the same. The same goes for a check that ends without passing.
- **A send-back while the tests still run** stops them (`_audit_stop_sent_back`): the release ends with the findings
  before anything is deployed. `audit_timing.stop_on_send_back` switches this off.

Pre-build verdicts are `pass`, `revise`, `ask` or `stop`; a late audit answers only `pass` or `revise`. Every finding
has the form `{criterion, verdict, evidence, required_change, user_input_needed, tests}` (pre-build
adds `harm`), where
the criterion verdict is `met`, `partly`, `not met`, `unclear` or `out of scope`. A finding
whose criterion is not in the frozen intent version is refused. `tests` is the auditor's
review of the tests behind the criterion ("Tests review").

The pre-build verdict holds only for the inputs it judged: the broker stores the change
fingerprint (`change_fingerprint`) when the build starts, and a later release job with a different one (a reopened
and changed task) sends a passed audit back to `revising` and the pre-build auditor runs
again on the final revision. A rebase onto other releases' changes at deploy time leaves
the builder's own diff unchanged; for a release that was not parked it does not re-audit,
and a same-lines conflict fails the job. A resumed parked release whose rebase changes its
inputs goes back to the pre-build auditor (see "Parked releases").

The pre-build stage asks
the user at the third send-back (see "Revise verdicts, repeat audits and ask cards"). A builder may
dispute numbered findings of a pre-build send-back once (see "Disputes").

Auditor timeouts: low and normal tier releases go on, recorded as an unclear criterion and
marked "not audited"; the high tier holds for the user.

## Auditor assignments

The live setting `config/system/build-audit.json` holds agent ids. The broker reads only
`prebuild`, `report`, `steward` and `auditor`. An empty string means that role is
unassigned ("Unassigned stages"); with no pre-build auditor assigned no release is held and
builds run unaudited. Old `postbuild`, `second` and `docs` keys are still accepted by the validator
and ignored. Two optional keys hold no release: `report` (the report-only
auditor) and `steward` (Broker Steward); a third, `auditor`, is the agent the Builds page
keeps for the Build Auditor; only **Audit now** starts it. `config/system/build-audit.settings.json`
has no descriptors; every key is excluded with a reason, so All Settings and the configuration composer cannot turn Blocking on. The file saves through the admin configuration API
(`GET/PUT /api/v3/admin/configuration/build_audit`) with a digest fence; its validator
is `crates/modules/configuration/src/build_audit.rs`.

Administrator → Builds has a collapsed **Auditors** row in its lower list. Its heading says the saved
mode only ("Blocking"), and "Unsaved changes" until Save. The row holds **Off**, **Report only** and
**Blocking** as plain radio lines; no agent is chosen there.
Off empties `prebuild` and `report`; Report only sets `report`; Blocking sets `prebuild`.
A save changes the mode only: the agent ids already in the file (`prebuild` or `report`, `auditor` and
`steward`) are written back as they are, `auditor` is `build_auditor` when none was saved, and nothing is
saved until Save is pressed. A file with both keys shows as Blocking (`web/admin/pages/builds/auditor-setting.js`). The app watcher
records the model the auditor chat actually runs on: the roster's model for the new chat's execution mode,
resolved as message admission resolves it (`audit_watch.rs` `auditor_model`).

## Broker hooks

The broker reads `config/system/build-audit.json` for the `prebuild` and `report` assignments
(`audit.assignments`, `AUDIT_STAGES`); when no pre-build auditor is assigned the pipeline is off and builds run unaudited. `build_work begin` creates the audit record for the task and
sets the deterministic starting tier from the task paths, recomputed as paths change
until the intent is frozen. `build_work finish` snapshots the raw user messages and
task list supplied by the server (never model-typed text) and freezes intent version 1
before build admission; the audit database lives in the broker work directory.

Auditor launches go through a launch queue in that database. Each launch names its `mode` (`LAUNCH_MODES`: `prebuild`, `dispute` or `postbuild` for the late audit), which the app switches the auditor chat to. A small app watcher
(`crates/modules/administration/host/api/audit_watch.rs`) polls the broker every five
seconds through `v3_build_audit`, opens a session with the assigned agent, sends the
auditor message built by `audit.auditor_message` (role, raw request, frozen criteria,
changed paths, any evidence and note) and acknowledges the launch with the session id,
model id and model family. An audit of a task from an app chat links that chat after the task
id in the opening message as `[<session name>](/app?session_id=<builder chat>)`; the dispute
message links it the same way. An audit with no builder chat (report-only, local operator)
has no link. While the file `asleep.json` exists beside the broker's socket the
watcher asks nothing (`broker_sleep` in the Administration module): the broker is asleep, which it
is only with nothing pending here, and a request would wake it (`build-service/README.md` "Sleep
when idle"; off by default). Before that message the watcher puts the chat in the launch's
`mode` (`enter_mode`); a launch without one keeps the agent's default mode. The modes and
their texts are in `docs/build-audit-modes.md`. A launch that cannot start gets no message
and is reported with the broker action `launch_failed`: at once when the agent lacks the
mode, and after a minute when the agent keeps refusing the chat (`REFUSED_FOR`), because a
busy database gives the same refusal for a moment. Every other error (creating the chat,
entering the mode, sending the message) is tried again at the next poll and reported once it
kept failing for two minutes (`LATER_FOR`), with the failing step and its status but not the
error's text. A failed poll (the broker unreachable) tries no launch, so it clears both clocks
(`forget_streaks_after`). When the report itself fails, the next one comes two minutes later. A 409 (chat limit, changed revision) clears that clock and is never reported; a
started chat, or a launch the broker no longer lists, clears it too. `deploy_gate`
holds deployment until the pre-build verdict is `pass`, ends the release with its findings on
`revise` and cancels the job on `stop`. Auditor sessions run read/run only. Successful `prebuild_audit_verdict` and
`prebuild_audit_dispute_result` tool results are forwarded to the broker by
`src/ability_plugins.rs`, which records the verdict, finishes the launch and records
the shadow controls. Launches time out by tier policy: `low` and `normal`
go on unaudited, `high` holds for the user.

Tests: `tests/test_build_audit_wiring.py` (assignments, intent criteria, auditor
message, launch queue, deploy gate and the host `v3_build_audit` actions).

## Release behaviour while audited

- The auditor brief carries a bounded unified diff of the task, with checkout paths
  (no `v3/` prefix), because an auditor cannot open the builder's unreleased copy.
- The deploy gate waits for the verdict instead of failing the job. A built release
  parks while it waits, and a release that cannot park polls every 10 seconds
  (`AUDIT_HOLD_POLL_SECONDS`) with a "Waiting for the build audit" progress note; both give
  up after `audit_minutes`, or when the last of its auditor runs (`audit_tries`) and any extra time ends, or on cancel (see Parked releases). A high-tier
  timeout opens a stage card with "Proceed on best guess" and "Stop this change".
- Releases by the local operators (`LOCAL_OPERATORS`) are audited (see Local operator releases).
- A failed job whose phase history never reached a live install step
  (`installing_prepared_assets`, `switching_ui`, `stopping_loop`; `EFFECT_PHASES` in
  `build-service/scheduler.py`) is not a live effect, so a task held by the deploy gate can
  be abandoned at once.

## Tests review

Every finding carries `tests: {coverage, missing_cases}`. Coverage is
`adequate` (a test fails if the criterion breaks), `weak` (tests would miss a likely
break), `missing` (behaviour changed and nothing tests it) or `not needed` (prose,
configuration or other changes no test can check). `weak` and `missing` list each test
case to add, one line each, at most eight. `abilities/Administrator/prebuild_audit/runner.py` and the verdict tool's
`tool.json` require the field; the broker accepts findings without it and counts them as not reviewed.

The pre-build auditor makes a code change with `missing` tests `not met`, naming the tests
in `required_change`, so the builder writes them in a fix round before deployment. The
next pre-build auditor checks that the asked-for tests were added and test the criterion
rather than the code as written. Auditors never write tests.

Tests: `tests/test_build_audit_tests_review.py`, `tests/test_build_audit.py`
(`TrackerTests.test_weak_tests_must_name_cases`).

## How critical the pre-build audit is

The `prebuild` mode and the `prebuild_audit` skill ask the auditor to judge the requests and then to try to break the change: read every diff, follow what uses the changed code, and walk failures, concurrency, access, data loss and cost. The brief's "Guides for this change" (`review_guides`, `REVIEW_GUIDES`) lists the project guides that fit the changed paths. With `file` (and `from_line`) the task view returns any finished source file of the unreleased draft (`Broker._audit_draft_file`), because the checkout still holds the released version; paths outside the task's tree and inspection data are refused, and no link is ever followed (`_audit_read_inside` opens each folder from the one before it, because the broker reads as root and a builder can change its draft meanwhile).

The brief stays under `AUDIT_MESSAGE_BYTES` (60000). The user's raw request keeps at least `AUDIT_REQUEST_CHARS` (8000), and the diff is cut first.

The brief's "Docs that describe the changed code" (`docs_section`) names up to 15 docs pages whose `covers` front matter matches a changed file and says whether the change edits each, unedited pages first; when no page matches, it says so. A change to Markdown files only gets no such section. A page without `covers` is never named.

## Docs check before a release

The pre-build auditor also checks the docs: it compares the pages the brief lists, and any doc edit, with the finished code. A docs fault never holds a release (user, 2026-12-31). The finding names its kind in `docs`, and once the release is live the broker files it as an issue: a false security page `high`, a false page `normal`, an incomplete page or a new back-end area no page describes `low` (`docs/build-audit/records.md` "Feedback filing" "Small docs corrections"). Real harm in a page, such as a password, still holds it. Later tasks that change the described code see the open issue (`build-service/README.md` "Open docs issues"). No other agent reviews the docs. The rules are in the `prebuild_audit` skill, "Checking the docs".

Limits: a page without `covers` is not named, so the auditor only finds it by searching. A builder who releases a doc separately, or leaves a page alone that seems to need an edit, says so in a recorded decision or the evidence. A late audit gets the same list but reports only proven harm.

## Known issues

After it found a fault the auditor searches the issue tracker for it (`issue_read`) and may name at most 3 entries in its verdict, and it marks a fault that was there before the change as `existing`. Both are information: they hold nothing and the builder is told not to fix them in this release. Once the release is live the tracker follows (`docs/build-audit/records.md` "Known issues"). The rules are in the `prebuild_audit` skill, "Known issues and older faults".

## Components check before a release

`docs/ui-components.md` covers `web/**`, so the brief lists it for every interface change, and the pre-build auditor checks the change against it: making by hand what a component marked "Standard" there already does, or adding a shared component without its inventory entry and live example, holds the release. The same for a component marked "Being built", or a hand-made part that was there before, is a follow-up. A component starts to hold releases when its row in that page changes to "Standard"; the broker needs no change. The rules are in the `prebuild_audit` skill, "Checking the components".

## Brand check before a release

The broker refuses a new line that types the product's name or address (`docs/branding.md`, The release check). The pre-build auditor looks for what that check cannot see: a shown name, address or logo from `brand/` turned into a fixed copy, or a needless exception in `brand/typed-names.json`, holds the release; the name in a new internal identifier is a follow-up. The rules are in the `prebuild_audit` skill, "Checking the brand".

## Where the code is

- `build-service/audit.py`: the audit store, verdict recording, deploy gate and shadow controls; `docs_covering`, `_keep_docs_remarks`, `_docs_page`, `_docs_issue`; disputes: `dispute_claims`, `check_dispute`, `open_dispute`, `ask_about_findings`, `check_results`, `record_dispute`, `settle_dispute`, `end_dispute`, `builder_text`, `undelivered_notes`, `dispute_message`
- `build-service/host.py`: `_audit_begin`, `_audit_queue_wait`, `_audit_operator_view`; disputes: `_audit_dispute_request`, `_audit_dispute`, `_audit_dispute_result`, `_audit_quote_found`, `_audit_builder_notes`, `_audit_hold_clock`, `_audit_gate`
- `build-service/buildctl.py`: `audit_command`, `audit_exit`
- `crates/modules/administration/host/api/audit_watch.rs`: `file_feedback`, `open_auditor_chat`, `enter_mode`, `settle_closed_card`, `deliver_builder_note`
- `abilities/Administrator/prebuild_audit/runner.py`: `respond`, `dispute_results`
- `src/ability_plugins.rs`: `forward_verdict`, `dispute_request`
- `crates/modules/configuration/src/build_audit.rs`: `OPTIONAL_ROLES`, `validate`
- `config/system/build-audit.json`: the auditor assignments
- `config/system/build-audit.settings.json`: why no key is offered in All Settings ("Auditor assignments")
- `web/admin/pages/builds/builds.js`: the Auditors row in the lower list of the Builds page
- `web/admin/pages/builds/limits.js`: the Time limits row beside it, which saves `config/system/build-limits.json`
- `web/admin/pages/builds/auditor-setting.js`: `readAuditor`, `writeAuditor`, the Build Auditor's choices
