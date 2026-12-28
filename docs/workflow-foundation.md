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

The Rust runtime owns admission, attachment handling, context assembly, model
dispatch and output, pre-tool authorization, tool-result handling, and final
publication, in that order. A model may return tools and repeat the context/model
portion of the loop. The Rust tool worker (`crates/modules/worker`) executes only a dispatch authorized
by Rust. It cannot admit work, alter policy, approve itself, or publish chat.

Each checkpoint records a typed, versioned input digest and a Pass or Reject
decision in the private run document. The receipt binds the run generation,
policy revision, turn, and call index. A receipt is evidence of a decision,
not an authorization token. Tool dispatch rechecks live permission, agent
visibility, session mode, cancellation, and shutoff. An approval is bound to
the relevant revisions; a changed restriction invalidates it. Recovery may
resume a safe read, but an interrupted write remains uncertain until resolved.

The installed module set is `message_visibility_v1` (model dispatch) and
`closing_status` (publication), from `config/engine/loop-runtime.json`
`workflow.modules`. Module configuration names only fixed
checkpoints; unknown checkpoints and uninstalled modules fail validation.
A later module adapter must accept a versioned checkpoint input and return
a bounded typed contribution or decision. It cannot skip or reorder checkpoints,
mutate another plane, lower a native denial, or publish directly. Module errors
must have an explicit fail-closed or optional-skip policy before installation.

Context contributions have History, Run, Turn, or Call lifetime. A History
contribution is committed by its owning producer before projection and is not
reinserted as an instruction. Run contributions last one run; Turn and Call
contributions expire at their respective boundaries. Only trusted Rust
producers can submit contributions. Model text, tool output, and client JSON
never become trusted instructions by default. The projection leaves durable
history intact. The current module list contributes nothing.

Final output is accepted by the Rust publication service only after nonempty
and size checks. The run state, private model interaction, and one terminal
assistant chat row commit in one user-plane transaction. A failed commit keeps
the caller's recoverable run unchanged. Drafts, tool results, failures, and
cancellations remain private.

Workflow defaults are embedded in the binary. An authenticated, validated
application-plane override may tighten limits within shipped ceilings. The
effective policy revision is a digest of resolved settings, not an independent
counter. Live changes are read at loop boundaries; the current limit is checked
again before publication. Tool denials remain mandatory. Named Auto mode waives
only per-tool Ask checkpoints after live denial checks; other modes retain
approval semantics. Model selection remains pinned at admission. Base prompts, saved agent slots,
selected guidance and permitted schemas resolve from current sources at each
model-call boundary; dispatch rechecks their source and authority fingerprints.
Permanent selection identities survive compaction and restart without freezing
their text. See [live model-call context](context-assembly.md). Live revocation
still applies before dispatch.

## Manager message admission

The independent V3 incoming-message gate stores submissions as visible user chat
before admission to the working agent. Agent metadata owns
manager_incoming_message enablement and criteria beneath the Identity revision. User-owned
manager_review: documents retain submissions, pinned criteria/model plans and
generation-fenced verdicts; manager_pending: documents are temporary per-session
queue pointers. Acceptance alone atomically adds the user interaction and agent
run. Rejected and errored submissions never enter model history. See manager.md.

## Authoritative record map

Each family has one owner. Cross-plane references are checked in application
code because separate SQLite files cannot enforce cross-file foreign keys.
All persisted sensitive values use the v3-only encryption key; identifiers and
indexes needed for lookup may remain clear. No v2 data or credentials are imported.

