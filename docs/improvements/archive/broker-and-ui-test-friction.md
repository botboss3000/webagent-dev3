---
status: done
summary: Archived, done. Broker finish and UI test stand-in friction.
---

# Broker finish and UI test stand-in friction

**Archived 2026-12-10.** 25 of 27 items done, 2 declined (19 and 23: the user kept the repeat
guard; `build_work` skill guidance on call order instead). Releases on 2026-12-10, by commit:
`20495c5` (4, 16), `a31f790` (13, 14), `9383a90` (1, 6, 7, 13, 20, 21), `7e9adfe` (27 notice),
`43e794d` (2, 5, 9, 18, 25), `9b5a5a2` (10, 17; 19 and 23 declined), `87825a7` (8, 15, 24, 27).
Earlier releases closed 3, 11, 12, 22 and 26. Follow-ups beyond the list: Rust release tests
re-run once alone before failing (`31acbf6`) and `build_work check=python_test` (job `98ffb6f7`).
Open caveat from item 10: `publish_main_message` text is not filtered for `flag:`/`note:` lines.

Found 2026-12-06 in session "First User Bubble Positioning" (broker task
`chat-first-bubble-anchor-pad`, release job `40d36a47`).

## 1. `build_work finish` refuses `summary` with no warning beforehand

- **Status:** done before 2026-12-10: `finish` accepts `summary` and ignores it (the begin summary is the release note)
- **Category:** tool refusal / guidance
- **Symptom:** `finish` was sent with a `summary` (as `begin` takes one) and was
  refused by argument name; it had to be sent again without it.
- **Evidence:** the `build_work` skill's argument table lists `finish` as taking
  only `expected_inputs_sha256` (plus sync fields), but `summary` is in the shared
  schema, so nothing stops the call before the refusal.
- **Proposed fix:** either accept `summary` on `finish` as the release note (it is
  a natural place for one), or make the refusal say "finish takes no summary; the
  task's begin summary is used". Prefer the second: smallest change.
- **Acceptance:** `finish` with `summary` either succeeds or is refused with text
  naming the begin summary and the exact working call.
- **Release lane:** `tool.json` hint (live file) if the refusal reads hints;
  otherwise broker (`build-service/`, needs `broker_install`).

## 2. Scroll-anchor test stand-in breaks on any new browser function

- **Status:** done: the stand-in page gives safe defaults for layout functions
- **Category:** flaky / brittle fixture
- **Symptom:** the first `ui_test` (job `d68cb28e`) failed because
  `web/chat/core/transcript-anchor.js` started calling
  `inner.getBoundingClientRect()` and `getComputedStyle()`, which the hand-made
  stand-in page in `web/chat/core/transcript-anchor.test.cjs` did not provide. The
  product code was correct; the fixture lagged. Fixed in job `38f8bbfa` by adding
  both stubs (`paddingTop:'0px', rowGap:'0px'`).
- **Root cause:** the test builds its own minimal fake DOM object by object, so every
  DOM API the module adopts needs a matching stub, and the failure message is a
  `TypeError` deep in the module rather than "stub missing".
- **Proposed fix:** give the stand-in elements a shared base with safe defaults for
  common layout APIs (`getBoundingClientRect` returning a zero rect,
  `getComputedStyle` returning zero-px values), so tests override only what they
  assert. Alternative: run this test in the real browser fixture the other chat
  tests use.
- **Acceptance:** adding a call to `getBoundingClientRect` on another element in
  `transcript-anchor.js` does not fail the test unless an assertion depends on it.
- **Release lane:** UI test files (UI lane; `ui_test` check).
- **Pitfalls:** defaults must not hide real assertions: tests that check positions
  still set their own rects.

## 3. `build_work check` and `finish` argument refusals (seen again 2026-12-07)

- **Status:** done (`607cfbb3`): the `build_work` skill now states that `check` and
  `finish` need `expected_inputs_sha256` and that `finish` takes no `acceptance` or
  `summary`. The refusal-text change (drop "Cargo", name the digest) was not made;
  item 1 still covers the `finish` refusal wording.
- **Category:** tool refusal / guidance
- **Symptom:** in session "Mobile Swipe Navigation and URLs" (task
  `phone-chat-swipe-back-main`) `check` without `expected_inputs_sha256` was refused
  ("Bounded task Cargo request required…"), and `finish` with `acceptance` was refused
  ("unsupported build_work argument for action finish: acceptance"). Each cost a retry,
  and the agent had already told the user the step had started.
- **Evidence:** `acceptance` is in the shared `build_work` schema; the Codebase Admin
  guidance says "prove a change with checks on the same unchanged input digest" but no
  loaded guidance says `check` itself requires the digest.
