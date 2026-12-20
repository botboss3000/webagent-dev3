---
status: roadmap
summary: Flaky UI test press.browser.test.mjs "a cancelled touch pulses only on down" (parked 2026-12-20) - the broker's flaky marking covers Rust tests only
---

# Flaky UI test: "a cancelled touch pulses only on down" (parked 2026-12-20)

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
