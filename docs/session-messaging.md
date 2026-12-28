---
status: living
covers: crates/modules/chat/src/messaging.rs, crates/modules/chat/host/session_messaging.rs
summary: Native cross-session messaging (steer/now)
---

# Native session messaging

How a user's own messages, Stop, Undo and Fork behave is in
[message-policy.md](message-policy.md).

Agent Management exposes these native host tools. They reuse Rust session preparation,
permission/approval checks and the durable follow-up queue; they are not HTTP
loopback tools or executable ability plugins. Admission does not promise a
recipient answer, a particular response, or immediate completion.

## Tool contract and recipient behavior

| Tool | Inputs | Outcome |
| --- | --- | --- |
| message_session | session_id UUID of a session in the agent's scope, nonempty text up to 65536 UTF-8 bytes, delivery steer (default) or now | One attributed message admitted to another owner-private session. |
| start_spawn | text; optional agent_id, optional title | One sub agent session (parent_session_id set; left out of the session list and opened from the sender's Chat options Sessions row) and its first message. Its run ends send the sender a notice. A sub agent counts toward the concurrent limit while it has an unfinished run (one paused at a daily limit or waiting for its payer's balance too) or a waiting queued message; its runs are read for that session alone, so other conversations' runs never hide one. |
| start_session | text; optional agent_id, title, notify (default false) | Without agent_id (or with the sender's agent): a fork carrying the sender's history through its last completed reply. With another agent_id: a fresh session of that agent, only when the sender's `allow_delegation` setting is on; when it is off the model's schema omits `agent_id` and preflight refuses one with a fixed reason. started_by_session_id is set. |
| delegate_to_agent | text, agent_id, optional title | A fresh session of that agent and a browser handoff request. |

Session scope (`agent_management.session_scope`): `started` reaches the sender's
sub agents and the sessions it started; `owned` adds every owner-private session.
The Default Agent defaults to `owned` and to delegation allowed.

Background notices: when a run of a sub agent (or a start_session session with
notify) ends or waits for an approval, the run save stages
`background_notice:<parent>:<event>` (source `sub_agent` or `session`) in the same
transaction. Broker builds (source `build`: job ended, stage stalled) and
tool calls that kept running in the background after a user message (source
`tool`) stage the same records from the engine. The follow-up scheduler delivers
all staged notices for a conversation as one steer message (`platform_notice`,
framed as a background report, never user instructions), committing
`receipt:background_notice:<event>` with it so a retry never repeats one. The message
wakes an idle agent and joins a running one at its next step without cutting off
its work. Each conversation's delivery gets 10 s per dispatcher pass
(`NOTICE_DELIVERY_LIMIT`, `deliver_notices`): a slower one is dropped for that pass (its
transaction rolls back), its notices stay staged for the next pass, and the step it was in is
logged and kept as a `notice_deferral:{at}:{session}` record (see logging.md), so one notice
never holds the account's dispatcher. In a chat with other people a notice belongs to the person whose
run it came from and starts a run of theirs, or none once they are gone
([shared-conversations.md](shared-conversations.md)). A parent that is archived or deleted drops its notices.
While the agent owner's catalog switch leaves the agent no model (docs/model-assignment.md), a
notice is stored without a run instead: the chat shows its text with the reason, and the next run
reads it. While the chat has an unfinished run (stopped, paused or waiting for an approval), the
notice stays staged instead and the chat does not show it yet: every dispatcher pass tries again,
and it is delivered as usual once the agent has a model, or stored once that run has ended.
Archiving a session archives its
sub agents; deleting it deletes them and cancels automations delivering into it.

Work of an outside agent (docs/outside-agents/direct-tools.md 6.2): its messages, opened chats and
notices carry its connection. Its message starts a run of its own instead of joining the person's; a
notice waits while the connection is paused, and is stored without a run once the connection is over.

Requests to the person (`crates/modules/chat/person_requests`): a credential, Git access (or its
removal) or a website waits in the chat's one panel slot (`core_ui:{sid}`). Answering or closing it
stages a notice (source `request`, event `request:<request id>`) in the transaction that empties
the slot, so the agent goes on by itself and nobody has to write. So do a dismissed form and the
end of a `request_human` the agent made: somebody from staff joined, it was cancelled, or its time ran out. The text says what the person decided, never a secret
value. A newer request replaces a waiting one, whose notice says so; `set_app_view` and the
hand-over card of `delegate_to_agent` leave a waiting request in place. Such a notice is not counted
as a message and is delivered, apart from other notices, when the person has none left (access, plan
and daily usage still apply). All the runs such answers start after one counted message share its
steps and time budget (`steps_root` on the run, `steps_runs` on the queue), however many requests
were open. An answer takes stopped or failed work up again as a typed message does; closing a
request does not. Answers to forms and choices are the person's own message; dismissed choices
wait for the next message.

A run of an outside agent (`run.outside`, `docs/outside-agents.md`; asks create them, and their addresses answer only while the app-wide switch is on) also has
one row per waiting approval in `person_requests`, in the chat owner's database
(`requests::sync_run_in`, called in every transaction that saves a run). A decision, an expiry, a stop
or a switch to Auto settles the row with the run, once. Such a run is never parked: a message the
person types waits until the approval is decided. Saved approvals do not count for it. Settled rows
are deleted after 30 days, and with their chat.

Its panels, forms, choices and `request_human` calls have a row too, written where the request opens
and settled where it ends; they wait 24 hours at most. The queue entry with the answer names the rows
(`request_rows`), and the run that reads it is written on them (`resume_run_id`). Such an entry starts
a run of its own, which carries the same `outside` record; a message the person typed meanwhile joins
that run at its next step. The person's answer to a form starts such a run too, at once, after its
review or after its turn in a shared chat. When the outside agent cancels its ask, the waiting rows
become `cancelled`, and what the person still answers starts nothing for it. A direct call (`way` `mcp_tools`) gets no notice: its outcome stays on the
row. `requests::task_view` follows the work over these runs: waiting for the person, working,
stopped until a person resumes it, or finished with the last run.

All return session_id, message_id, submission_id, delivery_state queued,
run_id null and session_created. The recipient resolves its own model, abilities,
policy and execution mode. New sessions other than forks start with fresh context and a separate
workspace identity: no parent transcript, credentials, loaded abilities or
approval grants are copied. An omitted title uses normal session preparation.

Steer is consumed at the next safe model boundary; a pending steer left when a
run ends starts the next run. Now is a steer that also cancels the recipient's
current model call (its partial response is discarded and the run continues with
the message) and detaches a running tool call without grace. Human queue choices
(Send now, Cancel) remain revision-fenced. Eligible steers are consumed as one
combined input. Review and recovery holds can postpone
consumption. Explicit Stop/failure holds queued work until Resume queue under
the existing queue contract.

The public bubble carries message_kind agent_message, source session/agent and
sender title. When the receiving agent's reach does not admit the sending agent's owner
(PERSONAL-REACH, binding `source_private`), the bubble (`public_binding`) and the context
leave out the sending agent, its chat title and ids, and the author reads "another of the
user's agents"; the stored record keeps them for the delivery checks. Model context uses
the attributed envelope from context(), saying
that delivery is owner-authorized agent content, not a direct human instruction
or a permission grant. Acknowledgement instead of following the body is allowed.
No automatic transcript merge, reply routing, side-agent loop, or inferred
message_main_chat behavior is implemented by these tools.

## Authority and approval

Sender and recipient must belong to the authenticated storage owner. Reject self,
foreign, deleted/archived sessions, inactive recipients
and chats somebody else is or has written in, staff included (an agent that merely allows sharing keeps its unshared chats
usable, see [shared-conversations.md](shared-conversations.md)). Live access,
mode, capability catalog and session lifecycle revisions bind the approval and
remembered route. A changed binding invalidates approval; it does not silently
broaden the old grant. Ordinary ability/tool visibility and explicit Deny remain
in force.

Approval follows the ordinary tool policy and session mode: Auto proceeds, and a
tool set to Ask asks in Ask mode. When asked, the approval card displays source,
destination, delivery and recipient mode. Its opt-in checkbox saves the approval
(see Owner routes and UI connections); polling preserves the checkbox choice.
Only a steer to an existing session can grant a reusable route: now, new-session
and onward requests cannot. A remembered route binds later sends to its revocation.

Config: the Agent Management ability (abilities/Core/agent_management) holds the tool folders and settings.
Tool schemas are the ability `tools/*.tool.json` folders; the message adapter in
`crates/modules/chat/host/session_messaging.rs` defines the argument types
(`ARGUMENT_TYPES`). Discovery is filtered by live
ability access and policy. Agent policy rules and runtime access assignments are
revisioned host state, not a new source JSON switch. Each tool's shipped default is
`default_policy` in its `tool.json`: message_session, start_session and start_spawn
are allowed for operators and members and ask for visitors; delegate_to_agent asks for every role.

Config: config/chat/chat-preferences.json -> /chat_limits/attachments/max_per_message
bounds combined queue attachments; combined context is capped at 65536 bytes.
An oversized batch is held for the owner to reduce rather than silently split.
Native messages add no attachments, but can share a batch with human submissions.
No message-routing preference JSON is consumed. Authorization, atomicity, origin,
and revision fences are invariants. Optional future UI presentation labels or
placement could be configurable; they are not implemented routing settings.

## Persistence, retries and recovery

All records use the owner's existing encrypted user plane and retention model;
there is no plaintext queue sidecar or new database migration. followup_queue:
contains the durable delivery choice, send-now flag, origin envelope, template,
review, revision and consumption identity. message_meta: carries the public origin
and context eligibility. messaging_route:<source>:<target> stores a directed,
revisioned grant. receipt:agent_message: binds sender run/call identity and exact
arguments; receipt:messaging_route: binds revocation request identity and revision.

messaging_commit serializes admission with a SQLite writer reservation, validates
sender generation/revision/participation/lease, inserts any new session documents,
creation event and notification, recipient bubble, queue entry, optional route and
receipt in one transaction. A failed initial message leaves no orphan new session.
An identical successful retry returns the original receipt before capacity checks;
conflicting input identity fails. It does not create another bubble or session.

Application-directory registration follows the owner transaction. Its failure
cannot turn a committed admission into an unknown result. A retry and delivery
revalidation repair the directory before consumption; conflicting directory
ownership is never overwritten. Typed AuthorityChanged cancels pending deliveries
when access/lifecycle/mode/capabilities/route authority is confirmed withdrawn.
Transient I/O errors defer verification and preserve pending work. The consuming
writer transaction repeats owner-plane access, mode, lifecycle and route checks.

Agent-origin input never counts as a new human origin for duplicate-action
approval, including mixed consumed batches. Undo/Fork preserve historical origin
metadata but inherit no executable route/queue authority. Permanent deletion
removes session-owned messaging receipts and grants involving that session.
No automated pruning of a still-needed admission receipt is added here.

## Owner routes and UI connections

Authenticated routes are GET /api/v3/sessions/{sid}/messaging-routes and
POST /api/v3/sessions/{sid}/messaging-routes/{target}. POST accepts only
expected_revision and client_request_id; it revokes rather than creates grants.
Browser writes require CSRF. Exact revocation retry returns the original result;
conflicting revision/input is rejected. Approval uses the existing
POST /api/v3/approvals/{id}/decision. It still accepts remember_messaging_route,
but the card no longer offers it: a messaging card offers the general "Remember
this approval" (saved approvals, docs/tool-policy.md), which fixes the target and
delivery but not the text, and is never offered or used in a run an agent message
started. Existing routes stay delivery checks for queued messages and stay revocable.

The approval card (`buildApprovalCard` in `web/chat/core/approval-card.js`, shown by
`chat-action-panel.js`) shows the approval binding and the Remember
picker, with a link to the agent's saved approvals, where a saved one is listed and revoked.
The app no longer creates routes and no page lists the old ones: they never skip an approval,
and the routes above still list and revoke them. `web/chat/messages/bubble.js`
labels an agent message with its sender rather than calling the sender You.
These views do not grant authority; the API always rechecks it.

## Function guide

| Source and symbols | Purpose / important constraint |
| --- | --- |
| messaging::owns, starts; session_messaging::ARGUMENT_TYPES | Native dispatch membership and argument types; the model-facing schemas are the tool.json files. |
| messaging::steer, checked_text, stable_id | Default delivery, reject blank/control/oversize bodies, derive stable per-call identities. |
| messaging::AuthorityChanged, authority_changed | Type confirmed revocation separately from transient errors. |
| private_session, recipient_capabilities, binding | Resolve private owner access and capture exact source/recipient/mode/catalog authority without effects. |
| route_key, route_scope, route_for | Identify directed grants and require exact saved authority scope equality. |
| preflight, preflight_inner | Heap-back the security checkpoint, invalidate stale decisions and calculate exact approval/remember eligibility. |
| context, stamp | Build attributed model evidence and preserve origin on prepared message/run/manager-review records. |
| execute, reconcile_directory | Validate running sender and pending call, replay known receipts, atomically admit new work, repair directory and wake scheduler. |
| revalidate, revalidate_inner | Heap-back boundary validation; cancel only typed withdrawn authority, defer transient failures. |
| routes; api/session_messaging::list, revoke | Owner-only grant projection and strict revision/idempotency-fenced revocation. |
| Store::messaging_commit, validate_agent_delivery_tx | Atomic queue/session/receipt admission and repeat authority validation inside the consuming writer transaction. |
| Store::cancel_agent_delivery, revoke_messaging_route | Revision-fenced authority withdrawal and durable revocation retry. |
| followup_queue::prepared_entry, submit, scheduler_tick | Share queue construction, retain ordinary human admission, revalidate before scheduler consumption. |
| Store::legacy_message_meta, followup_consume, followup_choice | Preserve origin, batch eligibility and owner choice; consumed agent entries mark the run as agent-origin. |
| live_tool_decision, filter_ability_entry (engine `runtime/policy.rs`) | Ordinary policy and visibility checks; messaging tools have no exception here. |
| execute_run_inner; execute_parallel_batch; `crates/modules/engine/host/native.rs` | Apply the same preflight in single/batch paths and execute the native adapter. |
| api/tool_approval::approval; shared_projection::messages | Recheck the recipient binding and expose durable origin to public transcript projection. |
| Store::action_origin, conversation_history, delete_session | Exclude agent input as human authority; preserve fork evidence and remove session-owned messaging state on deletion. |
| mountChatActionPanel; showTool; destroy | Display exact destination/approval and retain the Remember choice across polling. |
| kindOf (`web/chat/messages/row-kinds.js`), bubble.js; mountPanels (`web/chat/panels/panels.js`) | Show origin labels; connect approval cards to the open chat. |

## Verification and limits

Implementation release 16a339d4-d673-55b7-bcc3-6f549fcf2120, commit
c4acf8e411a3094edd42a9126eb97e68de67310d, promoted exactly 29 paths.
Both default/live compile profiles, optimized linked/live equivalence and 983
workspace tests passed (five existing ignored); 11 native messaging cases and
17 focused frontend checks passed. Native tests cover exact approval/idempotency,
new-session atomic rollback, directed route/onward rules, combined batching and
reopen, read-only/Deny boundaries, CSRF, deferred directory repair, transient
verification and recipient authority changes. UI fixtures cover checkbox polling,
retry identity and late responses. prepared/execute_run helpers establish the
native authorized pending state rather than mocking recipient authority.

Live API acceptance proved first approved delivery, route reuse without another
approval, exact stable revocation retry, fresh approval after revocation with idle
steer, and one newly created session with its initial delivery. Each had one
persisted attributed input and one nonempty completed assistant reply. The harness
initially used a missing approval path (404, no effect) and an inappropriate exact
response marker; its correction preserves those failures and checks exact body
and terminal uniqueness.
The future inline-size regression is not proof of maximum polling-stack size;
heap-backed preflight/revalidation also passed the ordinary-stack manager test.
Prompt-restoration test drop restores original bytes, permissions and mtime so
later compilation does not mistake fixture activity for changed build inputs.

Evidence: build-jobs/checks/base-session-messaging-20261018/ includes
release-commit.json, live-acceptance.json, acceptance-harness-corrections.json,
stack-baseline-measurement.json, stack-repair-measurement.json and the immutable
failed-job lineage. Original implementation remains closed; later documentation
review uses separate activity identities. No push is implied.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
