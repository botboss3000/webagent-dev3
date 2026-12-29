---
status: living
covers: crates/modules/context/src/assembly.rs, crates/modules/engine/src/runtime/local_time.rs, crates/context-assembly/**, crates/modules/engine/src/runtime/call_context.rs, crates/modules/models/src/transport/anthropic.rs
summary: What goes into each model call: placement, per-step guidance (with the requester's local time), task list in context, provider projection, dedup
---

# Live model-call context

Sister spec: [compaction.md](compaction.md) covers model limits (the ceiling), folds,
merges, major reorders, the summarizer, task folds and keep-alive. This spec covers what
goes into each model call and where.

The context release resolves permanent instruction identities against current sources at
every model-call boundary. Prompts, skill bodies and tool schemas participate in that
refresh; selecting a skill does not freeze its text.

## At a glance: what is in a model call and when it changes

A request is read in this order; a provider reuses its cache from the first byte up to
the first byte that changed.

| Part | What it holds | When it changes |
| --- | --- | --- |
| Tool definitions | Schemas of every installed, enabled tool the agent may use | Only a direct change; see **What the tool definitions depend on** |
| Instructions | The agent's profile (name, short name, description), its prompt slots, skills not in the history, the skill menu, Main Notes guidance and snapshot, the session task list snapshot | A merge or major reorder; a changed live source (profile, prompt, skill or menu file) |
| Skill rows S1, S2, ... | Per fold, the loaded skills (`load_skill` results) it kept, just ahead of its block | Written once by their fold; unchanged until a merge or major reorder |
| Summary blocks B1, B2, ... | One summary per fold | A merge rewrites the oldest ones into one |
| Trailing group K | One group after the newest block: latest `set_execution_mode` result, combined Main Notes changes, combined task list changes | Each fold starts its range with the previous K, puts its block where K was and a recombined K after it |
| Verbatim tail | Recent turns word for word | Grows each call; every fold keeps at least the tail (a share of the ceiling, rounded up to whole turns) and summarizes the older part |
| Per-step guidance message | Mode turn guidance, the "Now:" local time line, the one-line task state, the run status request (direct models) and, once per new run-health issue, a review prompt | Sent after the history for one call only, never saved |

Folds, merges, major reorders and keep-alive: [compaction.md](compaction.md#at-a-glance).

## Execution route and ownership

The run loop (`crates/modules/engine/src/runtime/run.rs`) hydrates native selection
identities through `hydrate_context` (`crates/modules/engine/src/context/assets.rs`),
resolves current catalog and live policy, and assembles the permitted schema set.
`prepare_capability` reads current prompt defaults and saved agent slots, then calls the
capability-context planner; `project_context` obtains safe placements and schema order
from context-assets. The host validates both results before assembly and dispatch.
Dispatch fingerprints and a synchronous source fence recheck source and authority after
credential retrieval and before the network call; repeated changes pause for review
rather than dispatching stale context.

Model calls read prompts through `runtime_prompts_at` (`crates/modules/configuration/src/prompts.rs`:
the mounted checkout first, then the call's release snapshot); validation and tests that name a
candidate use `resolved_prompts_at`. Both assemble the live
Markdown prompt files under `config/configuration/prompts` (`name.md` text, `name.json`
settings, folders nest). There is no base prompt file: an agent's instructions are its
profile, made at each call from its name, short name and description, and then its prompt slots (host-owned encrypted records, read again by `prepare_capability`; edited and
versioned as in [agent-instructions.md](agent-instructions.md), versions never sent), and
general rules live in the core Base skill.

`crates/store-host/src/context_assets.rs` keeps encrypted conversation selections scoped by agent
and requester in the conversation owner's user plane. Services compute plans from
validated snapshots; only the host commits them, with run, lease, chat and
revision fences. Selections grant no permission. Automatic dependencies are resolved from
current authority, not made permanent. The Base `context_assets` tool lists selectors and
their revision; unload requires the exact selector, `expected_revision` and a stable
`request_id`, and changes selection only.

## Placement and cache behavior

Permanent selections store identities, layout anchors, schema order and bounded
idempotency receipts, never frozen instruction bodies. Current full skill bodies are kept
without preview truncation. Temporary menus and Call/Turn contributions are rebuilt at
their lifetime boundaries.

For append profiles, surviving definitions keep safe anchors; new ones append after a
completed exchange. Schemas keep surviving order and append new permitted names
deterministically. Non-append profiles use their declared instruction prefix. The host
accounts for serialized synthetic growth once.

Synthetic instructions are a model-call projection: they never enter durable history or
the history compaction summarizes. A fold does not change the instructions; see
[compaction.md, Compaction layout and cache reuse](compaction.md#compaction-layout-and-cache-reuse).
Compaction and Undo reset layout metadata while keeping selectors and receipts. Unload is
revision-fenced.

Stable bytes and ordering preserve a provider's reusable prefix; changed live sources
deliberately change them. Placement tests do not guarantee cache hits or billing. Tool
schemas stay in each endpoint's native request field.

**Per-step guidance message.** Call-lifetime contributions (the mode's turn guidance, the
task step line, the run status request, a one-call review prompt for a new run issue) are
joined into one message in the profile's instruction role and appended after the history
for that call only. It is never saved, so the next request differs only from that point.

**The local time line** (`crates/modules/engine/src/runtime/local_time.rs`). Every call adds
`Now: Wed 23 Dec 2026, 14:05 in Europe/Berlin (the local time of "Ana", who started this
run).`, to the minute. The display name is self-chosen, so it is put on one line in quotes,
without control, invisible or quote characters, at most 64 characters. For somebody whose messages are
reviewed ([manager.md](manager.md)) the line says "the person" instead. The zone and name belong to the run's requester (in a shared chat
the person whose message started the run; an automation's requester, read again at each run)
and are read once per run: a zone the person chose on the account page wins, then the browser
zone sent with the message (`time_zone` on the message; a guest's only source, kept on the
run and never stored on an account), then the zone the app saved from the browser. A missing,
unknown or over-64-character zone gives the time in UTC with "time zone is unknown; ask before
using local times". The account zone is set by `PUT /auth/time-zone {time_zone, source}`
(`manual` always writes, `browser` never replaces a manual choice; guests refused) and shown
on the account page. Another owner's agent learns only the time of the person chatting with
it.

**Who is speaking.** In a chat with several people the text the model reads of each new message
starts with a server's line naming its writer, and every call carries one Call-lifetime line saying
whose words count as the owner's (`crates/modules/engine/src/runtime/speakers.rs`). Earlier messages are not
rewritten, so the cached prefix stays; a chat with its owner alone gets neither line. A summary of labelled messages is
asked to keep who said what. Rules: [shared-conversations.md](shared-conversations.md).

**A person who sees the chat only from joining.** A run they asked for is assembled from the messages from
their starting point on (`shared_model_context` in `crates/store-host/src/participation.rs`): no saved
summary, notes or task list of the whole chat, and the tools that reach the earlier part are left out of its tool
list. Rules: [shared-conversations.md](shared-conversations.md), "Seeing only from joining".

**What the tool definitions depend on.** The tool list is every installed tool of an
ability that is not Off, minus tools switched Off, abilities removed from the session and
tools the caller's permissions deny, with fixed per-agent schema edits (web search
providers, `start_session` without delegation). It changes only when a user or
administrator acts: switches an ability or tool Off or on, removes an ability, changes
permissions or those settings, installs, enables or disables an optional package, or
releases a changed tool. An ability's `on_request` or `loaded` mode decides only whether
its skills are in the instructions. Optional packages (Automation, notifications, MCP,
Optimization) count as present while installed and enabled, whatever their health
(`module_enabled`, `mcp_installed`, `optimization_installed` in
`crates/modules/abilities/src/ports.rs` take no health input); a call made while a package
is unhealthy fails at execution (`crates/modules/extensions/host/modules.rs`). Reason:
a tool list that followed health flapped and forced a cache-losing reorder
([compaction.md, Major reorder](compaction.md#major-reorder)).

**Skills stay through transient failures.** A visible or loaded skill's text changes only
on the same direct changes or an edit of the skill file. A `load_skill` result is never
shortened to the tool-result preview (`crates/modules/context/src/retention.rs`), since
the instructions leave that skill out while its result is in the history. A failed skill
read mid-write reuses the last text (`last_skill_text` in
`crates/modules/abilities/src/catalog.rs`); an ability turns absent only when two checks
at least 2 seconds apart both miss it. A failed comparison of the live checkout keeps the
previous drift (`src/ability_drift.rs`). A failed own-skill read retries, then pauses the
run.

## Session task list in context

The session task list (Task Progress ability) is one list per session, split into
sections of steps. This section is the whole path from storage to the model, for API
providers and for bridge harnesses.

### Data and tools

| Part | Where | What |
| --- | --- | --- |
| Rules | `crates/modules/chat/src/task_list.rs` | Sections (`s1`) and steps (`s1.2`) with server-assigned ids; statuses `open`, `in_progress`, `blocked`, `done`, `cancelled`; section notes, closing summary and plan flag; step outcome, evidence ids and `started_at`/`finished_at` (ms); one write adds or updates one section (`apply`), with the change lines and the sections it `created`, `started` and `closed` (`marks`); the gate's filing write (`gate`) and the turn-end settling (`settle`); snapshot and step line texts |
| Storage | `crates/modules/chat/host-storage/src/task_list.rs` | Current list `base_tasks:{sid}` and every revision `base_tasks:{sid}:r{n}` in the session owner's user plane, erased with the session; revision-fenced writes with a receipt per tool call (`task_list_write`) or user request (`task_list_user_write`); the user's changes wait in the current document until delivered; the snapshot view `base_tasks:{sid}:view` |
| Tools | `abilities/Core/task_progress/tools/` | `task_list_read` (overview, one section, an old revision, or the changes between two) and `task_list_write` (one section and its steps; `expected_revision` optional and not enforced, since a write changes only what it names); both core and allowed for every role |
| Plan seeding | `set_execution_mode` | Sending `plan` with no `mode` saves the plan in the current mode; leaving Plan with an approved plan adds a user-requested section from its checklist (plan flag set, no step started). Each plan is kept as its own session artifact of kind `plan`, id `plan-N` (the first free number, at most 100 per session; a retried call reuses the identical plan it saved), and its section records that id as `plan_id`. Either way the result reports the section as `task_list`, and each plan's checklist follows its own section's progress, from agent writes and panel edits; a section saved before plans were numbered has no `plan_id` and keeps the single `plan` artifact |
| Panel | `web/chat/controls/tasks-chip.js`, `GET/POST /api/v3/sessions/{sid}/tasks` | The Tasks chip (done/total) and panel with Tasks, Plan and History tabs. The Plan tab, shown only when the session has a plan, lists a Draft first while a `set_execution_mode` plan waits for approval (read from the pending run's arguments), then the saved `plan-N` artifacts newest first; plans are not listed in the Artifacts chip; everyone who sees the whole chat reads and edits it; every write adds a session event so open chats refresh |
| Texts | `config/configuration/prompts/task_list.json` | Snapshot heading and rule, empty text, step line, fold hint, user change heading, gate change heading; read live, no compile |
| Skill | `abilities/Core/task_progress/skills/task_progress.skill.md` | When to keep the list and how; loaded by default (`task_progress.skill.json`), so it is in the instructions whenever the ability is on |

### What reaches the model

| Item | Placement | Lifetime | Changes when |
| --- | --- | --- | --- |
| Snapshot | Instructions, right after Main Notes (definition `session-tasks-{revision}`) | Frozen per `notes_basis` | A rewind, a merge or a major reorder rebuilds it from the current list |
| Agent writes | The agent's own `task_list_write` call and result in the history (new revision, change lines, `created`/`started`/`closed`) | Durable | Each write |
| User edits | A server-added `task_list_read-<id>` exchange (`changed_by: the user`, the revision and its change lines) at the end of the history before the next call | Durable, delivered once each | Each panel edit |
| Step line | Per-step guidance message: `Session tasks: s1 "Title", 2 open, active s1.2 "Label", next s1.3 "Label".` (each open section with unfinished steps) | One call, never saved | A step starts or finishes; it carries no revision |
| Gate filing | The task gate's filing reaches the history as a `task_list_read-<id>` row under `gate_change_heading` | Durable, delivered once | The gate filed unfiled requests before a tool call (docs/tool-policy.md) |

The list belongs to the session: the runs of every participant who sees the whole chat get the
snapshot, step line and reminders, and the agent's tool calls in them write the session owner's list. A
run of somebody who sees the chat only from joining gets none of it and no task gate.

**Turn end.** When a final reply publishes, the server settles the list once
(`settle`, saved with `by: turn_end`): requests still unfiled are set aside as answered in
the reply, and every open section whose steps are all done or cancelled (or that has none)
closes with the reply as its summary; a blocked step keeps its section open. This change is
not delivered to the agent as a row; the step line of the next call shows only sections
still open, and the snapshot shows the closed section after its next rebuild.

**Turn-end check.** Before that, a reply that would leave a step open or in progress (or,
after `steps_after_calls` tool calls of work, an open section with no steps) and that names no
blocker (`docs/task-progress.md`) does not end the turn: it stays
shown as the run's live message and the next call's per-step guidance message carries
`turn_end_nudge` after the step line (`run["task_nudge"]`, cleared when the model answers).
At most `turn_end_nudges` per turn (Task Progress setting, default 2); then the turn ends and
`closing_left` joins the run status request. Each reminder is one extra model call; nothing
else is added to the history. The reminded reply's assistant message carries `step_end`
(provider-contracts `STEP_END`, stripped before any provider sees it), so chat-completions
endpoints and bridges give the next step's tool calls a message of their own instead of
joining them to it: the history already sent stays unchanged. Details: docs/task-progress.md.

**Folds.** A fold keeps task list changes in its trailing group, and a task start can
fold earlier work (Fold boundary by tasks, agent fold): see
[compaction.md, Task folds](compaction.md#task-folds).

### API provider profiles

The host assembles one request per call and the provider profile places it
(**Provider-specific projection**): OpenAI subscription sends Responses items with the
instructions, snapshot included, in the developer role; DeepSeek and other compatible chat
endpoints send chat completions with them as leading system messages.

- The per-step guidance message, with the step line, is appended after the history in the
  profile's instruction role for that call only, so the cached prefix ends just before it.
  The Claude API profile merges that message into the last user turn, but puts its explicit
  cache breakpoint on the last history block before it, so its cached prefix also ends just
  before the per-step message.
- Agent writes and user-edit rows are ordinary function call and output items, so they
  extend the cached prefix like any tool exchange.
- The snapshot changes the instructions only at a rewind, merge or major reorder, which
  rewrite the start of the request anyway.

### Bridge harnesses (Claude, OpenCode, Muse, Freebuff)

The server sends bridge calls the same assembled request as a chat-completions body; the
paired client (`tools/harness-bridge/harness-bridge.py`, served at `/api/v3/harness-bridge/harness-bridge.py`) turns it into prompts for its own
harness session, which it resumes while the history only grows. Muse and Freebuff have no CLI: the
client hands each turn's prompt to a live agent as a handoff file (`answer_muse`, `answer_freebuff`)
and posts the reply JSON that agent writes.

- One Claude run is one model message (`--max-turns 1` in `claude_command`): it ends at the message that calls
  tools, because their results only arrive with the next prompt. A model that was asked to go on wrote invented
  results and judged on them. When no call reached WebAgent (it opened an image itself, or used a tool name Claude
  refuses), the same session goes on (`run_claude`). For every
  harness, text beside tool calls that copies the transcript labels (`[tool result …]`) is dropped (`parse_reply`).
- The snapshot travels in the instructions; on a resumed session a changed instruction text
  is sent to the harness as a text diff.
- The per-step guidance message is stripped from the recorded history and re-sent only when
  there is a new user message, its text differs from the last copy, or the session is fresh;
  each copy stays in the harness transcript. A turn-end reminder changes the text, so it
  reaches the harness (at most `turn_end_nudges` copies per turn), with the reply the
  harness just gave as the new item before it. A bridge's run status call runs before
  publication when a reminder is possible, so a reply that asks the user ends the turn. Because the step line has no revision and
  changes only when a step starts or finishes, copies appear only at those points.
- Agent writes and user-edit rows reach the harness as new items rendered as text; the
  harness model sees ids on tool results (`[tool result <id>]`) but not on its own calls, so
  `evidence` should name result ids. Step times record the evidence window without ids.
- A fold ([compaction.md](compaction.md#compaction-layout-and-cache-reuse)) changes the history prefix, so the next call starts a fresh harness session with
  the compacted history (or a fork of a checkpoint session where the harness supports it).
  The call names the latest fold (`webagent_history.fold`, its compaction segment); any
  other rewrite (an Undo, a changed earlier message) starts a plain fresh session, since a
  harness fork tells the model it is a copy whose original may still be running. A
  checkpoint fork's first prompt says it is the same chat, continued.
- Usage-limit resume: with `auto_resume_on_usage_reset` on for the failing model (a per-model
  flag on the catalog entry or the owner's My Models entry, bridge models only, off by default;
  a switch under the Aliases note in the model's row details, shown on the catalog page and for
  the caller's own bridge models; an adopted catalog model carries the catalog's value, and the
  retired app-wide backup-policy key is ignored), a bridge usage limit with no backup model left
  parks the run until the provider's reported reset plus a margin of 2 min that doubles on
  each wait up to 30 min, or, with no reset time, for 15 min, 30 min, then hourly
  (`failure.rs`, at most eight waits per run, none beyond 8 days, never after a reply started
  or with an uncertain tool effect). A client error whose text says "hit your … limit" is a
  usage limit whichever side reported it, and its "resets 2am (America/Detroit)" is read in
  that zone from `/usr/share/zoneinfo` when the client reported no reset time
  (`harness_bridge.rs` `failure_of`). The run then re-sends the same turn: the session's `usage_resumes` counter is
  added to `webagent_history.revision`, so the client starts a fresh harness session with
  no script change, while the session's own `history_revision` and caches stay as they
  were. If a background summary is running, the first resumed call waits for it and sends
  the folded context. The chat's activity log shows a "Usage limit reached · resuming…"
  row, a `usage_resumed` row (revision sent, fold, whether it waited for a summary) and,
  when the wait is allowed but not possible, a `usage_reset_unscheduled` row naming why.
- Private requests never enter the chat's harness session: a background summary is answered
  from a throwaway fork on Claude, OpenCode and Codex while that model's cache is warm, and
  otherwise by the Compaction model ([compaction.md, Summarizer](compaction.md#summarizer)); the run status call is answered by the
  Run status model in its own session on every route. See **Run status (flag and note) stays out of
  context**. Voice, image description, attachment, Scout and critical guard calls (`engine/src/runtime/lane.rs`)
  run in side sessions on a bridge (`<chat id>-side-<process>-<number>`): calls at once each have
  their own, later calls reuse the names, and each call starts a fresh harness session.
- Every WebAgent tool reaches the harness model as a full native tool definition, so it can
  call any listed tool and load its skill by name. OpenCode runs its tool server with code
  mode off (`"codemode": false` in `opencode_config`); Claude runs with tool search off
  (`ENABLE_TOOL_SEARCH=false`, `CLAUDE_ENV`), which otherwise shows the model only deferred
  tool names. Each call writes the server's tool list to the chat's `tools.json`: a Claude
  call starts a new process whose tool server reads it, and OpenCode restarts its tool
  server when the file's digest changes, so an added or removed tool reaches a resumed
  session at its next call. The tool definitions lead the provider's request, so such a
  change costs that call its cached prefix; the tool list changes only on a direct change
  (see **What the tool definitions depend on**).

## Run status (flag and note) stays out of context

Each finished run leaves a status for the session list: a flag (`complete`, `needs_input`,
`waiting`, `unverified`, `failed`; the app sets `incomplete` when task work is left after the
last turn-end reminder) and a one-line note of about five words, at most `max_chars` (100),
cut at a whole word with "…" when longer. The flags, the closer
prompt and the attempts live in `config/engine/gates/closing_status.json` and
`closing_status.md`; Agent Identity turns the status and its parts on or off. Nothing
about it is ever part of a model call's history, and the reply is never held for it
(`crates/modules/engine/src/runtime/run.rs`, `crates/modules/engine/src/gates.rs`).

The working model never labels its own run and is never asked to. One status call, on every
route, goes to the **Run status** model (pinned at admission in `run_status_selection_plan`,
see [model-assignment.md](model-assignment.md#each-use)) in its own session
`<session>-closing`, never the chat's; on a bridge every call starts it fresh. It gets a short request: the message that started the
run (`request_text`, saved at admission) and the final reply, with no tools and no history.
A failed call follows the backup policy on that plan (same-model retries, then the entry's
Models-page backups) on a local cursor, without pausing the run. The answer's flag and note
are read each on its own (`read_closer`): filler lines are skipped, the note ends where an
inline `flag:` starts, and a valid half is kept while the other is asked again, every retry
asking for both, up to `closer.attempts` times. A flag that never comes gives the fallback
(`unflagged`, source `system`); a note that never comes reads "Summary note not available".
The whole call has a 60-second deadline (`closing_call`): a call that times out, errors
(including a model that is not authorized or a plan that cannot be prepared) or gives no
status still writes that fallback, with a `closing:` activity row naming the error, so the
pending-note marker always clears. Failed, stopped and cancelled runs get their flag from code
and make no call.

The same call also asks for up to `suggestions.max` (3) `suggest:` lines: short next prompts
(about `target_words` words, at most `max_chars`) the user could send. `read_suggestions` keeps
them (deduplicated, clipped) in `closing.suggestions`; the run view and the chat's public run
(`public_run`) carry them, and the `run-activity` control above the composer
(`web/chat/controls/run-activity/`, placed by `config/web/chat/chat-footer.json`) shows them as
one-click chips after a completed run. Failed or stopped runs show its fixed `failed_prompts`
(Retry, Continue) instead, with no model call. Suggestions exist only when
the status call runs, so an agent with both the status flag and the note off gets none.

The flag code can decide always wins (`code_flag`): an unanswered choice or form panel is
`needs_input`, unfinished background work is `waiting`, task steps left are `incomplete`;
the model's flag is then ignored (source `system`). Before publication the run saves
`closing_pending` with that code flag (or none), so the session list shows it at once with
`notification_pending: true`; the session list draws typing dots in place of the note and
leaves the flag blank until one is set (`web/chat/controls/session-dropdown/row.js`).

The status call runs once per run, after publication, for the reply that really ends it. A reply
that leaves task steps open first goes through the turn-end check (`docs/task-progress.md`), whose
flag check asks for a flag alone: the Decision default model answers one fixed question
(`runtime/turn_flag.rs`), else the Run status model answers a flag-only status call. A reply that
gets a reminder therefore has no note or suggestions of its own. `task_left_flag` turns
`complete`/`unverified` into `incomplete` when task work is left after the last reminder.

A model can still end a reply with `flag:`/`note:` lines (copied from old guidance or a test
log). `reply_trailer` cuts such a trailing block from every final reply; it never sets the
status.

The late status is recorded once on the finished run (`save_run` kind `closing_status`,
which may change only `closing`, `closing_pending`, its usage and activity rows) and copied to the session
list, unless a newer run's flag is already there. Each attempt is a `closing:` activity
row; context assembly skips those steps. A user's next message never waits for it.

The status task lives only in the loop process. When the loop stops after publication and
before the status is recorded, start-up recovery finds the run among the account's newest 20
completed runs (the run view's `closing_pending` mark) and, once the run is 120 s old (past the
task's 60 s deadline, so a task still running in another loop finishes first), records the
fallback status through the same record-once save, with a `closing:` row naming the restart.
The model is not asked again; a status already recorded is kept and nothing is written twice.

## Provider-specific projection

provider-projection emits bounded references into host-supplied items. The shared
contract validates coverage, ordering and identity; the host reconstructs content
and retains endpoint, credential, transport and publication authority.

| Provider profile | Placement and replay |
| --- | --- |
| OpenAI subscription | Responses items, developer instruction placement, subscription session cache key |
| DeepSeek | Chat-completions system placement, implicit prefix caching, original DeepSeek reasoning replay (an empty string on turns with none) |
| Other installed compatible chat endpoints | Their existing chat-completions prefix profile, without foreign reasoning fields |
| Typesafe | Decision profile; ordinary chat projection is rejected |

DeepSeek's thinking mode requires `reasoning_content` on every assistant message when
the request carries tools: a call after an assistant turn that carries none is rejected
with provider HTTP 400. Materialization therefore always sets the field for DeepSeek,
replaying the original reasoning where a turn has one and an empty string where it has
none (server-added `task_list_read`/`main_notes_read`/`set_execution_mode` rows and
history imported from other providers). Thinking disabled
(`thinking: {"type":"disabled"}`, effort `none`) or a request without tools imposes no
requirement, and an empty string is accepted in both modes. The live DeepSeek tool-loop
journey in docs/ui-journeys.md exercises this.

These are installed protocol profiles in crates/provider-contracts, not
model-selectable formatting or permission overrides. No new endpoint is enabled
by a component result.

## Drop-in components and configuration

| Component | Shared contract / implementation / service | Operation |
| --- | --- | --- |
| context-assets | assets-contracts / context-assets / assets-service | assets.plan v1 |
| capability-context | capability-contracts / capability-context / capability-service | capability.prepare v1 |
| provider-projection | provider-contracts / provider-projection / provider-service | provider.project v1 |

Crate package names have the webagent- prefix. Each descriptor under
plugins/engine declares the corresponding service, pure implementation, contract,
engine-service transport, Cargo.toml and Cargo.lock as build inputs. Each has no
runtime component dependency. Limits are 16 MiB request and response, 30 seconds,
and one concurrent request per service. The private-pipe limit includes framing.
The provider contract currently allows a payload up to the same 16 MiB value,
so envelope overhead creates a small linked/live discrepancy near that ceiling.
Exact maximum-size equivalence is not claimed (open correction). A service generation is reused; each
ability does not require a new host connection.

Default linked-context builds call implementation libraries directly. Live builds
disable defaults and enable live-context, resolving independently sealed service
artifacts. Compatible implementation replacements use the engine publication
lane. Contract/registration changes require coordinated consumer validation.
Implementation versions are 0.1.1; the context-assembly interface is version 2.

Runtime data-root config/engine-components.json owns revisioned availability;
source config/engine-components.json initializes only an absent file. The
authenticated engine-component controls fence runtime and catalog revisions.
Deliberate withdrawal pauses accepted work at the relevant component boundary,
without a linked fallback. Restoration rechecks authorization and resumes only
eligible host-marked component pauses. Manual pause, cancellation and uncertainty
remain stopped. A run whose own request is larger than the component accepts
(`max_request_bytes`) is no outage: it ends as failed at once (`end_too_large`), and the
component stays available to other runs.

## Exact duplicate tool results

Every call executes and saves its complete original output. Suppression changes
only model-facing context. Match the same tool, canonical JSON inputs and
host-resolved session/agent/requester/workspace scope, then compare complete
original result text exactly. Object keys are canonicalized for input identity;
result timestamps, array ordering, domain IDs and embedded result metadata are
not normalized. Interaction-row metadata and transport correlation are separate.
The component receives each result's fingerprint and size, never its text, so its request
does not grow with the size of the results (#782); the host holds the texts and checks that a
replaced result and its reference are exactly equal.

Unrelated calls never evict earlier results. Changed results and errors reset
only their matching sequence; errors stay full. The first full result remains
the primary until compaction. Later successful exact repeats become references
only when their serialized replacement is smaller. Recorded call order controls
selection even in parallel batches. Assignments persist across turns, restart and
provider changes. Toggle/allowlist/template edits affect future observations;
previously emitted placeholders stay stable until compaction.

Successful compaction ([compaction.md](compaction.md)) promotes the latest surviving occurrence in each unchanged
sequence to full. Earlier survivors may reference it forward, but every reference
points directly to a full result in that assembled context. Folded changes/errors
remain reset barriers. The host reconstructs and verifies authorized originals,
expands summary evidence, and pauses if provenance cannot be verified. Recall
returns stored original output; it never moves primaries or rewrites placeholders.
Ordinary preview/envelope limits remain separate; no provider cache-hit, billed
cost or latency improvement is claimed by these correctness tests.

The list of outputs and assignments behind this is kept between runs in a record of its own,
`session_projection:{sid}`, that the chat's session record names by revision and digest, so the
session record does not grow with it. A run save writes both together, only when the list
changed and never an older revision over a newer one. A chat last saved by an earlier release has
the list in its session record until the next change. Undo removes the list, a fork starts
without one, and permanent deletion removes the record. The release that first read this record
(issue #503) is the oldest one to go back to: an undo by older code would leave it.

### Controls and required live prompt

Identity's **Suppress identical tool results** defaults enabled. Each tool's
Abilities panel independently includes/excludes it through **Suppress identical
results**. Default inclusion is file_read, file_list and file_search; all other
tools default excluded. Inclusion grants no
permission and never skips execution. Lifetime/budget eviction remains separately
preserved as **Under development · Experimental — disabled**; effective forces
that policy off while retaining saved settings.

Identity uses /api/v3/models/agents/{id}/identity with revision. Tool inclusion
uses /api/v3/agents/{id}/abilities/{ability}/tools/{tool}/result-deduplication with
expected_revision and included. Manager authority, tenant scope, catalog identity
and stale-write rejection remain host checks. Agent tool_result_deduplication
policy and tool_result_deduplication_tools overrides have separate persisted
namespaces. The ability API projects the tool map as tool_result_deduplication.

Config: config/configuration/prompts/tool_result_deduplication/placeholder.md
ships the required value. dedup_template reads the live file at each
model-call boundary; it does not consult
embedded defaults or alternate text. Supported variables are {current_call_id},
{reference_call_id} and {tool}. Empty text, malformed braces, unsupported variables
and templates over 8192 bytes are rejected. Prompt files are bounded to 64 KiB each, edited
in place and need no Rust compilation. Enabled suppression with missing/invalid configuration
pauses before model dispatch. New placeholders capture current validated text;
compaction can use captured assignment configuration when policy is later off.
That captured configuration is not a hardcoded/alternate-template fallback.

### Planner and host connections

| Functions / source | Purpose and boundaries |
| --- | --- |
| context-contracts/tool_results::canonical, key, fingerprint | Canonical input/scope identity and exact-text fingerprints; never normalize result content. |
| validate_template, replacement | Validate required syntax, substitute variables once and compare serialized sizes. |
| context-assembly/tool_results::project; context-contracts/tool_results::validate_plan | Plan and independently validate sequence resets, stable prefixes, bounded state and direct full-result references. |
| context retention: dedup_policy, dedup_included, dedup_template | Resolve fresh host-owned policy, per-tool inclusion and mandatory live text without granting tool authority. |
| dedup_scope, record_dedup_origin | Capture existing call/run identity, scope and original hash before pending state is cleared; native names come from recorded calls. |
| dedup_prepare (production calls `dedup_prepare_bounded`, `crates/modules/engine/src/context/retention.rs`) | Recover authorized journal originals, reject ambiguous/mismatched provenance, order observations, invoke linked/live planner, validate and persist through run fences. |
| dedup_summary_source, dedup_config_fingerprint | Expand original summary evidence and fence changed policy/template/inclusion at model dispatch. |
| pause_dedup | Preserve input; use a restorable component marker only for unavailable context-assembly, otherwise report projection/configuration error. |
| storage/activity::tool_result_origin, tool_result, tool_call_record | Resolve session-scoped immutable output and native call identity; reject ambiguity. |
| history/session storage and Base recall_adapter | Carry projection state between turns, mark compaction/history rebase and recall original output without reference mutation. |

The planner uses tool_results contract version 1, the webagent-context-assembly
library and existing webagent-context-service prepare envelope. Stable builds link
the library; live builds reuse the confined component generation. It adds no
per-ability connection. context-assembly remains context.prepare interface 2,
implementation 0.2.1. Its catalog declares service/implementation/contracts, Cargo
inputs and context-compaction config as build dependencies, no runtime component
dependencies, one concurrent request, 16 MiB framed request/response and 30 seconds.
Configuration, credentials, permissions, scope, encrypted persistence, original
reconstruction, final validation and run authority remain in the host.

## RPC execution metadata

Worker protocol 2 returns an outer version/id/result envelope: the worker checks version
before execution, the host checks version and correlation before accepting a result. The
build host keeps its flat protocol; `host_reply` removes only its known outer routing id.
RPC IDs correlate wire exchanges only; model tool-call IDs still bind placeholders,
results and recall, and interaction sequences still identify durable activity.

Version-1 execution metadata stores `rpc_calls` for the fixed peers tool-worker and
build-host (at most 256 entries, control-free IDs up to 128 bytes).
`Store::attach_execution_metadata` encrypts it into `interactions.execution_metadata` in
the original result transaction, scoped to session/run/step. Authenticated private
activity shows it beside the output; public chat is not hydrated from it, and old history
is not backfilled.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
