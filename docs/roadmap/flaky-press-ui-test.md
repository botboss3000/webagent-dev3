---
status: planned
summary: Flaky UI test press.browser.test.mjs "a cancelled touch pulses only on down" (parked 2026-12-20) - the broker's flaky marking covers Rust tests only
---

# Flaky UI test: "a cancelled touch pulses only on down" (parked 2026-12-20)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Grouped with the small broker fixes. The press test's cause was found and fixed on 2026-12-06 (commit `1719ede9`), and a release's UI stage already reruns failing fixture files once. What is built: the standalone `check ui_test` job reruns failing fixture files once too and reports a pass on rerun as flaky. The shell edge-swipe flake (fixed 2026-12-09, `e511291f`) gets a deterministic regression test in the same group.

**Review 2026-12-20 (session "Roadmapper").** The press test was changed on 2026-12-06 (commit `1719ede9`) and the review found no press failure in job receipts since. A release's UI test stage already reruns failing files once (`build-service/ui_publication.py`); the gap that remains is the standalone `ui_test` check, which never reruns, and that nothing marks a UI pass-on-rerun as flaky. Package: `work/roadmap-prs/ui-test-flaky-rerun/` in the control project. The other UI test that timed out repeatedly (the phone edge-swipe test in `shell.browser.test.mjs`) was fixed in `e511291f`; a regression test is packaged in `shell-edge-swipe-flake/`.

`web/components/press/press.browser.test.mjs` ("a cancelled touch pulses only on down") failed
once and passed on the same inputs on 2026-12-03: broker check `484efa99` failed 143 of 144,
check `1d2f74bd` passed 144 of 144, in a release that did not touch that file
(`work/unified-plan/chat-scroll-check/build-report.md` in the control project).

Since broker commit `3186ee31` (2026-12-19) a failed Rust release test stage reruns each
failing test alone and reports one that passes as flaky (`rust_test_rerun`;
`docs/controlled-build-scheduler.md`). Read in `build-service/executor.py`, that rerun is only
for `cargo test`; a failing browser (UI) test is not rerun, so the same flake would still fail
a UI release.

- **Find the cause of the flake and fix the test, or give UI tests the same rerun-alone and
  flaky marking.**
  - Benefit: a UI release does not fail on a test that passes on the same inputs.
  - Risk that stopped it: unknown cause so far (one failure, not reproduced); a UI rerun must
    still fail the release (as the Rust one does) and must not hide a real regression.
- Reproduce locally first (see the Playwright fixture notes in the project instructions), at
  desktop and phone size, before changing the broker.
