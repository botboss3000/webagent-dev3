---
status: living
summary: Record ownership, workflow checks, storage
covers: crates/modules/storage/src/pool.rs, crates/modules/storage/src/agent_stop.rs, crates/modules/models/src/agent_rosters.rs, crates/modules/agents/src/service.rs, crates/store-host/src/session.rs, crates/store-host/src/followup_queue.rs, crates/store-host/src/actions_ledger.rs, crates/store-host/src/participation.rs, src/tool_execution.rs, crates/modules/chat/host/session_naming/config.rs, config/configuration/prompts/session_naming.json, config/context/tool-output-retention.json
---

# V3 workflow and storage decision (Phase 0)

Status: accepted for the in-process v3 foundation. Scope: the current administrator
and agent, with ownership rules that remain valid when more users and agents arrive.
This document defines contracts; it does not claim v2 feature parity.

## Tenant model-role records

<!-- TENANT-MODEL-OWNERSHIP: each agent stores its own roster; each owner stores their own models. -->
Each agent's own database holds its model roster under
`agent:<agent id>:model_roster`, sealed with the agent's key. The record
(`AgentModels` in `crates/modules/models/src/selection.rs`) binds the directory
owner, the roster and the role appointments with ordered backups (`ModelRole`).
It holds references only: the models and connections are in the owner's own
model database (`docs/model-assignment.md`). Connection and entry owners alone
change sharing grants and credentials. API projections hide private tenant
records and preserve hidden records during a save.

Encrypted membership records add `agent_administrator`, limited to agent/model
administration. Owner, member, caller (visitor), and revoked keep their existing
tool-policy meaning. Membership writes check actor authority, target account,
directory ownership, and expected revision in one application transaction,
then rotate account access generation and stop affected work. Initial owner
creation advances the access revision but preserves sign-in generation; it grants
new ownership and must allow the same authenticated creator to configure models.

Each agent's roster lists its models, its role appointments (the Standard role
is shown as Text), an optional text model per execution mode (`mode_models`,
falling back to Text) and, per model, an ordered list of aliases: other roster models a call falls back to under the
model backup policy (`config/chat/model-backup.json`, with a per-agent
overlay; the whole recovery behaviour is in `docs/recovery-policy.md`). An explicit empty role map stays empty. User-owned run documents pin
the chat plan and the independent Compaction and Run status plans, each with its own failover cursor. Role changes
affect new runs, while live revocation and account ceilings still stop dispatch.
No session database inspection or alternate state access path is introduced.


## Agent ability authority and migration

Application access-policy tiers hold no ability or tool grants. Each ability
manifest's `owner_tier` lists the lowest tiers whose owners' agents may have it (every
tier ranked above a listed one has it too); the
agent owner's tier decides, and Administrator abilities also need an
administrator caller (see `docs/drop-in-abilities.md`).

Agent metadata owns `capability_levels` (aggregate revision and keyed records)
and the base `ability_permissions` / `tool_permissions`. A membership in the
application plane references `capability_level_id`. Legacy memberships project
owner/delegated administrator to administrator, member to member, caller to
visitor. Built-in and custom levels start with no saved grants: an ability's
availability comes from its manifest `default_policy` for the level's built-in
role unless the level saves an `ability_exposure` choice (capped by the levels
above it), and missing tool settings inherit tool defaults and existing ceilings.
Level names never confer administrative authority.

One live Rust access snapshot meets installation tool policy, account tier,
agent base policy and membership capability level before discovery, guidance,
schemas, approval and dispatch. Visibility cannot grant execution. Revisions
and resolved grants enter the context fingerprint; edits stop affected runs,
and recovery still rechecks live policy. Capability-level and base-policy CAS
updates commit encrypted agent-owned audit receipts with metadata in the agent
file. Membership assignment and its audit commit in the application file and
rotate the target account generation. No session database migration is used.

Agent owners, delegated administrators and explicit installation oversight use
tenant-scoped ability APIs after resolving directory authority. Nonmanagers
receive a sanitized effective view, without private policy maps or roster.
Prompt settings use the same authority. Installation tier edits remain separate.
Capability levels cannot be deleted while memberships may reference them.

