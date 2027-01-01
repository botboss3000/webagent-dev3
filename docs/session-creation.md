---
status: contract
summary: Session-creation contract and status codes, including the optional callback
covers: crates/store-host/src/session.rs, crates/modules/chat/host/api/sessions.rs, crates/modules/chat/src/session.rs, crates/modules/chat/host-storage/src/shared_chat.rs, crates/modules/chat/host/api/outside_port.rs, config/chat/chat-preferences.json
---

# Session creation and retry recovery

POST /api/v3/sessions uses agent_id or shared_default when omitted. Reuse the
same client_request_id and exact body after interruption. A changed body under
that ID is HTTP 409. A new ID creates another session, except that an unnamed
creation (no title, no expected_conversation_privacy) returns the caller's newest
untouched chat for that agent while it has no message (user decision 2026-11-27:
for every caller; the former `reuse_draft` flag is no longer read). Tenant,
agent admission and session limits remain host checks; callers never choose the
storage owner.

The session limit counts chats that are not deleted, archived ones included, of agents the person can still
open. Chats of a removed agent, or of one that no longer admits them, are kept but don't count, because the
list doesn't show them; they count again once the agent is back (`within_reach` in
`crates/store-host/src/session.rs`). Hidden Designer chats never count.

A creation body may also carry a `callback` object (`url`, optional `expires_in`).
It is validated before any write: the caller must be an active administrator
identified by a person or messaging-bearer credential, callbacks must be enabled
with an exact hostname allowlist, and the address must be HTTPS on port 443
without embedded credentials or a fragment. A session created with a callback
never reuses an untouched draft, so the one-time secret is issued once for the
new session and a receipt replay never repeats it. The callback contract is in
docs/outbound-notifications.md.

## Chats an outside agent starts

The record of such a chat carries `outside_agent` (`name`, `way`, `connection_id`), written only
by the server when it creates the chat (`outside_agent_label` in
`crates/modules/chat/src/session.rs`); a creation body that names the field has no effect, and no
later write sets, changes or drops it. Readers get `name` and `way`, never the connection. The
chat is listed even while it has no message, and its row and the chat header show the name as a
chip, as plain text the app has not verified. The app creates such a chat when an outside agent starts
a conversation (`open_labelled` in `crates/modules/chat/host/api/outside_port.rs`); see
`docs/outside-agents.md`.

## Persistence and function connections

For a chat with a title, create_session first checks access to the agent and then the title. When that
access check fails with an error the request is refused, also a repeated one that already has a receipt.
It then locks the host gate and checks the owner-scoped receipt.
prepare_session/prepare_session_id validate agent access, title, limits and
the initial execution mode. Store::atomic_docs_event/atomic_admission
commit session, session-mode, request receipt and session_created event together
in the owner's encrypted user plane. Store::register_shared_session then projects
the immutable owner/agent into the application directory. These are separate
commits across distinct authorities, not one cross-database transaction.

finish_session_creation runs after new creation and every valid receipt replay.
It uses the saved session/agent IDs and authenticated store owner. Registration
inserts idempotently and shared_directory verifies correspondence; conflicting
owner/agent rows are never overwritten. Recovery returns the same session and
original creation time/title without another creation event. Shared-chat resolve
and API user wrappers still separate actor from storage owner and enforce access.

| Outcome | API behavior |
| --- | --- |
| Registration complete, including identical replay | HTTP 200 with the same saved result. |
| Request body changed under existing ID | HTTP 409 before finalization. |
| SQLite busy/locked registration | One retry after 20 ms; each operation retains its SQLite timeout. |
| Registration still fails after owner commit | HTTP 503 explains that the session is saved and requires the same client_request_id. |
| Conflicting directory ownership | Rejected without rewriting ownership or falsely reporting success. |

Warnings contain only the fixed operation and sqlite_busy/sqlite_database/storage
classification, never SQL text or session content; the content-free backend-error
counter advances. The finalization rule is an invariant, not a configurable bypass.
Named/default modes remain agent-owned settings. The records written here hold the
owner's choices; someone who joins later starts from the agent's default mode and keeps their own
([shared-conversations.md](shared-conversations.md)).
Config: config/chat/chat-preferences.json -> /chat_common/execution_mode/default_mode and
/chat_common/execution_mode/confirm_auto_mode affect initial mode/confirmation;
they never authorize ownership changes. A new chat's mode is, in order: the agent's own chat
setting (its `chat` overlay's `default_mode`), a default explicitly saved on the agent's Modes and
Models page (`default_execution_mode_saved`, or any stored default other than the fallback `ask`), the
app-wide `default_mode` above, then the agent's stored default (`new_chat_mode` in
`crates/modules/chat/host/agent_config.rs`). People without the Mode control are held to the same
mode. The Default mode menu of the Chat modes card on Modes and Models starts with "App-wide default
(<mode>)" while the agent has made no choice; choosing it again saves an empty default, which clears
the mark and stores `ask`. Its hint is always "New chats start in this mode."; while the agent's own
chat Default mode names a mode, that one comes first and the menu shows it. Recovery resets no Identity or connection.
Persistence and authority remain host-owned; no supporting pure planner changed,
so this fix adds no engine service, logical ID or history migration.

## Evidence and limits

The original HTTP 500 at 2026-10-19T14:11:03.415610Z occurred after the owner commit:
replay returned original session f3eaa303-1a03-41f9-8642-c4b82152a508, created_at
1792419063. The precise database error was not retained. Do not claim corrupt
agent settings or a proven lock cause. Fresh creation later passed both normally
and during context-component withdrawal.

Release 59ae0ffd-20b9-4adf-b870-5171d7d773ee, commit
ee812b6f6c8935bee1ccd750e73fc5ceb6993b18, changes only src/api/sessions.rs.
It passed 989 workspace tests, zero failures, five existing ignored tests, both
compile profiles and optimized linked/live checks. Failure injection verifies
repair after the owner commit, one session/event and preserved conflicting
directory authority. Evidence in build-jobs/checks/shared-default-session-create-20261019/:
investigation.json; focused-current.json; test-proof.json; live-acceptance.json;
release-commit.json; closure.json. Live acceptance covers original-request recovery,
implicit/explicit agent selection, identical/conflicting replay, creation during
withdrawal and unchanged Identity. Implementation is closed with zero claims.

Only provenance-bound empty test sessions were recycled; the original failed
fixture and other conversations remain. A cleanup helper initially selected an
Identity GET record as a session ID and stopped before modifying that record.
cleanup-correction.json records filtering by operation; accepted-before-cleanup.json
separates acceptance from cleanup. That correction changed no application source.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