| Record family | Authority and current location | Sensitivity | Lifecycle |
| --- | --- | --- | --- |
| Accounts, profiles, role, status, tier assignment | Application; `db/app.db` | Private identity and access | Create or revise by administration; retain audit of changes |
| Global shutoff, workflow/tool policy, installation policy and grants | Application; `db/app.db` | Security configuration | Revisioned; recheck at dispatch and recovery |
| Model Catalog (platform roster and keys); each account's own models and keys | `db/models.db`; `user_data/<user>/models.db` (its own data key) | Security configuration and credentials | Revisioned; recheck at dispatch and recovery |
| Provider credentials, machine tokens, auth sessions, encryption key | Secrets interface backed by application documents and `v3/data/encryption.key` | Secret | Never expose through chat, receipts, logs, or migration from v2; rotate/revoke explicitly |
| Agent definition, prompt slots, ability visibility, connections, gate configuration and agent catalog membership | Agent; `agent_data/<agent>/<agent>.db` | Private agent configuration | Revisioned; delete/disable after reference checks |
| Conversation, public chat, run, private interaction, approval, receipt, context checkpoint, attachment, memory, user artifact | User; `user_data/<user>/<user>.db` and bounded workspace/upload storage | Private user content | Owned by one user; preserve ordering and encryption; apply explicit retention |
| Operational events, diagnostics and measurements | Telemetry; existing app/user event streams and runtime logs | Redacted operational metadata | Bounded retention; no credentials, raw tool arguments, or provider payloads |
| Issue tracker features, entries, occurrences and comments | Application; `db/issues.db` (see [issue-reporting.md](issue-reporting.md)) | Private operational content: the symptoms, evidence and error text a session reported | Append and revise while open; resolved, wontfix and duplicate entries retained with their comments; shared by every session, never per-user |

Current schema declarations and document routing are mapped below. "Canonical"
means the authoritative mutable record; "projection" can be rebuilt from it.
Encrypted content and sensitive metadata follow the sensitivity noted above.

