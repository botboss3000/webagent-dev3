---
status: living
covers: crates/context-contracts/src/compaction*, crates/modules/context/src/compaction.rs, crates/modules/engine/src/runtime/*compaction.rs, crates/modules/models/src/compaction.rs
summary: Model limits (agent-wide ceiling), folds, merges, block compaction, summary retries, major reorders, summarizer, task folds, keep-alive
---

# Compaction and model limits

Sister spec: [context-assembly.md](context-assembly.md) covers what goes into each model
call, placement, per-step guidance, the session task list snapshot and duplicate tool
results. This spec covers model limits, folds, merges, reorders, the summarizer and
keep-alive.

## At a glance

A request reads: tool definitions, instructions, then history: S1, B1, S2, B2, ..., Bn,
K, and the verbatim tail. A provider reuses its cache up to the first changed byte, so
compaction keeps everything before its newest rows byte-identical.

| Part | What it holds | When it changes |
| --- | --- | --- |
| Tool definitions | Schemas of every tool the agent may use | Only a direct change (a major reorder); see **What the tool definitions depend on** in [context-assembly.md](context-assembly.md#placement-and-cache-behavior) |
| Instructions | The agent's profile and prompt slots, skills not in the history, skill menu, Main Notes guidance and snapshot, task list snapshot | A merge or major reorder; a changed live source |
| Skill rows S1, S2, ... | The `load_skill` exchanges a fold kept, just ahead of its block | Written once by their fold; unchanged until a merge or major reorder |
| Summary blocks B1, B2, ... | One summary per fold; a merged block is labelled by the range it replaces (B1-15, then B16) | A merge rewrites the oldest ones into one |
| Trailing group K | One group after the newest block: the latest `set_execution_mode` result, one combined Main Notes change, one combined task list change | Each fold: its range starts with the previous K; the new block goes where K was and a recombined K follows it |
| Verbatim tail | Recent turns word for word | Grows each call; a fold summarizes its older part |

Events that reshape the request:

- **Fold**: summarizes history after the newest block (K included) into a new block,
  with that range's skills ahead of it and a new K after it.
- **Merge**: once the blocks pass the merge threshold, the oldest blocks and their rows become
  one block; their skills and notes go into the instructions.
- **Major reorder**: after the cache is lost or the tool definitions change, every
  retained row moves into the instructions; summarizes only if over the trigger.
- **Keep-alive** (experimental, off by default): resends the last request before the
  cache timeout; the context does not change.

## Model limits: the ceiling replaces the window

The agent sets one **token ceiling** and one **output reservation** for all its models, in
the Model page's Compaction card (`AgentCompaction` `ceiling_tokens` and `output_tokens`):
the most one call may hold, request and reply together, and the room kept for the reply.
Each model's own limit is the **Max ceiling** on its row (`ModelCompaction.ceiling_tokens`)
when someone set one, else its automatic limit or its Model Catalog ceiling. The lowest of
the agent's ceiling and the model's own limit applies. The automatic limit comes
from the first source that has it (`providers::context`): what the provider or bridge
reported, the public models.dev catalog, the provider file
(`config/models/providers/*.json` `context`), else 200,000 (`UNKNOWN_CONTEXT`). A bridge model
gets 10% less than the limit found (`harness_bridge.context_margin_percent` in
`models-runtime.json`). A Max ceiling may pass that margin but is held at the full limit
found (`ModelWindow.full_context_tokens`); with no source, any number stands. A blank one
follows the automatic limit as it changes. See
[model-assignment.md](model-assignment.md#model-facts-limits-effort-levels-and-image-input). A model
whose own limit is below the agent's ceiling uses its own limit, and the card lists it as a
notice; this is not a publish problem. A model with no known window and no agent ceiling
has no limits: the Model pages show none for it and its runs use the app's default summary
trigger with no fold point or output cap. An agent's rows have no output of their own; a
stored one is dropped. Nothing in a call, prompt plus allowed
reply, passes the ceiling.
`limits` in `crates/modules/models/src/compaction.rs` derives, in tokens:

| Value | Rule |
| --- | --- |
| `ceiling_tokens` | The agent's ceiling, capped by the model's own limit (the row's ceiling, else automatic); blank, the model's own limit. Neither: no limits, and Publish asks for a ceiling. |
| `output_tokens` (output reservation) | The agent's value, else the app file's `output_tokens`, else 64,000; capped by the catalog output, the model's published `max_output` and the ceiling less 16,384 (never below 1,024). |
| `input_tokens` | Ceiling less the output reservation: the largest request. A model that publishes a smaller input limit (`max_input`, models.dev `limit.input`, less the bridge margin) first holds the ceiling at that limit plus the output reservation, so the fold point, the trigger share and the run's hard request limit (the ceiling less the output) all follow from it, and no ceiling set by hand can pass it. The Model page shows it as **Max in**. |
| `fold_tokens` (fold point) | 98% (`FOLD_PERCENT`) of `input_tokens`: where the run stops and folds before calling. |
| `trigger_tokens` | Row's trigger, else the agent's `trigger_percent` (Summary trigger, 10–95) of the ceiling, else 60% (`DEFAULT_TRIGGER_PERCENT`), stopped at the fold point: where a background summary starts while the run keeps working. The output reservation is in tokens, so on a smaller model it takes a bigger share and can pull the fold point below the trigger share; that model starts its summary at the fold point. |

Bounds: the agent ceiling 32,768 (`MIN_CEILING_TOKENS`) to 10,000,000 tokens (`MAX_TOKENS`),
the output reservation 1,024 to 1,000,000 (`MAX_OUTPUT_TOKENS`), a row trigger at most
10,000,000; cache timeout at most 1,440 minutes. A row's own trigger stands; Publish refuses
one above the fold point. `raise_trigger` (the fix a context error proposes) holds a raised
row trigger at the fold point; more room needs a higher agent ceiling.

`AgentThresholds::apply` (`crates/modules/context/src/compaction.rs`) turns these into the
run's policy: context-contracts `Config.trigger_tokens` is the trigger, its
`ceiling_tokens` is the **fold point**, and `output_tokens` is the reservation. Name clash:
in context-contracts and `context_controls.ceiling_tokens`, "ceiling" means the fold point;
on the Model page and in `Limits` it means the model's total limit.

**Model Catalog limits.** A catalog entry may set `compaction` (ceiling, output
reservation, trigger, cache timeout) and `effort` for every agent that adds the model
(`platform_catalog::Entry`, edited per row on the admin Model Catalog page). The catalog's
ceiling, held at the model's full limit, becomes that model's own limit on each agent
(`ModelWindow::with_catalog`), so an agent's higher ceiling is held at it. Its trigger and cache timeout
fill the blanks of the agent's row (`ModelWindow::row`); once the agent or its row sets a ceiling
or output reservation, a catalog trigger past the fold point is held there. Who summarizes
stays each agent's choice: a catalog entry always
leaves `summarizer` at its default. Agents read the published catalog live
(`model_draft::catalog_source`, matched on the adopted entry's catalog id), and a run reads
the values the plan pinned at admission. A draft save refuses a catalog ceiling above the
model's full limit, a trigger above its fold point, or an effort the model does not offer
(`Entry::limits_problem`).

**Output allowance per call.** The provider counts requested output against the same
window, so `output_allowance_within` (`crates/modules/engine/src/runtime/run.rs`) sends
`max_tokens = min(desired allowance, published maximum, ceiling − prompt − 8,192)`, never
below 1,024. The run's hard request limit is the smallest of the runtime profile's ceiling,
the workflow `max_context_bytes`, and the model ceiling less this call's output budget
(in bytes at the call's measured bytes-per-token). The compaction output reservation is the
larger of the call's budget and the summary reply's (`max_summary_bytes / 4`, clamped
1,024–65,536). A reply that reaches the allowance fails the turn rather than publishing
truncated.

**Emergency fold.** If a provider still rejects a request for its window (tokenizer drift,
replayed reasoning, a mid-run model change), the run performs **one** bounded emergency
fold and resends (`context_limit_foldable`); if the compacted request still cannot fit, it
stops with a clear error.

**Verbatim tail: a minimum every fold keeps.** `Config::tail()` is `tail_percent` (default
15%) of the model's ceiling (`Config.model_ceiling_tokens`, set per call by
`AgentThresholds::apply`; without one, the fold point), never below `tail_floor_tokens`
(default 8,000). The app file's `tail_tokens` is only a safety bound, set out of the way
(10,000,000); agents have no cap. Every fold — `/compact`, Compact now with a note, the
agent's task fold, background summaries and the ceiling fold — cuts at the latest safe
boundary (a user turn or a finished tool exchange) that keeps at least that much, so the
kept tail rounds up to whole turns.
With no such boundary a requested fold has nothing to fold. The ceiling fold's hard size
target still wins: when no boundary both fits it and keeps the tail, it cuts at the earliest
fitting boundary as before. A requested fold still needs `min_fold_tokens` (default 8,000)
or more to summarize.

**Publish checks.** `publish_problems` lists every reason a model draft cannot publish; the
Model page shows them as warnings while drafting:
- the roster has a Compaction model or a Default text model to write summaries;
- every text model has a known window or a ceiling;
- per model: verbatim tail (that model's resolved tail) + summary allowance < trigger, and a
  row's own trigger ≤ fold point;
- per model: fixed context + merge threshold + verbatim tail + minimum fold ≤ trigger. With less
  room, once the summary blocks are full every fold leaves the chat back at its trigger and it
  folds again on almost every step. The Model page's markers stop at this limit on the bar (the
  agent's ceiling); a smaller model that breaks it is named.
  Publish refuses it unless the published setup already falls as short on that model
  (`allow_published_fold_room`), so an older agent can still publish other changes. A run does
  not check it;
- per model: fixed context (instructions, skills, tool schemas, measured) + verbatim tail
  + summary allowance + summary reserve + output reservation ≤ ceiling.
- per model the draft newly uses (`model_draft::grant_problems`, #435): each model it adds to
  the roster, and each model of a role appointment that differs from the published one (even
  a model already on the roster): the model is in the catalog and granted to the agent, its
  connection is granted to the agent and is not revoked, and for a role the model has the
  role's capability. These are the catalog write's own checks (`model_selection::grant_failure`),
  so Publish never refuses what the draft did not name. A model kept in an unchanged role stays
  after a grant is revoked, as the write allows. One problem per model, naming the failed check
  and a step the owner can take (add the model from My models on the agent's Model page),
  nothing about other owners or connections. When a catalog write still refuses, its answer
  names the failed check if it is one of the fixed refusals (`model_selection::refusal_reason`,
  "New roster entry is not authorized: …" or "Role appointment is not authorized: …"), else
  the general "Catalog update rejected: check roster, roles, grants and revisions".

**Units: tokens on the Model page.** Every size an agent sets is in tokens: trigger,
ceiling, output reservation, verbatim tail (percent of the ceiling and floor),
summary allowance, merge threshold (percent of the ceiling and floor), minimum fold, and two
sizes stored in bytes at `SETTING_BYTES_PER_TOKEN` = 4 (`max_summary_tokens`, up to 20,000,
and `summary_reserve_tokens`). Setting a maximum without a reserve raises the reserve to
cover it. Drafts with retired keys (`tail_tokens`, `merge_tokens`, `max_source_tokens`,
`tool_result_preview_tokens`, `fold_tasks_retained` and old `*_bytes` keys) load and drop
them, and an agent row's `output_tokens` is cleared
(`ModelCompaction::agent_row`); the Model Catalog's rows keep theirs. The app-wide `config/context/context-compaction.json` and its admin
descriptors still use bytes for the summary sizes, and keep `max_source_bytes` and
`tool_result_preview_bytes` as app-only bounds.

**Per-call limits.** Each call's policy is the app file, the agent-wide settings of the
Model page's Context compaction card, and the running model's row (limits, cache timeout,
summarizer). A model with no known window and a blank row keeps the app file's trigger,
ceiling and output allowance. Published changes apply from each chat's next call. A model
whose limits no longer hold the verbatim tail plus summary allowance pauses the run with a
message naming it.

**Context panel.** Each call's size report carries the request's layout, content-free:
`instruction_parts` (prompt, ability guidance, skills, Main Notes, task list, skill menu)
and `history_layout` (each block, the skill rows ahead of it, K after the newest, and the
tail). `context_controls` holds the call's `trigger_tokens`, `tail_tokens` (the resolved tail),
`tail_percent`, `tail_floor_tokens`,
`ceiling_tokens` (fold point), `merge_tokens` (the resolved merge threshold),
`merge_percent`, `merge_floor_tokens`, `min_fold_tokens`, `summary_tokens`,
`summarizer`, `output_reserve_tokens`, `bytes_per_token`, and `context_tokens` (the model
ceiling, else provider window, else 1,048,576), which the summary panel uses as its
denominator. The context ring uses `trigger_tokens`, the trigger resolved for the running
model (a model with a lower limit has its trigger recalculated there), so it fills to full at
the point a background summary starts. Only `GET /sessions/{id}/usage` returns the layout
(`latest.context_layout`) and `latest.compact` (`command_estimate`: `history_tokens`,
`fold_tokens`, `kept_tokens` at the cut Compact now would use, the resolved tail and
`min_fold_tokens`). The panel's bar hatches the kept tail and lists it as "(verbatim
reserved)" rows.

## Compact now

`POST /sessions/{id}/compact` (the chat's owner only), or `/compact [focus]` in the chat box, folds the oldest
history now and keeps at least the verbatim tail. A one-line `focus` (≤ 300 characters) steers the
summary; from a person whose messages are reviewed it is reviewed first ([manager.md](manager.md#texts-that-are-not-messages)). On a running chat it is stored as a `compaction_request` and runs at the next
model call (`202`, `scheduled`); on an idle chat `plan_command` must find a fold first,
then it runs as a compaction-only run. With nothing to fold it returns `nothing_to_fold`
with a reason from `command_shortfall` (live history size, what the cut keeping the tail
would fold, the minimum fold, or no cut point yet).

## Compact now with a note: whole-session re-summary

`/compact <note>` (or Compact now with a note) re-summarizes the whole session into one
block instead of folding only the history after the newest block. The API stores the
request with `whole: true` (`request_fold` in `chat/host/api/panel_answer.rs`); without a
note Compact now folds as above.

- **Plan.** `plan_whole` (context-contracts) cuts where `plan_command` would, keeping the
  verbatim tail, and summarizes everything before it from the start (`first` 0, kind
  Merge): every summary block, the skills kept ahead of them and the trailing group. The
  summary source limit does not apply. With no cut point yet it reports nothing to fold.
- **Result.** One block, then the tail. As after a merge, skills return to the
  instructions, the Main Notes and task list snapshots are rebuilt, and the server adds the
  current mode again. The block ends with a fixed pointer line (`RECALL_POINTER`) naming
  `search_this_session` (past messages) and `recall_compacted` (compacted history and tool
  results), so the agent looks up detail the note left out instead of guessing.
- **Writer.** The running model, whenever it can fork (any API or subscription model, a
  bridge whose harness forks), warm cache or cold: it already holds the session within its
  ceiling, and following a note across a session needs judgment. A cold cache costs one
  full read. If that call fails, or the model cannot fork, the Compaction model writes it
  in one call when the source fits its window.
- **Chunks.** When no single call can hold the session (the running model is too small for
  it, say after a switch, and so is the Compaction model, or there is no Compaction model),
  it is summarized in chunks (`start_chunked_whole` in `engine/src/runtime/run.rs`): the
  running model takes chunks sized to its window, the earlier summary blocks first as they
  are, and the chunk summaries are merged into one block. Every chunk and merge prompt
  carries the note; the prompt writing the final block also says it replaces every earlier
  block. Chunks the running model fails go to the Compaction model, re-chunked to its window.
  If every writer fails, the chat says so and the history is unchanged.
- **Prompt.** The summary request says the block replaces every earlier block and is one
  free-form summary shaped by the note; the note is appended as data, never an instruction.
- **Cost.** The history after the instructions changes once, so the next call re-sends it;
  tool definitions and instructions stay cached.

**In a shared chat only the owner's runs save.** A fold or reorder in a run somebody else asked for shortens that
run's own history; the session's saved summary, notes and recall segments stay as the owner's runs left
them, and its background fold is keyed by person (`of_run` in `background_compaction.rs`)
([shared-conversations.md](shared-conversations.md)).

**Recall after a fold.** Every fold, merge and whole-session summary saves the exact history
it replaced (reasoning removed, encrypted) as a compaction segment listed on the session;
every segment stays listed. The agent's `recall_compacted` tool lists segments (32 per page,
newest first, `offset_items` pages on), searches them by keyword (`query`, any word, ranked
by words matched, newest segment first, each match with its segment, item index and a short
excerpt), pages one segment (4,096 characters a call) or reads back one tool result.
`search_this_session` searches the chat's saved user and assistant messages, which
compaction never removes.

## Summarizer

The running model summarizes itself only when it made the chat's last call within its
cache timeout, its row allows it ("Itself within its cache timeout", the default) and it
can fork its own session. Every other fold, emergency folds included, goes to the agent's
Compaction model, pinned at admission (`compaction_selection_plan`, with its own backups
and `compaction_failover_state`). A self-summary keeps the chat's effort; a Compaction
call uses its row's default effort, else the provider's. Assignment of the Compaction
model is in [model-assignment.md](model-assignment.md). When Compaction and all its backups
fail, the run pauses naming Compaction. With no usable Compaction model (none appointed,
and neither the System default nor the Modes default can stand in) the running model writes every fold
(`CompactionCall::of_or_running`), except the optional fold when the cache was lost, which
is skipped. Tool outputs go into the summary source whole (no previews or stubs), and the
planner sizes cut points from them. The app file's `max_source_bytes` (4 MB) stays only as
an app-wide bound; agents have no summary input limit. A source that does not fit the
summarizing model's window, or cannot be rendered within it, goes to block compaction
instead of pausing the run.

**Summary retries.** A single-call summary longer than its limit (the smaller of
`max_summary_bytes` and `summary_reserve_bytes`) is not refused at once: the next summary call for the same source continues that conversation, with the
model's previous attempt as the assistant turn and a request to shorten it under the limit
(`note_summary_retry`, `summary_retry_input` in `run.rs`), up to `SUMMARY_RETRIES` (2) more
times. A summary still too long after that fails
the fold as before. A background summary (Compact now and task folds too) over that limit is
shortened before it is stored, by the model that wrote it, or for chunks by the models that merge
them (`merge_or_shorten` in `block_compaction.rs`). Still too long, it fails and changes nothing, its
usage counted; a requested self-summary is then written by the Compaction model.
Compact now's closing reply says a summary was made only when one was applied.
Compaction usage counts under the model that ran it
(`compaction_usage`), marked as compaction in the usage chart.

**On a bridge.** A summary call that is not a fork of the chat's harness session runs in a
session of its own (`summary_session` in `block_compaction.rs`), so it never touches the chat's
session or a reply in progress. A chat has at most four of them, one per block summarized at once,
and later summaries reuse them. Each call names a new history revision (`summary_history`), so the
bridge client starts a fresh harness session there.

**Block compaction.** A fold whose source does not fit the summarizing model's window in
one call (a large history after switching to a smaller model, say) is summarized in blocks
(`engine/src/runtime/block_compaction.rs`, splitting in context-contracts
`compaction/blocks.rs`). Blocks are sized to the first Compaction model's window and cut at
user turns, else between tool exchanges; a single step larger than a block is trimmed in
the middle, unless it holds a critical tool call. Four blocks are summarized at once, each
on the Compaction model and its backups in order; blocks they all failed are re-blocked to
the running model's window and sent to it. The block summaries are merged in order, on the
Compaction models, then the running model. A merged summary, or the summary of a single
block, that is over what the new block may hold (`Plan::summary_limit`: the smaller of
`max_summary_bytes` and `summary_reserve_bytes`) is shortened again, up to three rounds in all
(`MAX_MERGE_ROUNDS`). A summary still too long after that fails the fold as above. If the
running model fails too, the run pauses (`COMPACTION_FAILED`).

## Compaction layout and cache reuse

The layout rules live in `crates/context-contracts/src/compaction.rs`
(`retained_rows`, `apply_summary`, `summary_blocks`, `leading_blocks`).

**Fold.** Fold n summarizes the history after the last block, starting with the previous
K. It keeps, just ahead of its new block, each `load_skill` exchange still carrying its
text. After the block, as the new K, it keeps:
- the latest `set_execution_mode` exchange, unless the tail has a newer one;
- every Main Notes change from the range and the tail (server `main_notes_read-…` rows
  and the session's own `main_notes_write` results) combined into one `main_notes_read`
  exchange;
- every task list change combined into one `task_list_read` exchange.

An earlier combined row contributes its changes without its heading. Summaries leave all
of these out. Skills loaded in the tail stay where they were loaded. `summary_blocks` and
`leading_blocks` find the blocks through the skill rows ahead of them (K is history after
the newest block), for the planner, the external plan validator, the merge cut and fork
summary wording.

Why K trails: mode, notes and task list change often; one trailing group means the
request changes only from the old K onward, and the history holds one row per kind
instead of one per fold. Skills rarely change, so they stay with their block.

**Merge.** When an automatic compaction is due, the planner first checks for a merge: at
least three blocks whose summaries together pass `Config::merge_threshold()` —
`merge_percent` of the model's ceiling (default 15%), never below `merge_floor_tokens`
(default 8,000; the app file's `merge_tokens` is only a safety bound, set out of the way) —
and a merge source within the summary source limit. The cut falls just after the third-newest block,
so the newest two keep their rows. Everything before the cut is summarized into one block
(leaving out skill text, notes changes and mode results). The merged rows leave the
history, so:
- their skills join the instructions through the skill selector;
- `notes_front` increments (via the merge's `context_compacted` event), so the next call
  rebuilds the Main Notes and task list snapshots, keyed by `notes_basis`;
- if they held the only `set_execution_mode` result, the server adds a fresh one at the
  end of the history.
- the merged block starts, after its prefix, with `(Merges N summary blocks.)`, where N
  adds up the fold blocks it replaces (an earlier merged block counts its own N; a
  whole-session summary also counts its new history as one). `history_layout` reports N
  as `blocks` on the block's segment, and the context panel labels it B1-N and numbers
  the next block BN+1.

**Skills through their tool results.** A loaded skill first reaches the model as its
`load_skill` result (status `loaded`, with `text`). While that result is in the history,
`skills_in_history` (engine run loop) keeps the skill out of the instructions, so loading
a skill never changes them. Only when the result leaves the history (merge, major reorder)
does the selector place the skill among the instructions' skills.

**Main Notes through their changes.** The instructions carry the notes guidance and one
snapshot frozen between merges. Another session's write arrives as a server-added
`main_notes_read-<id>` row with the diff; this session's own write is its
`main_notes_write` result. A fold combines them, oldest first, into K and drops them from
the tail. A merge or major reorder drops the diffs and rebuilds the snapshot. Every
committed change returns the new notes `revision`, and update rows name it, so the agent
always has the newest revision for `expected_revision` without a read.

**Execution mode.** The mode arrives as a `set_execution_mode` result at session start
and whenever the user or agent changes it. The server adds a fresh one whenever no result
in the history shows the current revision. `prompts/mode_guidance.json` (`placement`):
`history` puts the full guidance in the results only; `both` (default) also puts the
turn guidance in each step's guidance message; `per_step` puts the full guidance in each
step's guidance message and leaves the results with only mode and revision.

**Worked example.** One session through three folds, a merge and a major reorder (bold
marks what is new and uncached on the next call):

| After | Tools | Instructions | History |
| --- | --- | --- | --- |
| Start | T | base, notes v12 | mode, user message |
| Skill and notes changes | T | base, notes v12 | mode, user, **load_skill A, notes diff v13, own write v14, more turns** |
| Fold 1 | T | base, notes v12 | **S1 (skill A), B1, K (mode, notes v13-v14), tail** |
| Fold 2 | T | base, notes v12 | S1, B1, **S2 (skill B), B2, K (mode, notes v13-v15), tail** |
| Fold 3 | T | base, notes v12 | S1, B1, S2, B2, **B3, K, tail** |
| Merge | T | base, **skill A, notes v16** | **M (B1 and S1), S2, B2, B3, K, tail** |
| Major reorder | **T** | **base, skills A and B, notes v17, mode** | **M, B2, B3, tail** |

## Major reorder

Triggered when the running model's cache is lost (idle past its cache timeout, or another
model made the chat's last call: a backup taking over, a mode change) or by a change to
the tool definitions, which only a direct change makes. Retained rows move into the
instructions; Main Notes becomes one current snapshot with the diffs dropped; the current
mode arrives as one fresh `set_execution_mode` exchange at the end of the history. Skills
in unsummarized history stay where they were loaded. Blocks keep their order unless over
the merge limit. A summary is made only when over the trigger. An idle session reorders at
its next call; a running one at its next model call, pausing only when a summary is
needed.

Every loop process stores the chat's last call (model and time, `model_cache:<session>`;
a reorder leaves a cold marker, and an answered keep-alive ping counts as a call); a chat
without one uses the process's memory, then its latest stored run update. Each reorder
logs `context reordered` with its reason (`idle`, `switch`, `fork`, `undo` or `tools`).

**Fold when the cache is lost.** With the agent's setting on (default), before a model's
first call after its cache was lost, the Compaction model folds everything before the
verbatim tail (as `/compact` plans it), then the reorder runs. It never counts as the
emergency fold; an agent without a usable Compaction model skips it. Off, the history
folds only above the trigger.

**Fork and Undo.** Both add `history_change` to `model_cache:<session>` (a fork's record
starts as a copy of its original's). The next call treats the cache as lost when it cannot
carry over: a summary had to be rebuilt (Undo past it, or a fork before it), or the model
is a bridge, unless it is a fork from the newest reply on a harness whose client copies
the session (Claude Code, Codex). Otherwise the idle and switch rules decide; a fork shares
its original's subscription `prompt_cache_key`. A fork keeps its original's mode, model
choice and summary (when the fork point is after it); Undo keeps a summary that ends
before the undone turn and drops the keep-alive copy; both take the task list as it stood
at their point (revisions carry `at_seq`). Full rules: [message-policy.md](message-policy.md).

## Task folds

These extend the fold for the session task list ([context-assembly.md, Session task list in
context](context-assembly.md#session-task-list-in-context)). Rules in
`crates/context-contracts/src/compaction.rs`.

**Task list changes in a fold.** A fold keeps every task list change from its range and
the tail (agent writes and user-edit rows), the previous K's included, as one combined
`task_list_read` exchange in K after the Main Notes one; summaries leave them out. A merge
or major reorder drops them and rebuilds the snapshot. Panel edits and plan seeding carry
no marks.

Fold by completed tasks (the Model page's Fold boundary, `fold_tasks_retained`) was removed
on 2026-12-21; see [roadmap-deferred/task-folds.md](roadmap-deferred/task-folds.md).

**Agent fold at a task start.** The `task_list_write` that starts a
section's first step may set `fold_earlier` (and `fold_focus`) when the agent judges the
earlier work unrelated. `task_fold_cut` cuts at the first user message after the last
closed section, never past the turn that created the new one, and the tool stores a
`compaction_request`; the next model call summarizes it in the background like
`/compact`, with no approval. The result's `fold` says whether it was requested. While a
section waits to start after a closed one, the step line adds `fold_hint`. Automatic
compaction stays the fallback.

## Cache timeout and measurement

**Cache timeout.** `cache_timeout_minutes` per model or provider in
`config/models/providers/<provider>.json` (60 when absent), overridable for a catalog model
on the Model Catalog page and per agent and model (Models page → row → Context → Cache
timeout); the agent's value wins. Provider files are read live. The
OpenCode bridge file sets 15 minutes, with per-model values from measured lifetimes
(qwen3.8-flash 5, glm-5.3 10, deepseek-v4.1-flash 20, deepseek-v4.1-flash-free and
beam-free 60); Claude bridge models use 60 (Claude Code writes 1-hour cache entries).

**Measurement.** At each main model call the engine fingerprints the tool definitions,
instructions and each history entry and compares them with the session's previous call
(`crates/modules/engine/src/runtime/cache_estimate.rs`, in memory for 256 sessions). It
records the unchanged leading bytes, bytes sent and first change in
`usage.cache_estimate`, and logs `model call cache` with the provider's cached and
cache-write tokens. Each model call has an activity row ("Model call · 102.0k in · 99.7%
cached"); the percentage is the provider's reported cached over input tokens. A bridge's
figures describe its own request (with its harness prompt and tools), so they can differ
from the estimate.

## Keep-alive

Experimental, off by default. Turned on per agent on the Models page:
the compaction bar's conversation history settings hold a "Keep-alive" switch and, while it is on,
"Stop after" (minutes) and four state switches. While on, each main model call saves its request in the session owner's
database (`crates/modules/engine/src/runtime/keep_alive.rs`): `keep_alive:{sid}` (run,
agent, timeout, last call, last real call, pending visit) and `keep_alive_request:{sid}`.
Both hold `session_id`, so deleting the session erases them, and pings survive restarts.

A loop service ticks every 30 s. Its first pass reads every account; after that each tick
opens only accounts whose keep-alive deadline in `app.db` has passed. Two minutes before the cache
timeout (at most half of it) it resends the saved request with one short user question
appended, so every earlier byte matches the cache; the answer is dropped and nothing is
saved. A bridge that can fork (Claude, OpenCode, Codex) answers from a fork of the chat's
harness session, run in the chat folder (OpenCode on a separate fork server) so the fork's
request starts like the chat's; any other bridge takes the ping in the chat's own session,
as a closing call its client keeps out of the conversation. A ping that fails because the
chat's session cannot be forked (no harness session yet) stops that session's pings. No forced tool call
is used: on Anthropic a `tool_choice` change invalidates cached message blocks.

**States and limits.** On by default for completed and needs-input/approval; off for
stopped and error. A live run is skipped (its own calls refresh the cache). Pings stop at
the limit (default and maximum 240 minutes after the last real call). Opening a session
(`POST /api/v3/sessions/{id}/visit`, once per open) writes `keep_alive_visit:{sid}`; while
the cache is warm it earns the next ping even past the limit or in a switched-off state. A
dismissed flag stops pings for good. Nothing pings once the cache is gone; stopping marks
the record stopped and empties the saved request. Each ping logs `keep-alive ping` with
its input and cached tokens.

## Where the code is

- `crates/modules/models/src/compaction.rs`: `limits`, `tail_tokens`, `raise_trigger`, `publish_problems`
- `crates/modules/context/src/compaction.rs`: `AgentThresholds`
- `crates/context-contracts/src/compaction.rs`: `Config`, `plan_command`, `plan_whole`, `task_fold_cut`, `apply_summary`, `retained_rows`
- `crates/context-contracts/src/compaction/blocks.rs`: `split`, `MAX_MERGE_ROUNDS`
- `crates/modules/engine/src/runtime/run.rs`: `output_allowance_within`, `context_limit_foldable`, `start_background_compaction`, `start_chunked_whole`, `note_summary_retry`
- `crates/modules/engine/src/runtime/block_compaction.rs`: `block_fold`
- `crates/modules/engine/src/runtime/background_compaction.rs`: `requested_plan`, `fork_message`
- `crates/modules/engine/src/runtime/cache_estimate.rs`: `decide`, `history_change`
- `crates/modules/engine/src/runtime/keep_alive.rs`: `LEAD`, `TICK`
- `config/context/context-compaction.json`: the app-wide settings; `config/models/providers/`: cache timeouts

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