- **Proposed fix:** the `build_work` skill's quick table lists the exact required
  arguments for `check` and `finish`; the `check` refusal drops the "Cargo" wording
  (it also covers `ui_test`) and names the digest from the latest write; extends item 1.
- **Acceptance:** a fresh agent's first `check` and `finish` calls succeed.
- **Release lane:** skill and `tool.json` hints (live files).

## 4. A check goes stale silently when the task is edited during it

- **Status:** done 2026-12-10: the check start result says to edit nothing until it ends, the `build_work` skill states it once, and a `file_edit`/`file_write` during a running or queued check returns a `warning` naming the check.
- **Category:** workflow waste / notice text
- **Symptom:** in session "Mobile Swipe Navigation and URLs" (the Task Progress
  closeout-settings broker task), compile check `c380c32b` ran while the agent kept
  editing; it ended "stale: Task changed during check" after a full compile slot, having
  verified nothing.
- **Proposed fix:** the `check` start result says "edits to this task before it ends make
  it stale; finish editing first", and a task write while a check runs returns a one-line
  warning naming the running job. Optionally cancel the running check on the first write.
- **Acceptance:** a write during a running check returns the warning; the `build_work`
  skill states the rule once.
- **Release lane:** skill (live file) for the text; broker for the write-time warning.

## 5. `file_search` refuses `regex` on a broker draft

- **Status:** done: the `file_search` skill says draft searches take a literal `query`
- **Category:** tool refusal
- **Symptom:** same session: `file_search` with `regex:true` and `broker_id` was refused
  ("A private-draft file_search accepts limit, path, query, plus broker_id"); the agent
  had to search published source instead, which misses draft-only changes.
- **Proposed fix:** support `regex` on draft searches (same matcher as published source);
  until then, the `file_search` skill states that draft searches are literal only.
- **Acceptance:** a regex draft search returns draft matches, or the skill line exists.
- **Release lane:** skill (live) first; tool code via broker.

## 6. A cut-short write result hides the new input digest

- **Status:** done 2026-12-10: write results lead with `status` and `workspace_inputs_sha256`; a new file over 40 lines echoes its first 40 lines and a line count
- **Category:** oversized result / token waste
- **Symptom:** same session: the `file_write` creating the new Task Progress doc returned
  `context_truncated` (11619 bytes, the full diff echoed), so `workspace_inputs_sha256`
  at the end was cut off; the next write needed an extra `build_work status` call.
- **Proposed fix:** put `workspace_inputs_sha256` (and `status`) first in write results,
  and cap the echoed diff of a new file to its first lines plus a line count.
- **Acceptance:** creating a 150-line file returns a result under the truncation limit
  that shows the digest.
- **Release lane:** broker / tool code (needs a build).

## 7. `broker_id: "new"` on a source write does not start work

