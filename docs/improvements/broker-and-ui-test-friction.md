# Broker finish and UI test stand-in friction

Found 2026-12-06 in session "First User Bubble Positioning" (broker task
`chat-first-bubble-anchor-pad`, release job `40d36a47`).

## 1. `build_work finish` refuses `summary` with no warning beforehand

- **Status:** open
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

- **Status:** open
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

Back to the [improvements list](README.md).
