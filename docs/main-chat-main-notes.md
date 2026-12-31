---
status: spec
summary: Main chat / main notes settings, ability-off behavior, one per user per agent
covers: crates/store-host/src/main_notes.rs, crates/modules/chat/host/main_chat.rs, crates/modules/extensions/host/modules.rs, abilities/Core/main_notes/*, config/configuration/prompts/main_chat.json, web/pages/agent/abilities/main-chat.js, web/chat/elements/main-notes/*, web/chat/session/details.js, web/chat/controls/details/details.js, web/pages/agent/artifacts/page.js
---

# Main Chat and Main Notes

Main Chat is the permanent private coordination conversation. Main Notes is a
user-scoped cross-session document stored independently of transcript compaction.
Both names are editable in the Main Chat section of the Main Notes ability page. The canonical session ID and protected
session metadata establish identity; a display name never does.

## One per user per agent (2026-12-11)

Every user with access to an agent has their own Main Chat and Main Notes with it: the owner,
members, and website widget visitors alike. The notes live in the agent's database under the
owner's original keys (`main_chat`, `main_chat_pending`, `main_notes_emitted`) for the owner and
under `main_chat:user:<user_id>` (and the matching journal and emitted keys) for everyone else
(`crates/store-host/src/main_notes.rs` `notes_keys`); each user's Main Chat session and transition receipts live
in that user's own database. The agent's settings (on/off, names, write mode, schedule approval and
guidance overrides) stay in the owner's state; every other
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
Off is a hard off for people too: GET `/api/v3/models/agents/{id}/main-notes` and
`/main-chat` answer only `{agent_id, can_manage, ability_enabled: false}` (no saved notes,
proposals, settings or skill text), POST writes, proposal decisions and manager topic
deletes answer 403 "Main Notes is off for this agent", and PUT `/main-chat` refuses
`settings.enabled: true`. Saved notes stay stored and return when the ability is on. The
same ability check (`main_notes_ability_on` in `crates/store-host/src/main_notes.rs`) gates
the internal schedule approval and model binding fences; Main Notes schedule target checks
require the ability, enabled Main Chat and the current Main Chat session.
The Main Notes element (`web/chat/elements/main-notes/index.js`) clears its content and
hides itself with `shown()` false when `ability_enabled` is false, without an error
message, so the Chat options row and standalone button disappear; the Artifacts page's Main Notes
card shows only "Off for this agent. Saved notes are kept and return when it is on again." instead of the editor.

GET/PUT `/api/v3/models/agents/{id}/main-chat` reads or changes `settings` (`enabled`,
`chat_name`, `notes_name`, `write_mode`, `schedule_approval`) and `skill_overrides`.
A GET while the ability is on adds `ability_enabled: true`; while off it returns only the
small status object above. PUT refuses `enabled: true` while the ability is off.
Defaults are false, Main Chat, Main Notes (names from `main_chat.json`), automatic and
tool (`Settings` in `crates/modules/chat/src/main_chat.rs`). Names are bounded to 200
bytes; `write_mode` is every_write, new_topics or automatic; `schedule_approval` is
tool, each, recurring or free. There is no clearing action.
Disabling retains the session and document; ordinary Compact remains available.

The state is stored in the agent database under the document key `main_chat`, or
`main_chat:user:<user_id>` for users other than the owner
(`crates/store-host/src/main_notes.rs`), not in a JSON config file.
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

`main_chat_change` in `crates/store-host/src/main_notes.rs` reserves the SQLite writer before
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
page. `main_notes_write` uses the same durable approval pipeline. Both tool handlers
(`tool_store`) also require `ability_on`, so a run started before the toggle cannot use
them while off. Shared-chat membership alone does not grant access to someone else's
private Notes.

## Review and scheduling

Approved committed changes advance a Notes version and transactionally emit
`main_notes.updated`. Pending proposals do not advance that version. The fixed
`main-notes-review` subscription bootstraps through `crates/modules/extensions/host/modules.rs::tick_package`
only while the Main Notes ability is on, Main Chat is enabled and the schedule is permitted;
`tick_package` leaves ability-off agents out of the tick inputs, and `admit` and the Main Chat
schedule binding check in `tool_call` also require `ability_on`. It persists across restarts
without duplicate IDs.
The Automation reducer consumes changes with a durable cursor and deduplicated
version occurrence IDs. New evidence or intent still wakes review; Main Chat's
progress-only writes remain observable without triggering a review loop.

The review guidance is `main_chat_prompt` in
`config/configuration/prompts/main_chat.json`. It chooses
an already authorized action, a permitted schedule/reminder, an input/approval
request, or waiting. Main Chat owns note-bound scheduling. The host verifies its
stable ID, destination and current intent again before admission. A retimed or
terminal entry cannot reuse an obsolete schedule. Time-based work wakes through
the existing Automation scheduler; update events alone cannot wake a due action.

Installation or a Notes approval is not a tier override.

## Backend function reference

These contracts supplement the source's transaction, privacy and wake-boundary
comments. They describe implementation responsibilities rather than new authority.

| Function in crates/modules/chat/src/main_chat.rs | Purpose and boundary |
| --- | --- |
| Settings::default / validate | Create opt-in defaults; reject invalid names, write modes and schedule approvals. |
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
| owns | Identify the native Notes tools; grants no tool permission. |

| Function in crates/modules/chat/host/main_chat.rs | Purpose and boundary |
| --- | --- |
| ability_on | Delegates to the store's `main_notes_ability_on`; gates routes, tools, context, guidance and automation. |
| error | Map state/revision errors to the existing HTTP conflict response. |
| read_api | Project private state with the canonical session's current name and review status. |
| configure_api | Initialize once or rename with aggregate and session metadata fences; refuses enabling while the ability is off; disabling retains identity. |
| write_api | Commit an authenticated human contribution without executing its action. |
| decide_api | Decide the exact pending proposal, rejecting stale topic revisions. |
| tool_state / tool_contribute | Read the caller's notes and submit policy-gated agent contributions for the Notes tools in `abilities/Core/main_notes/tools/`, whose `*.tool.json` files hold the schemas; both require the ability on. |
| contribution (test helper) | Build a small actionable fixture with an explicit source reference. |
| storage_receipts_isolation_events_and_restart (test) | Exercise encrypted durability, exact retries, isolation, events and store reopening. |

The tests `modes_scope_merge_and_self_loop` (approval scopes, duplicate merging and
progress-only wake suppression) and `new_evidence_from_main_requires_review_but_progress_does_not`
(new evidence versus quiet coordinator progress) are in `crates/modules/chat/src/tests.rs`.

In `crates/store-host/src/main_notes.rs`, `main_chat_state` loads the encrypted aggregate
or returns an initial value without writing. `main_chat_change` acquires the writer
reservation before reading, validates request fingerprints/revisions and commits
notes, initialization/rename documents and notifications atomically. Its receipt
retry returns the original result; stale revisions, capacity failures and reused
IDs with different content abort the transaction. Post-commit cache invalidation
does not make note content an execution authorization.

## Integration function reference

| Owner and function | Verified feature responsibility |
| --- | --- |
| `crates/modules/abilities/src/package.rs` automation_contract | Accept the legacy native package or its exact Notes-tool/skill extension; keep native identity validation strict. |
| `crates/modules/engine/src/context/assets.rs` (`main_guidance`) | Add the Main Notes guidance for the current model call. |
| `crates/modules/engine/src/tools/dispatch.rs` call_inner | Dispatch Notes through the native adapter after existing tool authorization. |
| `crates/modules/abilities/catalog/src/lib.rs` is_read, `schemas.rs` native_schemas | Classify the bounded read and register both native tool schemas. |
| `src/api/auth.rs` auth | Apply the existing chat-page permission boundary to Main Chat and Notes routes. |
| `src/api/chat.rs` events / opening_main_owner | Refresh the private widget without transcript messages or revealing Notes revisions to anybody but its owner. |
| `src/api/user.rs` router | Register the agent's Main Chat settings, open, contribution and proposal-decision endpoints. |
| tool.json `default_policy` | `main_notes_read`: operator allow, member and visitor require approval; `main_notes_write`: operator allow. |
| `crates/modules/extensions/host/modules.rs` tool_call | Require the Main Notes ability, enabled Main Chat and this session for note-bound schedules; stamp current host-derived intent and destination. |
| same file, binding_valid / admit | Recheck the ability, enabled state and current schedule intent before admission or further tool effects. |
| same file, package_service | Retain wake generations received during an in-flight reducer; same-second writes are not lost. |
| same file, tick_package | Bootstrap one fixed review subscription and supply up to 128 ordered changes after its durable cursor; leave ability-off agents out of the inputs. |
| `crates/modules/chat/src/session.rs` public_session | Expose role and deletion capability independently of the conversation title. |
| `crates/store-host/src/session.rs` lifecycle_session / delete_session | Reject archive and delete of the permanent Main Chat. |
| `crates/modules/chat/src/session.rs` prepare_session_document | Preserve the immutable role across partial checkpoint and compaction writes. |
| `crates/store-host/src/module_records.rs` module_events | Resolve committed Notes notification versions back to their bounded change metadata. |
| `crates/host-core/src/notifications.rs` stage_notification | Stage the `main_notes.updated` kind in the caller's transaction. |
| `abilities/Core/automation/service/engine.rs` dispatch / reduce / tick | Validate reducer context; bootstrap fixed identity; consume Notes versions and queue bounded deduplicated review occurrences under current settings. |

The integration modules also retain their pre-existing unrelated responsibilities.
The ordinary storage/module declarations wire the feature into the existing crate;
no additional runtime configuration or execution authority comes from a declaration.

## UI ownership

`renderMainChat` (`web/pages/agent/abilities/main-chat.js`, on the Main Notes ability
page) owns the agent's Main Chat settings and exact uncertain-write retries. The Notes element owns its private SSE connection, edit revision fences,
lossless untouched fields, proposal controls and teardown; it hides itself when GET returns
`ability_enabled: false`. The session details panel (`web/chat/session/details.js`) mounts it
and hides the Chat options row; the Artifacts page
(`web/pages/agent/artifacts/page.js`) shows the Main Notes card: while the ability is off only the line "Off for this agent. Saved notes are
kept and return when it is on again.", and when it is on the notes drawn into the card. The session menu (`web/components/session-menu/session-menu.js`) and the
Sessions page adapter (`web/pages/sessions/js/adapter.js`) guard archive and deletion
independently of visibility. Backend archive and delete refusals remain authoritative protections.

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
for the whole list. In list mode the chat's session shelf asks for 40 rows at a time and the next 40 only when
scrolled near the end; it keeps each filter's first page for the page load and draws it at once
on the next open while a fresh one loads (`web/chat/session/shelf-pages.js`). Section mode is
the default and is described in `docs/session-sections.md`: six fixed status sections, a saved
mode and open-section state, Main Chats above them, Settle and Archive marks, and the server's
`settled` field.

| Owner | Contract |
| --- | --- |
| web/chat/session/shelf.js and web/chat/controls/session-title/session-title.js | Use the wavy `session-row-agent-main` class for `main_chat === true`, else the pinned `sess-title-agent-warning` halo; the server supplies Main-Chat-first order. |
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

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