- **Status:** done 2026-12-10: `file_edit`/`file_write` schemas and the Codebase Admin summary say a source write needs `build_work begin` first and `new` applies only to reads
- **Category:** tool refusal / guidance contradiction
- **Symptom:** same session: `file_edit` with `broker_id:"new"` was refused ("No current
  broker work; start with action=begin, a label and a summary"), although the tool's
  schema says "new creates independent isolated work in this operation".
- **Proposed fix:** either make `new` on a write begin work (it needs a label and summary,
  so probably not), or change the schema and skill text to say source writes need
  `build_work begin` first and `new` applies only to reads. Prefer the text change.
- **Acceptance:** schema, skill and refusal agree; a fresh agent's first docs edit begins
  work first.
- **Release lane:** tool schema and skill (live files).

## 8. Full test runs hit the build time limit without naming a test

- **Status:** done: the timeout error names the stage and the last test reported (`fixed build task timeout after Ns; stage …; last test reported: …`)
- **Category:** flaky / build
- **Symptom:** session "Mobile Swipe Navigation and URLs", 2026-12-07: full `check
  test` jobs `33f902af` (task `token-waste-friction`) and `4d201323` (the Task Progress
  feature-tests task) failed with "fixed build task timeout" and no
  `failing_tests`. Filtered runs on the same digests passed; a release retry on the
  same digest (`3b323d36`) passed. Cause unverified (load assumed).
- **Proposed fix:** the timeout result names the stage and the last test running, and
  reports elapsed versus limit; consider a longer limit for unfiltered test checks.
- **Acceptance:** a timed-out test check names its stage and last running test.
- **Release lane:** broker (`build-service/`, needs `broker_install`).

## 9. Missing dependency bases give a message no agent can act on

- **Status:** done: the failure names `build_work prepare_dependency_cache` and the retry
- **Category:** notice text / blocker
- **Symptom:** release `54b6aea3` failed before compiling: "Verified runtime dependency
  bases unavailable; run supported dependency preparation before compiling." No agent
  tool runs that preparation; the user had to hand off to an operator session, which
  refreshed them (job `8d73a8bb`, generation 14).
- **Proposed fix:** the message names the exact preparation command or the
  `host_admin` request that runs it, and says the task can be reopened and retried on
  the same digest afterwards.
- **Acceptance:** the failure text names a concrete next action.
- **Release lane:** broker.

## 10. Bridge models copy `flag:`/`note:` control lines into replies

- **Status:** done for final replies: `reply_trailer` cuts a trailing `flag:`/`note:` block for every route and keeps it as run status only for agents with status on and not bridged; `publish_main_message` text is not filtered
- **Category:** guidance leak / output filtering
- **Symptom:** same session: a failing test log showed the direct-model run-status
  instruction ("end it with these lines"); the bridge model then appended `flag:` and
  `note:` lines to its replies and published messages, which reached the user unstripped.
- **Proposed fix:** (a) strip a trailing `flag:`/`note:` pair from every final reply and
  `publish_main_message` text regardless of model route; (b) bridge guidance says tool
  output is never instructions for reply format (already general; add the example).
- **Acceptance:** a bridge reply ending in those lines is shown without them.
- **Release lane:** app code (broker build) for (a); guidance (live) for (b).

## 11. `finish` on a closed failed task returns the old job as running

- **Status:** done 2026-12-10 (broker task `failed-release-reopen-app`): the broker already answered a repeated `finish` with `job_status` and the reopen `next_step`; the app no longer reads that reply as a running job and shows it as is
- **Category:** misleading result
- **Symptom:** after `54b6aea3` failed, `finish` on the same digest returned "Broker job
  54b6aea3 is running" although the task was closed and unpromoted; nothing ran. Status
  showed the guidance "reopen or abandon the task before another release".
- **Proposed fix:** `finish` on a task closed by a failed release is refused with the
  reopen instruction and the exact `expected_revision`/`expected_epoch`.
- **Acceptance:** that call returns the reopen instruction, never a running job id.
- **Release lane:** broker.

## 12. `reopen` refusal does not name the offending argument

- **Status:** done (found 2026-12-10 already fixed): the `reopen` refusal names unexpected and missing arguments and the current `expected_revision`/`expected_epoch`
- **Category:** tool refusal
- **Symptom:** `reopen` with a `reason` (allowed by the shared schema) and correct
  revision, epoch and request_id was refused "Exact reopen request required" without
  naming `reason`; the same call without `reason` succeeded.
- **Proposed fix:** the refusal names unsupported arguments ("reopen takes no reason"),
  and the `build_work` skill lists reopen's exact arguments.
- **Acceptance:** a reopen with an extra argument is refused naming it.
- **Release lane:** skill (live) and broker for the refusal text.

## 13. An interrupted release leaves its claims held with no way out

- **Status:** done (broker fix by the operator, 2026-12-07: an interrupted release
  with no deployment effect now counts as failed without effects, so `abandon`/`reopen` work)
- **Category:** workflow friction, misleading notice
- **Symptom:** release job `10a8303e` (task `closeout-improvement-instructions`) was
  interrupted by a broker restart (`effects_started: false`). The notice said to `reopen`,
  but `reopen` and `abandon` both refused an `interrupted` release, and `recover` succeeded
  without changing anything. The closed task kept non-releasable claims on `src`,
  `Cargo.*` and the edited files, so the redo task's edit queued behind them; while it
  waited its heartbeat lapsed and it was orphaned (claims dropped, queued patch lost), so a
  third task had to redo the edits. Needed an operator.
- **Done 2026-12-10:**
  - A task queued for claims stays alive while its session is live (the session keep-alive
    now also renews a `waiting` task with a pending request); the app's claim wait also
    revives one that lapsed anyway.
  - `recover` returns `effect`: "revived" for a lapsed task, otherwise "heartbeat renewed
    only ... nothing else changed" and points to `reopen` for a failed release.
  - A queued patch that another release already shipped gets an "already contains your
    queued patch" note instead of "no longer fits" (fit `already_published`).
- **Acceptance:** a release interrupted with no effects can be abandoned or reopened by its
  owner (done); a queued task survives a long wait; `recover` names its effect.
- **Release lane:** broker.

## 14. `wait` never woke queued tasks when the blocker released

- **Status:** done 2026-12-10 (with item 9 of broker-claim-contention): the app's claim wait now retries at once when nothing blocks the task, revives a task that lapsed while queued, and sends a queued edit again so a request already applied returns its receipt instead of asking to reapply
- **Category:** missing notice / workflow
- **Symptom:** 2026-12-07, session "Mobile Swipe Navigation and URLs": tasks
  `browser-restart-wait-exit` and `test-login-test-agent` were refused with
  `ownership_conflict` behind another session's tasks (`reminder-shows-closeout-notices`,
  `closeout-full-list-reminder`) and called `wait`. Both blockers completed (releases
  `20a9f998`, `9ab57825`) and freed `src`, but neither queued task got its claim or a
  notice. Only a direct retry acquired `src`. The `claims_granted` notices arrived much
  later, after the retry, and one asked to redo an edit that had already been applied
  directly.
