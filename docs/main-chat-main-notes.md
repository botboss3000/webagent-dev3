---
status: spec
summary: Main chat / main notes settings, one per user per agent
---

# Main Chat and Main Notes

Main Chat is the permanent private coordination conversation. Main Notes is a
user-scoped cross-session document stored independently of transcript compaction.
Both names are editable on Identity. The canonical session ID and protected
session metadata establish identity; a display name never does.

## One per user per agent (2026-12-11)

Every user with access to an agent has their own Main Chat and Main Notes with it: the owner,
members, and website widget visitors alike. The notes live in the agent's database under the
owner's original keys (`main_chat`, `main_chat_pending`, `main_notes_emitted`) for the owner and
under `main_chat:user:<user_id>` (and the matching journal and emitted keys) for everyone else
(`storage/main_notes.rs` `notes_keys`); each user's Main Chat session and transition receipts live
in that user's own database. The agent's settings (on/off, names, write mode, context size,
reporting, schedule approval and guidance overrides) stay in the owner's state; every other
user's state takes them from there on each read and change (`agent_settings_into`), so a
manager's change applies to everyone. A non-owner's Main Chat is created the first time they
open it: `POST /api/v3/models/agents/{id}/main-chat/open` returns `{session_id}` (null while
the Main Notes ability or the agent's Main Chat is off) and records the pair in the plain
`main_chat_users(user_id, agent_id)` index in `app.db`, which `main_chat_agent_ids` reads so the
notes review visits that user's notes too. The agent's Main Chat and Main Notes routes give a
manager the owner's notes (and the settings); everyone else reads and writes their own. Turning
the agent's Main Chat off stops every user's notes guidance and stops opening new Main Chats;
existing non-owner Main Chat sessions are kept, not archived.

## Settings and permissions

On/off is the Main Notes ability (Abilities > Core, `abilities/Core/main_notes`), which
owns `main_notes_read`/`main_notes_write`. Off removes the notes and their guidance from
every session's context (`main_chat::ability_on`), hides the tools and archives Main Chat;
on creates a new Main Chat from the current notes (`main_chat::follow_ability`, called when
the Operator capability level's availability for Main Notes changes and when a manager
reads the settings). Its manifest declares no `default_policy`, so it starts off; enabling
it saves the Operator level's `ability_exposure`, and its tools then follow their own
modes. The stored `enabled` setting follows the ability. The Main Chat settings panel
(`web/pages/agent/abilities/main-chat.js`) shows on the ability's page while it is on.

GET/PUT `/api/v3/models/agents/{id}/main-chat` reads or changes `enabled`, `chat_name`,
`notes_name`, `context_limit_bytes`, `write_mode` and `reporting`. Defaults are
false, Main Chat, Main Notes, 262144 bytes, new_topics and meaningful. Names are
bounded to 200 bytes; context accepts 1024 through 4194304 bytes and remains
subject to the existing workflow context ceiling. There is no clearing action.
Disabling retains the session and document; ordinary Compact remains available.

Settings live in encrypted `module_state:main_chat`, not a JSON config file.
Automation has separate effective settings/ceilings, declared in
`abilities/Core/automation/automation.json` under `config.settings`.
Installation, tier, agent, tool, approval and execution permissions still apply.
A successful Notes write or approval authorizes neither execution nor scheduling.

Write modes are `every_write` (agent contributions become proposals), `new_topics`
(new topics and changed approved scope need approval), and `automatic`. Human
contributions commit directly and approve their supplied topic scope. Proposed
changes are approved/rejected through the dedicated Notes UI, with topic revision
checks preventing approval of stale content. The Notes UI also appears on the agent's
Artifacts page, where managers can delete a topic (POST
`/models/agents/{agent}/main-notes/topics/{id}/delete`); a topic with a timed entry that is
not done or cancelled is kept, so no scheduled action outlives its note. Temporary plans and minor changes
remain session-local; contribute ongoing goals, decisions, blockers and actions.

## Durable data and API contracts

GET `/api/v3/models/agents/{id}/main-notes` reads private topics, entries and proposals.
POST to that route contributes a complete topic scope and entry; POST
`/api/v3/models/agents/{agent}/main-notes/proposals/{id}` decides an exact pending proposal
(routes in `src/api/user.rs`). Mutations
carry `expected_revision` and a stable `request_id`; settings renames also carry
`expected_session_revision`. Retrying the same ID with different content fails.
Browser mutations use existing cookie authentication and CSRF checks.

`src/storage/main_notes.rs::main_chat_change` reserves the SQLite writer before
reading, compares revisions/fingerprints, and commits encrypted notes, chat
initialization/rename documents and committed-change notifications together.
State is bounded to 3 MiB, 256 topics, 256 entries per topic, 256 proposals and
4096 receipts/change records. Capacity failures preserve existing data.

Topics retain approved scope, optional groups and entries with action text, state,
optional subtopic, source references, requested timing/condition, progress and
outcome. IDs and matching normalized titles merge topics. Matching unfinished
intent/timing/conditions fold duplicate entries, preserving source evidence.
Canonical entry IDs derive stable note-owned Automation IDs. No timing is invented.

The native `main_notes_read` tool pages topic summaries or entries, at most 20 per
page. `main_notes_write` uses the same durable approval pipeline. Shared-chat
membership alone does not grant access to someone else's private Notes.

## Review and scheduling

Approved committed changes advance a Notes version and transactionally emit
`main_notes.updated`. Pending proposals do not advance that version. The fixed
`main-notes-review` subscription bootstraps through `crates/modules/extensions/host/modules.rs::tick_package`
when enabled and permitted. It persists across restarts without duplicate IDs.
The Automation reducer consumes changes with a durable cursor and deduplicated
version occurrence IDs. New evidence or intent still wakes review; Main Chat's
progress-only writes remain observable without triggering a review loop.

The review skill is
`abilities/Core/automation/skills/main_notes_review.skill.md`. It chooses
an already authorized action, a permitted schedule/reminder, an input/approval
request, or waiting. Main Chat owns note-bound scheduling. The host verifies its
stable ID, destination and current intent again before admission. A retimed or
terminal entry cannot reuse an obsolete schedule. Time-based work wakes through
the existing Automation scheduler; update events alone cannot wake a due action.

At original acceptance the account's Automation capability tier denied the
ability. The subscription/model/restart journeys were therefore not enabled or
claimed passed. Do not treat installation or a Notes approval as a tier override.

## Backend function reference

These contracts supplement the source's transaction, privacy and wake-boundary
comments. They describe implementation responsibilities rather than new authority.

| Function in src/main_chat.rs | Purpose and boundary |
| --- | --- |
| Settings::default / validate | Create opt-in defaults; reject invalid names, context bounds and modes. |
| empty | Construct the initial private aggregate without creating a conversation. |
| identifier | Bound durable IDs and receipt keys to portable characters. |
| Contribution::validate | Bound IDs, text, optional timing, references and states before any write. |
| target | Resolve an existing topic by ID or normalized exact title. |
| apply | Merge approved intent, preserve duplicate evidence, assign stable scheduling IDs and append a change version. |
| contribute | Apply Notes write-mode rules; either retain a proposal or commit the contribution. |
| action_intent | Hash the current scope, action, timing and condition for schedule admission. |
| scheduled_entry_current | Reject redirected, terminal, retimed or otherwise obsolete schedule bindings. |
| public | Strip private idempotency receipts from the API projection. |
| request_fields | Require the global revision and stable request identity on every mutation. |
| error | Map state/revision errors to the existing HTTP conflict response. |
| read_api | Project private state with the canonical session's current name and review status. |
| configure_api | Initialize once or rename with aggregate and session metadata fences; disabling retains identity. |
| write_api | Commit an authenticated human contribution without executing its action. |
| decide_api | Decide the exact pending proposal, rejecting stale topic revisions. |
| owns / schemas | Identify and describe bounded native Notes adapters; grant no tool permission. |
| tool | Enforce private caller identity, page reads and submit policy-gated agent contributions. |
| contribution (test helper) | Build a small actionable fixture with an explicit source reference. |
| modes_scope_merge_and_self_loop | Check approval scopes, duplicate merging and progress-only wake suppression. |
| new_evidence_from_main_requires_review_but_progress_does_not | Distinguish new evidence from quiet coordinator progress. |
| storage_receipts_isolation_events_and_restart | Exercise encrypted durability, exact retries, isolation, events and store reopening. |
| identity_names_stable_session_and_exact_proposals | Check persistent identity, naming and exact revision-fenced proposal decisions. |

In `src/storage/main_notes.rs`, `main_chat_state` loads the encrypted aggregate
or returns an initial value without writing. `main_chat_change` acquires the writer
reservation before reading, validates request fingerprints/revisions and commits
notes, initialization/rename documents and notifications atomically. Its receipt
retry returns the original result; stale revisions, capacity failures and reused
IDs with different content abort the transaction. Post-commit cache invalidation
does not make note content an execution authorization.

## Integration function reference

| Owner and function | Verified feature responsibility |
| --- | --- |
| ability_plugins::automation_contract | Accept the legacy native package or its exact Notes-tool/skill extension; keep native identity validation strict. |
| agent_loop/run::execute_run_inner | Apply the permanent chat context ceiling, load the review skill and contribute requester-specific policy only for the current model call. |
| tools/dispatch::call_raw_inner | Dispatch Notes through the native adapter after existing tool authorization. |
| tools::is_read / native_schemas | Classify the bounded read and register both native tool schemas. |
| api/auth::auth | Apply the existing chat-page permission boundary to Main Chat and Notes routes. |
| api/chat::events / opening_main_owner | Refresh the private widget without transcript messages or revealing Notes revisions to shared observers. |
| api/user::router | Register the account-scoped settings, contribution and proposal-decision endpoints. |
| app::policy_default | Give Notes read the existing read default and Notes write the independent approval default. |
| modules::tool_call | Restrict note-bound schedules to Main Chat and stamp current host-derived intent and destination. |
| modules::binding_valid / admit | Recheck enabled state and current schedule intent before admission or further tool effects. |
| modules::package_service | Retain wake generations received during an in-flight reducer; same-second writes are not lost. |
| modules::tick_package | Bootstrap one fixed review subscription and supply up to 128 ordered changes after its durable cursor. |
| storage/session::public_session | Expose role and deletion capability independently of the conversation title. |
| storage/session::lifecycle_session / delete_session | Reject archive and delete of the permanent Main Chat. |
| storage/session::prepare_session_document | Preserve the immutable role across partial checkpoint and compaction writes. |
| storage/module_records::module_events | Resolve committed Notes notification versions back to their bounded change metadata. |
| storage/notifications::stage_notification | Stage the recognized Notes update kind in the caller's transaction. |
| automation/service/engine::dispatch / reduce / tick | Validate reducer context; bootstrap fixed identity; consume Notes versions and queue bounded deduplicated review occurrences under current settings. |

The integration modules also retain their pre-existing unrelated responsibilities.
The ordinary storage/module declarations wire the feature into the existing crate;
no additional runtime configuration or execution authority comes from a declaration.

## UI ownership

Identity's `renderMainChat` owns account preferences and exact uncertain-write
retries. The Notes element owns its private SSE connection, edit revision fences,
lossless untouched fields, proposal controls and teardown. The panel mounts it in
the measured header extension; embed disables it because embed authority is
session-scoped. The dropdown and Sessions page guard deletion independently of
visibility. Backend archive and delete refusals remain authoritative protections.

Automation management recognizes fixed review IDs and note-managed action IDs.
It retains Pause/Resume/History, hides generic Edit/Run now for managed intent,
and prevents fixed-subscription recycle/cancel/delete. Change intent or requested
timing in Main Notes. Individual tool policies remain on Abilities.

## Session priority and the wavy avatar ring

Main Chat leads pins in both session lists, using strict `main_chat === true`
metadata. Rename and pin state do not change its identity; an ordinary chat named
Main Chat remains ordinary. No engine or authorization behavior changed.

The server's session list (`GET /api/v3/sessions`, `crates/modules/chat/host/api/sessions.rs`)
orders the same way: Main Chat, pins, then the most recently active. It leaves out sub-agent
sessions (rows with a `parent_session_id`; their parent chat's Chat options Sessions row opens
them) and returns every other row, or one page with `limit` (1–100) and `offset` plus `next_offset` (null on the last page), and
`agent` narrows it to one agent's sessions. Agent access is decided once per agent, not per row.
The plain session facts (`session_index`) choose which session records are decrypted, so archived
and deleted records are skipped, and each row's run status and message check are one statement
for the whole list. The chat's session shelf asks for 40 rows at a time and the next 40 only when
scrolled near the end; it keeps each filter's first page for the page load and draws it at once
on the next open while a fresh one loads (`web/chat/session/shelf-pages.js`).

| Owner | Contract |
| --- | --- |
| session-dropdown/list.js::label | Synchronizes the selected trigger's Main Chat wavy class versus ordinary pinned-circle class. Clears stale classes on selection changes; existing visibility/deletion guards remain. |
| session-dropdown/list.js::render | Stable-partitions visible active rows, putting Main Chat first and retaining other supplied ordering and search snippet/session associations. Does not inject nonmatching results or reorder archived rows. Main Chat's wavy class takes precedence over its pin. |
| sessions/js/adapter.js::compareSessionsByPinnedOrder | Main Chat, pins, descending last_active_at, then stable ID tie-breaks. Archived-origin rows receive neither role nor pin priority. Inputs are not mutated. |
| sessions/js/sessions-page.js::_applySort | Sorts a copy using the adapter for default recent order. Explicit column sorts retain Main Chat/pin priority, existing pinned sort_order and column handling within groups. |
| sessions/js/sessions-page.js::_renderTitleCell | Chooses the wavy Main Chat class or existing pinned halo; retains escaped labels, avatar slots and family disclosure controls. |
| chat/session-avatar/session-avatar.css | The one stylesheet for session avatar rings, loaded by the session shelf (shelf.js), the chat header (session-title.js) and the Sessions page (@import in sessions.css). It also holds the pinned halo (.sess-title-agent-warning: round, orange box-shadow). The static SVG mask on .session-row-agent-main::after draws a wavy ring at inset -3px, using --warning with yellow fallback. No animation; pointer-events:none keeps actions unobstructed and the avatar slot unchanged. |

Config: the dropdown's former avatar/ring visibility settings
(`session-dropdown.json` -> `trigger.agent_icon`, `menu.agent_icons`) were retired
with that file; no config/web/chat file sets them. Sessions column sorting is an
existing browser-local preference. Priority and wave geometry have no new JSON
settings. Ring color/amplitude are potential future preferences, not implemented
configuration.

Fixtures cover rename versus same-named ordinary chats, pinned/unpinned Main Chat,
selection changes, existing pinned circles, dark/light and desktop/mobile dropdowns,
and Sessions recent/title sorts. Fixture refresh preserves the tested selection.
Release `f5eb894e-ffa0-46c1-a6da-c1449b0b5a9a`, commit
`a8068ca9a65161b32bd548b8483d57249793e2e1`, passed 22 frontend files.
Nine frozen/promoted files and all six served JS/CSS assets matched; readiness
returned 200 and API/loop IDs/images/PIDs were retained. Superseded attempt
`b6b8b8b2-4829-4907-8f3a-43ea38438e26` failed before publication on two
fixture-selection assertions. No live interactive authenticated journey is claimed.
Receipts: `build-jobs/checks/main-chat-list-priority-final-20261019/acceptance/`.

## Release evidence and maintenance

Originating chat: 01a1357b-0ff4-7201-99ba-c1aaffdbbab9. The backend release is
446bf9c3-5b10-42af-b516-e8b38ad4a9b9 (commit f973f745); Identity is
da1f5864-539c-46c3-8e73-df56b73c0c1f (277f9405); Notes UI is
77a53f63-1eb3-40c5-b8c0-1a6c9a93e44d (df36c17a); session protections are
e3ee88a7-2754-4d30-969d-db1edbe406c6 (0ba5edb3); final Automation UI is
456e5ed4-f5c4-45a7-be5a-4e0551ef5ec4 (9441c786).

Backend acceptance passed 859 tests with five ignored, four focused Main Notes
tests and default/live compile profiles. Separate frontend fixtures covered
responsive layout, exact retries, proposal rendering, lossless timing, revocation,
renamed session protections and teardown. Live served bytes and healthy retained
API/loop identities were checked. Interactive live-browser/model/restart journeys
under an allowed Automation tier remain separate from those fixture results.

Release-bound maintenance receipts and remaining-work records live under
`build-jobs/checks/main-chat-maintenance-20261018/`. A scan does not certify a human
review. Final maintenance status must come from the current source/index bindings
and named review records, not this prose. The maintained execution tour is the
control project's local docs/code-tour.md; do not update the historical server copy.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
