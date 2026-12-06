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
   update the table below in the same patch. Once every spec in a topic is done,
   write `archive/<topic>.md` with completion notes (dates, jobs, commits), delete
   the whole `<topic>/` folder (specs and any other files), drop its table row and
   add an Archive line. Leave no empty topic folder behind: Git does not track
   empty folders, so after the release also `rmdir` it in the live checkout if a
   removed folder is still there.

## Spec template

Every spec uses these headings: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Topics

| Topic | Specs | Category | Status |
| --- | --- | --- | --- |
| [build-warnings](build-warnings/spec.md) | Leftover clippy and 324 unused `axum::Json` warnings | code quality | open |
| [flaky-press-browser-test](flaky-press-browser-test/spec.md) | `press.browser.test.mjs` intermittent failure | tests | open (diagnostic shipped) |
| [deferred-features](deferred-features/spec.md) | Per-tool `tool.json` publish hints; unused web module finder | feature | deferred |

## Archive

- [broker-workflow](archive/broker-workflow.md): 6 broker gaps, all done 2026-12-06.

Found 2026-12-06 in session "Agent output optimization" (task list s15).

Back to the [documentation index](../index.md).
