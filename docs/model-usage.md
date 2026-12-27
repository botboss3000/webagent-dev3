---
status: living
covers: crates/modules/usage/src/**, crates/modules/engine/src/usage_*.rs
summary: Which model each call counts under (compaction and Run status calls), model usage totals and analytics routes, batched totals, one report at a time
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

The feed (`usage_turns`, kept 35 days, and `usage_agent`, read by the Dashboards) gets separate
rows for these shares when the run is saved finished, stopped, paused or parked, under their own
marks `<run>:compaction:<entry>` and `<run>:status:<entry>` in `usage_marks`; whether they are
catalog usage follows the serving model's connection, not the run's. Each call carries who added
that connection (a background compaction keeps it in its stored job). When that is unknown (a
plan or job made before it was kept, a record with no model entry), the call stays under the
run's own model and class, so an owner is never charged for their own model by a guess.
Compaction calls recorded before `compaction_feed` existed (2026-12-22) stay there too.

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

The model calls of an incoming-message review are in none of these totals: a review is not a run,
and its usage stays in its own record (docs/manager.md, "When models fail"). A review of a text that
is not a message (docs/manager.md, "Texts that are not messages") keeps no usage at all.

## Cost and limits

Every request collects the caller's usage samples (every non-test user's, for the
administrator view) and sends them to the usage-reports service once, with the reset and
clear markers, which applies the markers and returns the totals or the chart
(`totals_after_resets`, `analytics_after_resets`). To keep that small:

- Run views are read 200 at a time (`RUN_PAGE`) and each is dropped once its numbers
  are taken. A sample keeps only input and output tokens, known cost and the compaction
  mark (`report_fields`), the only fields the reports read. The administrator view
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