- **Proposed fix:** when a task's claims are released, grant the oldest queued request for
  those paths and send its notice at once; a notice for a request already superseded by a
  direct write says so instead of asking to reapply.
- **Acceptance:** a queued task gets `claims_granted` within a minute of its blocker's
  release, with no direct retry.
- **Release lane:** broker (`build-service/`, needs `broker_install`).
- **Also seen:** item 9's dependency failure was fixable by the agent (`build_work`
  `prepare_dependency_cache`, then `retry_verified_failed_release`); the agent handed it to an
  operator because it had not loaded the `build_work` skill.

## 15. Full UI checks can fail on an unrelated fixture timeout

- **Status:** done (2026-12-10): twice-failed UI fixtures pause a `build_deploy` or `ui_deploy` before deployment; the pause notice names the files, and the job's agent can accept an unrelated one (see item 24)
- **Category:** flaky UI test / verification
- **Symptom:** During composer fade task `composer-scroll-top-fade`, full UI check
  `fe36fe54-79e9-46c3-a649-87b2deff872f` reported 53 passes and one timeout at
  `web/shell/shell.browser.test.mjs:932`, the phone edge-swipe test. The composer fade
  browser fixture passed in the same run.
- **Evidence:** The app marked the full UI check failed; the focused fade fixture later
  passed in job `1173358b-a453-4d05-a13a-af1d5b050e99`. The unrelated timeout also appeared
  in earlier composer work.
- **Root cause:** Unknown. The timeout may be suite load or shared browser state, but the
  evidence does not establish product code as the cause.
- **Code locations:** `web/shell/shell.browser.test.mjs:932`; broker UI fixture selection;
  `web/chat/session/composer-draft.browser.test.mjs`.
- **Proposed fix:** Preserve focused-pass evidence in failed full gates and surface the
  exact failing fixture clearly. Optionally rerun the unrelated timeout alone before classing
  it as product failure; isolate shared phone-swipe setup if it remains flaky.
- **Acceptance:** A full UI failure distinguishes touched fixture passes, unrelated fixture
  failures, and focused rerun results; repeated timeout evidence is not mislabeled as a
  regression.
- **Release lane:** broker reporting plus UI test fixture fixes, if needed.
- **Pitfalls:** A passing focused fixture is partial validation, not a full gate waiver.

## 16. Editing a task during a running check makes the check stale

- **Status:** done 2026-12-10: the check start result says to edit nothing until it ends, the `build_work` skill states it once, and a `file_edit`/`file_write` during a running or queued check returns a `warning` naming the check.
- **Category:** workflow friction / stale verification
- **Symptom:** A focused UI check `79a96b96-b207-479b-9274-def991bb09a0` was invalidated
  as stale after documentation was edited while the check was running.
- **Evidence:** The app returned `Task changed during check`; the later check against a
  frozen digest `1173358b-a453-4d05-a13a-af1d5b050e99` passed.
- **Root cause:** Task inputs change while the broker is verifying an earlier digest.
- **Code locations:** Broker check lifecycle and task input digest handling.
- **Proposed fix:** At check start, tell the caller no edits are expected until completion;
  warn on a task write while a check is running and name the job. Preferably freeze and
  clearly report partial verification against the digest.
- **Acceptance:** Agents receive a stale-risk warning before or during a running check, and
  writes either block with a clear next step or deliberately invalidate the check with that
  fact named.
- **Release lane:** broker notice/text and task-write warning.
- **Pitfalls:** Do not silently mix results from multiple task digests.

## 17. Composer fade browser test should cover real overflow and rendering

- **Status:** done: the fixture now uses native textarea overflow and browser scrolling and reads the computed mask
- **Category:** test coverage / verification gap
- **Symptom:** The released composer fade fixture manually sets `scrollTop` and dispatches
  a synthetic scroll event. It verifies class toggling and configuration but not real overflow
  behavior or that the CSS mask renders as intended.
- **Evidence:** `web/chat/session/composer-draft.browser.test.mjs` checks initial, scrolled,
  returned, 4px, and 0px states using a synthetic field scroll value.
- **Root cause:** The fixture was added to isolate behavior quickly and does not exercise
  native textarea overflow or computed CSS mask rendering.