| New record family | Owner/location | Migration/lifecycle |
| --- | --- | --- |
| Tier ability-ID grants | Installation access-policy configuration | Legacy field omission projects only ready adapters; CAS saves persist |
| Capability levels, base policies, encrypted ability audit receipts | Selected agent metadata and docs in agent data file | Defaults project on read; atomic revisioned writes persist |
| Membership capability-level reference | Application membership record | Legacy authority-based default; revisioned assignment invalidates sign-in |

## Fixed execution boundary

Moved to its own page: [Fixed execution boundary](workflow-foundation/fixed-execution-boundary.md).

## Manager message admission

The independent V3 incoming-message gate stores submissions as visible user chat
before admission to the working agent. Agent metadata owns
manager_incoming_message enablement and criteria beneath the Identity revision. User-owned
manager_review: documents retain submissions, pinned criteria/model plans and
generation-fenced verdicts; manager_pending: documents are temporary per-session
queue pointers. Acceptance alone atomically adds the user interaction and agent
run. Rejected and errored submissions never enter model history. See manager.md.

## Authoritative record map

Moved to its own page: [Authoritative record map](workflow-foundation/authoritative-record-map.md).

## Conversation history operations

Moved to its own page: [Conversation history operations](workflow-foundation/conversation-history-operations.md).

## Migration and rollback contract

Moved to its own page: [Migration and rollback contract](workflow-foundation/migration-and-rollback-contract.md).

## Acceptance evidence

Phase 0: review this ownership map against every new record and verify the
versioned migration, conflict rejection, and encrypted reopen tests. Phase 1:
run locked Rust tests for checkpoint contracts, live policy validation,
context lifetimes, publication idempotency, approval invalidation, cancellation,
shutoff, and uncertain-write recovery. Then deploy the tested image to
`webagent-dev-v3` and exercise authenticated chat, read tool, approval gate,
reload, and recovery in the v3 development UI. A healthy container or unit-test
pass alone does not meet the Phase 1 exit condition.

## Tool-execution policy and background record ownership

| Record or resource | Owner and authority | Sensitivity and retention | Cross-plane contract |
| --- | --- | --- | --- |
| Agent `tool_execution` settings | Revisioned agent ability configuration; shared Rust resolver validates mode, concurrency and run-end behavior | Agent configuration; existing encrypted agent-record retention | Scheduling only, never a grant, capability escalation or approval |
| Effective execution flags and semantics | Trusted model-call runtime guidance from `src/tool_execution.rs` | Call-scoped contribution; not durable user instructions | Bundled skill text and tool outputs cannot override effective flags |
| Active tool counters and installation resource lock | Process-wide Rust OnceLock limiter; per-agent/tool counters across users/sessions, total bounded by loop-runtime tools.max_parallel_calls (1–16, default 4), installation-wide shared-read/exclusive-write guard | Transient identity keys only; removed when active count reaches zero; no per-resource registry | Applies to actual authorized foreground/background execution, not submit/task-wait controls; no database reads or persisted semaphore state |
| Background task handle and completion envelope | Parent authenticated runtime task service, not low-level worker or model arguments | Session/user-bound tool arguments/results are sensitive untrusted evidence; use runtime’s existing encrypted run/event ownership and retention, never a plaintext sidecar | Deliver results/completion at a model-call boundary; stop cancels, silent notifies without a loop and carries leftovers to next user turn, wake has a read-only ceiling with no escalation, background spawn or inherited approvals |
| Durable V3 broker job and finish receipt | Protected build broker plus original Rust call/recovery watcher | Existing caller/session-bound broker receipts and retention | Not a generic background task; no duplicate uncertain deployment/finish and no implied cancellation/replay by generic run-end policy |

The module adds no storage schema or migration and does not establish a new durable background-record format. The parent service owns task persistence, cancellation, authorization rechecks, completion publication and recovery; audit its exact record names and existing retention when those contracts change. OnceLock coordinates one executor process only; independent executors require installation-wide coordination before aggregate concurrency can be claimed. Do not inspect encrypted session database files for this verification.

Background capability and concurrency capability are separate. In addition to the six background-vetted tools, get_time, get_date, calculate, web_search, get_weather and maps_geocode allow foreground concurrency up to four and use the shared installation read guard, but cannot background or silent/wake. Other stateful discovery/native controls stay concurrency one and exclusive. The API can report max_supported_concurrency(name); omitted/null tool_execution maps or null tool entries resolve to defaults.

