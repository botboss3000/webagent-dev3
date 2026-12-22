---
status: living
summary: Model usage totals and analytics routes, batched totals, one report at a time
---

# Model usage

The Models pages show each model row's lifetime tokens and cost, and a usage chart.
Code: `src/api/model_usage.rs` (routes, authorization, sample collection),
`crates/modules/usage` (`Sample`, `UsageReports`, `TotalsItem`, `model_totals_batch`),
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
single-row result for that row (test `batched_totals_match_one_request_per_row`).

## Cost and limits

Every request collects all of the caller's usage samples (every user's, for the
administrator view), applies the reset and clear markers, and sends the samples to the
usage-reports service. That costs memory in proportion to the usage history, so:

- The Model page asks for all its rows in one batched request per load, and a row that
  re-renders while its answer is pending waits for it rather than asking again
  (`batchedUsage` in `web/components/models/v3-adapter.js`, `usagePending` in
  `model-table.js`).
- The server runs one usage report (totals or analytics, own or administrator) at a time
  per process; others wait. Before this, 13 rows × 4 re-renders gave about 55 parallel
  reports and the API container ran out of its 2 GB (2026-12-21).

Access is decided fresh on every request and nothing is shared between requests or kept
after one. Samples still travel to the service twice per request (reset markers, then
totals); folding both into one service call needs a new service method and is not done.
