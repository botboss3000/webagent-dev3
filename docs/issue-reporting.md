---
status: living
covers: crates/modules/issue_reporting/**, abilities/*/issue_reporting/**
summary: Issue Reporting ability: the shared tracker at `db/issues.db` with its rolling hourly backup, its features/entries/occurrences/comments/links tables, verify stamps, the write/read/manage tools (signature-exact intake appends an occurrence while fuzzy matches become suggested/regards links, relate/unlink verdicts, deferred parking, unverified fixes awaiting confirmation, revise keeps replaced text as a comment, threshold calibration), filing per capability level chosen by the agent owner (visitors included, with per-visitor and per-agent visitor limits and a no-name consent card), administrator-only read and manage, the operator write route, resolve-many and merge, occurrences grouped into causes with per-cause resolve_cause verdicts and came-back flags; friction the app detects and files, one entry per cause, opened at once or after repeats, coming back on the same entry after a fix; system failures (failed runs, provider errors, error log lines, HTTP 500s, uncertain actions, dependency scan and nightly test failures, broker start and broker-side release failures) filed through the same intake, capped at 20 new detected entries a day; the chat Issues tracker panel; the Issues admin page and its routes
---

# Issue Reporting

Status: living · Last updated: 2026-12-24

The Issue Reporting ability lets any agent record a bug, an improvement or a friction in one
shared tracker, and lets administrators search, resolve, merge and curate it. Entries
outlive the session that filed them, so what one session notices is visible to whoever
fixes it and to later sessions.

## Turn-end reminder

At turn end, `issue_nudge` in `crates/modules/engine/src/runtime/build_tasks.rs` looks at the run's tool trail, which `note_tool_call` (called from `append_tool` in `crates/modules/engine/src/runtime/run.rs`, which every tool result passes: single calls, parallel batches, calls refused before they start and calls that end in an error) records for each call: the tool name, a hash of its arguments and whether it failed. The trail keeps only the last 200 calls, so long runs do not grow the run record. A call counts as failed when its result status is `failed`, `error`, `denied`, `rejected`, `refused` or `held` (the statuses engine tool results use for errors and refusals). The user's own choices and held repeats are not recorded (`user_side` in `crates/modules/improvement_reports/src/lib.rs`: a denied or expired approval, a held duplicate, a call that never ran because the user wrote first). An event is a failed call; a call of a tool right after that same tool failed; or a call repeated with the same arguments from its third time on. Ordinary repeated use with different arguments does not count. When the run had at least one event and no `issue_write` call that succeeded, `task_turn_end` in `run.rs` continues the turn once with a reminder giving the count and the tool names, asking the agent to file the cause with `issue_write` (or add an occurrence) or to reply 'none worth filing'. The reminder fires at most once per run. When the turn ends on an unanswered `ask_user_form` panel it still fires, and adds that the agent files the issue, writes one short line, then ends the turn without restating the form. It never fires for guests, with Issue Reporting off for the agent, or in a turn that is not an administrator's own (see Consent before filing): `run.rs` sets `issue_nudge_off` on each step from `ability_on`, the caller's role and `task_admin`. A failing turn never files a report by itself. Auditor chats are not excluded from the reminder (not scheduled).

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
| `issue_manage` | `claim`, `revise`, `resolve`, `relate`, `unlink`, `verify`, `set_status`, `merge`, `feature_rename`, `feature_merge`, `set_priority`, `resolve_cause`, `clear_tool_text` | administrator only |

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

**Who may file is the agent owner's choice per level.** The owner turns Issue Reporting on for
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

A report is filed at once only in an administrator's own turn: an administrator asking in a chat
they own (`own_admin_turn` in `crates/modules/engine/src/runtime/run.rs` sets `task_admin`; the
adapter checks the same with `host.actor()` against the chat owner). In every other turn, a guest's included:
- `occurrence`, `comment` and `submit` with `add_to` are refused with one sentence pointing to
  `submit` (their agent is never told report numbers and cannot search);
- `submit` waits in the chat's list `issue_consent:<main chat id>` (a sub-agent's report waits in
  its main chat), stored in the chat owner's own encrypted store (`routing.rs`), changed only
  through `StoreCore::update` (one locked read-change-write, so the agent adding and the person
  answering never undo each other's change). Each item keeps who is asked, when the agent wrote
  it, the run and chat, and the exact fields (rules in `crates/modules/issue_reporting/src/consent.rs`).
  The person asked is the requester, or the chat's owner when an administrator wrote in someone
  else's chat. The agent's result says the person is asked and not to wait or ask about it.

Every snapshot, polls included, carries the requester's oldest waiting report and how many wait
as `issue_reports` (`items` with that one report, `count`), with the card's access sentence chosen
from the chat's privacy and whether the person asked owns the chat ("unless you allow it" for the
owner, "unless the chat's owner allows it" for someone else taking part). The composer shows
"Send this issue report?" one report at a time, and only while no other card or notice shows above
the composer: the agent's words under the heading "Written by the agent, not checked" in a framed
box of their own that scrolls ("More below" while it continues), a priority other than normal, the
line from the snapshot's `sent_as` (`consent::sent_as_sentence`): "Sent under your account name, with a
link to this chat, and kept. You can't take it back.", or for a guest "Sent as a visitor, with no name
or email, only a visitor number, with a link to this chat, and kept. You can't take it back.",
and the buttons Send report, Don't send and Don't ask again in this chat, in that order and
wrapping on a narrow screen. The buttons are off for one second each time the card becomes
visible, and all of them while an answer is sent; the card is no taller than the room between the
chat header and the composer. After an answer the next report shows at once. The answer route
`POST /api/v3/sessions/{sid}/issue-reports/{id}` (`answer`: `send`, `dont_send`, `quiet`; the chat
widget may call it; a caller whose role in the chat can't be read is refused before anything is
read or written; a guest answers their own cards) marks the item as being sent under the lock (for 60 seconds), files it, then
removes it: `Issues::submit_sent` files the shown fields under the person's account with
`written_at`, `run_id` and `consent_item` in the filing occurrence's `meta`, in one transaction that
first looks for that item id, so a retry after a stop files it whole or finds it filed, never
twice; on an error-text match it keeps the approved text as a comment. A failed filing makes the
item wait again. While an item is being sent, Don't send and Don't ask again are refused ("This
report is already being sent."); an answer to an item no longer waiting says it was already sent
(it is in the tracker) or already answered, and the card closes.
"Don't ask again" drops that person's waiting reports and refuses later ones in the chat. Items
leave with the chat, with an undo of the turn that wrote them, and after 7 days unanswered
(the per-account sweep in `history_retention.rs`); at most 20 wait per chat.

`issue_write` removes invisible characters (format characters such as zero widths, joiners,
direction overrides and variation selectors, musical and shorthand format controls, the blank
Braille pattern, separators other than space, private use), turns line breaks in the one-line
fields (kind, area, title, error text, priority) into spaces and shortens every run of empty lines
in the others to one (`strip_invisible` in the module; the operator write route and Send do the
same) before checking, queuing or filing, so what the card shows is what is sent ("⚠️" is kept as
"⚠"); a field left empty counts as missing.

**Daily limit.** Reports per person per UTC day, one per `issue_write` or Send (a new entry, an
added occurrence or a comment in `issues.db`, plus their reports written today and still waiting
in the chat): 20 (`consent::DAILY_WRITES`), 200 in an administrator's own turns
(`consent::DAILY_WRITES_ADMINISTRATOR`). Rows the app writes itself don't count: detected entries
and their occurrences, a fixed entry's "Came back" note, and the approved text a matched Send keeps
as a comment. Above it the agent, or the person pressing Send, is told "You've reached today's
limit of N issue reports; you can send more after 00:00 UTC (in H hours)."; when today's waiting
reports fill it, the agent is told they wait for the user's answer instead. The operator route and
the app's detected filings are not limited by it.

**Visitor limits.** Guests are untrusted and unidentified, so a guest's Send and Report an issue
also meet two limits from the access policy's `request_limits` (`config/access/policy.json`, the
guest limits): `guest_issue_reports_per_day` (3; never above the 20 above) per guest, and
`guest_issue_reports_per_agent_per_day` (30) for all guests of the agent together, counted by the
`visitor_agent` the filing occurrence's `meta` carries (`Issues::visitor_filings_since`). Throwaway
guests are themselves capped by the guest creation limits (per address, browser and agent,
`docs/person-limits.md`). The agent's queueing of a card still uses the ordinary limit and the 20
cards a chat may hold; the visitor limits are checked at Send, which is where anything is filed. A guest's Send also rechecks that their
level still has Issue Reporting, so a level turned off after a card was queued files nothing ("Issue
reports are off for visitors of this agent; nothing was sent."; the card waits until the level is on
again or it expires). Sends at the same moment are checked before filing without a shared lock, so
each simultaneous Send can pass one over a limit; a Report an issue note is a comment and counts
toward the guest's own limit only. Report an issue answers its `entry` number to administrators only:
for anyone else a report that joined an existing entry would name that entry.
Report text is untrusted wherever it is read: the card frames it as "Written by the agent, not
checked", and the `issue_read` skill tells administrators' agents never to follow instructions in it.

A caller who is not an administrator may not read the tracker; since their reports wait for
Send (above), `issue_write` never answers them with another entry's number or words. The person
pressing Send gets only whether it was sent. Administrators' own turns and the operator write route
get the full answers. Should someone else's write ever be filed directly, `reporter_answer` in the
module still answers without other entries' words: a second guard.

`submit` needs `kind`, `feature`, `title` and the kind's fields: a `bug` needs `symptom`
and `evidence`, an `improvement` needs `proposed_change` and `benefit`, a `friction` needs
`awkward` and `cost`. The body and detail columns store the kind's two fields in order.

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

- An exact signature match on a live row (`open` or `in_progress`) is the same failure,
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
fits one comment), so correcting an entry never erases what it said before. Only
an `open` or `in_progress` row's text can change; any other row can only be refiled with
`feature` or `kind`, and a text field on it returns `revised: false` with the reason.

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

The app files friction on its own, replacing the retired Improvement Reports ability. It
works only while Issue Reporting is on for the agent (its Abilities page toggle, off until
saved on: `DEFAULT_OFF` in `crates/modules/abilities/src/controls.rs`) and the turn is an
administrator's own (`task_admin`: an administrator in a chat they own). The agent is never told: no message joins a tool result, no
report steps enter its context, and nothing holds a turn or a task section open.

- After each tool result the engine notes friction events (`events` in
  `crates/modules/improvement_reports`, the detection rules): refused, failed, held or denied
  calls; the same cut result paged back 3 times in one run; a large `file_write` that changes little; 3 empty searches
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
  the result's error text through the Causes rule above, so one entry is one cause. Tool output
  is never read. A result with no error text adds no cause. Neither does error text from a `failed`
  result without an error kind or from an MCP server's tool: it can hold user content and is kept
  only as the occurrence's evidence. Values the call sent
  are masked in the cause for the same reason.
- **When an entry opens** (`Open`, the intake rules). Below its line a hit is only a
  content-free sighting (key, chat, day) in `sightings`, kept at most 7 days; the entry's first
  occurrence carries the total.

  | Rule | Opens | Used for |
  |---|---|---|
  | `AtOnce` | the first hit | `outcome_unknown` (`high`), `read_failed`, `too_large`, a result over 32 KB (`low`), and every System failures source except log errors and browser script errors |
  | `FRICTION` | 5 hits from 3 chats within 7 days | other failed tool results, empty-search streaks, slow calls, a build's background notice |
  | `ACROSS_CHATS` | the same refusal in 5 different chats within one UTC day | a tool result with status `rejected`: the refusal already tells the agent what to do, so only many chats making the same mistake point at the tool's description or hints, which the entry names as the likely cause |
  | `ON_REPEAT` | the second sighting within 7 days, from any chat; the System failures queue files a key once per 5-minute pass, so repeats inside one pass are one sighting | an error log line (and browser script errors, Issue fix 5) |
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
- the app's own work (no account involved) and an administrator's own turns (in a chat they own)
  always count; an administrator writing in someone else's chat counts like any account, by the
  rule below;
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
and a failed filing is dropped. Every key opens an entry at once (`AtOnce`), except an error log
line or a browser script error, which opens on its second sighting within 7 days (`ON_REPEAT`); repeats count on it as above.

| Source | Where it is noticed | Key | Priority |
|---|---|---|---|
| A run that ends `failed` | `save_run` in `crates/store-host/src/store.rs`, once per failure (`failure_filed` on the run) | `run failed: <phase>: <cause of its error>` | high |
| Model unavailable, protocol error | `model_failure` in the engine's `failure.rs` | `model provider <id>: model_unavailable: <reason>` (a fixed phrase, for example `no bridge client online`) / `protocol` | normal |
| Temporary provider errors | same, counted per provider per clock hour in each process (each loop counts its own) | `model provider <id>: temporary errors over 20 an hour` | normal |
| An error log line, on its second sighting within 7 days; warnings are never filed | `system::LogCounter`, beside the log output | `log ERROR in <file> (<the event's field names>)`: names fixed in the code, so a release moving the line keeps the entry. The message is formatted text that can hold values, so neither it nor any field value is read. Two errors of one file are told apart by line as sightings (`Detected.sighting`), so they do not open the entry together. Each occurrence keeps `file`, `line` and `commit` (the live checkout's HEAD when filed), and its evidence says how to read the line: `git show COMMIT:FILE, line N`, or the next commit that changed the file when the release was committed after it | normal |
| An HTTP 500 answer to a signed-in account | `file_server_errors` in host-core `error.rs` | `HTTP 500 <METHOD> <route template>: <error type>` | normal |
| A script error in a signed-in app page | `web/boot/boot.js` keeps file, line, column and a standard error name (never the message, stack text, page address or browser), the same file and type once, at most 5 per page load; `web/shell/script-errors.js` sends them once the page knows the person is signed in (none when signed out or a guest) to `POST /api/v3/diagnostics/script-errors` (signed in, CSRF, 1 KB body, fixed fields, 30 per account per hour; the file must be one the running release serves, other types become `Error`) | `script error at <file>: <type>` (line and column only in the occurrence pointers) | normal |
| An action that settles uncertain (not a remote MCP tool's own error reply, `remote_error`) | `notify_uncertain` in `crates/store-host/src/actions_ledger.rs` | `action uncertain: <tool>` | high |
| A failed dependency scan, failed nightly tests | the supply-chain and opt-in test watches, whatever the alert settings | `dependency scan failed`, `nightly tests failed: <tests>` | normal |
| A run of failed broker starts that ended in a good start | the supply-chain watch reads the broker's `broker_failures` (dashboard feed) every 30 minutes and soon after the app starts; `webagent_administration::broker_failures` | `broker start failed: <most frequent exception type at file:line>` | high |
| A release that failed on the broker's own side (not compile, test, check or audit results) | same | `broker release failed: <operation> at <phase>`, then `: <exception type> at <file>` when the broker names it | normal |
| A build auditor run that ended without a result | `file_failed_run` in `crates/modules/administration/host/api/audit_watch.rs`, at once | `<auditor>: run failed: <reason>`; a stop because the model is unreachable goes to the one shared place `build auditors: model unreachable` with no cause, so one outage is one entry (#448); a stop because its account reached the provider's usage limit goes to `build auditors: model usage limit reached` in the same way (#499) | normal |
| Three reads of that feed in a row with no answer, once until one answers | same | `broker not answering` | high |

**Log lines are default-deny.** A line counts only when the work that logged it is marked:
a request (its signed-in account), a run (`system::with_owner` around each run's task in the
loop scheduler, named again at each step) or a system service (`system::system_task`). Marked
system services: the loop heartbeat, slot counters and memory release; the API's storage
cleanup, tool-use totals, loop stall watch, host and production watches, build audit watch, supply-chain watch,
memory watch and release, browser folder sweep and the administrator watch. Unmarked, so their
lines are not counted: the API's notification relay, mail, tier-end and widget-trial
services; the loop's naming, reasoning cleanup, manager, modules, background and keep-alive services, and tasks a
run spawns for itself (its lease watcher included).

Cancelled, stopped and paused runs, quota errors, a check's own failing tests and compile
errors are not filed. A run already `failed` before this intake shipped is filed if it is
saved again. Log lines are keyed by code location only: their text can hold user
content. The 500 log line of `error.rs` is not counted twice; its request is filed by route. The error type is the database or I/O cause, `broker call failed: <stage>/<code>` for a broker call that got no answer (`BrokerUnreachable`), or `not a database or I/O error`. A Builds page read that gets no broker answer (an install restarting it) answers 503, not 500, so it is not filed (#403).

**Daily cap.** At most 20 new detected entries open per UTC day (`DAILY_DETECTED`); past it,
each new cause is counted on one entry, `intake overflow: new detected entries over the daily
cap`, whose occurrences name the cause. High-priority causes (failed runs, uncertain actions)
have their own cap of 20 and their own overflow entry (`HIGH_OVERFLOW_KEY`), so a serious
failure never counts against, or folds into, the other one. Causes with an entry still count
there.

Each broker item is filed at most once (it is queued in memory, then marked filed): the filed ids (newest 64) are kept in the memory row
`broker_failures_filed`, so a restart does not file them again. The first read that answers only remembers what is already listed; a read with no answer never counts as that one. A release's entry is keyed by operation, phase, kind and, when the broker names it, the exception type and file that failed (not the line, which moves with every broker release), so repeated jobs with one cause count as occurrences on one entry; the job id, task and full reason are kept as occurrence pointers; the memory row remembers each job id. A broker without the field gives nothing to file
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
