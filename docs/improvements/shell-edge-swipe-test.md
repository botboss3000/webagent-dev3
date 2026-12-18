---
status: open
summary: Legacy backlog. Phone edge-swipe browser test fails though the feature works.
---

# Shell edge-swipe browser test fails

## 1. "phone edge swipes switch between the main page and the chat, kept in the address"

**Status:** open

**Category:** failing test (product or fixture unknown)

**Symptom:** `web/shell/shell.browser.test.mjs` test at line 938 fails on 2026-12-09, both in the full
ui_test suite (broker job `0cdbe32c-78fc-486c-a22b-254c33c8870b`, 52/53 pass) and run alone
(job `807b41c8-bf2c-4e04-921e-dda970116be0`, 9/10 pass). The broker reported no failure_line
beyond the test name.

**Evidence:** both runs were on task `context-note-height-fix`, which only changed
`web/chat/controls/context-summary/context-summary.{js,css}`; the test touches neither (it loads
`#/wiki` at 390x844 with touch and dispatches synthetic TouchEvents on `document`). Earlier
ui_test runs the same day (jobs `c2727870`, `ccfc351f`) completed. The user confirmed on a phone
that edge swipes between the main page and the chat still work. The release was shipped with a
ui waiver for this test (job `54a8a751`).

**Unknowns:** which assertion fails (the springing `translateX(-…)` check, the `#/chat` switch,
the `main=/wiki` address parameter, the return swipe or the sidebar opening), and whether the
test fails on published source: the `source: "published"` ui_test probe only runs changed test
files, so it refused this one (job `8ffa340e`).

**Code locations:** `web/shell/shell.browser.test.mjs` near line 938; the edge-swipe handler in
`web/shell/` (search `page-body` transform and `menu-open`).

**Proposed fix:** run the test alone and read its assertion message; if the app behaves (user
confirmed on device), fix the fixture (timing of `is-booting`, a route redirect, or a changed
swipe threshold); otherwise fix the handler. Alternative: let the published probe run a named
unchanged test, so pre-existing failures can be told apart from caused ones.

**Acceptance:** the test passes alone and in the full ui_test suite on two consecutive runs;
remove any remaining waiver for it.

**Release lane:** UI source (broker task, ui_test check, finish).

**Pitfalls:** do not loosen the assertions to make it pass; do not force a hidden control.
