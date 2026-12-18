---
status: proposed
summary: Legacy backlog. Targeted ui_test checks miss a changed module's .test.cjs and dependent tests.
---

# Targeted ui_test checks miss a changed module's .test.cjs and dependent tests

Status: proposed · Lane: broker (Python) + build_work hints · Found: 2026-12 session 18730e5f

## Symptom

Task `chat-bottom-gap-footer` changed `web/chat/core/transcript-anchor.js` and
`web/chat/messages/messages.js`. The check `build_work check ui_test` with
`ui_tests: ["web/chat/core/transcript-anchor.browser.test.mjs"]` (job df1e6b7d) passed, but
the release (job 654c499c) then failed in three tests the targeted check never ran:

- `web/chat/core/transcript-anchor.test.cjs:100`: its `ResizeObserver` stand-in keeps only the
  last observer's callback, so a second observer in the module broke it.
- `web/shell/shell.browser.test.mjs:1056` and `:1117`: they assert the transcript padding that
  `messages.js` sets.

Retrying with the `.test.cjs` file in `ui_tests` was refused: "ui_tests picks only .mjs or .js
test files; ... omit ui_tests to run it". So no targeted check can cover a module's node test.

Cost: one failed release, a reopen, and a full-suite check per occurrence.

## Proposed fix

1. Accept `*.test.cjs` paths in `ui_tests`, and run them with node's test runner.
2. When `ui_tests` is given, also run every `*.test.cjs` / `*.test.mjs` in the same folder
   as a changed source file, and say so in the notice ("also ran: …").
3. Optional: list the test files that import a changed file (a simple search for the module
   path), such as `shell.browser.test.mjs` for `messages.js`, as a hint after a passing partial check.

## Acceptance

- A broker test: `ui_tests` naming a `.test.cjs` file runs it, with no refusal.
- A broker test: a partial check on a task that changes `web/chat/core/x.js` also runs
  `web/chat/core/x.test.cjs`.

Back to the [index](../index.md).