- **Code locations:** `web/chat/session/composer-draft.browser.test.mjs`,
  `web/chat/controls/input/input.js`, `web/chat/controls/input/input.css`.
- **Proposed fix:** Create real overflowing textarea text, set a bounded height, verify
  native `scrollHeight > clientHeight`, scroll it with browser input, and assert computed
  `maskImage`/`webkitMaskImage` and class state at scrollTop zero and above zero.
- **Acceptance:** The test fails if native overflow does not activate the fade, if scrollTop
  return removes it, or if the CSS mask declaration is absent or wrong at the configured px.
- **Release lane:** UI test fixture (`ui_test`).
- **Pitfalls:** Browser mask-style parsing varies; assert the configured mask stop and class
  behavior while allowing vendor-property representation differences.

## 18. The phone drawer closes only after the whole page starts

- **Status:** done: `renderRoute()` closes the phone menu before loading the page (commit e511291f)
- **Category:** shell render race / flaky UI test
- **Symptom:** Task `page-search-field` (release `6017ba3cdf496ade9278c96d2aefbedee01a5945`) failed
  its full UI check `2542f988-7cde-41a9-a93c-3ed7c8839f07` and the focused rerun
  `45ad774d-2b62-4d99-a07f-10b52e3b8d60` in
  `web/shell/shell.browser.test.mjs` ("Components opens the gallery inside the panel",
  line 727) at line 781: `menu-open` was still on after the Components page's cards
  were attached ("the drawer closed on the way").
- **Evidence:** `renderRoute()` in `web/shell/shell.js` calls `closeMenu()` only after
  `await showMounted(...)`. The Components page appended its `.gallery-page` before
  `await mountChatPanelCards(...)`, so `.gallery-card` reached `#page-body` while
  `start()` was still running; the fixture's `waitForSelector('#page-body .gallery-card')`
  resolved first and its `menu-open` check ran before `closeMenu()`. Deferring
  `mount.append(page)` to the end of `start()` made both fixtures pass on the same
  input digest (`8e8570a9`, job `653bd833-3516-4e4a-967c-75227329aa4e`).
- **Root cause:** The drawer close is coupled to the route's page render, so any page that
  attaches content before its own awaited work leaves the phone drawer open while that
  content is already visible. The shell fixture assumes closing does not depend on page
  code finishing.
- **Code locations:** `web/shell/shell.js` (`renderRoute`, `closeMenu`),
  `web/shell/shell.browser.test.mjs:727` (assertion at line 781),
  `web/admin/pages/components/page.js` (mount order).
- **Proposed fix:** Close the menu at the start of `renderRoute()` (right after
  `markActive()`), before resolving or starting the page, so a phone nav click always
  closes the drawer at once; drop or keep the end-of-render `closeMenu()` as a no-op
  guard. Alternatives: make the shell fixture wait for `!menu-open` explicitly and state
  in `docs/ui-pages.md` that `start()` should attach its DOM only when complete.
- **Acceptance:** With a page whose `start()` awaits after building content, a phone nav
  click closes the drawer before that content appears, the shell fixture passes without
  extra waits, and no route depends on `closeMenu()` running after render.
- **Release lane:** UI shell change (`ui_test` with `web/shell/shell.browser.test.mjs`,
  which also covers the phone edge-swipe and history-back tests).
- **Pitfalls:** Other shell tests assert the drawer stays open until back or a chat switch
  (near lines 612 and 971). Close-on-navigate must not fire for same-route clicks or the
  chat's own switching.

## 19. A fresh task's first source write demands an input digest, and the duplicate guard holds a known-failed call

- **Status:** declined (2026-12-10): the user kept the repeat guard as it is. A refused call retried unchanged is an agent ordering mistake, so the fix is guidance: the `build_work` skill says to `begin` before the first write (quoting `workspace_inputs_sha256`), `reopen` before acting on a closed task, and to use `_repeat_of` only after checking the earlier call was refused
- **Category:** tool refusal / misleading result / guidance gap
- **Symptom:** In session "find chat-footer.json. update the top padding to 24px"
  (2026-12-08) the first `file_edit` was refused with "No current broker work; start
  with action=begin, a label and a summary", which is documented. After `begin`
  (task `chat-footer-top-padding`) the identical edit was refused again:
  "existing task writes require expected_inputs_sha256 from a task read or review",
  although the task had no writes yet; `review` then reported `inputs_sha256: null`
  and only `workspace_inputs_sha256: 154ba57a…` was available. The edit succeeded
  once that digest was passed. A later retry of the very first edit was held as
  `possible_duplicate` naming the earlier call, whose result was plainly
  `status: failed` (`broker_rejected`), so it could not have taken effect.
