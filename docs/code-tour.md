---
status: living
summary: Plain-language architecture tour
---

# A plain-language tour of WebAgent v3

Agent ability access follows `src/api/ability_admin.rs` into the selected agent's
metadata and membership reference. `crates/modules/access/src/capabilities.rs` owns revisioned
capability levels; `LiveAccess` in `crates/modules/access/src/authority.rs` meets them with installation rules,
account-tier ability/tool grants and agent base policy. The same result filters
model guidance and schemas and is checked again before execution. A listed
manifest remains metadata until compiled registration and readiness exist.
Partial ports expose only registered tools and keep unsupported declarations
unavailable. Native tool adapters sit beside each tool in its own ability folder.
Startup-resume installation configuration lives in `crates/modules/engine/host/services.rs`, with its
revisioned administrator API in `src/api/service_admin.rs`; startup recovery
checks it before requeuing safe interrupted work. Uncertain writes still require
reconciliation regardless of that setting.

## Tool schemas and Jev decisions

There is no tool search step: each model call carries the schemas of every
installed, enabled tool the agent may use (see [context assembly](context-assembly.md)),
and `load_skill` returns a skill's text. Session grants, Off settings and
approval requirements still apply.

Core's Decision ability follows `abilities/Core/decision/tools/decide_with_jev/decide_with_jev.rs`
and `score_directory_with_jev/score_directory_with_jev.rs`. The agent can supply bounded System One JSON,
or ask for one directory page to be scored without first listing its entries.
Rust checks file_list permission, then the worker can recursively find
basename-filtered files and return up to 32 relative paths per page. An
explicit content option also requires automatic file_read permission and sends
only bounded source excerpts. Rust sends the resulting state and score
questions to the assigned TypeSafe Decision model. Jev cannot read files
or execute tools itself; scores need source verification. The ordinary tool
gate still decides whether this call is allowed.

This is a map for someone reading v3 code for the first time. The
[README](../README.md) has deployment commands and the detailed contracts.

A **run** is one attempt to answer a user's message. It can be queued,
working, waiting for approval, or finished.

## Tenant agents and model roles

<!-- TENANT-MODEL-ROUTE: resolve authority, then pin the role before dispatch. -->
The agent directory fixes each owner. A separate membership capability appoints
an agent administrator for model and member administration, without changing
tool or ability authority. Owners appoint administrators; delegated administrators
assign existing accounts as members or visitors. Installation administrators
retain oversight without becoming owners. See `agent_authority` and
`assign_agent_membership` in the Access crate's storage adapter,
[access/host-storage/src/repository.rs](../crates/modules/access/host-storage/src/repository.rs).
Initial owner creation advances access revisions while preserving the creator's
sign-in, allowing immediate configuration and retry. Later membership edits
rotate sign-in generation and stop affected work.

The Models API mounted at `/models`
([models/host/api/selection.rs](../crates/modules/models/host/api/selection.rs)) resolves the selected agent before
returning a filtered catalog or accepting changes. Only a connection owner can
edit its credentials or sharing grants. Both the connection and model entry
must grant an agent access. Rust mints credential references; browser input
cannot select another owner's stored secret.