## Background read tasks (additive, integration acceptance pending)

`background_task:` documents belong explicitly to the authenticated user plane.
Arguments, results, origin references, lease state, and delivery references are
always AEAD-encrypted, including when administrator plaintext storage is enabled.
`background_task_index` is a bounded pending-work projection in the same user
file; it holds only task/session identifiers, revision, and status.
`background_task_delivery` holds task ID and consuming run ID. A consuming run's
input and task delivery receipt commit in its existing save transaction; a
competing consumer fails instead of duplicating evidence. Cross-plane agent and
account references are checked through live authorization before dispatch and
again before result delivery. Reads never confer new authority.

Admission permits at most 256 active or unconsumed completed tasks per user;
consumed completion documents remain retained for stable-call idempotency and
status lookup, excluded from pending scans. Cancelled/failed records are also
retained but excluded from pending quota. This implementation does not yet
supply archival pruning of retained task documents. Admission fails closed when
the pending quota is full. Schema creation is additive and idempotent and does
not read or migrate live session database files outside the Store APIs.

The scheduler starts an independent background service with at most four local
inflight reads. Shared execution limits remain enforced by call_foreground.
Leased interrupted safe reads may be reclaimed after expiration. The renewable lease lasts thirty seconds and is refreshed every ten seconds; a lost claim cancels the local operation before another executor can publish its result. Completion evidence stays untrusted.
Postrun classification, durable notices and read-only wake admission are owned
by background_followup; its delivery claims must share the delivery receipt
transaction. No deployment or end-to-end acceptance is implied by these modules.

## Live diagnostic plugin archive

`/state/diagnostics/logs.db` owns fixed-admin operational evidence and sealed
context snapshots. The standalone diagnostics process writes and prunes it; the
trusted core bridge provides authenticated read-only projections without creating
archive files. Existing seven-day metadata and 24-hour snapshot defaults remain.
No plugin reads session databases through the protocol, and credentials/keys are
never transmitted. Installed executables run as administrator-trusted application
code, not as untrusted tool workers. The operational config travels with the installed package.

The installed package (`plugins/diagnostics/`) holds diagnostics.json and the executable. Since stream D5 (the API mounts the checkout read-only) the archive `logs.db` and its SQLite WAL sidecars live in `/state/diagnostics/` beside the plugin's socket, PID and ready files (`bridge::data_folder()`); the first start after the move copied the old package database there once. Removing the package folder still removes archive access and capture (the database is kept and comes back with the package). The host does not recreate the package. Snapshot ciphertext still requires the originating installation key to decrypt.

## Session naming configuration

The live prompt files own session naming: `prompts/session_naming/prompt.md` and
`session_naming.json` under `config/configuration/prompts/` hold prompt,
model_role (system or standard), attempts_per_job (1–10),
retry_delay_ms (0–60000), request_timeout_seconds (1–300),
recovery_retry_delay_seconds (1–86400), and max_job_attempts (1–20).
The shipped defaults are System, 3 calls per job, 400 ms between calls,
45 seconds per call, 60 seconds recovery cooldown, and 3 job claims total
(at most 9 provider calls, fewer when an interrupted claim consumes a slot).

Startup adds a missing section under the existing prompts lock without
replacing other fields. Invalid live configuration uses shipped defaults with
a fixed diagnostic; invalid content is preserved for correction. A prompt-only
string remains readable, and omitted object settings use shipped defaults.

The first successful chat turn queues naming and snapshots these settings in
encrypted session auto_naming.config. Edits apply to newly queued jobs; retries
and restart recovery retain their snapshot. System uses the first message's
independently pinned System selection. Other supported roles resolve and pin
their own agent assignment at first dispatch, persist that plan, and never
alter chat or compaction selections. Live authorization is still rechecked.
Exhausted jobs leave the New: fallback title and leave the discovery queue;
manual titles remain locked against late results. Existing pending jobs receive
a settings snapshot on their first new claim and honor the configured cap.

## Outbound notification ownership (Phase 1)