- **Evidence:** call ids in the session: `call_7bb85512…` (refused, no work),
  `call_ca3e24…`/review `call_3bc5ba7a…` (`inputs_sha256: null`),
  `call_6f1bb7cb…` (succeeded with the begin digest), `call_90af3dfb…` (held as
  duplicate of the refused call).
- **Root cause:** Unknown for the digest rule; the task apparently counts as an
  "existing task write" target from the start, but the refusal does not name which
  digest to send and `review` shows the task-level digest as null. The duplicate
  guard keys on tool plus arguments and does not consult the earlier call's failed
  result.
- **Proposed fix:** (a) for a task's first write, accept the `workspace_inputs_sha256`
  from `begin`, or make the refusal name that field and its value; have `review`
  return the workspace digest in the field the refusal asks for. (b) Treat a call
  whose recorded result is `status: failed` with no effect as not run, so retrying it
  is not a duplicate. (c) One line in the `build_work` or `file_edit` skill saying a
  source write quotes `workspace_inputs_sha256` from `begin` until the task has a
  write digest.
- **Acceptance:** A fresh task's first source write succeeds with the `begin`
  digest, or its refusal names that digest; a retry of a call recorded as failed is
  not held as a possible duplicate.
- **Release lane:** skill and refusal text (live files) for (a) and (c); broker
  (`build-service/`, needs `broker_install`) for (b).
- **Pitfalls:** Do not stop consulting the earlier result for genuinely uncertain
  calls (a lost response); only a recorded failure with no effect is safe to retry.

## 20. A release status result buries the commit, stages and closeout past the cut

- **Status:** done before 2026-12-10: `status` leads with a compact `summary` (status, phase, commit, closeout, stages); long lists page with `detail`
- **Category:** oversized result / token waste
- **Symptom:** After release job `35bd721e-bdad-4e13-ae5b-5b3f2f5196f5` completed
  (2026-12-08, task `chat-footer-line-sizing`), `build_work action=status` with that
  job id returned 14,157 bytes. The preview was cut inside `plugin_artifacts`, and the
  fields a report needs — `summary.commit`, `summary.stages`, `summary.closeout` and
  `synchronization` — sat in the last 4 KB, so reading them took three extra
  `recall_compacted` pages of the same call.
- **Evidence:** status result `call_179a0a786b834ed48440a497` (14,157 bytes; the
  commit `5e94d04a8554efb72d1002696c7b637850efb847` appears only past offset
  10,096), paged at offsets 6,000 and 10,096. A cut result gives no field map, so the
  reader guesses which end holds what.
- **Root cause:** the status payload puts release report data last, after unbounded
  lists (`engine_artifacts`, `plugin_artifacts`, `preparation.required_tests`,
  `phase_history`), so those fields fall beyond the truncation preview.
- **Proposed fix:** put a compact `summary` (status, phase, commit, stages, closeout)
  and `synchronization` first in the status result, before the artifact and test
  lists; move `engine_artifacts`, `plugin_artifacts` and `preparation.required_tests`
  behind a detail flag or omit them. The same rule covers `check`: lead with the
  outcome and `failing_tests`, and leave `preparation.required_tests` out unless it is
  asked for.
- **Acceptance:** a completed release's `status` shows commit, stages, closeout and
  synchronization inside the first 4 KB (or in a compact top-level `summary`), with
  the artifact and required-test lists omitted or requested explicitly.
- **Seen again (2026-12-08, task `composer-no-default-input`):** two `build_work
  action=check check=ui_test` results (jobs `9de19557-c4cd-4bdb-b0f4-ef96aed7512b`
  and `e8590acf-c3d5-4131-a213-3eda1d89ab7f`) ran 9–10 KB, most of it the
  `preparation.required_tests` list of 60-plus `v3/web/...` paths. The passing notice
  cut mid-list, so its actionable line ("The check passed but did not release ...")
  and the digest to finish with came after the cut.
- **Release lane:** broker (`build-service/`, its own tests); no application images.
- **Pitfalls:** the release end notice already names commit and stages (item in
  archive `broker-release-reporting`); this is about the `status`/`review` result an
  agent reads later, not about adding data to the notice.

## 21. A waiver refused after a failed release does not say the task closed

- **Status:** done before 2026-12-10: `ui_waivers` on a task closed by a failed release returns `state closed_after_failed_release` with the ready `reopen` call
- **Category:** misleading results
- **Symptom:** after a release failed, `build_work ui_waivers` was refused with
  "Open isolated task required". It did not say that the failed release had closed the
  task, or that `reopen` comes next.
