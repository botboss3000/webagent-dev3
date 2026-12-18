---
status: done
summary: Archived, done. Flaky press.browser.test.mjs.
---

# Flaky `press.browser.test.mjs`

**Status:** done (press-test-timing) · **Category:** tests

Task-list item s15.10, session "Agent output optimization" (2026-12-06).

## Symptom

The browser fixture `press.browser.test.mjs` (under `web/`; locate with
`file_list pattern=*press.browser.test.mjs`) fails intermittently in release
`frontend_tests` and `check=ui_test`. The failing assertion finds the recorded
vibration "pulse" record empty or reset: the touch press happened but the
record the test reads back was wiped before the assertion. Reruns usually pass.
A flaky fixture can fail a good release and cost a full ~25-minute cycle.

## What is known

- Diagnostic released in job `a21135f8` (lessons batch D, draft
  `press-test-navigation-diagnostic`): the assertion message now includes a
  navigation log, so the next failure shows whether the page navigated or
  reloaded between the press and the read-back.
- Vibration helper: `web/components/vibrate/vibrate.js`
  (`requestTouchVibration(event)`), config `config/ui/vibrate.json`. See the
  `ui_design` skill section "Optional touch haptics" for intended behaviour.

## Unknowns (answer these first)

1. Does the page navigate/reload (boot curtain, route change, live reload)
   between press and assertion? The navigation log answers this on the next
   failure.
2. Is the pulse record stored on `window`/module state that a re-init resets?
3. Is the press racing the component's mount (listener not yet attached)?

## How to investigate

1. Find the newest failed release or `ui_test` job that ran this fixture
   (`build_work status job_id=...`; the failure reason quotes the assertion
   with the navigation log). If none since `a21135f8`, run
   `build_work check=ui_test` on a draft touching the fixture a few times.
2. Read the fixture and the helper together; identify where the record lives.
3. Classify: fixture problem (timing, waiting for mount, record lost on
   reload) vs product problem (helper double-registers or resets state).

## Proposed fix (depends on cause)

- Navigation/reload: wait for the page to settle (a ready signal the app
  already exposes) before pressing, or store the record where reload keeps it
  only inside the fixture.
- Mount race: wait for the control's listener readiness before pressing.
- Product reset: fix the helper's teardown/re-init in shared code.
Fix the fixture rather than forcing hidden controls (codebase_admin rule).
Remove the diagnostic message once the cause is fixed, unless still useful.

## Acceptance

The root cause is stated with evidence from a reproduced failure; the fixture
passes repeated `ui_test` runs (at least 5 in a row) with the fix; a fix
without a reproduced failure is reported as unverified.

## Release lane

UI/test change: `check=ui_test`, then `build_work finish`.

## Completion notes (2026-12-06)

Reproduced in the pinned UI test image at `--cpus 0.3`: 2 of 25 runs failed with
`got=[]` after a main-frame navigation to `about:blank` and no crash. The drag-off touch
(80 px sideways) is Chromium's back-swipe overscroll gesture; history held only the tab's
initial `about:blank`, so the init script ran again and cleared `window.__pulses`. The fixture
now sets `overscroll-behavior: none` on its page, and its fixed waits (round shrink, held wash,
fade-out, wide shrink) became per-frame `waitForFunction` checks, which removed a second flake
(wash already faded after the 60 ms wait). 50 of 50 runs passed at 1 and 0.3 CPU. The
navigation log in the pulse assertion stays as a diagnostic.

Back to [improvements](../README.md) · [documentation index](../../index.md).
