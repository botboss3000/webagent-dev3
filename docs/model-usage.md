---
status: living
covers: src/api/model_usage.rs, crates/modules/storage/host/src/review_usage.rs, crates/modules/usage/src/**, crates/modules/engine/src/usage_*.rs, crates/modules/models/src/transport/meter.rs
summary: Which model each call counts under (compaction and Run status calls), model usage totals and analytics routes, batched totals, one report at a time, one record per Model catalog call
---

# Model usage

The Models pages show each model row's lifetime tokens and cost, and a usage chart.
Code: `src/api/model_usage.rs` (routes, authorization, sample collection),
`crates/modules/usage` (`Sample`, `UsageReports`, `TotalsItem`, `report_fields`),
`crates/usage-reports` (the arithmetic; its own service process in dev builds).

## Routes

| Route | Who | What |
| --- | --- | --- |
| `GET /api/v3/usage/models/totals` | signed-in user | own runs of agents they can access now |
| `GET /api/v3/usage/models/analytics` | signed-in user | the chart series for the same runs |
| `GET /api/v3/admin/usage/models/totals` | administrator | catalog-model runs of every non-test user |
| `GET /api/v3/admin/usage/models/analytics` | administrator | the chart for the same runs |

## Who sees what a call cost

A run's `known_cost_usd` is what the providers reported. `own_cost_usd` beside it is the part that models people connected
themselves cost (`record_own_reply` and `record_own_cost` in `usage_ledger.rs`; `usage_agent` keeps it in `own_cost_micros`).
**Only administrators read the cost of catalog models.** Everybody else gets the own part as the known cost, and at least
one call of unknown cost when something was left out (`hide_catalog_cost`, `crates/modules/usage/src/lib.rs`). That holds for:

| Answer | Where it is left out |
| --- | --- |
| A chat with its runs, a chat's usage, the session tree, the stream | `Held::strip_run` and `Held::usage` (`crates/modules/chat/src/controls.rs`) |
| `/sessions/stats` | `session_statistics` (`src/api/user.rs`), through the same `Held::usage` |
| Any other public run (`public_run`) | `crates/modules/engine/run-presentation` |
| An agent's Dashboard | `agent_usage`, which then reads `own_cost_micros` |
| The two `/usage/models` reports | `own_costs_only` (`src/api/model_usage.rs`); the chart's answer says `own_costs_only` when it left some out |
| Message review answers | `public_usage` in `crates/store-host`: no cost for anybody |
| The answer of `decide_with_jev` | The tool, when a catalog model answered |

Every run has `own_cost_usd` from its first counted call on, 0 when no own model answered (`record`). Runs recorded
before it existed do not say whose cost it is: it counts as unknown for everybody but administrators, except that the
Model page goes by the model such a run ended with. When such a run goes on, only its new own cost is shown.

The administrator's report is an estimate, and its page says so: what owners are charged comes from the billing
program, which counts calls and its own prices ([billing.md](billing.md)).

## Totals

Totals take one row (`entry_id`, `model`, `include_unassigned=1`) or a batch:
`items` is a JSON list of up to 100 `{entry_id, model, include_unassigned}` rows and the
reply is `{"results": [...]}` in the same order. Each batch result is exactly the
single-row result for that row (test `usage_report_one_call_matches_old_path`).

## Which model a call counts under

A run's `usage` is the total of all its calls. Two kinds of call may be served by another model
than the run's own, so the run also keeps their share per model, and both the Models pages and the
usage feed count that share under the serving model:

- **Compaction calls**: `compaction_usage`, marked as compaction in the chart, and
  `compaction_feed`, the same share for the usage feed (`record_compaction_share` in
  `crates/modules/engine/src/usage_ledger.rs`).
- **Run status calls** (the flag and note of a finished reply): `status_usage`
  (`record_status_calls` in `crates/modules/engine/src/runtime/run.rs`).

The feed (`usage_turns`, kept 35 days, and `usage_agent`, read by the Dashboards and each agent's People list) gets separate
rows for these shares when the run is saved finished, stopped, paused or parked, under their own
marks `<run>:compaction:<entry>` and `<run>:status:<entry>` in `usage_marks`; whether they are
catalog usage follows the serving model's connection, not the run's. Each call carries who added
that connection (a background compaction keeps it in its stored job). When that is unknown (a
plan or job made before it was kept, a record with no model entry), the call stays under the
run's own model and class, so an owner is never charged for their own model by a guess.
Compaction calls recorded before `compaction_feed` existed (2026-12-22) stay there too.

Model health probes (`usage_ledger::record_probe`): an answered own-model probe counts like a
normal model call for the connection owner (tokens, cost and a daily call); an answered
catalog-model probe counts for no user's limit or billing and is stored as platform usage
(`usage_daily`, scope `platform`, zero turns). See [model-health.md](model-health.md).

Calls to catalog models that are charged to the agent's owner do not count toward the daily calls of
the person who caused them (`usage_daily`, scope requester; `paid_call` in `usage_ledger.rs`,
[person-limits.md](person-limits.md#model-calls-a-day)): they add tokens and cost there but no turn.
The agent's own count includes them. The blocks of one long summary count as one call, left out only
when charged models wrote all of them. Nothing is charged unless billing is connected and charging ([billing.md](billing.md)).

Run status calls are normally made after the run is saved as `completed` and are added to it by a
second save, so a reader right at the run's end may briefly see a total without them. Every call
the model answered is counted once, also when the step then times out (60 s) or fails; a call
that never answered adds nothing, and an answer without usage counts as an unreported call. They
are still lost when the loop stops during the step, that second save fails, or the run was
changed or got its status another way meanwhile. A status call asked for before publication (the
turn-end task check) that fails no longer stops the run: its answered calls are counted and the
status is asked for again after publication. They are left
out of the daily turn counts (`usage_daily`, `docs/person-limits.md`). Runs recorded before
2026-12-22 keep their Run status calls under the run's model.

## Message review

A review is not a run, so its model calls are counted apart, in `review_usage` of the agent's own
database: one row per minute and model with calls, tokens and cost, no text and no person. Every
answered call counts: of a message, of a text that is not a message (docs/manager.md, "Texts that
are not messages") and of a test on the settings page, by the text model or the decision model. A
decision model reports no usage, so its input is estimated from the bytes sent (four to a token), its output counts
as none and its cost is unknown. Counting began with this table on 2026-12-27; earlier reviews are missing.
The table is for these reports only: charging reads `catalog_calls`, which has its own row for each
review call on a catalog entry.

The Model page of an agent adds these calls to its totals and chart for those who may edit the
agent, whoever wrote the messages; everybody else sees only their own runs. `total_review_tokens`
and the chart's `review_tokens` say how much of a model's figure they are, and the chart's
sum names it. Grouped by session they are the series "Message review". The administrator's
catalog view adds the calls of Model catalog entries over all agents, except agents of test accounts and
stopped agents. Reset and clear markers apply as to runs. Session totals and the usage
feed do not include them.

## Cost and limits

Every request collects the caller's usage samples (every non-test user's, for the
administrator view) and sends them to the usage-reports service once, with the reset and
clear markers, which applies the markers and returns the totals or the chart
(`totals_after_resets`, `analytics_after_resets`). To keep that small:

- Run views are read 200 at a time (`RUN_PAGE`) and each is dropped once its numbers
  are taken. A sample keeps only input and output tokens, known cost and the compaction
  or message review mark (`report_fields`), the only fields the reports read. The administrator view
  drops each user's non-catalog runs before reading the next user's.
- The Model page asks for its rows in batched requests of at most 30 rows (rows travel in
  the address; about 80 would pass the proxy's address length limit), sent one after
  another, and a row that re-renders while its answer is pending waits for it rather
  than asking again (`batchedUsage` in `web/components/models/v3-adapter.js`,
  `usagePending` in `model-table.js`).
- The server runs one usage report (totals or analytics, own or administrator) at a time
  per process; others wait. Before this, 13 rows × 4 re-renders gave about 55 parallel
  reports and the API container ran out of its 2 GB (2026-12-21).

Access is decided fresh on every request and nothing is shared between requests or kept
after one. The older `UsageReports` methods (`model_totals`, `apply_resets`, `analytics`)
remain on interface version 1 for compatibility; the routes no longer call them.

## One record per Model catalog call

Every call to a model of the installation's Model catalog leaves one row in `catalog_calls`
(`app.db`), from which a connected billing program charges for them ([billing.md](billing.md)). Calls to owners' own models
and to self-hosted Local models leave none. The numbers above come from runs and are not made from
this table: `usage_turns` holds what a run used, this table holds single calls, also of work that
belongs to no run (chat names, picture requests, safety checks, files read for an upload).

A row holds ids, counts and times, never text, a chat or a run:

| Column | Meaning |
| --- | --- |
| `seq`, `call_id` | Order of writing, and the call's own random id |
| `owner_id`, `agent_id`, `requester_id` | Who pays (the agent's owner; on the built-in Designer the person it works for, [billing.md](billing.md#who-pays)), the agent, and who caused the call |
| `entry_id`, `model` | The catalog's own id of the model, and the provider's name for it |
| `kind` | `reply`, `summary`, `status`, `naming`, `safety_check`, `decision`, `helper`, `image`; `other` is only the call that keeps a chat's cache warm, whose cost the payer reads on its own line ([billing.md](billing.md#what-people-see)) |
| `input`, `cached_input`, `cache_write`, `output` | Tokens; input includes both cache counts |
| `estimated`, `cost_micros` | Whether a count is estimated, and the cost when the provider names one |
| `outcome` | `completed`, `stopped` or `failed` |
| `billable` | Whether billing charged when the call was allowed ([billing.md](billing.md#three-cases)); always 0 without billing. From the same access answer as `owner_id` |
| `started_at`, `finished_at` | Unix seconds |

- **Outcome:** `completed` only when the call returned a usable answer. `stopped` when a person's
  Stop, or a message sent now, cut off a reply or a summary. Everything else is `failed`: a
  provider error, a time limit, a lost connection, a restart, an unusable decision answer, and any
  other side call that Stop cut off. A call refused before it was sent leaves no row.
- **Counts:** the provider's own report is used as it is. Without one, four bytes count as one
  token: a completed call takes its input from the request's text (1,500 tokens for each picture)
  and its output from the text received; a stopped call does the same once something was received.
  A failed call's input is never estimated.
  When a cut-off call received more than was reported so far, its output is estimated.
- **How it gets there:** the key a catalog model is called with carries who pays
  ([model-assignment.md](model-assignment.md#sources-access-and-pinning)). `CallMeter` follows
  the call from the request to its end, and its last holder hands the row to the process's
  `Recorder`, which writes it a moment later
  ([capacity.md](capacity.md#the-writer-of-catalog-calls)). A catalog call in a process without a
  recorder is refused before it is sent.
- **Kept for:** 35 days while billing is off ([billing.md](billing.md#three-cases)). While it is on,
  until billing confirmed them, and at least 7 days; billing reads them through `page`. The newest row always stays, so
  `seq` never starts again; `catalog_feed` holds a random name of this list, which shows a reader
  that the database was replaced.
- **Can be missing:** the calls of a process that was killed, or that were still going when a
  stopping process ended.

A test reads the sources and fails when a model provider is called anywhere else
(`src/runtime_tests/catalog_calls_tests.rs`). A new way to call a model goes through
`Provider::dispatch`, `generate_image` or `decide`.

## Where the code is

- `crates/modules/usage/src/catalog_calls.rs`: rows, count rules, table, writer, retention, `page`.
- `crates/modules/models/src/transport/meter.rs`: what is measured during a call.
- `crates/modules/models/src/account_catalog.rs`, `runtime.rs`: who pays and what the call is for.
- `crates/modules/engine/src/runtime/run.rs`: which calls a person stopped.
- `crates/modules/usage/src/lib.rs`, `crates/modules/engine/src/usage_ledger.rs`: the usage totals.