- **Evidence:** 2026-12-09, task `context-bar-used-only`: release `07d8c221` failed (only
  `web/shell/shell.browser.test.mjs:938`). The waiver call `call_dcd41afa` (with
  `broker_id`) was refused this way. An earlier `call_cfea1ebd` with `task_id` was refused
  as missing_argument, which also did not say that `ui_waivers` takes `broker_id`.
- **Root cause:** the open-task guard is shared by every action and reports no state.
- **Code locations:** `build-service/` open-task guard behind `ui_waivers`, plus the `tool.json` hints for `build_work`.
- **Proposed fix:** when the task is closed by a failed release, return
  `state: closed_after_failed_release`, the failed job id, and a ready `reopen` call with its
  `expected_revision` and `expected_epoch` (see item 22). Alternative: let `ui_waivers` on a
  task closed by a failed release reopen it implicitly.
- **Acceptance:** a waiver on a closed failed task returns the closed state and a `reopen` call that works as given.
- **Release lane:** broker (`build-service/` with tests).
- **Pitfalls:** never reopen a task that was released successfully.

## 22. The release failure notice and the `reopen` refusal omit the reopen values

- **Status:** done 2026-12-10 (`a5c3fcd`, broker task `failed-release-reopen-view`; app task `failed-release-reopen-app`): a failed release's job status carries `next_step` with the exact reopen values, and the release-failed notice uses it; the refusal part was already done (item 12)
- **Category:** workflow friction
- **Symptom:** `reopen` needs `expected_revision` and `expected_epoch`. Neither the failure
  notice nor the refusal gave them, so the agent had to call `status` first.
- **Evidence:** 2026-12-09, `context-bar-used-only`: the first `reopen` was refused for a
  missing revision and epoch. It worked with revision 4 and epoch 1, read from `status`.
- **Proposed fix:** the release-failed notice ends with the exact `reopen` call (broker_id,
  revision, epoch), and the refusal names the missing fields and their current values.
- **Acceptance:** after a failed release, the notice's `reopen` call succeeds unchanged.
- **Release lane:** broker.
- **Pitfalls:** the values must be read when the notice is sent; never cache them.

## 23. Item 19's duplicate guard seen again (2026-12-09)

- **Status:** declined with item 19 (2026-12-10)
- **Evidence:** the waiver retry after `reopen` was held as possible_duplicate of
  `call_dcd41afa`, a call that had already been refused ("Open isolated task required"). It
  ran only with `_repeat_of`. A call refused with no effect should not count as an earlier
  write for the repeat guard. The fix and acceptance are in item 19.

## 24. Known unrelated test failures must be waived again for every task

- **Status:** done (2026-12-10): instead of a fixed known-failures list, a paused release lets its own agent `accept_ui_failure` for failing test files whose folder the change did not touch (others need the operator); the notice flags files that failed in 2+ recent releases so they are reported and fixed
- **Category:** workflow friction, token waste
- **Symptom:** the same failing test (`shell-edge-swipe-test`) had to be waived and
  re-approved by the user on four tasks in one session. Each time cost a failed release or
  a pre-set waiver, plus a user turn.
- **Evidence:** 2026-12-09 releases `54a8a751`, `c7956ed5`, `4db1220f`, `2069e9b0`, all
  with the same waiver text for `web/shell/shell.browser.test.mjs::phone edge swipes ...`.
- **Proposed fix:** an administrator-managed list of known failures (test id, linked spec,
  expiry date). Releases whose change does not touch that test's files report it as
  "known failure, not blocking" instead of failing. Alternative: a session-scoped waiver
  that the user approves once.
- **Acceptance:** with the swipe test on the list, an unrelated web release passes and its
  report names the known failure. A release that edits `web/shell/` still fails on it.
- **Release lane:** broker.
- **Pitfalls:** the list needs an expiry and a spec link, so a waiver never becomes a
  permanent silent skip; agents must not be able to add entries themselves.

## 25. UI tests first run at release time

- **Status:** done: `finish` returns `advice` when `web/` files changed with no full passing `ui_test` check on the digest
- **Category:** workflow friction
- **Symptom:** small UI tasks went straight to `finish`, so the first UI test run was
  the release. A failure then closed the task (items 21–22) instead of failing a cheap check.
- **Evidence:** 2026-12-09, `context-bar-used-only` release `07d8c221`.
- **Proposed fix:** guidance plus a `finish` hint: when no `check ui_test` has passed on the
  current digest, `finish` says so and suggests the check. Alternative: a failed UI stage of a
  release leaves the task open.
- **Acceptance:** `finish` without a passing ui_test check on the digest returns the advice
  (and still runs if confirmed); or a UI-stage failure leaves the task open.
- **Release lane:** broker plus `codebase_admin` guidance.
- **Pitfalls:** do not make the check mandatory for docs-only tasks.