The reviewed [outbound notification contract](outbound-notifications.md) adds
application-owned notification_outbox, notification_relay and notification_retention
tables plus sealed notification_reader: credential documents. User-owned
notification_stage and notification_emitted tables commit metadata projections
with lifecycle changes. The relay watermark makes acknowledgement retries safe
after canonical pruning. Exported IDs, timestamps and fixed status metadata are
plaintext and installation-admin-only; no conversation content or secrets leave
the user plane. Reader credentials bind live administrator authority, generation
and expiration and grant only event reads. Schema creation is additive and
idempotent; retain rollback data and follow the existing backup contract.
Canonical history expires after 30 days or one million rows; source markers
follow source-resource retention and staging is acknowledged after relay.

## Tool-output retention

Moved to its own page: [Tool-output retention](workflow-foundation/tool-output-retention.md).

## Optimization experiment ownership

Agent metadata ability_settings.optimization owns encrypted, revision-fenced
preferences. User-owned run documents pin optimization_request settings and
explicit command guidance; session_ability_state owns dependency activation.
These use existing Store routing and retention without a database migration.
The protected broker owns durable build-jobs/performance reservations, caller
scope, frozen application-only source, pinned image/harness identities and
bounded profiling artifacts. Plugin folders cannot grant execution or erase
these records. Ephemeral data/optimization readiness and sockets are shared by
API and loop; current policy and renewable host leases govern execution.
Interrupted workloads retain charged reservations and never replay. Profiling
outputs remain untrusted evidence rather than instructions.

## Shared conversations
Who may do what in such a chat is in [shared-conversations.md](shared-conversations.md).

The application plane owns shared session directory, participants, hashed
invitations with who used them, invitation signing secret, alerts about requests for help, the list of chats staff joined and requester run
reservations. The people of a chat with their names, and whether they wrote, are kept in the owner's
session record. Reservations atomically enforce account run ceilings across canonical
owners, reconcile legacy active work, and release only after a durable terminal
outcome. Stable retry IDs retain uncertain admissions without freeing capacity
merely because a canonical write is absent. Canonical chat,
runs, attachments, shared help, per-message author/eligibility metadata, durable
follow-up queue and mutation receipts remain in the original owner's
user database, and so do the messages between people, which no agent reads. Personal participant read markers remain inside that canonical session.
Existing conversations are indexed additively through authenticated Store operations.

Shared access never changes authentication identity. Actor, storage owner, run requester
and credential owner are separate values. A session invitation only supplies a scoped
visitor relationship when general agent membership is absent or only records an earlier sign-in; explicit revocation,
account ceilings, agent restrictions and tool denials remain authoritative.
Staff of the agent read a chat only after joining it, where its conversation privacy or a request its owner agreed to allows it.

Queue withdrawals are public human transcript only: they are never added to interactions,
compaction or recall input. Claims, tool results, publication, background completion and recovery
are refused for a run whose chat no longer has a record.

Restricted tool credentials use app/secrets-plane tool_credential:<owner>:<kind>
documents, bound to the authenticated requester. Authorization records bind account,
credential version, arguments and current execution restrictions. No invitation,
staff role, agent mode, or model-selected user ID delegates that authority.
Tool results remain internal execution records and are not automatically published
as chat messages. The chat's owner decides every approval. Approval projections show a call's input to
its requester and the owner only, and another person's credential call to the owner by tool name only.

Help request, taking and ending transitions and retry receipts commit with staged
metadata-only outbound events in the canonical user database. The existing outbox
relay exports no conversation text, credentials, tool arguments or approval contents.

## Durable followup queue

How queued messages behave for the user (joining a run, Stop, Undo) is in
[message-policy.md](message-policy.md).

Encrypted user-owned followup_queue:<session> version-1 documents are the
canonical bounded session ledger, including submissions, attachment references,
review decisions, delivery choices, interruption target, batch membership and
consumption receipts. receipt:queue: is user-owned idempotency state. The ledger
and retry receipts share existing user retention; terminal entries remain for
stable bubble association. Each pending session permits at most 256 submissions.
No application-plane fallback or plaintext queue sidecar is used.