| Table or key family | Plane and authority type | Sensitivity | Lifecycle |
| --- | --- | --- | --- |
| `user_accounts`, `user_profiles`, `account_tiers`, `tier_changes`, `tier_change_counter` and the sign-in records (`docs` keys `auth:` plus a digest) | App; canonical identity, profile and sign-ins; `account_tiers` is a projection. Reached only through `webagent_accounts::Repository`: account transactions are its `AccountTransaction`, and every exception is listed with its reason in the `OUTSIDE` list of the guard in `crates/modules/accounts/src/account_rows.rs` | Private | Revisioned account lifecycle; a sign-in ends at its expiry or when it is revoked |
| `agent_memberships` | Agent; canonical caller relationships (tiers live in `config/access/policy.json`). The table of the same name in `db/app.db` is a legacy import source with the first administrator's row; it does not decide access | Private security configuration | Revisioned; changes rotate account generation and recheck running work |
| `agent_directory` | App; canonical agent ID and owner index | Private identity metadata | Add after validated agent storage; check each referenced agent file |
| `agent_stops`, `agent_stop_removals` (and the files `db/agent_stops/<agent>`) | App; canonical mark of agents stopped by the safety check, and memberships to remove before they return | Private security state | Set by the check; removed only after a passed full check |
| `started_programs`, `agent_stop_times` | App; programs that completed a start, and when and why each agent was last stopped | Operational; no content | Written by the start; a time outlives the agent's return |
| `agent_names` | App; copy of each agent's last known name, for the page of a stopped agent | Private identity metadata | Written at start, creation, rename and return; deleted with the directory row |
| `agents`, `agent_connections`, `agent_prompts` | Agent; canonical configuration | Private | Revisioned agent lifecycle; nondefault agents use separate validated files |
| `review_outcomes` | Agent; one row per reviewed message for the owner's list ([manager.md](manager.md)) | Ids of the chat and its account, no message text | Written after the verdict; deleted after the agent's `keep_days` ([manager.md](manager.md#limits)) |
| `review_usage` | Agent; model calls of its message review per minute and model ([model-usage.md](model-usage.md#message-review)) | Numbers only, no text and no person | Added with each answered call; kept |
| `prompt_slots` | Agent; legacy compatibility source | Private | Retain for rollback; active reads use `agent_prompts` |
| `chat` | User; canonical accepted publication | Private content | Append once per accepted message |
| `people_messages`, `people_reads` | User (the chat's owner); canonical messages between the people of a shared chat, and how far each has read | Private content, sealed; never read by the agent | The newest `people_messages_kept` per chat; a read mark goes when its person leaves; both go with the chat ([shared-conversations.md](shared-conversations.md)) |
| `shared_sessions`, `shared_participants`, `shared_invitations`, `shared_invitation_uses` | App; index of chats, who joined, links and their uses | Private; a link's token only as a hash | People, links and uses go with the chat; a link also goes 30 days after its end, when the next one is made |
| `help_alerts` | App; index of the staff members to alert about an open request for help, written only by `webagent_notifications::help_alerts`; the request itself is `shared_help:` in the chat owner's database | Ids and times only; never a name, reason or chat text | Gone when somebody joins or the request ends; deleted with the chat, the agent and either account |
| `staff_chats` | App; list of the chats of others that staff joined, so that a person's chat lists find them; written only by `webagent_notifications::staff_chats` through the relay. Who may be in a chat is decided by the chat's record alone | Ids and the joining time | Gone when they leave or are sent away; deleted with the chat, the agent and either account |
| `interactions` | User; canonical private execution history | Private content | Append by run step; retain for replay |
| `outside_calls` | User; one row per direct tool call of an outside agent (`docs/outside-agents/direct-tools.md` 4.2) | Ids and a digest of the call, no arguments or results | Written with its run in one transaction; deleted after 48 hours (not the newest of a chat, nor of unfinished runs) and with the chat |
| `outside_chat:{digest}` | User; one document per conversation label of an outside agent (`docs/outside-agents/protocols.md` 5) | The id of the chat that holds its direct calls; the label only as a digest | Written with the chat in one transaction; erased with it |
| `deleted_chat_copies`, `deleted_chat_days` | User; the Main Notes copies the clean-up of long-deleted chats erased, and how many went per day | Private, sealed as the originals | Made by the first erase; copies go after `copy_days` (`docs/storage-limits.md`) |
| `run_index` | User; projection of run documents | Private metadata | Update with run; rebuild or verify against it |
| `events` | App or user; operational event stream | Redacted metadata | Append; bounded retention |
| `legacy_event_map` | App or user; migration mapping | Private metadata | Preserve through rollback window |
| `docs`: `manager_review:`, `manager_pending:`, `session:`, `session_mode:`, `session_chat_controls:`, `session_ability_state:`, `run:`, `run_view:`, `attachment:`, `promotion:`, `receipt:session:`, `receipt:message:`, `receipt:run:`, `receipt:approval:`, `receipt:chat_controls:` | User; canonical state and idempotency receipts | Private | Revisioned or immutable by key; user ownership check |
| `docs`: `agent:`, `agent_abilities:` | Agent; compatibility/configuration document | Private | Migrate to typed agent tables when replaced |
| `docs`: all remaining keys, including `workflow_policy`, provider tokens, shutoff, auth, model catalog, `storage:split_migrated`, `storage:access_v1`, and `storage:agent_split_v1` | App; canonical policy, secret, control, or migration marker | Security sensitive or secret | Revisioned, revoked, or versioned by family |

| `docs`: `user_agent_page_preferences:` | User; canonical ordered Agent page favorites | Private UI preference | Revision-fenced writes; caller identity selects user file; retained with account |
| `push_device` | App; canonical notification devices, written only by `webagent_notifications::push::store` | Private: push address, browser keys and user-agent text are one sealed value; plain columns hold ids, the address digest, service, times, switches and the sign-in key | Written only while its sign-in record exists (read before the write and again after it); ended right before and again after that sign-in is deleted (Sign Out, Revoke); at most 10 on per person; ended rows kept 30 days, removed ones a day, by the hourly clean-up ([push-notifications.md](push-notifications.md)) |
| `push_job` | App; derived notification queue, written only by `webagent_notifications::push::jobs` (queued by the notification relay from staged `push.*` rows, which never reach `notification_outbox`) | Ids, times and a fixed result word only; never a title or text | Kept 2 days after it ends; dropped with its device |
| `docs`: `push_server_key` | App; canonical notification signing key | Secret, sealed | Made on first use; replaced only by an administrator's new key |

The `docs` routing is implemented in `Store::pool_for`; new prefixes must be
declared here and routed deliberately. A key without a declared owner must not
be treated as user or agent state merely because the generic app fallback can
store it.

The table declares ownership for both implemented and planned records. Confirm
runtime wiring and migration markers before treating newly added accounts, tiers,
or agent stores as live capabilities. Inline text attachments now use encrypted
`attachment:` user documents and a same-transaction interaction copy. They are
scoped to the owning session, retained with its user history, and never treated
as trusted instructions. Binary attachments, memories, and optional modules
remain planned. For any new table or document, add its owner, authority,
sensitivity, retention, and cross-plane checks here before migration.

## Conversation history operations

Undo atomically archives removed public chat and private interactions inside the encrypted user-owned `receipt:session:history:` record, removes them from active history, resets compaction context, and fences retained run documents against further control. Run and attachment audit records remain retained; Undo does not reverse external tool effects. Outstanding runs, reviews and undelivered background work block rewind. Fork copies bounded chat, complete tool pairs and attachment records with new identifiers into the same caller-owned plane, retaining the source agent but inheriting no executable runs, approvals, workspaces, credentials or activated capabilities. `chat_context_boundaries` is an additive user-plane projection binding each publication to its durable interaction cursor. Legacy final replies use whole-run boundaries; legacy progress without an exact boundary fails closed. History archives inherit session receipt retention.

Archiving or disabling an agent (`Service::set_archived`, `Service::set_status`) saves the new state under the application gate and releases it. Only then are the agent's runs stopped and its chats' resources closed, account by account: the gate is taken again just to mark one account's runs, never while a chat waits for the host or the tool worker. It stops early when the agent is switched on again, and runs to its end when the request is dropped. Every other change that stops chats (`stop_runs_now` in `crates/app-runs/src/lib.rs`: leaving or blocking on an agent, account, tier and page access, MCP and repository connections) also saves first and stops afterwards: the change is saved under the gate, which is then released, so only what the change still allows is admitted while the old work stops. A run started after the save goes on, but its chat's terminals, commands, browser sign-in and host job are closed all the same, because they may date from before the change; a command the new run has just started can be stopped with them. Deleting one chat and changing its mode also close its resources without the gate.

Deleting an archived agent (`Service::delete` in `crates/modules/agents/src/service.rs`) checks the caller and the revision, then, without the application gate, finds the accounts that have chats with it and stops the work of those chats: stopping a run takes the gate, and closing a chat's resources can wait seconds for the tool worker. Under a short hold of the gate (also at most 20 seconds) it checks again and records that the deletion has begun (a file named `.deleting` in the agent's folder); from then on unarchiving and status changes are refused and only the deletion can go on. Without the gate it erases those chats and the owner's guest archive for the agent, each chat in its own transaction. Then it takes the gate for at most 20 seconds, checks once more, and erases the shared-chat rows, the model catalog references and the agent's registration. The agent's files go after that, without the gate. The chats' workspaces and browser folders go last, in the background; a start of the app removes any that are left. The deletion runs to its end when the request is dropped, but not across an app restart; each step can be repeated, so one that failed or ran out of time leaves the archived agent for another try. Files left after the registration is gone are removed at the next start, which knows them by the `.deleting` file.

Deleting a chat (`erase_session` in `crates/store-host/src/session.rs`) must find every record that belongs to it. Which chat a record belongs to is kept in plain form (`doc_owner`), and every write of the record removes that entry. `record_missing_owners` decrypts the records without an entry before the deletion takes the application gate or the account's lock; under them the deletion decrypts only what was written since, and the chat's own runs and attachments. A record that can't be read stops the deletion, so nothing is left behind unnoticed; records of the action ledger always stay.

## Migration and rollback contract

Migrations are numbered and idempotent. Stage new schema without deleting the
old representation; copy and validate record IDs, ordering, encryption, counts,
and references; then write a completion marker only after all records verify.
Retry must detect conflicting destinations instead of overwriting them. Back
up the whole v3 data directory, including its key, before a deployment that
migrates live state. A compatible rollback may read the preserved old records;
an incompatible rollback requires restoring that whole backup. Never copy v2
accounts, tokens, credentials, keys, or session data into v3 as part of this
phase. Existing split-storage migration uses `storage:split_migrated` version 2;
future schema changes need their own versioned marker and tested retry path.

Restoring a backup brings back notification devices a person had removed, their sign-ins and
the notification key together. Before a restored server starts, run on its `db/app.db`:
`DELETE FROM push_device; DELETE FROM push_job; DELETE FROM docs WHERE key='push_server_key';`;
people then turn notifications on again
([push-notifications.md](push-notifications.md)). It also brings back cancelled connections of outside
agents and used links; the statements that end them are in
[restore-development.md](restore-development.md).

The Phase 3 agent split keeps `agent_data/shared_default/shared_default.db` as the
default agent store and preserves legacy nondefault agent rows there as rollback
material. The additive `storage:agent_split_v1` marker binds a digest of those
source rows; an initial copy or interrupted retry must match every destination
record before the marker is written. After completion, each nondefault agent's
database is authoritative. Later configuration edits go only to that database,
so the preserved legacy rows become stale and cannot provide a current rollback.
Rolling back after such edits requires restoring a whole-v3-data backup captured
at a compatible point or explicitly reconciling agent changes. The runtime must
fail on changed legacy source rows, missing agent databases, ownership conflicts,
foreign rows, or malformed encrypted records rather than silently choosing one
copy. When one agent is the cause, the start error names its ID and the reason.
This migration never opens or copies user session databases.

### An agent stopped by the safety check

An agent can carry a mark that closes its database (`crates/modules/storage/src/agent_stop.rs`). The mark is
kept outside that database and has two parts: a row in `agent_stops` in `app.db` (reason and time) and the file
`db/agent_stops/<agent>`. Either part alone closes the agent, and a mark that cannot be read counts as set.
`StorageStore::for_agent` refuses a marked agent, and every connection to an agent database looks for the file when
it is opened and each time it is taken from its pool, so a mark set by one process also stops databases other
processes hold open. A statement or transaction already running ends normally.
After a return, pools and keys from before the stop are dropped (`db/agent_returns/<agent>`), because the file
may have been replaced. A queued run ends stopped, and a stopped agent cannot be deleted. The agent's pictures and saved
elements are refused as well. Work over all agents skips it; memberships of accounts deleted meanwhile are recorded
in `agent_stop_removals` and removed before the agent returns. A restart keeps the mark. Only
`recheck_stopped_agent` removes it, after the full check passed; it never creates a missing database. The default
agent is never marked. Its owner and administrators get it from `GET /api/v3/models/agents` under `stopped`, apart
from `agents`, with the reason, the time and when its folder was made; its page shows these in place of the agent's
pages. Only administrators can have it checked again
(`POST /api/v3/admin/access/agents/{id}/safety-check`), and there is no way to start it without a passed check.
Everyone else reads that the agent is unavailable.

**At start** the web part and each loop check every agent but the default one before they use any of them
(`agents/host-storage/src/start.rs`). The read-only look described below judges a database that is up to date and at rest. One made by
an older version, or with a side file beside it, is opened normally, updated and checked in full; if it is locked, up to
four openings each wait about five seconds, and then the start stops. A refused agent is judged a second time after two
seconds with a new connection, and only a second refusal counts.
- The first start of a program (web part or one loop, and the fingerprint of its file, `started_programs` in `app.db`) stops when it refuses any
  agent, so a release that refuses an agent the version before it accepted fails. A program is recorded once it is ready.
- Any other start stops when it refuses two or more agents and they are over one in five of those checked. Agents already
  marked do not count.
- Otherwise each refused agent is marked and the app starts without it. The mark is reported in the issue tracker by agent ID and
  reason; when another agent was marked within seven days (`agent_stop_times`, which outlives a return), with high priority.
- Trouble of the machine (disk, memory, open files, the app's own database) or a mark that cannot be read or saved stops the start. A stopped
  start names every refused agent and saves no mark, unless saving a mark itself failed.

Known limit: when a whole table such as `agent_prompts` or `agent_connections` is missing from an agent's database, the normal opening creates
it again empty and the check passes, because it cannot tell damage from a table an older version did not have.

`agent_names` in `app.db` keeps each agent's last known name, written at start, when the agent is made or renamed and after a passed
check, and deleted with it. Only the owner and administrators get it, with the stopped agent.

Two minutes after it is ready, the web part looks once at every agent's database, except the default agent's, by
the start check's rules (`agents/host-storage/src/look.rs`). It logs only counts: passed, busy, made by an older
version, trouble of the machine, not reached in time, and refused by fixed reason. "Busy" also holds a database
nobody has open whose `-wal` file stayed because its last connections closed at the same moment. The look opens the files
read-only, creates nothing and decides nothing; a half-saved stop mark it meets on the way is made whole.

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

Lifetime/budget eviction is preserved as **Under development · Experimental — disabled**. The host validates saved config/context/tool-output-retention.json and revision-fenced agent overrides, then forces the effective policy off without deleting settings. Its former ledger/promotion/recall implementation is separate from active exact-duplicate suppression.

Exact-duplicate suppression is a model-facing projection with an Identity toggle and per-tool inclusion. Config: config/configuration/prompts/tool_result_deduplication/placeholder.md is required and validated each model boundary without code/default-text fallback. Calls always execute and save original encrypted output. Only later exact successful repeats of tool/canonical inputs/resolved scope may become smaller direct full-result references; unrelated calls never evict originals. Compaction promotes the latest survivor, expands original summary evidence and retains reset barriers. See [context assembly](context-assembly.md).

RPC routing evidence is encrypted separately in interactions.execution_metadata, using existing session/run/call identities and the original result transaction. Staging stays outside model-facing run.input. Recall reads the original interaction item; payload IDs/timestamps remain part of exact equality. Configuration, permission/scope resolution and persistence remain host authority.

Session creation commits owner-plane session/mode/receipt/event before app-directory finalization. New creation and identical receipt replay both finalize it. Busy retry is bounded; an unresolved saved-session failure is actionable HTTP 503, and conflicting ownership is never rewritten. See [session creation recovery](session-creation.md) for exact statuses and evidence.

### Retained build task reminders

The protected V3 broker owns reminder metadata in its existing
build-jobs/coordination/items.json task registry. Session storage is not a
second authority. Each task keeps last_activity_at and an optional
leftover_notice; its revision includes task identity, outcome, activity and
operator timing policy. Reviewed revisions persist across restarts.
Completed, cancelled, abandoned or operator-reconciled work withdraws its
reminder. A later unresolved revision can create a new reminder.

A bounded post-process reconciles every minute. Open work becomes eligible
after 24 hours without broker-recorded edits, state changes or Cargo checks;
failed, interrupted, uncertain and stale terminal jobs qualify immediately.
Polling does not reset activity. Disk accounting is advisory, capped at four
two-second inspections per cycle, and cannot authorize cleanup.

The authenticated session notice route projects only tasks with the same user
and session and current Codebase Admin access. Rust checks access again after
broker I/O; the browser discards switched-session responses. Administrator Builds
provides the fallback for operator tasks without a chat session identity.
Review acknowledges an exact revision and preserves source, receipts and
uncertain effects. There is no model wake, automatic retry, chat-history
publication or deletion.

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
