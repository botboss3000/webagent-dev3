---
status: done
summary: Archived, done. Broker release and check reporting.
---

# Broker release and check reporting

Found 2026-12-06 in session "Present chat panel updates" while releasing small UI
changes (jobs `d7830625`, `926d294e`, `7e15ba51`, `023cfd1f`, `23714c48`,
`220a97b0`, `b9fc9e8f`). Each item costs extra calls on every release or check.

## 1. Release end notice and status bury the commit

- **Status:** done 2026-12-06: broker `8b8d99f` leads `status` with a `summary` (state, commit, closeout, stages, failing tests) and moves the large records last; the app's end notice adds `Commit <sha> (closeout ...)` and a `Stages:` line.
- **Category:** workflow friction (broker reporting)
- **Symptom:** the "Broker release build ... ended: completed" notice carries no
  commit, closeout or stage timings. `build_work status` with `job_id` returns
  about 9.5 KB; the preview is truncated before `rebuild_closeout.commit`, so
  every release needed `status` plus `recall_compacted` at offset ~8600 to read
  the commit. Six releases in one session paid this.
- **Evidence:** job `926d294e` status `full_output_bytes: 9547`, commit
  `1b867d4b` only at the tail; same pattern for `7e15ba51` (`119a6396`),
  `023cfd1f` (`582371fd`), `23714c48` (`99c11dfe`), `220a97b0` (`5dda78c0`),
  `b9fc9e8f` (`82a605f6`).
- **Root cause:** the end notice text is built without closeout fields; the
  status payload puts `required_tests` and `plugin_artifacts` (large) before
  `rebuild_closeout`.
- **Code locations:** `build-service/` notice text for terminal jobs and the
  status serializer (search `rebuild_closeout` and `required_tests`). Not yet
  read; re-verify.
- **Proposed fix:** add `commit`, `closeout.status`, `promoted` and a compact
  stage list (phase, seconds) to the end notice. In `status`, emit a short
  `summary` object first (state, commit, closeout, stages, failing_tests) and
  move `required_tests` and `plugin_artifacts` last or behind a `detail` flag.
  Alternative: a `release_summary` action.
- **Acceptance:** a finished UI release's notice names its commit; the `status`
  preview shows the commit without paging.
- **Release lane:** host_service_deploy (broker files need `broker_install`).
- **Pitfalls:** keep existing fields for current readers; reorder, do not drop.

## 2. Failed check notice omits the failing test

- **Status:** done 2026-12-06 (broker `8b8d99f`): node:test's `failing tests:` block is parsed into `failing_tests` as `name (file:line)`, with the assertion as `failure_line`.
- **Category:** workflow friction (broker reporting)
- **Symptom:** the failure notice for ui_test job `b10e0284` showed only a stack
  tail (`mjs:68:10) at Test.runInAsyncScope ...`), no test name, though the
  notice tells the agent to read `failing_tests` and `failure_line`.
- **Evidence:** job `b10e0284-6bfe-4131-ac54-54baf960c8d2`; the name ("a panel
  whose run drew no row sits by its stored position",
  `web/chat/transcript/transcript.test.mjs:60`) appeared only in the status log.
- **Root cause (assumed):** the notice is cut from the log tail; node:test
  output is not parsed into `failing_tests`, or the field is not in the notice.
- **Code locations:** broker ui_test result parsing and failure notice builder.
- **Proposed fix:** parse node:test `✖` lines and the "failing tests:" block
  into `failing_tests` (name, file:line, first assertion line) and lead the
  notice with them.
- **Acceptance:** a deliberately failing UI fixture yields a notice naming the
  test, file and line.
- **Release lane:** host_service_deploy.
- **Pitfalls:** Rust libtest parsing already works; do not regress it.

## 3. No way to run a test against current live source

- **Status:** done 2026-12-07 (broker `06bb4fef`): `build_work check` accepts `source="published"` for `ui_test` (v1). It overlays the task's changed UI test files onto the published source blob and runs them as a check-only probe; probe results are not recorded as reusable release evidence and cannot satisfy finish.
- **Category:** tests (trust)
- **Symptom:** to show a new test catches the old bug, or that a failure exists
  without the change, an agent needs a throwaway probe task with a reverted
  edit (done for the flaky press test, task `press-test-base-probe`).
- **Proposed fix:** a `check` option that runs the task's changed test files
  against published source instead of the draft.
- **Acceptance:** the placement tests added in `82a605f6`
  (`web/chat/transcript/transcript.test.mjs`) fail when run against
  `web/chat/transcript/placement.js` as it was before `99c11dfe`.
- **Release lane:** host_service_deploy.
- **Pitfalls:** the option must be check-only, never finishable.

## 4. Reused test results look like real runs

- **Status:** done 2026-12-06: a reused UI stage carries `reused_from` (broker `8b8d99f`), shown as `reused from <job>` in the stage table and notice and `(reused)` on the chat Broker card.
- **Category:** reporting clarity
- **Symptom:** release stages show "frontend_tests 0.15 s" when results were
  reused from the earlier check; it reads as if tests ran.
- **Proposed fix:** report `frontend_tests: reused from <job id>` in stages and
  in the notice.
- **Acceptance:** a finish after a passing check on the same inputs names the
  reuse source.
- **Release lane:** host_service_deploy.

## 5. Test selection rules are undocumented

- **Status:** done 2026-12-06: the `build_work` tool skill explains which UI tests a change selects and when a pass is reused.
- **Category:** guidance gap
- **Symptom:** an agent could not say which tests a change outside `web/chat/`
  runs (the user asked whether chat tests are mandated for every chat UI change).
- **Evidence:** every chat release in the session listed both
  `web/chat/chat-config.browser.test.mjs` and
  `web/chat/transcript/transcript.test.mjs` in `required_tests`; the selecting
  rule was not read.
- **Proposed fix:** read the broker's selection code and add one paragraph to
  the `build_work` tool skill: how paths map to tests and when reused results
  are invalidated.
- **Acceptance:** the skill answers "does a change to `web/components/x` run the
  chat browser tests" without reading code.
- **Release lane:** live file (guidance).

## Completion

- Done 2026-12-06/07. Items 1,2,4,5 landed in broker `8b8d99f` (2026-12-06). Item 3 landed 2026-12-07: `build_work check` `source="published"` ui_test probe (check-only, no release-evidence reuse) — broker `06bb4fef`, job `8481e193-847b-4b41-befb-f91452df5b78` (commit `3616c436`); tool/schema/doc update job `02937c58-fb97-4864-bb5a-aa749a686f60` (commit `eb05e8a6`).

Back to [improvements](../README.md).
