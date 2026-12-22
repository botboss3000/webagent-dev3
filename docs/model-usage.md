---
status: living
summary: Model usage totals and analytics routes, batched totals, one report at a time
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
