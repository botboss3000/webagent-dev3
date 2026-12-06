# Improvement specs

Working handoff documents for known improvements that have no release yet. Each
topic folder holds one or more specs a fresh session can pick up without the
conversation that found them. Find new items with the `codebase_admin` skill
`improvement_finder`; record each one here before fixing it.

## How to use a spec

1. Read the topic's `README.md` (if any), then the spec.
2. Re-verify the "Evidence" section against current source: line numbers drift.
3. Follow "Proposed fix" and "Acceptance"; release by the lane in "Release".
4. When released, set the spec's **Status** to `done (<job id or commit>)` and
   update the table below in the same patch. Delete a topic folder once every
   spec in it is done and nothing else links to it.

## Spec template

Every spec uses these headings: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Topics

| Topic | Specs | Category | Status |
| --- | --- | --- | --- |
| [broker-workflow](broker-workflow/README.md) | 6 broker gaps (manual publish, drift decide, preflight digest, idle claims, partial rebuild, notice tail) | workflow / tool failure | 1-3, 6 done; 4-5 open |
| [build-warnings](build-warnings/spec.md) | Leftover clippy and 324 unused `axum::Json` warnings | code quality | open |
| [flaky-press-browser-test](flaky-press-browser-test/spec.md) | `press.browser.test.mjs` intermittent failure | tests | open (diagnostic shipped) |
| [deferred-features](deferred-features/spec.md) | Per-tool `tool.json` publish hints; unused web module finder | feature | deferred |

Found 2026-12-06 in session "Agent output optimization" (task list s15).

Back to the [documentation index](../index.md).
