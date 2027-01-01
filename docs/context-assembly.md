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

Moved to its own page: [Session task list in context](context-assembly/session-task-list-in-context.md).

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

The flag code can decide always wins (`code_flag`): an unanswered choice or form panel, or a
closed app the browser needed ([browser-page-away.md](browser-page-away.md)), is `needs_input`, unfinished background work is `waiting`, task steps left are `incomplete`;
the model's flag is then ignored (source `system`). Before publication the run saves
`closing_pending` with that code flag (or none) and whether a closed app ended the run, so the session list shows it at once with
`notification_pending: true`. A finished run keeps no input, so `needs_input` and the prompt `Continue` of the late status come from there; the session list draws typing dots in place of the note and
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

Moved to its own page: [Exact duplicate tool results](context-assembly/exact-duplicate-tool-results.md).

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
