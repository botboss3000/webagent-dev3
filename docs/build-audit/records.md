---
status: living
covers: build-service/audit.py, crates/modules/administration/host/api/performance.rs, crates/modules/administration/host/api/audit_watch.rs, web/admin/pages/performance/**
summary: What the build audit stores: the versioned intent record and its amendments, audit cards, shadow controls, tier log, feedback groups, accuracy and the performance tracker
---

# Build audit: records, cards and tracker

How releases are audited: `docs/build-audit.md`.

## Intent record

The broker snapshots the user's raw messages and the builder task list (including each
task's verification steps). Version 1's criteria come only from the user's messages, one
per message (`intent_criteria`); task-list sections and operator steering never become
criteria (`intent_record` in `crates/modules/administration/host/src/tools.rs` leaves out
role user rows with a `message_kind` of operator, agent_message, which includes background
notices, or after_stop, and messages of the build audit itself (`AUDITOR_NOTE`)), and a release with no user message is refused rather than audited.
**Request naming.** `build_work finish` takes `requests`, the task-list labels (`u7`, 1-16)
of the user messages this task delivers, and an optional `part` (at most 200 characters)
naming its stage of a staged plan, for example "R2 of 3: the expiry notice". The broker
accepts both fields at every layer a finish passes (`v3_build_work` and `unified_build`). The criteria
are exactly the cited messages (`cited_messages`, criterion ids `request-u7`) plus a `part`
criterion when a part is given. A label that is not one of this chat's user messages
(operator, agent_message and after_stop messages carry no label) refuses finish with a clear
message. The uncited user messages since the chat's last released task reach the auditor
under "Other recent requests, not claimed by this task": it may flag one that looks
forgotten as a finding, never as a failure by itself. The cited labels, part and those other
requests are stored in the `audits` table of `audit.sqlite` (`cited_requests`, `part`,
`other_requests`). Without citations (older clients) the criteria are the messages sent
after the same chat's last released task closed (status closed with a completed release
job, `Broker._last_released_task`); abandoned or failed tasks do not move that point, and a
chat with no released task uses every message (`messages_since` in
`build-service/audit.py`). Each raw message's send time is its `at` field, in seconds or
milliseconds, which `intent_record` copies from the chat row's `created_at`; a message
without one is kept. The app attaches each counted message's `label` and message `id`
(`intent_record` in `crates/modules/administration/host/src/tools.rs`), so cited labels
work end to end. The
pre-build auditor validates that record against the raw request. Version 1 is frozen
before build admission. Every version stores its approver and reason.

### Amendments

Not in use: the audit store has these methods, but no tool or broker action calls them, so today every audit is
judged on version 1. What the user writes later reaches the auditor as "Later user messages"
(`docs/build-audit/send-backs.md`).

The intent record is versioned in `intent_versions`: every version stores its criteria,
approver, reason and timestamp, and the audit points at the current version. A
change request is filed with `request_amendment(audit_id, found, why,
alternatives, criteria)`: `found` and `why` are required text, `alternatives` is one
to three non-empty strings, and the proposed criteria are validated like frozen
criteria.

`decide_amendment(amendment_id, decision, approver, reason, criteria)` records the
decision with its approver and reason:

- `approve` is the pre-build auditor's how-only path. It refuses any proposal that
  changes or adds a criterion ("what-changes amendments need the user's decision")
  and otherwise writes the next intent version (`v2`, ...).
- `user_card` is the what-changes path: it opens a pre-stage audit card tied to the
  first frozen criterion with the choices `Approve change` and `Reject change`.
  Answering the card with `Approve change` writes the next intent version with the
  user as approver; `Reject change` (or any other answer) rejects the request and
  leaves the frozen version in place.
- `reject` records an auditor or broker rejection; dropping a requirement to dodge
  difficulty is rejected here.

`intent_versions(audit_id)` lists all versions, `amendments(audit_id)` lists change
requests, and `snapshot()` exposes both beside the audit record the broker stores with
the task receipt.

Tests: `tests/test_build_audit.py` (`AmendmentTests`).

## Audit cards

An audit card is a distinct card type in the builder chat, visibly from the auditor
and tied to one criterion, with one to four choices plus free text. The app watcher
(`crates/modules/administration/host/api/audit_watch.rs`) polls the broker every five
seconds and writes each open card once into its builder session as an `audit_card`
component; the open chat receives the raised `component_revision` on its session
stream and reloads its snapshot. The card's answer travels back through the broker:
the app checks the choice is one of the displayed options (or free text of at most
2000 characters), sends `answer_card` as the signed-in user, and settles the card
without posting a chat message. The builder sees only the outcome and which criteria are
held, never the question wording.

Stage cards (an auditor timeout on the high tier or after a send-back) decide how to continue: `Proceed on best guess`
moves the audit to `prebuild_passed` once no other card is open, and `Stop this change` stops it. Amendment cards approve or reject
a change to the frozen intent. While any card is open the deploy gate holds
deployment. Only an auditor's own question and an amendment answer themselves; the no-verdict question
never does, nor a question about a finding or an ask beside a proven harmful finding. A text typed instead of a choice leaves the
no-verdict question open: it is asked again. If the user does not answer, the low tier expires the card after its
timeout (`audit_minutes`, 15 minutes by default): an auditor's own question proceeds on its best guess with the gap recorded
on the audit (`gaps` in the snapshot), and an amendment card rejects the change and
keeps the frozen intent; normal and high keep holding. Silence on `pass` sends
nothing.

The broker records the card's question, choices, stage, criterion and answer durably. The
builder-facing snapshot omits auditor text.

### How a card is delivered and answered

The `v3_build_audit` broker action `pending` also returns every open card with its
owner, and `answer_card` records the owning builder's (or an administrator's) answer
and advances the audit. The app watcher delivers each card once into its builder
session as an `audit_card` chat component; the open chat receives the raised
`component_revision` on its session stream and reloads the snapshot. The card stays
read-only after the answer. When the audit snapshot's `launch_sessions` already holds the
raising stage's auditor chat, the card data carries its `auditor_session_id` and the chat
draws an "Open auditor chat" link (`web/chat/panels/auditor-link.js`); the id is looked up
once, when the card is delivered. The builder receives only the outcome as a note with its
next message and sees held criteria in the snapshot, never the auditor's wording.

A card or open audit whose owner has no app account (for example a task opened by the local
operator, owner `t480`) cannot be delivered. The watcher checks the owner with
`account_exists` first (`owner_app` in `audit_watch.rs`): when the account is gone it gives the
delivery up, writing `audit_delivery_given_up:card:<id>` or `audit_delivery_given_up:audit:<id>`
with the owner and reason into the administrator's store and logging "Build audit delivery
given up" once; later polls skip it silently. A failed lookup (database busy, store not ready)
is never taken as gone and is retried on the next poll, and nothing is ever delivered to
another account. The card stays open on the broker. Tests: `audit_watch.rs` `owner_tests`.

A question never outlives its task. When the registry trim (`build-service/README.md`, "Task registry trimming")
is about to forget an ended task whose audit still has an open card, the broker closes the card and the audit
first ("the task ended and the broker no longer keeps it") and forgets the task at a later trim, so
the app can still mark the card closed in its chat. A `pending` read closes the cards of a task that is already
forgotten the same way, and writes one broker log line. The verdict, the question and the closing reason stay in the audit
record; no release waits for such a card, because only a task with every job settled is forgotten.

The watcher also settles cards the broker closed by itself: each card in `closed_cards` of the
`pending` page is marked answered in the builder's chat with the broker's note
(`settle_closed_card`). An answer already given stays, and a missing list means none. Tests:
`audit_watch.rs` `mode_tests`.

The link opens `/app?session_id=<auditor chat>`. An auditor chat is created with its
builder chat (`audit_builder_session_id`) and audit (`audit_id`) on its session record, so
the session tree nests it under the builder chat. Its title is the task id and role, for
example `models-abilities-redesign pre-build audit` (`auditor_chat_title` in `audit_watch.rs`);
a launch that carries no task id keeps `Build audit <role> <audit id>`. The owner-only route
`GET /api/v3/sessions/{id}/audit-launches` (signed-in app only; embedded chats are refused)
returns each auditor's role, chat, status and, once finished, the verdict word, read from
the audit snapshot only when the snapshot's session is the requested builder chat; findings
and auditor wording are never returned. The chat draws these rows in the progress band
(`web/chat/panels/audit-launch-rows.js`) and rereads them every 30 seconds while an auditor
runs.

Tests: `tests/test_build_audit.py` (card delivery state, proceed/stop, low-tier
silence and gap, normal-tier hold), `tests/test_build_audit_wiring.py` (`pending` cards
and `answer_card` ownership), `crates/modules/administration/host/api/audit_watch.rs`
(card spec and id rules) and `crates/modules/chat/host/api/panel_answer.rs` (answer
validation). The chat draws the card in `web/chat/panels/panels.js` with no Dismiss button;
the server refuses to dismiss an audit card. A card about a finding (`batch` `finding`) names
its finding numbers ("From the build auditor · finding 3"), offers Proceed anyway, Fix it first
and Stop this change with an optional comment, and has no free-text row, because the broker
refuses text without a choice. Other cards keep their choices and a "Something else…" row.
Tests: `web/chat/panels/audit-card.browser.test.mjs`.

## Shadow deterministic controls

Path and module rules, permission-code detectors, coverage gates and diff-size limits
run in shadow: the auditor decides, and the broker records whether each control agreed.
Shadow results never block or speed a release.

### The four controls

Shadow deterministic controls run alongside the auditor and never block or speed a
release. `audit.py` defines `SHADOW_CONTROLS` (`path_rules`, `permission_detectors`,
`coverage_gate`, `diff_size_limit`), the thresholds `SHADOW_DIFF_LIMIT` (400 changed
lines) and `SHADOW_COVERAGE_MIN` (0.6), and `PERMISSION_PATTERNS`.

`evaluate_shadow_controls(paths, change)` evaluates a change descriptor and reports,
for each control, whether it would flag the change and why:

- `path_rules` flags any change whose paths start at the high tier under the
  deterministic path and module rules (`starting_tier`).
- `permission_detectors` flags diff text that matches permission-code patterns such
  as `is_admin`, `can_manage`, `has_permission`, `check_access`, `require_auth`,
  `Permission::` or role checks.
- `coverage_gate` flags a coverage below 0.6.
- `diff_size_limit` flags more than 400 changed lines.

A control the change has no reading for is left out: no row, no agreement.

`record_shadow(audit_id, change, auditor_verdict)` evaluates the controls and records
one row per control in the `shadow_controls` table: the control, whether it triggered,
its detail, the auditor's verdict, whether the control agreed with the auditor
(agreement means the control would have flagged exactly when the auditor's verdict was
`revise`, `ask` or `stop`) and the time. The broker passes only the paths today, so only `path_rules` is recorded
(until 2027-01-02 all four were, three of them without a reading). The change defaults `paths` to the audit's
recorded tier files and accepts `diff_text`, `diff_lines` and `coverage`. The method
returns the recorded rows with `agreed` and `total` counts. Shadow records never change
audit state and never gate deployment: `deployment_allowed`, `before_deploy` and
`deploy_gate` ignore them. `shadow_controls(audit_id)` lists the records and the
builder-visible snapshot includes them as `shadow_controls`.

Tests: `tests/test_build_audit.py` (`ShadowControlTests`).

## Tier log, feedback groups and accuracy

`tier_log(audit_id)` lists every tier decision for an audit: the deterministic
starting tier and any later raise, each with its reasons and
files. The builder-visible snapshot includes `tier_decisions`.

Audit feedback groups findings by root cause and area:

- `FEEDBACK_CAUSES`: `unclear intent`, `missing guidance`, `missing or weak tool`,
  `model limitation`, `auditor false positive`.
- `FEEDBACK_LABEL` is `audit-feedback`.
- `record_audit_feedback(audit_id, criterion, cause, area, note)` validates the
  criterion against the frozen intent version and only counts the finding: the first one of a
  cause and area creates a feedback record, each later one adds an occurrence row.
- `pending_feedback()` builds what the app files: one `issue_write` request per record
  (`action: submit`, `kind: improvement`, `feature` = the area, `labels: ["audit-feedback"]`)
  once 3 different audits found it (`FEEDBACK_MIN_AUDITS`), then `action: occurrence` with the
  linked tracker entry for each further one. `model limitation` and `unclear intent` are
  counted but never filed (`UNFILED_CAUSES`).
- `link_feedback(feedback_id, issue_entry)` records the issue tracker entry
  number returned by `issue_write`; until then the record stays `open`.
- `feedback()` lists every grouped record and `feedback_occurrences(feedback_id)`
  lists its occurrences, each naming the audit, criterion and note.

Accuracy tracking: `record_accuracy(audit_id, kind, note, criterion=None)`
records a `user_override` or a `bug_after_pass` event (the criterion, when given,
must be in the frozen intent version). The broker records an override when the user lets a finding go live;
nothing records `bug_after_pass` yet, so bugs after a pass always count 0. `accuracy(audit_id)` lists events and
`accuracy_stats()` returns `verdicts`, `passes`, `user_overrides`,
`bugs_after_pass` and `pass_accuracy` (passes without a recorded bug, over
passes; `null` when there is no pass). The builder-visible snapshot includes the
audit's accuracy events.

Tests: `tests/test_build_audit.py` (`FeedbackTests`, `TierLogTests`).

## Verification and feedback

The builder runs each task's verification steps and may record evidence per criterion
(`build_work evidence`, `buildctl audit --evidence`); the next pre-build auditor's brief lists it.

A finding may name a root cause and an area. The broker groups those that ask for a change, and files one Issue
per cause and area once 3 different audits found it (see "Tier log, feedback groups and accuracy").

## Feedback filing

Each verdict finding may carry `cause` (one of `FEEDBACK_CAUSES`) and `area` (1-120
characters). They are only labels for these groups: the verdict tool (`prebuild_audit_verdict`) leaves
out a pair that is incomplete or unusable and still passes the verdict on. The broker refuses such a pair, which
can reach it only from an agent outside the app (`record_outside`). After recording a verdict the broker groups every finding with a
cause that is not `met` (`record_verdict_feedback`). `pending` returns the feedback still
to file (`pending_feedback`): one `submit` per unlinked record, from its first
occurrence, and one `occurrence` per later occurrence once the record has its Issue;
each request carries the error signature `audit-feedback:<cause>:<area>`. The app
watcher files them in the Issues tracker as the watching administrator and reports the
entry with `feedback_filed`, which links the record (`link_feedback`) on its first
filing and marks the occurrence delivered (table `feedback_deliveries`). A filing that
fails stays pending and is retried on the next poll.

**Small docs corrections.** What a live release leaves to correct on docs pages is filed as issues and told to its
builder. It never holds a release. Three sources, kept per audit and page in `docs_follow_ups`:

- The auditor's remarks: harmless findings of the last pre-build verdict whose required change first names a page under
  `docs/` (`_keep_docs_remarks`, `_docs_page`). A change that starts with code stays with the builder only. A finding with
  `docs` (`DOCS_FAULTS`: `false page`, `false security page`, `incomplete`) is always harmless to the broker
  (`_harmless`), whatever harm it names, so it cannot hold a release.
- Outdated names: once the release is live, the broker reads the pages it changed and the pages whose `covers` match its
  files, and lists the files and identifiers in backquotes that no source file has any more (`docs_index.outdated_names`).
  It skips planned pages and sections, and paragraphs that say a name is gone. Each name is reported once per page, ever, at most 20 per release
  (`docs_names`), so closing the issue settles a false alarm.
- Size: a page the release took past 30 KB, or made at least 1 KB longer when it was already past
  (`docs_index.size_advice`), with advice to shorten it or split it by topic.

The check runs in its own thread (`_docs_check` in `host.py`); a check lost in a restart holds the issues back for 10
minutes at most. `pending_feedback` then returns one issue per page (feature `docs`, signature
`docs-page:PAGE`), with the priority of its worst fault: a false security page `high`, a false page `normal`, anything else `low`. When every issue of the release has its number, an in-app builder gets them once in its chat, with the
request to correct the pages in a docs-only release (`docs/build-audit/send-backs.md` "Messages in the builder chat", id `docs-aud-…`). A local operator reads the same text in
`buildctl audit TASK`, field `docs_follow_ups`: `state` is `checking`, `filing`, `filed` or `none`.

**Known issues.** A finding may carry `known_issues`, at most 3 different ones in a verdict (`MAX_KNOWN_ISSUES`), each
`{entry, relation, note}`, and `existing: true` for a fault that was there before the change. Both are information: they
never hold a release, and the builder reads them under "Do not fix these in this release" (`known_issues_text`). Only once
the release is live does the tracker change (table `issue_updates`, `_keep_issue_updates`):

- `seen again`: `pending_feedback` returns an occurrence for that issue.
- `fixed`: `pending_resolutions` lists it, and `pending` returns it as `resolved_issues`, for the app to close.
- `worked on` and `related`: nothing is filed.
- An `existing` fault becomes a new issue, unless one of its known issues is `seen again`.

Every pre-build verdict of the release counts, because a repeat audit does not raise a thing twice; the newest one that names
an issue, or asks for the same change to an older fault, decides. A late audit's verdict is kept the same way when it comes in.

Each update has the occurrence id `AUDIT!N` and is settled with `feedback_filed`.

Tests: `tests/test_build_audit.py` (`FeedbackTests`), `tests/test_build_audit_wiring.py`
(`pending` feedback and `feedback_filed`), `tests/test_docs_remarks.py`.

## Report-only auditor

The report-only auditor is the choice **Report only** for the Build Auditor on the Builds page (role `report` in `config/system/build-audit.json`); the page never sets it together with Blocking. It is a trial of the pre-build auditor. After a finish it judges the release with the same brief and tools, and its verdict is only recorded: it never holds, fails, delays or marks a release, asks nobody and notifies nobody. It can run while the pre-build auditor is unassigned or beside it.

- `Broker._report_start` runs after the job is queued, in its own thread on a copy of the task; an error there is only logged.
- Its audits live in a database of their own, `audit-report.sqlite` (`Broker.report_audit`). The job and the task carry no link to them, and the deploy gate, cards, notices and the off switch read only the ordinary database. The performance tracker shows its totals in a section of their own ("Report-only results", from the `report_only` key of `metrics`).
- The app starts these auditors from the same `pending` page; `_report_request` answers their calls. Failed runs are retried at once, each with a time limit of its own.
- At most `REPORT_AUDITORS` (2) run at once. The others wait their turn, up to 2 hours (then listed as `never started`), and an auditor's time limit counts from its start.
- An unchanged version is judged once. A changed one gets a new full audit, not a second look. Broker installs are judged at finish, not before they go live.
- `buildctl audit report [--hours 24]` lists each audit's outcome (`no verdict` when every run failed or was too slow), its time, failed runs and unmet findings with their harm, and the totals.

Tests: `tests/test_build_audit_wiring.py` (`ReportOnlyTests`).

## Performance tracker

App → Performance tracker (`web/admin/pages/performance/`, route `#/admin/performance`)
shows how builder agents and auditors perform over the last 7, 30, 90 or 365 days.

Every number is counted by `AuditStore.metrics(window_days)` from the audit store
(broker action `v3_build_audit metrics`, administrators only); none is model-written, and
the snapshot's `digest` is the same for the same records:

- Totals: audits by state and tier, audit cards (open), user overrides, bugs after a
  pass, and criteria the builder fixed (found not met, later met).
- Problems: not-met and partly-met findings split by root cause into fixable (unclear
  intent, missing guidance, missing or weak tool), model limitation, auditor false
  positive and unclassified, plus counts per area.
- Tests: findings by coverage and the number of test cases asked for.
- Auditors, per role and model: verdicts by kind, timeouts, median seconds from launch to
  verdict, findings by verdict and tests.
- Builders, per builder chat: audits, complete, stopped, problems, fix rounds, tests
  missing, cards and evidence given. The app adds each chat's agent and model
  (`crates/modules/administration/host/api/performance.rs`).
- Report-only results (`report_only`): the totals of the report-only auditor for the same
  window. It lists only outcomes that occurred, so a missing outcome inside it is 0.
- Blocking audits (`pipeline`): releases, send-backs, findings that held, pauses, disputes by
  result, and three waits (release waiting only for its audit, audit waiting for a free
  auditor, finish to verdict). The time a release waited only for its audit may include a
  short wait for another release. Below the waits, the row "Late audits" (`pipeline.late`)
  counts releases that went live without a pre-build verdict: Waiting, Running, No proven fault,
  Proven faults and Never audited; without `late` it reads "not measured".
  While build audits are Off or on Report only, one line under the heading says nothing is being held now (the
  setting from `GET /api/v3/admin/configuration/build_audit`, `readAuditor`; without an answer there is no line).
- An open card on the Builds page shows a line for the audit before release and one for the audit after it (`docs/build-audit/per-build.md`). While those cannot be read it shows the release's `late_audit` as one line under its "Changes:" line
  (`lateAudit` in `web/admin/pages/builds/release-state.js`), read from the task's newest release job only, so a
  continued task never shows its older release's result; "never audited" and "faults found
  after release" also turn its Recent chip to the warning tone and join its spoken name.
- A missing `report_only` or `pipeline`, or a missing field in `pipeline`, reads "Not
  measured", never 0.
- The 50 most recent audits.
- Scout: the one section not counted by the broker. The app adds `scout` from its own
  `scout_events` table (see [scout.md](scout.md), "Measurements"); it is not in the
  snapshot's `digest` or the written summary.

The written summary: **Write summary** (`POST /api/v3/admin/performance/summary`) starts a
chat with the pre-build auditor's agent (else the report-only auditor, which only the setting
file names; `summary_agent` in `performance.rs`) whose
one message carries the metrics and asks for a plain summary that uses only those numbers
and ends with at most three changes to make. The chat is keyed by the agent and that
message, so unchanged numbers reuse it and another agent starts a new one. The report-only totals and the time of the metrics are left out of its text,
because the digest does not cover them. The broker records it (`summary_record`, table
`tracker_summaries`) and the page shows its latest reply.

The snapshot also holds `pipeline` inside the digest: send-backs, blocking findings, disputes by result
(and "no answer"), `wait_seconds` (time a release waited only for its auditor; it may include a short wait for another
release), slot waits, finish-to-verdict seconds, releases, releases not audited, pauses and late audits. The
`metrics` action adds `report_only`, the report-only auditor's totals, outside the digest.

Tests: `tests/test_build_audit.py` (`TrackerTests`, `DisputeTests`), `performance.rs` unit tests.

## Lessons shown to the auditor

An active build lesson that matches an `edit` lesson to the changed paths is copied into the
opening message under **Known mistakes in these files**, at most 5, together with the note that a
lesson is not a request and a missed one is a fault only with proven harm. The section is absent
when no lesson matches, so a message with no matching lesson is byte-for-byte unchanged. The
section is added by `auditor_message` in `build-service/audit.py` from the same live file the
builder hints use; a broken lesson file means no section and never fails an audit. The lesson
list, matching rules, flags and retention are in [build-lessons.md](../build-lessons.md).
