---
title: "Model limits: the ceiling replaces the window"
status: living
summary: "Model limits: the ceiling replaces the window, a part of Compaction and model limits"
index: false
covers: crates/context-contracts/src/compaction*, crates/modules/context/src/compaction.rs, crates/modules/models/src/compaction.rs
---

# Model limits: the ceiling replaces the window

Part of [Compaction and model limits](../compaction.md).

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
[model-assignment.md](../model-assignment.md#model-facts-limits-effort-levels-and-image-input). A model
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
  + summary allowance + summary reserve + output reservation ≤ ceiling;
- per model: fixed context + summary reserve, counted as a run counts them, fit in the largest
  request (the ceiling less the output reservation). A run compares bytes, at the model's own bytes per token, so both sizes (kept at 4 bytes
  per token) grow in tokens when that figure is lower. The check uses the provider file's
  `characters_per_token`, else `CAUTIOUS_BYTES_PER_TOKEN` (2). A run measures its own figure
  after its first call, so one with denser text than that can still end with
  `summary_reserve_unavailable`. Agents already published are checked at their next publish.
  The draft view sends the figure (`bytes_per_token`), so the card repeats the check and Resolve can lower
  the output reservation for it;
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