[models/src/selection.rs](../crates/modules/models/src/selection.rs) separates roster membership,
capabilities and role appointments (Modes default, System default, Image generation, Voice,
Critical guard, Decision default, Scout, Helper, Dictation, Compaction, Session naming, Run
status, Message review's text and decision models) plus per-mode models; see
[model-assignment.md](model-assignment.md). Backups belong to each roster entry (its ordered
aliases); role-level backups are retired. A permitted
custom choice selects one roster entry without changing Standard. The chat footer
reads permitted choices through `crates/modules/chat/host/api/chat_controls.rs`. Its revisioned preference
and retry receipt live in the owning user session; admission rechecks the choice
and pins it for dispatch. The loop consumes a newer composer revision at the next model-call boundary without another user message, preserving the current call and separate Compaction and Run status plans. The public run view exposes only the dispatched model ID.
Usage accounting in `crates/modules/usage/src/lib.rs` accepts only bounded provider-reported numeric fields. `index_run` (Engine crate `repository.rs`) updates session totals by the difference from the previous encrypted run view in the same transaction; repeated saves do not double-count. GET /sessions/{id}/usage returns a safe numeric summary and latest context projection. Context bytes and provider tokens remain separate, and unreported cost/cache values stay unknown.
Execution-mode changes from the footer supply the current revision; moving from
read-only to write-capable requires explicit browser confirmation. Model-tool
mode changes still require their separate Rust approval gate. Continue creates
a fresh ordinary user turn and never retries a stopped run implicitly.

`crates/modules/chat/host/api/message_admission.rs` pins the run's chat, System, Compaction and
Run status plans and the catalog revision at admission; [api/chat.rs](../src/api/chat.rs)
re-pins them on a human resume.
[app.rs](../src/app.rs) and the Engine crate's [runtime/run.rs](../crates/modules/engine/src/runtime/run.rs) recheck
membership, account tier, roster, grants and credential references at dispatch
and recovery. Models-page role changes reach a running run at its next model call;
revocation can stop a pinned run. Failover never crosses roles. Recovery cannot
invent a plan for an old run that never pinned one; start a new message after
choosing a Text model.


## The five actors

| Actor | Everyday meaning | Start reading |
| --- | --- | --- |
| Web API | The front desk: sign-in, access checks, message admission, and chat pages. | [api/mod.rs](../src/api/mod.rs), [api/chat.rs](../src/api/chat.rs) |
| Rust loop | The worker that picks up accepted messages, calls a model, and decides what happens next. | [runtime/scheduler.rs](../crates/modules/engine/src/runtime/scheduler.rs), [runtime/run.rs](../crates/modules/engine/src/runtime/run.rs) |
| Storage | The durable notebook: accepted work, progress, and final replies survive restarts. | [storage/mod.rs](../src/storage/mod.rs) |
| Rust tool worker | Runs installed low-level tools only after the loop permits them. | [worker](../crates/modules/worker/src/lib.rs), [tools/dispatch.rs](../crates/modules/engine/src/tools/dispatch.rs) |
| Gate modules | Optional checks at fixed Rust checkpoints, such as the final-reply size guard; they cannot publish. | [gates.rs](../crates/modules/engine/src/gates.rs) |

`V3_PROCESS_ROLE=api` and `V3_PROCESS_ROLE=loop` start the same Rust
executable in separate containers; `desktop` runs API and loop in one process. The `health`
role checks the loop heartbeat. [app.rs](../src/app.rs) reads `V3_PROCESS_ROLE`, builds the
shared state and starts it.

The file layout follows those responsibilities. [api/](../src/api/mod.rs) owns
HTTP handlers; the Engine crate's [runtime/](../crates/modules/engine/src/runtime/mod.rs) owns scheduling,
recovery, model turns, and publication. Single and parallel tool calls share
[tools/dispatch.rs](../crates/modules/engine/src/tools/dispatch.rs), while
[runtime/batch.rs](../crates/modules/engine/src/runtime/batch.rs) decides which calls may
overlap. Restart recovery lives in the Engine crate's `runtime/recovery.rs`: work
cancelled by a runtime restart stays `running` with a `restart_interruption`
marker (context preparation included, since it precedes any dispatch or effect),
and startup requeues it from the last checkpoint; safe reads are re-requested and
interrupted writes go to `recovery`. The Engine crate's
[runtime/config.rs](../crates/modules/engine/src/runtime/config.rs) reads the live loop settings in
`config/engine/loop-runtime.json`. [gates.rs](../crates/modules/engine/src/gates.rs) validates the selected gate
modules for each fixed checkpoint. The optional size gate has one
[descriptor](../plugins/gates/publication_size_guard_v1/gate.json) and runs in Rust.
The Context crate ([assembly.rs](../crates/modules/context/src/assembly.rs)), the Models crate
([transport/mod.rs](../crates/modules/models/src/transport/mod.rs)), the Access crate
([lib.rs](../crates/modules/access/src/lib.rs)) and [storage/](../src/storage/mod.rs) hold the
other Rust code. The Rust binary still uses some root module aliases so
existing storage and API contracts stay stable through this source move.
Storage-owned record methods that need only the storage core (activity journal reads,
the administrator review log, own skills, Base task records, reasoning cleanup, page
preferences and one-time account and mode migrations) live in their own crate,
[storage/host](../crates/modules/storage/host/src/lib.rs), so a root change does not
recompile them; the root `Store` reaches them through `StorageStore`. Their tests that
open the whole app stay beside it in `src/storage/*_tests.rs`.

## Follow one message

1. **Sign in and check access.** Account status, role, tier, agent membership,
   and current permissions decide whether the person may proceed. The rules
   are in the Access crate ([lib.rs](../crates/modules/access/src/lib.rs),
   [authority.rs](../crates/modules/access/src/authority.rs)) and its administrator routes under
   `/admin/access` ([phase3_api.rs](../crates/modules/access/app/src/phase3_api.rs)).
2. **Accept and save.** The API writes the user's message, a `queued` run,
   and a receipt in one transaction. Retrying the same message ID returns the
   same run. HTTP 202 means accepted, not answered.
3. **Notice the work.** The loop validates and acknowledges versioned command
   records, then scans queued runs. Queued storage is the execution authority;
   commands are a durable trigger ledger.
4. **Claim a run.** The loop takes a time-limited lease and assigns a new
   generation and revision. An old worker cannot overwrite a newer attempt.
   See `claim_run` and `save_run` in the Engine crate's
   [repository.rs](../crates/modules/engine/src/repository.rs).
5. **Prepare and call the model.** The loop assembles history, instructions,
   and available tools. Configured model-dispatch gates add trusted, call-scoped
   guidance and private control schemas; this guidance is not durable chat text.
   Before each call, Rust filters the installed ability catalog and tool schemas
   through live agent, account-tier, membership, installation, and session rules.
   The call carries the schema of every tool enabled for it ("Tool schemas and Jev
   decisions" above); `load_skill` returns a skill's text. Showing a tool to the model
   grants nothing by itself.
   Gate configuration is live JSON under `config/engine/gates/`; optional modules live
   under `plugins/gates/`. [workflow.rs](../crates/modules/engine/src/workflow.rs) names the fixed
   checkpoints; the context-contracts crate's [input.rs](../crates/context-contracts/src/input.rs)
   defines borrowed inputs and selects temporary contributions,
   [accounting.rs](../crates/context-contracts/src/accounting.rs) measures append-only history,
   [assembly.rs](../crates/context-contracts/src/assembly.rs) combines and validates the request and
   [compaction.rs](../crates/context-contracts/src/compaction.rs) plans and validates history
   compaction (the Context crate's same-named files adapt them to storage and configuration),
   and the Models crate's [transport/mod.rs](../crates/modules/models/src/transport/mod.rs) sends it.
   Each model-call boundary layers this agent's Identity trigger and verbatim-tail
   metadata over the data-root compaction defaults. The Identity API revision-fences
   those agent overrides; the summary safety limits remain app-wide.
   Prompt texts are live files under `config/configuration/prompts/`, for example
   `execution_modes.json` (read by `crates/modules/agents/src/modes.rs`) and
   `main_chat.json` (read by `crates/modules/chat/src/main_chat.rs`). Each is reread
   when used and falls back to the copy built into the release when it is missing or
   invalid, so an edit needs no rebuild.
   Ask, Plan, and Auto mode prompts provide call-scoped message formatting.
   Agent identity selects no working-message promotion, manual promotion through
   the private control, or automatic promotion of every nonfinal assistant message.
   The Identity API revision-fences edits. Manual promotion guidance accompanies
   the server-owned protocol only in manual mode; closing-notification guidance
   accompanies the separate closing protocol.
6. **Handle tool requests, if any.** Rust checks today's access and tool policy
   again. Auto mode proceeds without per-tool approval after all Deny checks;
   Ask decisions in other modes still pause for a person. A mode switch revokes
   pending approvals and rechecks each undispatched call. Eligible independent
   calls can run together under each tool's concurrency setting; rejected calls get their own
   result. Only a permitted low-level action reaches the Rust tool worker.
   The private `publish_main_message` control stays in Rust. Manual promotion makes a valid working update a nonterminal assistant
   chat row in the same transaction as its tool result. Automatic promotion
   writes each nonfinal assistant message beside its model interaction in one
   transaction. Showing a tool to the model does not permit its use.
7. **Check a final reply.** Rust applies its own output rules. If enabled,
   `publication_size_guard_v1` sees only the reply's byte count, never its text;
   it can pass or reject, but cannot publish. After publication, a separate Run
   status model call outside the run (`start_closing_call` in the Engine crate's
   `runtime/run.rs`) records a flag and short note; a missing, failed or timed-out
   answer records the code-decided flag or the configured `fallback_flag`
   (`unflagged` in `config/engine/gates/closing_status.json`).
8. **Publish once.** Rust commits the completed run, one final assistant
   message, and a publication record with the notification intent together.
   That record has no separate delivery consumer today. See the Engine crate's
   [publication.rs](../crates/modules/engine/src/publication.rs).

Clients read messages and run status through the API; they do not open database
files directly.

The session-scoped progress endpoint projects saved run state and bounded
checkpoint decisions. Receipts are shown in fixed name order, not execution
order. See [api/progress.rs](../src/api/progress.rs). This
content-free view has no completion percentage or proof of goal fulfillment.
Its compaction count is the run's saved count of completed summaries; missing
counts mean zero, while invalid or excessive stored counts appear as unknown.

## Where information belongs

- **Application storage:** accounts, roles, tiers, agent catalog, and audit.
- **Agent storage:** one agent's settings, abilities, connections, and policies.
- **User storage:** that person's chats, runs, approvals, and receipts.
- **Secrets:** keys and credentials stay behind controlled interfaces. The
  gate modules receive neither.
- **Transient files:** the host `runtime/` folder (mounted at `/runtime`) holds the
  API/loop coordination folder `control/`, the tool worker socket `worker/tools.sock`
  and the broker socket `build/build.sock` ([app.rs](../src/app.rs)). They are not chat
  backups.

App Settings exposes the fixed admin account's record encryption policy through
`crates/modules/configuration/host/app_settings.rs`. Both API and loop storage writers reread the shared
Storage live file `config/storage/storage-settings.json` (`admin_database_encryption.enabled`)
before each admin user-plane write. Turning
encryption back on affects subsequent writes; previously readable records are
not converted. Application, agent, and other-user records stay encrypted.

[storage/mod.rs](../src/storage/mod.rs), the Storage crate ([lib.rs](../crates/modules/storage/src/lib.rs):
pools, schema and namespace routing) and the Access crate's
[repository.rs](../crates/modules/access/host-storage/src/repository.rs) implement these boundaries.

## Access words

| Word | Plain meaning |
| --- | --- |
| Status | Whether an account is pending, active, suspended, or disabled. |
| Role | Whether the person is an ordinary user or administrator. |
| Tier | Which models, limits, and capabilities the account receives. |
| Relationship | Whether the person owns, belongs to, or may call an agent. |
| Visibility | Whether the model can see or discover a tool. |
| Permission | Whether an action is denied, needs approval, or can run automatically. |
| Availability | Whether the tool has an installed implementation. |

These checks are separate. Visible never means permitted. A saved approval is
rechecked if access or policy changes.

## Restarts and unfamiliar terms

The API returns **503 readiness** when the loop heartbeat is stale. It can
still save an accepted message while the loop is down. The returning loop
resumes queued work. It holds an interrupted external write for review when
the outcome is unknown, and it will not publish a second final reply.

A **lease** is temporary ownership of a run. A **generation** identifies one
execution attempt. A **revision** changes with each saved run update. Together
they keep stale processes and API requests from overwriting newer progress.
An **outbox** is a durable record written with the action it describes.
A **receipt** remembers the result of a request so a retry cannot make a second
run. A **transaction** means related records are saved together or not at all.
A **digest** is a one-way fingerprint used to compare inputs without sending
or storing raw content. A **checkpoint** is a named place where the loop
records what it checked and decided.

## Current limits

The final-reply size guard is the only optional gate module; every gate runs in
Rust ([gates.rs](../crates/modules/engine/src/gates.rs); `plugins/gates/` holds only
`publication_size_guard_v1/gate.json`).
The context planner can now summarize a completed tool exchange during one
long task when earlier-turn compaction cannot make room. Rust persists the
validated summary before calling the model again; the public chat and tool history remain durable. A background user-store job
removes reasoning from the aged private interaction and completed-run recovery
records after the checkpoint commits. Small inline text attachments are accepted and stored in the
user plane with the message; their text enters context as untrusted source data.
A completed run can supply the source for an explicit session memory note.
The authenticated API saves the bounded note in the user plane. At the next
message admission, Rust freezes the eight newest notes; loop hydration puts
them beside the newest user turn as labeled source data, never instructions.
List and delete are session-scoped. Automatic memory extraction is not
implemented. An ability catalog entry does not imply its tools are registered and
callable.

Authenticated run diagnostics also expose a bounded numeric context summary from
the durable assembly report. These values measure serialized JSON bytes, not
provider tokens; transcript text, instructions and tool contents remain private.

Each call's input ceiling is the smaller of `context.max_context_bytes`
(`config/engine/loop-runtime.json`) and the model's window minus an output reserve
(8,192 tokens by default, `Context::ceiling` in the Engine crate's
[runtime/config.rs](../crates/modules/engine/src/runtime/config.rs)); optional
`model_profiles` can only lower it.

Bundled skill reads resolve current caller, agent, tier, capability level and
visibility before returning exact catalog assets. Loading never grants execution.
Live bundle validity invalidates the run cache when a manifest or skill changes;
revoked native skill text is masked from future model inputs while its encrypted
journal remains intact. Compacted history remains past evidence, not permission.

Self Editing's read_own_prompt resolves the current caller-owned session before the agent
and rechecks live access and bundle validity around bounded prompt-slot reads.
Incoming user messages can first pass the independent V3 manager in
[crates/modules/manager/](../crates/modules/manager/src/lib.rs).
With the Identity gate enabled, chat admission stores visible text and a durable
review without creating an agent run. The manager asks the Message review job's decision
model (else the Decision default) and, when that leaves the message open, makes a tool-free call to its text
model (else the System default, else the Modes default); only acceptance commits the model-facing interaction and queued run.
See docs/manager.md for states, ownership and interruption behavior.

Internal slots are omitted; locked slots and nonmanagers are reported read-only.
The separate edit_own_prompt, save_own_skill and remove_own_skill tools target
the agent of the current chat. They require the caller to own the chat, the run to
belong to it, and the caller to administer the agent (its owner or an appointed
agent administrator); live access enforces the last rule (`tool_decision_for_abilities`
in `crates/modules/access/src/authority.rs`). They compare-and-swap revisions, refuse
locked prompt slots and save idempotency receipts. Self-authored skills remain selectable only;
loading one never grants execution.

Agent Management's search_sessions
(`abilities/Core/agent_management/tools/search_sessions`) searches the sessions in
scope by keyword stems. Manual compaction runs only at the next safe
model boundary; the reasoning-filtered source segment and checkpoint save atomically in encrypted
user storage. A hash-only cleanup marker lets the loop retire older reasoning
in a separate atomic transaction. Recall pages that source after masking revocable guidance. Task
checkpoints and declarative components use run-generation fences and revisions.
The session snapshot projects components as display-only data; the chat panel
renders them as text on reload. A model-generated choice, form or approval
display does not submit an answer or authorize an action.

## Administrator coding path

`src/engine/tools/administrator.rs` composes the Administration module
(`crates/modules/administration/host`): run authority for Administrator calls and
routing of Source Control adapters. `api/repository.rs`
owns tenant repository URLs and minted encrypted credentials; `api/ability_admin.rs`
owns CAS settings. `administrator_services.rs` renews host authorization leases and
polls opt-in content-free repository notices without publishing assistant replies.
`api/administrator.rs` checks authenticated session ownership for private PNG artifacts
and notices.

Static worker dispatch loads only installed Administrator adapters. Git uses no-follow directory
descriptors and exact HEAD/review fences; PTYs retain observation sequences and
bounded output. Confined child processes run under the host-enforced boundary in
`crates/modules/engine/src/sandbox.rs`, entered through the `--sandbox-exec` launcher mode
in [main.rs](../src/main.rs); approved shell, Python and terminal commands can reach the
development checkout mounted at `/code`;
trusted supervisors cancel descendants. Diagnostics profiles and preview authentication
remain outside the shell-readable workspace. The preview proxy rechecks that the
listener belongs to the same workspace terminal before forwarding.

`build-service/host.py` is installed as a protected host
service, with a root-created Unix listener and narrow frozen-input snapshot channel.
Generated Python bytecode caches are excluded from both protected and direct image
build inputs.
The app and worker do not receive host Docker privileges. Fixed development jobs
are caller-owned, idempotent and revision fenced. Revocation cancels a pending job;
after uncertain effects it retains receipts and rollback material for reconciliation.
V3 Build's work tool records per-session source claims in the protected broker's
durable coordination registry. A final close with the current full-context digest
assigns one durable job ID for that isolated task; other open tasks may
continue independently. Changes only to `web/` release as `ui_deploy`, a hot
operation (`HOT_OPERATIONS` in `build-service/host.py`) that activates a frozen asset
revision without a Rust compile and can run beside a full build; later releases
rebase onto live source. With `scheduler.merge_queued_releases` on, queued
`build_deploy` releases with disjoint paths (at most two per owning session) share one
compile, test and deploy and keep their own receipts (`build-service/README.md`
"Merged releases"). The broker checks exact digests before changing a live
container or asset pointer. Rust
checks live installation and tool authority and renews the job's short lease.
The initiating V3 run keeps its original tool call in a durable
`waiting_external` state. Core loop recovery reads the broker's existing
task and job receipts after a restart, then saves one result under the
original call ID and queues the run. It never repeats `finish`, even when the
loop was replaced between submission and saving the job ID. This does not
depend on an optional workflow module.
The administrator Builds page reads a bounded projection of these durable job
receipts through Rust's admin-authenticated API and the protected broker. Each
new receipt records phase times and whether the pinned image build confirmed
Rust tests. UI-only receipts report Rust tests as not required. A failed image
build before test confirmation reports tests as unconfirmed.
The broker also accepts its service account (checked with `SO_PEERCRED`) for a fixed
list of operator operations; the operator identity must be a configured local operator
(`t480`), and the app can never supply local authority. The broker requires an open
task and exact source digest before checking and applying a bounded text patch. It
saves an apply receipt before the write so restart or timeout cannot silently repeat
an uncertain edit. An unregistered external editor is outside the registry, so the
digest remains the final source-race fence.

## Composer media and voice

`crates/modules/files/host/api/uploads.rs` keeps upload bytes in encrypted caller-owned documents. Pending
files can be removed with an atomic quota update; admission makes the run link
immutable. Public chat metadata is separate from model-facing excerpts.
`crates/modules/abilities/host/base/session_adapter.rs` reads text, native image descriptions or honest
metadata, never raw binary content or another conversation's uploads.

The Media crate's `host/voice.rs` owns a bounded transient voice lane per caller and conversation.
PCM16 frames use cookie/CSRF-authenticated HTTP requests with monotonically
numbered, replay-safe frames. Rust VAD ends a turn after speech and silence;
periodic partial and final transcription use the agent's pinned Voice role.
MediaRecorder is the browser fallback. Audio, quick questions, answers and
unconfirmed proposals are memory-only and expire; restart discards them.
Confirmed work enters the existing send path with a durable receipt. Target-run
and mode revisions fence changes; cancellation preserves uncertain-write recovery.
Spoken confirmations never approve a pending tool action.

Spoken replies follow the agent's `voice_output` setting (on or off, and a Kokoro
voice) and are synthesized locally by the Kokoro speech process that the Media crate's
`host/voice.rs` starts. `V3_VOICE_TTS_API_KEY` only sets `tts_available` in the voice
capabilities. Agent Voice transcription needs an audio-capable API connection;
a ChatGPT subscription connection alone cannot transcribe microphone recordings.

The focused acceptance tests are `src/api/composer_tests.rs`, provider media tests,
`tests/composer-media.test.cjs` and `web/chat/controls/composer-media.test.mjs`. These use
isolated stores and local providers. Browser and live-provider acceptance require
deployment of both matching V3 API and loop images; fixture success alone does
not establish live microphone/provider acceptance.

## Shared tool execution policy and scheduling

The Engine crate's `tools/execution.rs` owns strict per-tool settings, the vetted read allowlist, effective trusted guidance, and the cancellation-safe shared execution limiter; `src/tool_execution.rs` re-exports them for the root. Agent settings resolve from `agent_abilities.tool_execution[tool_name]`. The parent runtime wires the module and calls guidance during model context assembly; generic foreground/background dispatch uses the same acquire wrapper, while background submit and task-wait controls bypass it. Keep the permit only around actual authorized execution (background jobs hold it until actual completion), never around submission or waiting for a task handle. Rust strips reserved `_execution_mode` before actual schema validation; model mode allows optional foreground/background selection.

One executor process shares a cap of four and per-agent/tool counters across all users/sessions. Changed limits reuse counters and respect active lower ceilings. An installation-wide RwLock permits only concurrency-eligible reads concurrently and makes all other tools exclusive, protecting shared live-checkout access across agents. Resource-lock waits hold no total slot; cancellation/drop release guards and counters, removing idle tool keys. This OnceLock is process-local: multiple tool-executing processes need a cross-process coordinator for a true installation aggregate cap.

Shared bundled usage guidance is `abilities/Core/base/skills/base.skill.md`, loaded by the catalog’s standard ability-skill path; trusted effective flags come from the runtime helper. Generic background handles/completions and stop/silent/wake are distinct from V3 Build’s durable broker finish/recovery contract. Silent still notifies the user and carries leftover results to the next user turn without a loop; wake has a read-only ceiling, no mode escalation, no new background spawn, and no inherited approvals. Results remain untrusted and settings never grant permission.

Background capability and concurrency capability are separate. In addition to the six background-vetted tools, get_time, get_date, calculate, web_search, web_read, get_weather and maps_geocode allow foreground concurrency up to four and use the shared installation read guard, but cannot background or silent/wake. Other stateful discovery/native controls stay concurrency one and exclusive. The API can report max_supported_concurrency(name); omitted/null tool_execution maps or null tool entries resolve to defaults.

## Optional admin-only assembly evidence

`src/diagnostics.rs` routes to the optional `src/diagnostics_plugin` module,
which the broker includes as Rust source. Startup seeds diagnostics configuration;
API and loop refresh it every five seconds. The agent loop supplies its trusted
user Store before constructing provider or context evidence. Public users and
unscoped HTTP/server hooks are excluded. Assembly failures retain typed fixed
codes; the session diagnostic projection allowlists fields rather than exposing
raw reports. Selected-session context copies are sealed explicitly and written
through bounded background queues to the separate diagnostic archive, with
idle retention cleanup. Snapshot reads recheck fixed-admin ownership and live
session/agent authority. This evidence never authorizes dispatch or recovery.

See [diagnostics configuration and read APIs](../src/diagnostics_plugin/README.md).

## Loop settings
App → Functions uses administrator-only /api/v3/admin/loop-runtime.
Digest-fenced edits preserve unrelated settings in config/engine/loop-runtime.json.
Blank or zero removes the scheduler concurrency cap; 1–64 sets the limit.
The loop adopts scheduler changes at its next settings read without replacing
active runs. Account and queue limits still apply.

Committed run transitions feed fixed-admin metadata through `diagnostics::committed`
after the observed Store save wrappers commits.

## Direct development UI editing

The live settings file `config/webapp/app-settings.json` supports
`development.live_ui_editing` (default false). When true, the development API
serves `/`, `/app`, `/setup.html`, `/web/` and the page catalog from the checkout's
`web/` folder (`checkout_web_root` in `crates/modules/webapp/src/pages.rs`; `live_ui` and
`catalog` in `crates/modules/webapp/host/ui_pages.rs`) instead of the release.
The flag is reread for requests: save it and refresh the browser; no restart is
required. Existing encryption and diagnostic capture settings are unaffected. Invalid
configuration or a missing checkout `web/` folder falls back to the frozen release.
Set the flag false to return to the release's files. Backend code remains frozen. Direct UI edits affect the public development app
immediately; preserve them in Git and reconcile them with isolated broker tasks
before the next promotion. The mode does not register or deploy source changes.

Disable live UI editing before a broker release, whose acceptance check verifies
the frozen UI bytes; re-enable it after promotion completes.

## Automatic session names

The UI and machine messaging API share session creation and message admission.
Unnamed creation stores `New chat`. Storage naming hooks atomically derive the
`New: <60 characters>` placeholder from the first accepted user message and
queue naming alongside the first successful terminal publication.
`crates/modules/chat/host/session_naming/mod.rs` owns optional System-only dispatch and recovery;
`crates/store-host/src/naming.rs` owns encrypted state, leases and conditional commits.
Settings and defaults come from `config/configuration/prompts/session_naming.json`
(model role `session_naming`): `request_timeout_seconds` 45 per call, `attempts_per_job` 3
blank-title answers per job with `retry_delay_ms` 400 between them (a failed call instead
follows the pinned plan's backup policy: same-model retries, then Models-page backups),
`max_job_attempts` 3 jobs per session,
`recovery_retry_delay_seconds` 60 before a failed job is retried. A job snapshots these
settings when claimed. The service runs at most 2 naming workers; lease recovery runs every
60 s and picks up at most 10 expired claims per pass.

A claim or renewal sets the lease to 30 s ahead; the worker renews it every 10 s. A lost
lease ends the job without writing a title. When every attempt fails or times out, the job is
exhausted and the `New: …` placeholder is kept; a blank model answer is retried, never
published. A worker error logs only "Session naming deferred" and leaves the claim for
recovery.

The naming model call runs with no database transaction open; each storage step (claim, plan pin, lease renewal,
finish) is its own short transaction. The lease renewal (`under_lease`) and the per-second
authority check in `generate` run alongside the call and never pause it, so neither can wait
on the store's write gate while the paused call holds it (2026-12-17: that pause held the
account database's write transaction until restart).
Manual title patches lock this state, including while a naming call is running.
No assistant text enters the title prompt and no naming result enters chat history.

Targeted build cancellation flows from the Builds administrator POST route or
`buildctl cancel` to `v3_build_cancel` in the protected broker. Durable intent
precedes a per-job process signal; admitted batches stop together. Queued jobs
are terminally cancelled. After deployment effects start, cancellation stops
at a phase boundary and retains an uncertain receipt and rollback material.
Recovery reconciles outcomes and never replays uncertain writes.


## Broker source synchronization guard

The protected V3 Build broker uses release.checkout_drift to compare allowlisted
source bytes/modes with the current release and frozen task candidate. Content-free,
paginated reports are exposed in work preflight, status, job receipts and the build
dashboard. finish/decide bind explicit choices to the full comparison digest.
_start_next and the pre-effect checkpoint recheck drift; Rust finish/recovery
returns needs_decision to the model instead of waiting indefinitely.

Live diagnostics: the API's core bridge discovers the administrator-installed
`plugins/diagnostics/` package, supervises its standalone Rust process and uses
versioned UID-checked local IPC for archive writes. The loop connects to the same
socket. Removal stops new capture; earlier archive reads remain ownership checked.
See `src/plugin_packages/diagnostics/README.md` for package lifecycle boundaries.

Diagnostics config and archive now reside in the live plugin package. Core reads use fresh read-only connections to its archive; only the child initializes and writes it. Package absence never seeds new config or recreates storage.

Session naming reads its live prompt files, `config/configuration/prompts/session_naming.json`
and `session_naming/prompt.md`, through the Chat crate (`crates/modules/chat/src/naming.rs`).
Storage snapshots settings when naming queues, fences configured-role plan writes and
enforces the total claim limit. `crates/modules/chat/host/session_naming/mod.rs` uses the snapshot for prompt, role, provider-attempt
limits and timing; the run's own plans remain independent. See
workflow-foundation.md for validation bounds and recovery ownership.

## Outbound lifecycle events

Lifecycle transactions stage metadata-only notifications of the 13 kinds in `KINDS`
through `crates/host-core/src/notifications.rs` (rules and SQL in the Notifications
crate's `staging.rs` and `outbox.rs`). The API process runs the relay in `crates/modules/notifications/host/api.rs`,
which publishes bounded user staging batches into the canonical app
outbox and prunes history. Its administrator long-poll/SSE routes support
cursor backfill, gap responses and scoped revocable read credentials. Browser
authentication and event-reader bearer authentication share live administrator
checks and connection caps. See [the contract](outbound-notifications.md).
Automation subscribes to these events through `event_subscribe`; inbound webhooks
stage `webhook.received`. Private chat events retain their existing path.

## Tool-output retention

Live app defaults in config/context/tool-output-retention.json and revision-fenced Identity overrides reload each working model call. The prompt files in config/configuration/prompts/tool_output_retention/ (guidance.md, placeholder.md) hold its guidance and placeholder. Expiration defaults off. Only successful native-designated perishable reads are eligible. A metadata-only ledger belongs to user-owned session/run documents, commits with existing run fences, and inherits at execution. Active context can replace expired output with bounded recall receipts; original encrypted interactions remain intact. Promotion has a separate character budget and never grants read permission. Compaction still applies; original source evidence must be reread after edits. Disabling expiration restores un-compacted available replay, with bounded recall for older segments.

## Single-call first message

POST /api/v3/messages uses the cookie/CSRF user router. Session and chat preparation
share admission checks with the existing two-step handlers. One user transaction
commits the new session, first message, run or manager review, immutable retry
receipt and both lifecycle notification stages. Inline attachments keep existing
validation; uploaded IDs remain session-bound. See [the API contract](direct-messages.md).


### Provider call typestate

All production completion calls use `provider::CallDraft` -> `ValidatedCall`
-> `ReadyCall` -> consuming `Provider::dispatch`. The private state fields prevent
direct ready construction, and calls are neither cloneable nor persisted.
The provider-internal `crates/modules/models/src/transport/call.rs` validates the existing
transport payload and binds only that transport's required credentials.
Subscription history vectors move through preparation without another copy;
compatible bodies are translated once. Stream parsing and wire contracts stay
in the private transport adapters.

Chat, compaction, manager review, naming and media-lane callers use this boundary.
Preparation stays within the completion future's first poll; the agent loop
still first-polls under its dispatch gate after live checks and checkpoint saves.
Ready means locally prepared, not currently authorized: live policy, revocation,
cancellation, durable recovery and publication checks remain authoritative.
Recovery reconstructs ephemeral calls and does not persist credential-bearing
typestate values. Typestate does not prevent concurrent database writes or
guarantee exactly-once remote effects.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
