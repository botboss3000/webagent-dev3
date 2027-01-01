---
status: living
covers: crates/modules/issue_reporting/**, abilities/*/issue_reporting/**, config/issue_reporting/**
summary: Issue Reporting ability: the shared tracker, work attempts with live-configured leases (needs_review on uncertain lapses) at `db/issues.db` with its rolling hourly backup, its features/entries/occurrences/comments/links tables, verify stamps, the write/read/manage tools (signature-exact intake appends an occurrence while fuzzy matches become suggested/regards links, relate/unlink verdicts, deferred parking, unverified fixes awaiting confirmation, revise keeps replaced text as a comment, threshold calibration), filing per capability level chosen by the agent owner (visitors included, with per-visitor and per-agent visitor limits and a no-name consent card), administrator-only read and manage, the operator write route, resolve-many and merge, occurrences grouped into causes with per-cause resolve_cause verdicts and came-back flags; friction the app detects and files, one entry per cause, opened at once or after repeats, coming back on the same entry after a fix; system failures (failed runs, provider errors, error log lines, HTTP 500s, uncertain actions, dependency scan and nightly test failures, broker start and broker-side release failures) filed through the same intake, capped at 20 new detected entries a day; the chat Issues tracker panel; the Issues admin page and its routes
---

# Issue Reporting

Status: living · Last updated: 2026-12-24

The Issue Reporting ability lets any agent record a bug, an improvement or a friction in one
shared tracker, and lets administrators search, resolve, merge and curate it. Entries
outlive the session that filed them, so what one session notices is visible to whoever
fixes it and to later sessions.

## Turn-end reminder

At turn end, `issue_nudge` in `crates/modules/engine/src/runtime/build_tasks.rs` looks at the run's tool trail, which `note_tool_call` (called from `append_tool` in `crates/modules/engine/src/runtime/run.rs`, which every tool result passes: single calls, parallel batches, calls refused before they start and calls that end in an error) records for each call: the tool name, a hash of its arguments and whether it failed. The trail keeps only the last 200 calls, so long runs do not grow the run record. A call counts as failed when its result status is `failed`, `error`, `denied`, `rejected`, `refused` or `held` (the statuses engine tool results use for errors and refusals). The user's own choices and held repeats are not recorded (`user_side` in `crates/modules/improvement_reports/src/lib.rs`: a denied or expired approval, a held duplicate, a call that never ran because the user wrote first, a call in the browser inside the app while they had the app closed). An event is a failed call; a call of a tool right after that same tool failed; or a call repeated with the same arguments from its third time on. Ordinary repeated use with different arguments does not count. When the run had at least one event and no `issue_write` call that succeeded, `task_turn_end` in `run.rs` continues the turn once with a reminder giving the count and the tool names, asking the agent to file the cause with `issue_write` (or add an occurrence) or to reply 'none worth filing'. The reminder fires at most once per run. When the turn ends on an unanswered `ask_user_form` panel it still fires, and adds that the agent files the issue, writes one short line, then ends the turn without restating the form. It never fires for guests, with Issue Reporting off for the agent, or in a turn that is not an administrator's own (see Consent before filing): `run.rs` sets `issue_nudge_off` on each step from `ability_on`, the caller's role and `task_admin`. A failing turn never files a report by itself. Auditor chats are not excluded from the reminder (not scheduled).

## Storage

All tracker records live in one SQLite database at `<state root>/db/issues.db`, next to
`db/app.db` and `db/models.db`. It is shared by every session, agent and user of the
installation: there is no per-user copy. The `webagent-issue-reporting` module crate
(`crates/modules/issue_reporting`) owns the schema, the queries, the duplicate search and
the field rules; the ability's tools only read checked arguments and shape results.

The database is opened through `webagent_storage::pool::open_pool(path, false, false)` and
its pool is reused per path for the life of the process, so repeat tool calls in a run do
not rebuild it. `CREATE TABLE IF NOT EXISTS` statements are applied on open; there is no
migration machinery, because the table set is the intended current model. Each open also
refreshes a rolling snapshot at `db/issues-backup.db` when it is missing or older than an
hour (`VACUUM INTO` staged beside the target, then renamed over it): the database is the
system of record and nothing else keeps its history, so at most one hour of filings is at
risk. The snapshot is best effort — a failure never fails the tracker — and the next open
retries. The 2026-12-14 schema change (relations table, verification columns, `deferred`
status) was applied to the existing live database once by rebuilding `entries` and adding
`links`; new installations get the same schema from the open-time statements.

## Tables

- `features(id, name UNIQUE COLLATE NOCASE, created_at, updated_at)` — the areas entries
  belong to. A feature is created by name on the first submit; the name comparison is
  case-insensitive.
- `entries(id, feature_id, kind, status, priority, title, body, detail, error_signature,
  merged_into, claimed_by, claimed_task, claimed_at, resolution_commit, resolution_note,
  verified_at, verified_by, verified_commit, created_by, created_at, updated_at,
  resolved_at)` —
  one reported problem. `kind` is `bug`, `improvement` or `friction`. `status` is `open`,
  `in_progress`, `needs_review`, `deferred`, `unverified`, `resolved`, `wontfix` or `duplicate`, validated
  by the module rather than a table constraint (the status set is workflow state that grows
  by design), and a `duplicate` row carries `merged_into` pointing at its canonical entry.
  `unverified` means a fix was released in `resolution_commit` but its behaviour has not
  been confirmed; `resolved_at` remains zero until a later `resolve` marks it `resolved`.
  `priority` is `high`, `normal` or `low`: `issue_write` `submit` may set it (`normal` when
  omitted), detection sets it by rule. `verified_*` record the latest premise
  verification (`verify`): who checked it, when, and against which commit; zero and empty
  mean never verified.
- `occurrences(id, entry_id, session_id, note, error_signature, created_by, created_at,
  meta, hits)` — one more time an existing entry happened, with the session that saw it and the
  exact error text when there was one, so a later duplicate search can match on it. `meta`
  is a JSON object of content-free pointers (see Occurrence pointers); `{}` for an
  administrator's own filings and for occurrences recorded before it existed; a sent report's
  filing carries `written_at`, `run_id` and `consent_item`. `hits` is how many times the row stands for
  (1 unless detection rate limited it); every occurrence count in the tracker sums it.
  `Issues::open` adds both columns to older databases.
- `sightings(signature, session_id, day, hits, PRIMARY KEY(signature, session_id, day))` —
  detected problems below the line for an entry (see Detected friction), kept seven days. No
  evidence is stored here, only the key an entry would get.
- `cause_resolutions(entry_id, cause, status, commit_ref, note, created_by, created_at,
  PRIMARY KEY(entry_id, cause))` — one verdict per cause of an entry (see Causes below):
  `resolved` (with the fixing commit) or `expected` (a refusal working as designed). A new
  verdict on the same cause replaces the old one.
- `comments(id, entry_id, body, created_by, created_at)` — append-only notes. Nothing edits
  or deletes a comment.
- `links(id, entry_id, related_id, kind, score, created_by, created_at, UNIQUE(entry_id,
  related_id))` — a relation between two entries, in either direction: `suggested` (the
  machine's word-overlap guess, with its `score`), `same` (administrator-confirmed, both
  rows kept), `regards` (points at a row without reopening it; a new report that resembles
  a fix), or `dismissed` (a rejected suggestion, recorded rather than deleted so the
  calibration sees both verdicts). Relating the same pair replaces its one row.

Indexes cover `entries(feature_id, status, updated_at)`, `entries(error_signature)`,
`occurrences(entry_id, created_at)`, `comments(entry_id, created_at)`, `links(entry_id,
kind)` and `links(related_id, kind)`.

## Tools

| Tool | Actions | Who |
| --- | --- | --- |
| `issue_write` | `submit`, `occurrence`, `comment` | anyone whose capability level has Issue Reporting (guests included); outside an administrator's own turn only `submit`, which waits for the person's Send |
| `issue_read` | `search`, `get`, `calibration` | administrator only |
| `issue_manage` | `claim`, `touch`, `release`, `set_lease`, `revise`, `resolve`, `relate`, `unlink`, `verify`, `set_status`, `merge`, `feature_rename`, `feature_merge`, `set_priority`, `resolve_cause`, `clear_tool_text` | administrator only |

The three tools are declared with `owner_tier` in the ability's tool JSON, and the adapter
rechecks the caller's live access (`session_access(...).principal.administrator()`) before
it opens the store, returning `{"status":"denied","no_effect":true,...}` otherwise. Write
supervision is therefore not the only gate: an administrator-only route cannot be reached
by a narrower account. `issue_read` and `issue_manage` also each carry a tool skill
(`tools/<tool>/<tool>.skill.md`) holding the audit workflow, with `owner_tier:
[administrator]` and `minimum_access: administrator` in its frontmatter, mirroring the tool
manifest's fields; skill-level enforcement of those declarations is planned with the
tool-gating build (the fields are declarations until then).

Its manifest's `default_policy` turns it on for the Operator level only (Member and Visitor
start off), so its tool schemas are absent from guests' prompts until the owner turns it on
for them; once on, its tools follow their own modes.

**Who may file is the agent owner's choice per level.** The owner turns Issue Reporting on or off for
Operator, Member and Visitor on the agent's Abilities page (each level's `ability_exposure`, capped
by the levels above it, `docs/drop-in-abilities.md`); `issue_write`'s `default_policy` in its
tool.json allows all three once the ability is on. That saved level is the only switch: dispatch
rechecks it live at every call (`live_tool_allowed` in `crates/modules/engine/src/runtime/policy.rs`),
so a level turned off is refused at the next call. There is no separate guest refusal in code. What
stays in code: `issue_read` and `issue_manage` are administrator-only (`check_administrator`; a
built-in role can't express "administrator" in `default_policy`), and outside an administrator's
own turn a write is only a new report waiting for Send. The automatic counting of an owner's
failures (Detection, below) is a separate consent and does not change with these levels.

## Consent before filing

Moved to its own page: [Consent before filing](issue-reporting/consent-before-filing.md).

## Report an issue button

**Report an issue** in a message's More menu files that message's run in one press
(`POST /api/v3/sessions/{sid}/runs/{rid}/report`, `report_run` in
`crates/modules/issue_reporting/host/api.rs`). It needs no consent card: the person files it
themselves, and it holds only ids, the run's status and its public error text, never message text.
- App administrators always have it; others need the agent's report control, which starts at Operator
  (`docs/web-chat-config.md`, "Controls per member level"). A guest has it when the owner gives
  the control to the Visitor level, and then meets the visitor limits above. A website
  chat's sign-in may use it when the person's level has the control, as in the app.
- The same error adds to its existing entry. The answer is `{created}` (with `entry` for an administrator); a second press on the
  same run answers `already_sent`. It counts toward the daily limit above.
- The row then offers an optional note (up to 1,000 characters; reviewed first for a person whose messages are, [manager.md](manager.md)). The same route with `{note}` adds it
  as a comment to the report that person filed for the run, and counts as one more write.

## Intake and relations

`submit` searches every entry in the same feature for the same `error_signature` (exact,
case-insensitive) or text overlap (token Jaccard similarity at or above `MATCH_SCORE`,
0.34), and the match's `status` decides what happens:

- An exact signature match on a live row (`open`, `in_progress` or `needs_review`) is the same failure,
  whatever the title: `submit` appends an occurrence there and returns `created: false` with
  that entry. The build audit's docs-page and late-audit filings then add their symptom text there as a comment (`submit_feedback` in
  `audit_watch.rs`). A filer who really disagrees passes `confirm_new: true`; the separate row is
  then filed with a `suggested` link to the row it duplicated, at score 1.0.
- **When a report matches a fixed entry.** An exact signature match on a fixed row (`resolved`
  or `unverified`), with no live match, files a row of its own: its body ends "Looks like #N,
  resolved by <commit>." and it gets a `regards` link to #N, which stays resolved. The answer
  carries `looks_like` (`entry`, `resolution_commit`) so the agent can tell the person. A
  person's report after a fix is new evidence to check, not a reason to undo the fix's
  closing; the app's own keyed filings (Detected friction, System failures) still reopen a
  fixed entry, except one closed as `wontfix`.
- A word-overlap match never blocks the filing. The new row is created with `related`
  links: `suggested` to rows still being worked (`open`, `in_progress`, `deferred`) and
  `regards` to fixed or closed ones (`unverified`, `resolved`, `wontfix`, `duplicate`),
  each carrying the score and the matched field. A report that resembles a fix is therefore
  told which one, and similar wording never reopens the fixed row.
- A new feature name also returns up to three `similar_features`, so a near-duplicate area
  can be reused instead of created.

Administrators turn suggestions into verdicts with `relate` (`entry`, `into`, `kind`
`suggested`, `same` or `regards`) and record rejections with `unlink` (the pair's link
becomes `dismissed`). `issue_read calibration` reports each feature's links grouped by kind
with counts and average scores beside `MATCH_SCORE`, so the threshold moves from evidence
(confirmed verdicts above it, dismissed ones below it) instead of per row. A report
that only resembles a fix starts a new unresolved row linked `regards` to the fixed one; the
auditor classifies it as a regression, a detection flaw or an unrelated report.

## Resolving

`issue_read search` finds the related entries for a report (every word of `query`, up to 32,
must appear in the title, body, detail or error signature, in any order) and `issue_read get` shows the
entry with its occurrences, comments and relations (both directions, with the kind and
score) plus its last 3 work attempts; its `status` filter accepts `open`, `in_progress`, `needs_review`, `deferred`, `unverified`,
`resolved`, `wontfix`, `duplicate` and `all`. `issue_manage verify` (`entries`, the `commit`
the premise was checked against, an optional `note`) stamps `verified_at`, `verified_by`
and `verified_commit` on each live entry and keeps the note as a comment; it is evidence
about a premise, so the status never moves, and a closed or unverified row is skipped.
`issue_manage set_status` (`entries`, `status` `open`, `deferred` or
`unverified`; `in_progress` comes only from `claim`; it ends any active attempt) parks, unparks or records an unverified fix; moving to `unverified` requires
`commit` and stores an optional `note`, leaves `resolved_at` zero, and applies only to
open, in-progress or needs-review rows. The closed states stay with `resolve` and `merge`. `issue_manage
resolve` takes `entries` (one or many), `status` `resolved`, `wontfix` or `unverified`, the
`commit` (commit hash or broker release id that delivered the fix) and a `note`; the commit
and note are stored on every entry it changes (`resolution_commit`, `resolution_note`), so
related entries are resolved together with the reason and the release that fixed them.
Resolving as `unverified` records the fix without setting `resolved_at`; a later `resolve`
with status `resolved` confirms the behaviour and sets `resolved_at`. Entries `resolve` leaves
unchanged are listed in `skipped`, and `skip_reasons` gives `{entry, reason}` for each
(missing, or already closed so its commit and note were not stored). `issue_manage claim`
takes `entries` and the
`broker_id` of the task doing the work, records it in `claimed_task` beside
`claimed_by`, and starts a work attempt per entry (see Work attempts). `merge` marks a duplicate against its canonical entry; both must share a
feature, and the duplicate keeps `merged_into` pointing at the canonical entry. `revise`
takes one entry plus any of `title`, `body`, `detail`,
`error_signature`, `feature` (moves that one entry; a new name is created) and `kind`,
replaces them, and stores each replaced text as an append-only comment
(each previous value capped at 3,600 characters so a trail with several large fields still
fits one comment), so correcting an entry never erases what it said before. Only
an `open`, `in_progress` or `needs_review` row's text can change; any other row can only be refiled with
`feature` or `kind`, and a text field on it returns `revised: false` with the reason.

## Work attempts

An `in_progress` entry means someone is working on it now, not that someone once claimed it
(`src/attempts.rs`). `work_attempts(id, entry_id, worker, broker_task, started_at,
last_seen_at, lease_minutes, lease_expires_at, state, ended_at, end_reason, handoff_note,
takeover_of, had_effect, noted)` holds one row per try; a partial unique index allows one
`active` attempt per entry.

- `claim` (`entries`, optional `broker_id` and `lease_minutes`) starts an attempt per entry and
  returns `attempts` (`{entry, attempt, lease_expires_at, takeover_of}`). A task's `begin` event adopts
  a live attempt on its issues that names no task, and its `released` event also finishes its
  attempts that lapsed while they were still the newest on the entry. An entry held by a
  live attempt is skipped with who holds it; `force` with a `reason` ends that attempt
  `taken_over` and queues a note to its broker task. Claiming an entry whose last attempt
  lapsed or was released links it in `takeover_of`.
- `touch` (`attempts`) renews; `set_lease` (`attempts`, `lease_minutes`) changes one attempt's
  lease; `release` (`attempts`, `reason` `blocked`, `deferred` or `gave_up`, `handoff`) ends
  it `released` and moves the entry to `open` (`deferred` for that reason) with the handoff
  as a comment. A stale attempt id is refused with what replaced it ("superseded by attempt N").
- `resolve` ends the attempt `finished`. It refuses (`refused`) entries a live attempt of
  someone else holds unless the caller passes that attempt in `attempts`, or `force` with a
  `reason`. Resolutions the app makes itself (a release fixed it, a detected cause works
  again) end attempts too. `merge` and `set_status` end them `released`.
- A lease runs out at `lease_expires_at`. Every tracker read (`search`, `get`, the page) and
  the build audit poll (every `sweep_seconds`) lapse such attempts: the entry goes to
  `open` when its task changed nothing, and to `needs_review` when it applied, queued or
  released work, or when the attempt had a broker task whose effects were never reported.
  It never silently goes back to `open`. A lapse and a claim each change the attempt and the entry in one transaction.
  Each lapse adds a comment. `merge` ends the attempt only when the merge happened.
- Live settings in `config/issue_reporting/work-attempts.json` (descriptors beside it; All
  Settings and the change tools save it as `work_attempts`, checked by the same parser):
  `lease_minutes` (30), `max_lease_minutes` (480), `sweep_seconds` (300),
  `renew_from_broker` (true), `lapse_without_effect` (`open` or `needs_review`).
- On first open each database moves entries left `in_progress` by older claims: with a
  claimed task to `needs_review`, otherwise to `open`, each with a comment (none were
  `in_progress` on dev when this shipped).
- Once a minute the build audit poll sends the broker action `issue_attempts` (`tasks`
  holding attempts, takeover `notes`, `acked` event ids) and applies its answer: a note
  stops once the broker lists it `noted`, an alive task (open, not suspended, its session
  still renewing, or its release queued or running) renews its attempts, a task that applied, queued or released sets `had_effect`, and
  task events `begin` (claims the issues a task names), `released` (entries `unverified`
  with the commit) and `ended` (abandoned: lapse now). A task names issues with `begin`
  `issues` (in-app `build_edit`/`build_work`, `buildctl.py begin --issues 12,34`,
  `tools/broker-cycle.py begin --issues`) or "issue #12" / "issues=12,13" in its summary or
  purpose; the broker side is in `build-service/README.md` "Issue work attempts". A failed
  release sends no event: the task stops renewing and its attempts lapse by the rules above.

## Causes

Detected entries are keyed by their cause since 2026-12-22. An entry from before that, such
as `build_work: broker_rejected`, or one reports were added to by hand can hold several
unrelated causes, so one fix rarely closes it whole.
`issue_read` `get` (and the admin route `GET /admin/issues/{id}`) therefore returns
`causes`: the occurrences grouped by `cause_key` in `crates/modules/issue_reporting/src/lib.rs`,
most frequent first. The key is the error text with quoted spans masked as `…`, up to its
first `: `, `. `, `; ` or line break, with every word holding a digit, a slash or an inner dot
masked too (ids, sizes, paths, file names and values differ between occurrences of one
cause), at most 120 bytes. The filing occurrence (`Filed`) is left out. Keys are computed when read, so
every occurrence already stored is grouped without a migration; a change to the rule
regroups history the same way, and saved verdicts are matched through the same
rule (one whose text the older rule masked less, inside a longer quote, may need giving again).

Each cause reports `count`, `first_at`, `last_at`, one `example` note and its verdict
(`status` `open`, `resolved` or `expected`, with `commit`, `note`, `resolved_at`).
`issue_manage` `resolve_cause` (`entry`, `cause` copied exactly, `status`, optional `commit`
and `note`) records the verdict; it refuses a cause no occurrence of the entry has. An
occurrence of a settled cause later than its verdict counts in `since_resolution`; after
`resolved` it also sets `came_back: true` (the fix did not cover it), while an `expected`
cause only counts. Verdicts do not change the entry's status;
resolve the entry once every cause is settled. The tracker page lists the causes above the
occurrences, with Fixed and Expected controls on each open or came-back cause.

## Clearing old tool text

Older intake rules kept tool output text in some app-filed entries. `issue_manage`
`clear_tool_text` (`entries`; `Issues::clear_tool_text`) replaces their detail and the
occurrence notes the app wrote with `[tool output removed]` (`TOOL_TEXT_REMOVED`). A note a
person or agent added with `issue_write` (an occurrence with empty `meta`, or a sent report's
`consent_item`) stays as written. Occurrences carry pointers only since release baab974a
(2026-12-19 17:31:35 -0500, `META_SINCE`); every older note has empty `meta` whoever wrote it.
`older_than` (a Unix time, refused past `META_SINCE`) also clears notes without pointers
written before it; without it they are left alone. Without `confirm: true` it only returns the
counts per entry (`detail`, `notes` it would clear, `older` it would clear because of
`older_than`, `left_alone`). It refuses any entry not filed by the app,
deletes no row and keeps every pointer and hit count; causes derived from the cleared notes
merge into one, their counts summed. Copies outside the tracker (the hourly
`state/db/issues-backup.db`, task inspection snapshots) are not touched. It runs only when an
administrator decides to.

## Occurrence pointers

A detected occurrence records where to find the call, not what it said. `facts` in
`crates/modules/improvement_reports/src/lib.rs` keeps the tool name and, from the call's
arguments and result, only short tokens (letters, digits, `_-.:`, at most 80 characters):
`action`, `status`, `error_kind`, `broker_id`, `task_id`, `job_id`, plus `elapsed_ms`.
Anything longer or containing spaces is dropped, since free text could carry user content;
arguments and result text are never copied. `improvement_flush` in
`crates/modules/engine/src/runtime/run.rs` adds the `run_id` and the tool `call_id`. The
tracker page shows these beside each occurrence with a link to the chat; the link opens
through the chat's own permissions, so the tracker grants no access to a conversation.
The occurrence `note` still holds the tool's message text, cut to 300 characters. Consent before
a person's report is filed is built (above); consent before sharing chat data with an
investigation is planned in `docs/roadmap/issue-report-consent.md`.

## Detected friction

Moved to its own page: [Detected friction](issue-reporting/detected-friction.md).

## System failures

Moved to its own page: [System failures](issue-reporting/system-failures.md).

## Chat panel

Chat options has an **Issues tracker** section listing the entries with an occurrence in the
chat (`GET /api/v3/sessions/{sid}/tracker`, administrators only): entries the agent filed
there (a new entry's first occurrence is its filing session) and friction detected in its
runs, with status, kind, feature and counts, and a link to the tracker page.

## Tracker page

Administrator → **Issues** (`#/admin/issues`, `web/admin/pages/issues/`) shows every entry
(at most `TABLE_LIMIT`, 5,000) in a table to search, sort and filter by any column,
modelled on the v2 database viewer: each column header opens a menu to sort either way,
tick the values to show (a searchable checklist) or hide the column; a search box matches
any shown cell; filtered headers carry a dot; 50 rows a page. The table opens sorted by
entry number with resolved rows hidden; a viewer's saved sort, value filters and hidden
columns (per-viewer browser storage) still take precedence. Choosing a row shows the
entry's fields and text, its verification once one was stamped, its occurrences, comments
and relations (kind, other entry and score, in both directions), and the actions: set
priority, revise (open entries only; the form is prefilled with the entry's words and the
replaced text is kept as a comment), and resolve, mark as an unverified fix, or won't fix
(with a note and a commit). An unverified row stays visible and offers Mark resolved (with
the stored note and commit prefilled) or Reopen; a deferred row shows Reopen (`set_status`
back to `open`), because resolve only covers open, in-progress and unverified rows: a
parked row is taken out of the drawer before it is worked or closed.
The table code (`data-table.js`) is generic so other admin pages can reuse it.

Routes (administrators only, `crates/modules/issue_reporting/host/api.rs`):
`GET /api/v3/admin/issues` (the table, `Issues::table`), `GET /api/v3/admin/issues/{id}`
(one entry, `Issues::get`), `POST /api/v3/admin/issues/write` (an `issue_write` argument
object for an operator with no chat behind the call, so occurrences carry an empty session
id, checked by `check_write` and run by the same store functions the tool uses) and
`POST /api/v3/admin/issues/manage` (an `issue_manage` argument object, checked by
`check_manage` and run by `Issues::manage`, the same function the tool uses).

## Not built yet

Ideas carried over from the retired Improvement Reports roadmap, not scheduled:

- An owner-level setting for what non-administrator sessions report about friction (off,
  silent records only, or full reports). Today detected friction is filed only for
  administrator sessions.
- Redacting evidence from non-administrator sessions (credentials, personal data, file
  contents beyond the error line) before it reaches the tracker.
- A consent panel asking a user to share the chat data an investigation needs
  (`docs/roadmap/issue-report-consent.md`; the panel asking before an issue report is sent is built).
- GitHub issues as an optional destination for tracker entries (repository, labels and who
  owns the token are open questions).

## Related

- Storage ownership and the record map: [workflow-foundation.md](workflow-foundation.md).
- Document index: [index.md](index.md).

## Where the code is

- `crates/modules/issue_reporting/src/lib.rs`: the tracker, `Issues` (`open`, `submit`, `submit_sent`, `file_detected`, `manage`, `resolve_cause`, `clear_tool_text`, `table`); `check_write`, `check_manage`, `strip_invisible`, `cause_key`, `reporter_answer`, `Open`, `MATCH_SCORE`, `DAILY_DETECTED`
- `crates/modules/issue_reporting/src/consent.rs`: the waiting list and `DAILY_WRITES`, `DAILY_WRITES_ADMINISTRATOR`
- `crates/modules/issue_reporting/src/system.rs`: `counts`, `report`, `spawn`, `with_owner`, `system_task`, `LogCounter`
- `crates/modules/issue_reporting/host/api.rs`: the routes, `consent_answer`, `report_run`
- `abilities/Core/issue_reporting/tools/shared/issue_reporting.rs`: `execute`, `outside_own_turn`, `wait_for_send`
- `src/api/user.rs`: the router that registers the report and answer routes. `src/api/credential_routes.rs`: the `widget` rows that let a website chat call `POST /api/v3/sessions/{sid}/runs/{rid}/report` and `POST /api/v3/sessions/{sid}/issue-reports/{id}`. `src/api/route_guard_table.rs`: both must refuse a request without credentials (checked by a test)
- `crates/modules/improvement_reports/src/lib.rs`: `events`, `hits`, `facts`
- `crates/modules/engine/src/runtime/run.rs`: `improvement_flush`, `task_turn_end`, `own_admin_turn`; `build_tasks.rs` beside it: `note_tool_call`, `issue_nudge`
- `crates/store-host/src/history_retention.rs`: the 7-day drop of waiting reports
- `web/chat/core/chat-action-panel.js`: `showReports`, the Send card
- `web/chat/gutter/debug-rows.js`: the Report an issue button and its note form (`report-note.browser.test.mjs` tests it)
- `web/shell/script-errors.js`: `reportScriptErrors`
- `web/admin/pages/issues/`: the tracker page
