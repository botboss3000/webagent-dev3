---
status: living
covers: crates/modules/issue_reporting/**, abilities/*/issue_reporting/**
summary: Issue Reporting ability: the shared tracker at `db/issues.db` with its rolling hourly backup, its features/entries/occurrences/comments/links tables, verify stamps, the write/read/manage tools (signature-exact intake appends an occurrence while fuzzy matches become suggested/regards links, relate/unlink verdicts, deferred parking, unverified fixes awaiting confirmation, revise keeps replaced text as a comment, threshold calibration), administrator-only read and manage, the operator write route, resolve-many and merge, occurrences grouped into causes with per-cause resolve_cause verdicts and came-back flags; friction the app detects and files, one entry per cause, opened at once or after repeats, coming back on the same entry after a fix; system failures (failed runs, provider errors, error log lines, HTTP 500s, uncertain actions, dependency scan and nightly test failures, broker start and broker-side release failures) filed through the same intake, capped at 20 new detected entries a day; the chat Issues tracker panel; the Issues admin page and its routes
---

# Issue Reporting

Status: living · Last updated: 2026-12-22

The Issue Reporting ability lets any agent record a bug, an improvement or a friction in one
shared tracker, and lets administrators search, resolve, merge and curate it. Entries
outlive the session that filed them, so what one session notices is visible to whoever
fixes it and to later sessions.

## Turn-end reminder

At turn end, `issue_nudge` in `crates/modules/engine/src/runtime/build_tasks.rs` looks at the run's tool trail, which `note_tool_call` (called from the tool-result handler in `crates/modules/engine/src/runtime/run.rs`) records for each finished call: the tool name, a hash of its arguments and whether it failed. The trail keeps only the last 200 calls, so long runs do not grow the run record. A call counts as failed when its result status is `failed`, `error`, `denied`, `rejected`, `refused` or `held` (the statuses engine tool results use for errors and refusals). An event is a failed call; a call of a tool right after that same tool failed; or a call repeated with the same arguments from its third time on. Ordinary repeated use with different arguments does not count. When the run had at least one event and made no `issue_write` call, `task_turn_end` in `run.rs` continues the turn once with a reminder giving the count and the tool names, asking the agent to file the cause with `issue_write` (or add an occurrence) or to reply 'none worth filing'. The reminder fires at most once per run. When the turn ends on an unanswered `ask_user_form` panel it still fires, and adds that the agent files the issue, writes one short line, then ends the turn without restating the form. It never fires for guests or with Issue Reporting off for the agent: `run.rs` sets `issue_nudge_off` on each step from `ability_on` and the caller's role. Auditor chats are not excluded from the reminder (not scheduled).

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
  `in_progress`, `deferred`, `unverified`, `resolved`, `wontfix` or `duplicate`, validated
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
  is a JSON object of content-free pointers (see Occurrence pointers); `{}` for filings
  and for occurrences recorded before it existed. `hits` is how many times the row stands for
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
| `issue_write` | `submit`, `occurrence`, `comment` | any caller (visitors need approval) |
| `issue_read` | `search`, `get`, `calibration` | administrator only |
| `issue_manage` | `claim`, `revise`, `resolve`, `relate`, `unlink`, `verify`, `set_status`, `merge`, `feature_rename`, `feature_merge`, `set_priority`, `resolve_cause` | administrator only |

The three tools are declared with `owner_tier` in the ability's tool JSON, and the adapter
rechecks the caller's live access (`session_access(...).principal.administrator()`) before
it opens the store, returning `{"status":"denied","no_effect":true,...}` otherwise. Write
supervision is therefore not the only gate: an administrator-only route cannot be reached
by a narrower account. `issue_read` and `issue_manage` also each carry a tool skill
(`tools/<tool>/<tool>.skill.md`) holding the audit workflow, with `owner_tier:
[administrator]` and `minimum_access: administrator` in its frontmatter, mirroring the tool
manifest's fields; skill-level enforcement of those declarations is planned with the
tool-gating build (the fields are declarations until then).

Like Main Notes, the ability is off until an agent turns it on
(`controls::DEFAULT_OFF`), so its tool schemas are absent from the prompt of an agent that
never files or reads reports; once on, its tools follow their own modes.

A caller who is not an administrator may not read the tracker, so `issue_write` answers them
without other entries' words (`reporter_answer` in the module): `related` keeps each entry's
number, link kind and score but no title or status, a signature match drops `matched` and
`came_back`, and `occurrence` (or `submit` with `add_to`) answers "Recorded on entry #N if it
exists" whether or not entry N exists, so numbers cannot be tried to map the tracker. Their
`comment` is accepted only on an entry they filed (`Issues::comment_own`); someone else's
entry and an unknown number get the same refusal. Administrators and the operator write route
get the full answers.

`submit` needs `kind`, `feature`, `title` and the kind's fields: a `bug` needs `symptom`
and `evidence`, an `improvement` needs `proposed_change` and `benefit`, a `friction` needs
`awkward` and `cost`. The body and detail columns store the kind's two fields in order.

## Intake and relations

`submit` searches every entry in the same feature for the same `error_signature` (exact,
case-insensitive) or text overlap (token Jaccard similarity at or above `MATCH_SCORE`,
0.34), and the match's `status` decides what happens:

- An exact signature match on a live row (`open` or `in_progress`), else on a fixed one
  (`resolved` or `unverified`), is the same failure, whatever the title: `submit` appends an
  occurrence there and returns `created: false` with that entry. A fixed row opens again
  (`came_back: true`) with a comment naming the old fix. A filer who really disagrees passes `confirm_new: true`; the separate
  row is then filed with a `suggested` link to the row it duplicated, at score 1.0.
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
score); its `status` filter accepts `open`, `in_progress`, `deferred`, `unverified`,
`resolved`, `wontfix`, `duplicate` and `all`. `issue_manage verify` (`entries`, the `commit`
the premise was checked against, an optional `note`) stamps `verified_at`, `verified_by`
and `verified_commit` on each live entry and keeps the note as a comment; it is evidence
about a premise, so the status never moves, and a closed or unverified row is skipped.
`issue_manage set_status` (`entries`, `status` `open`, `in_progress`, `deferred` or
`unverified`) parks, unparks or records an unverified fix; moving to `unverified` requires
`commit` and stores an optional `note`, leaves `resolved_at` zero, and applies only to
open or in-progress rows. The closed states stay with `resolve` and `merge`. `issue_manage
resolve` takes `entries` (one or many), `status` `resolved`, `wontfix` or `unverified`, the
`commit` (commit hash or broker release id that delivered the fix) and a `note`; the commit
and note are stored on every entry it changes (`resolution_commit`, `resolution_note`), so
related entries are resolved together with the reason and the release that fixed them.
Resolving as `unverified` records the fix without setting `resolved_at`; a later `resolve`
with status `resolved` confirms the behaviour and sets `resolved_at`. Entries `resolve` leaves
unchanged are listed in `skipped`, and `skip_reasons` gives `{entry, reason}` for each
(missing, or already closed so its commit and note were not stored). `issue_manage claim`
takes `entries` and the
`broker_id` of the task doing the work, and records it in `claimed_task` beside
`claimed_by`. `merge` marks a duplicate against its canonical entry; both must share a
feature, and the duplicate keeps `merged_into` pointing at the canonical entry. `revise`
takes one entry plus any of `title`, `body`, `detail`,
`error_signature`, `feature` (moves that one entry; a new name is created) and `kind`,
replaces them, and stores each replaced text as an append-only comment
(each previous value capped at 3,600 characters so a trail with several large fields still
fits one comment), so correcting an entry never erases what it said before. A closed row
keeps its text (`resolve` and `merge` own it) and can only be refiled with `feature` or
`kind`; a text field on a closed row returns `revised: false` with the reason.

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
The occurrence `note` still holds the tool's message text, cut to 300 characters; user
consent before filing and before sharing data is planned in
`docs/roadmap/issue-report-consent.md`.

## Detected friction

The app files friction on its own, replacing the retired Improvement Reports ability. It
works only while Issue Reporting is on for the agent (its Abilities page toggle, off until
saved on: `DEFAULT_OFF` in `crates/modules/abilities/src/controls.rs`) and an administrator
is the user (`task_admin`). The agent is never told: no message joins a tool result, no
report steps enter its context, and nothing holds a turn or a task section open.

- After each tool result the engine notes friction events (`events` in
  `crates/modules/improvement_reports`, the detection rules): refused, failed, held or denied
  calls; a cut result paged back; a large `file_write` that changes little; 3 empty searches
  in a row; a call over 60 s; and a result over 32 KB. A user's own choice (a denial, a
  skipped call) is not friction. Neither are plain measurements: corrected calls (a clamped
  limit), paging, rereads, results cut short, long steps, or a `shell` command's own non-zero
  exit. Builds that end stale
  (not failed: a failing check is the agent's own code, already told in the notice) are queued by their background notice in `improvement_pending:<sid>`.
- The flush (`improvement_flush` in the engine's `run.rs`, at each model step, before each
  tool call and at turn end) turns them into hits and files each with `Issues::file_detected`,
  the one intake function for problems the app finds itself. It takes the source, feature,
  kind, priority, place, cause text, evidence and pointers (`Detected`); friction uses the
  feature `Agent tools` and the kind `friction`.
- **Key.** An entry's `error_signature` is the place (`file_read: not_found`) plus the cause,
  the result's error text through the Causes rule above, so one entry is one cause. A result
  with no error text, a failed command's own output, or an MCP server's text adds no cause: it
  can hold user content and is kept only as the occurrence's evidence. Values the call sent
  are masked in the cause for the same reason.
- **When an entry opens.** `outcome_unknown` (priority `high`), `read_failed` and `too_large`
  (`normal`) and a result over 32 KB (`low`) open one at the first hit. Everything else
  (`normal`) opens one after 5 hits from 3 chats within 7 days; until then hits are only
  remembered in `sightings`, and the entry's first occurrence carries their total.
- **Seen again.** An open, in-progress or deferred entry with the key counts it. A fixed one
  (`resolved` or `unverified`) opens again with a comment naming the old status, commit and
  note. One closed as `wontfix`, or whose cause has an `expected` verdict, only counts. A
  duplicate passes it to the entry it was merged into. An `expected` verdict on an entry from
  before causes joined the key also still holds: the hit is counted there.
- **Rate limit.** An entry stores its first 5 occurrences one by one. After that, hits of the
  same chat and cause within an hour add to that chat's newest row (`hits`).
- Intentionally, every flush takes the pending build keys before checking the ability, so
  builds that fail while Issue Reporting is off (or for a non-administrator) are dropped, not
  filed later when it is switched on. A single filing finds-or-creates its entry and records
  the occurrence in one `BEGIN IMMEDIATE` transaction, so concurrent filings share one entry.

## System failures

Failures nobody files by hand reach the tracker through the same `file_detected` intake
(`crates/modules/issue_reporting/src/system.rs`).

**Whose failures count.** One rule, `system::counts`, decides at filing time:
- the app's own work (no account involved) and a signed-in administrator's work always count;
- another account's work counts only while that account has Issue Reporting on through an agent
  it owns, saved on for the owner level (`crates/store-host/src/issue_consent.rs`). Where the
  agent is known (failed runs, provider errors, uncertain actions, a run's log lines) it must
  own that agent; where it is not (HTTP 500s, request log lines) any agent it owns will do.
  Members and visitors of someone else's agent, and guests, are not counted: the owner's
  choice is not their consent. Turning the ability off stops counting at once, including
  failures queued but not yet filed. A failure that cannot be matched to an account, or whose
  ability state cannot be read, is not counted.
- Nothing about the account is stored: it stays in memory until the filing decides, and every
  entry and occurrence is the system's (`created_by` `system`, no chat id). The ability's
  description on the Abilities page says this before it is turned on.

The failing code calls
`system::report`, which only puts the failure on a bounded in-process queue (256 distinct keys;
a repeat only counts, new keys past it are dropped), so filing never blocks or fails what failed.
One task per process (API and each loop, `system::spawn`) wakes every 5 minutes, asks the rule
once per owner, groups the queue by key and files each key once, with its count as evidence
(at most 50 keys a pass; the rest wait). Lines logged by the filing task itself are not counted,
and a failed filing is dropped. Every key opens an entry at once; repeats count on it as above.

| Source | Where it is noticed | Key | Priority |
|---|---|---|---|
| A run that ends `failed` | `save_run` in `crates/store-host/src/store.rs`, once per failure (`failure_filed` on the run) | `run failed: <phase>: <cause of its error>` | high |
| Model unavailable, protocol error | `model_failure` in the engine's `failure.rs` | `model provider <id>: model_unavailable` / `protocol` | normal |
| Temporary provider errors | same, counted per provider per clock hour in each process (each loop counts its own) | `model provider <id>: temporary errors over 20 an hour` | normal |
| An error log line | `system::LogCounter`, beside the log output | `log ERROR at <file>:<line>` | normal |
| A warning call site past 20 lines in a UTC day (`WARNINGS_PER_DAY`), once that day | same | `log WARN at <file>:<line>` | low |
| An HTTP 500 answer to a signed-in account | `file_server_errors` in host-core `error.rs` | `HTTP 500 <METHOD> <route template>: <error type>` | normal |
| An action that settles uncertain | `notify_uncertain` in `crates/store-host/src/actions_ledger.rs` | `action uncertain: <tool>` | high |
| A failed dependency scan, failed nightly tests | the supply-chain and opt-in test watches, whatever the alert settings | `dependency scan failed`, `nightly tests failed: <tests>` | normal |
| A run of failed broker starts that ended in a good start | the supply-chain watch reads the broker's `broker_failures` (dashboard feed) every 30 minutes and soon after the app starts; `webagent_administration::broker_failures` | `broker start failed: <most frequent exception type at file:line>` | high |
| A release that failed on the broker's own side (not compile, test, check or audit results) | same | `broker release failed: <operation> at <phase>` | normal |
| Three reads of that feed in a row with no answer, once until one answers | same | `broker not answering` | high |

**Log lines are default-deny.** A line counts only when the work that logged it is marked:
a request (its signed-in account), a run (`system::with_owner` around each run's task in the
loop scheduler, named again at each step) or a system service (`system::system_task`). Marked
system services: the loop heartbeat, slot counters and memory release; the API's storage
cleanup, loop stall watch, host and production watches, build audit watch, supply-chain watch,
memory watch and release, browser folder sweep and the administrator watch. Unmarked, so their
lines are not counted: the API's notification relay, mail, tier-end, widget-trial and billing
services; the loop's naming, manager, modules, background and keep-alive services, and tasks a
run spawns for itself (its lease watcher included).

Cancelled, stopped and paused runs, quota errors, a check's own failing tests and compile
errors are not filed. A run already `failed` before this intake shipped is filed if it is
saved again. Log lines are keyed by code location only: their text can hold user
content. The 500 log line of `error.rs` is not counted twice; its request is filed by route.

**Daily cap.** At most 20 new detected entries open per UTC day (`DAILY_DETECTED`); past it,
each new cause is counted on one entry, `intake overflow: new detected entries over the daily
cap`, whose occurrences name the cause. High-priority causes (failed runs, uncertain actions)
have their own cap of 20 and their own overflow entry (`HIGH_OVERFLOW_KEY`), so a serious
failure never counts against, or folds into, the other one. Causes with an entry still count
there.

Each broker item is filed at most once (it is queued in memory, then marked filed): the filed ids (newest 64) are kept in the memory row
`broker_failures_filed`, so a restart does not file them again. The first read that answers only remembers what is already listed; a read with no answer never counts as that one. A release's entry is keyed by operation, phase and kind, so repeated jobs with one cause count as occurrences on one entry; the memory row remembers each job id. A broker without the field gives nothing to file
(build-service/README.md "Broker failures").

**Not filed yet.** Failed systemd units other than the broker: the app cannot see them without new host access.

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
- User consent panels: one asking a user before an issue report is sent, one asking to
  share the chat data an investigation needs (`docs/roadmap/issue-report-consent.md`).
- GitHub issues as an optional destination for tracker entries (repository, labels and who
  owns the token are open questions).

## Related

- Storage ownership and the record map: [workflow-foundation.md](workflow-foundation.md).
- Document index: [index.md](index.md).