SQLite writer reservation serializes submission, choice changes, review results,
batch consumption and final publication across API and loop processes. Individual
public user bubbles commit with submission; only approved consumed batches enter
private interactions. A continuation inherits retained private execution context,
while unknown effects remain behind existing recovery controls. Crash recovery
uses the same ledger and committed run identity; explicit Stop/failure holds
ordinary messages until Resume queue. New document families are additive, versioned
and do not copy or rewrite historical messages.

Session archiving cancels pending queue entries inside its lifecycle transaction,
advancing revisions so unarchive and late review results cannot revive them.
Permanent deletion also removes queue retry receipts and queued-message
attachment metadata.

History actions check the queue in the same writer transaction. Pending entries
block Undo. An individual followup belongs to a combined input; Undo requires
its original message rather than rewriting part of that input. Ordinary Undo
archives and removes affected queue entries. Fork includes only batches admitted
before the chosen context boundary, with remapped attachments and immutable
delivered status; it inherits no executable queue or review authority.

## Duplicate-action protection
Rust owns requester-scoped version-1 `action:` documents in the requester's user
database, independent of the canonical conversation owner. They are always
AEAD-encrypted, including administrator plaintext mode. The additive
`action_index` stores only IDs, resource identifiers, hashed intent lookup values and state;
`action_lock` reserves the SQLite writer before lookup, registration and claims.
Arguments, origin message references, claims, attempts, provider keys, results and
receipts remain sealed. Agent tool-execution settings own the revisioned
`duplicate_protection` override; settings never grant permissions.

Initial protected native adapters are prompt_slot_write, edit_own_prompt,
save_own_skill and remove_own_skill. Canonical effect identity excludes retry
preconditions; different effects remain separate. Equivalent prompt effects share
a family. Matching additional actions bind a later admitted human origin and
specific requester approval, including in Auto mode. Provider adapters must use
the native stable provider key and supply authoritative reconciliation; this
release adds no purchase or scheduling service.

Native prompt/self-edit receipts commit with the agent-plane mutation and may
resolve a running or uncertain requester-plane record after interruption, including
when cancellation already held the owning run for recovery. Missing evidence
never authorizes replay. Expired run ownership does not reclaim a consequential
action. Late results are attempt-fenced. Action records survive compaction,
Undo/Fork, and conversation deletion; no automatic expiry is introduced.
Fork inherits no executable claims. Cross-plane reads and claims recheck live
requester, resource, policy, chat and credential-owner authority.
Bounded action statuses and saved-result lookup use action_ledger_read and
call-scoped native guidance. Saved results remain untrusted evidence.

## Optional service module ownership

The authenticated user owns always-AEAD module_state:<module> documents and
receipt:module:<module>:<occurrence-hash> admission receipts. State includes
definitions, pending work, remembered state, event cursors, delivery reservations,
history and mutation receipts, of which the newest are kept (`docs/removable-modules.md`,
**What the record keeps**). CAS revisions serialize updates; admission
receipts commit with the ordinary message/run or manager-review transaction.
They retain the user's existing history lifetime and explicit bounded quotas.

Application-owned module_install:<module> binds enabled state and installation
generation. Package files are explicitly administrator-installed code, not tool
worker instructions. Packages use bounded host protocol frames and have no direct
database/key interface. Ordinary run policy, requester quota and approval authority
remain core-owned. Package removal retains user state but deactivates it on a new
generation. Pending and uncertain effects are reconciled without silent replay.

Ephemeral module lifetime and scoped request locks live beneath the state-root
modules directory. Content-free, peer-checked dispatcher wake hints use the
runtime control socket. Neither grants permission or replaces durable recovery.
The independent outbound package consumes canonical lifecycle metadata through
the existing administrator read contract; no conversation text is exported.

## Native cross-session message ownership

The owner user plane stores native messaging_route:, receipt:agent_message: and
receipt:messaging_route: documents alongside followup_queue: and message_meta:.
Admission atomically commits the new-session/first-message pair where applicable,
public origin, queue entry, optional directed grant and exact-call receipt. The
app directory is repaired after commit and before consumption; transient repair
never authorizes duplicate admission. Consuming transactions recheck access, mode,
lifecycle and route. Agent-origin input does not supply fresh human intent. See
[Native session messaging](session-messaging.md) for contracts, function boundaries,
retention/deletion behavior and the exact verified release.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