## 26. A subpage back press is dropped while the page transition runs

- **Status:** done (2026-12-09, commit `e2e4ef613ed3702a1eaf37d1371763245ff5c36e`, ui_deploy job `a5f97c83-5564-4b58-9ea5-f76b94c045ca`)
- **Category:** bug, test friction
- **Symptom:** `web/components/subpage-list/subpage-list.js` ignores `open()` and
  `close()` while `animating` is true (the 220 ms slide). A user who presses Back as soon
  as a category opens sees nothing happen, and a browser fixture that clicks `.spl-back`
  right after opening times out with `page.waitForFunction: Timeout 8000ms exceeded`.
- **Evidence:** 2026-12-09, `ui_test` job `eee01f91-5d34-4065-b9e7-71b0426151b6`
  (`surface-style-pills-gallery`) failed at `back()` in
  `web/admin/pages/components/components.browser.test.mjs:202`; the fixture now waits for
  `.spl-menu` hidden inside its `open()` helper. The guard is
  `if (animating || detail.hidden) return` in `close()`, with `animating` cleared in the
  same 220 ms timeout that hides the menu.
- **Root cause:** the guard treats input during a transition as invalid instead of
  queueing it, and exposes no settled state a caller can wait on.
- **Code locations:** `web/components/subpage-list/subpage-list.js` `open()` (around line
  297), `close()` (around line 321) and the `animating` flag; fixture helper in
  `web/admin/pages/components/components.browser.test.mjs`.
- **Proposed fix:** honour the request instead of dropping it: keep one pending open or
  close and apply it when the transition ends. Alternative: keep the guard and expose a
  `settled` promise or attribute so callers and fixtures wait deterministically.
- **Acceptance:** a back click during the 220 ms open transition closes the page (or the
  fixture passes without the extra wait); the fixture clicking back immediately after
  opening passes at desktop and phone widths.
- **Release lane:** UI source (subpage-list and its fixtures), `ui_test` check, then
  `finish`.
- **Fix (released 2026-12-09):** `subpage-list.js` keeps one `pending` open or close when a
  press arrives while `animating`, and both 220 ms timeouts call `runPending()` after
  clearing the flag, so the press is honoured when the slide ends. The Components fixture
  now clicks the category row and `.spl-back` in one `page.evaluate` (no settle wait) and
  asserts the page closes; `ui_test` job `d842fe01` passed that fixture before the release.
- **Pitfalls:** keep the phone back-press history handling (`claimBack`) consistent, and
  do not run a queued close after its page level was dropped.

## 27. `build_work note` takes different argument names from every other action

- **Status:** done: `note` accepts `broker_id` and `notes`/`text`/`message` as well as `task_id` and `reason`, and the board-note notice names the full call
- **Category:** workflow friction, misleading results
- **Symptom:** an agent answering a board note with the arguments other actions take
  (`broker_id` to name its own task, `notes` for the text) is refused. Only `task_id`,
  `target_task_id` and `reason` work. The board-note notice itself says "Answer with
  build_work note (target_task_id …)" but does not name `task_id` or `reason`. The refused
  call also raised the "Milestone: build_work check failed" prompt although no check ran
  (see `broker-claim-contention` item 6).
- **Evidence:** 2026-12-09, session `0498b013`, task `shelf-swipe-actions-components`:
  `build_work note` with `broker_id`, `target_task_id` and `notes` →
  `{"error_kind":"broker_rejected","output":"note takes task_id, target_task_id and reason"}`.
  The retry with `task_id`, `target_task_id` and `reason` posted note `bdaf55390dba`. In the
  same session `finish` with `summary` was refused again ("finish does not accept:
  summary"), which is item 1 seen again.
- **Root cause:** `note` reads `task_id` and `reason` while the rest of the tool's actions
  read `broker_id` (with `task_id` as a deprecated alias) and `notes`. Not checked in the
  broker source.
- **Code locations:** the broker's `note` action handler and the board-note notice text
  (search the broker for `note takes task_id`); `tool.json` hints for `build_work`.
- **Proposed fix:** have `note` accept `broker_id` (defaulting to the current work, like
  other actions) and `notes` as the text, keeping `task_id` and `reason` as aliases. Make
  the board-note notice give a complete call: `build_work note` with `target_task_id` and
  the text field. Alternative: keep the names and put the full argument list in the notice
  and in a `note` hint.
- **Acceptance:** `build_work note` with `broker_id`, `target_task_id` and `notes` posts the
  note; the board-note notice names every required field; a refused `note` does not raise a
  "check failed" milestone.
- **Release lane:** broker plus `build_work` `tool.json` hints.
- **Pitfalls:** never let `note` without a task resolve to another session's task.

Back to the [improvements list](README.md).
