---
title: "Session task list in context"
status: living
summary: "Session task list in context, a part of Live model-call context"
index: false
---

# Session task list in context

Part of [Live model-call context](../context-assembly.md).

The session task list (Task Progress ability) is one list per session, split into
sections of steps. This section is the whole path from storage to the model, for API
providers and for bridge harnesses.

## Data and tools

| Part | Where | What |
| --- | --- | --- |
| Rules | `crates/modules/chat/src/task_list.rs` | Sections (`s1`) and steps (`s1.2`) with server-assigned ids; statuses `open`, `in_progress`, `blocked`, `done`, `cancelled`; section notes, closing summary and plan flag; step outcome, evidence ids and `started_at`/`finished_at` (ms); one write adds or updates one section (`apply`), with the change lines and the sections it `created`, `started` and `closed` (`marks`); the gate's filing write (`gate`) and the turn-end settling (`settle`); snapshot and step line texts |
| Storage | `crates/modules/chat/host-storage/src/task_list.rs` | Current list `base_tasks:{sid}` and every revision `base_tasks:{sid}:r{n}` in the session owner's user plane, erased with the session; revision-fenced writes with a receipt per tool call (`task_list_write`) or user request (`task_list_user_write`); the user's changes wait in the current document until delivered; the snapshot view `base_tasks:{sid}:view` |
| Tools | `abilities/Core/task_progress/tools/` | `task_list_read` (overview, one section, an old revision, or the changes between two) and `task_list_write` (one section and its steps; `expected_revision` optional and not enforced, since a write changes only what it names); both core and allowed for every role |
| Plan seeding | `set_execution_mode` | Sending `plan` with no `mode` saves the plan in the current mode; leaving Plan with an approved plan adds a user-requested section from its checklist (plan flag set, no step started). Each plan is kept as its own session artifact of kind `plan`, id `plan-N` (the first free number, at most 100 per session; a retried call reuses the identical plan it saved), and its section records that id as `plan_id`. Either way the result reports the section as `task_list`, and each plan's checklist follows its own section's progress, from agent writes and panel edits; a section saved before plans were numbered has no `plan_id` and keeps the single `plan` artifact |
| Panel | `web/chat/controls/tasks-chip.js`, `GET/POST /api/v3/sessions/{sid}/tasks` | The Tasks chip (done/total) and panel with Tasks, Plan and History tabs. The Plan tab, shown only when the session has a plan, lists a Draft first while a `set_execution_mode` plan waits for approval (read from the pending run's arguments), then the saved `plan-N` artifacts newest first; plans are not listed in the Artifacts chip; everyone who sees the whole chat reads and edits it; every write adds a session event so open chats refresh |
| Texts | `config/configuration/prompts/task_list.json` | Snapshot heading and rule, empty text, step line, fold hint, user change heading, gate change heading; read live, no compile |
| Skill | `abilities/Core/task_progress/skills/task_progress.skill.md` | When to keep the list and how; loaded by default (`task_progress.skill.json`), so it is in the instructions whenever the ability is on |

## What reaches the model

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
[compaction.md, Task folds](../compaction.md#task-folds).

## API provider profiles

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

## Bridge harnesses (Claude, OpenCode, Muse, Freebuff)

The server sends bridge calls the same assembled request as a chat-completions body; the
paired client (`tools/harness-bridge/harness-bridge.py`, served at `/api/v3/harness-bridge/harness-bridge.py`) turns it into prompts for its own
harness session, which it resumes while the history only grows. Muse and Freebuff have no CLI: the
client hands each turn's prompt to a live agent as a handoff file (`answer_muse`, `answer_freebuff`)
and posts the reply JSON that agent writes.

- One Claude run is one model message (`--max-turns 1` in `claude_command`): it ends at the message that calls
  tools, because their results only arrive with the next prompt. A model that was asked to go on wrote invented
  results and judged on them. When no call reached the app (it opened an image itself, or used a tool name Claude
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
- A fold ([compaction.md](../compaction.md#compaction-layout-and-cache-reuse)) changes the history prefix, so the next call starts a fresh harness session with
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
  otherwise by the Compaction model ([compaction.md, Summarizer](../compaction.md#summarizer)); the run status call is answered by the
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
