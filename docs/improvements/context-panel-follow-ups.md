---
status: wip
summary: Legacy backlog, partly done. Context panel totals, fades and test gaps.
---

# Context panel follow-ups

Follow-ups from the 2026-12-09 context-summary chat panel work (releases `1cd851c5`,
`c7956ed5`, `4db1220f`, `2069e9b0`).

## 1. Header total and bar label disagree with the used-only bar

- **Status:** done (task `batch-b-ui`, 2026-12-11): the bar's aria-label lists the drawn sections with their tokens and the used share of the window, and no response reserve; the header keeps "used / window · %" as the limit indicator (the user can still choose used only).
- **Category:** bug, accessibility
- **Symptom:** the bar now scales to used context only (`const scale = used || 1;` in
  `render()`). The header total still reads "used / window · %", and the bar's aria-label
  still mentions reserved tokens, which the bar no longer shows.
- **Evidence:** user requests u10/u12 (bar shows used context only); release `4db1220f`.
- **Code locations:** `web/chat/controls/context-summary/context-summary.js`, `render()`
  (bar segments, header total and aria-label).
- **Proposed fix:** make the aria-label describe the segments that are actually drawn
  (used context split by section). Ask the user whether the header keeps "used / window · %"
  (useful as the limit indicator) or shows used only. The legend row "Reserved for response"
  stays in the body.
- **Acceptance:** the aria-label lists only the drawn segments and no reserve; the header
  matches the user's choice.
- **Release lane:** web UI (broker task with UI tests).
- **Pitfalls:** keep the percentage meaning stated (percent of window or of used).

## 2. Scroll fades and chevrons have no test

- **Status:** done (task `batch-b-ui`): `context-summary.browser.test.mjs` fills the body past its height and checks the fade classes and both chevrons at the top, the end and after each click.
- **Category:** test coverage
- **Symptom:** `scrollEdges(content)` toggles `can-scroll-up` and `can-scroll-down` on
  `.context-panel-scroll` and the chevrons scroll the body. No browser test covers them.
- **Code locations:** `scrollEdges()` in `context-summary.js`; `.context-panel-scroll`,
  `.context-scroll-chev` in `context-summary.css`.
- **Proposed fix:** a browser test that fills the body past its height and asserts:
  at the top only `can-scroll-down` is set; after scrolling to the end only `can-scroll-up`
  is set; a chevron click moves `scrollTop` and the classes follow; a body that fits shows
  neither chevron and no mask; an empty body hides the wrapper.
- **Acceptance:** the test passes and fails when the class toggling is removed.
- **Release lane:** web UI (broker task with UI tests).
- **Pitfalls:** use real overflow and rendered layout, not stubs (compare
  `broker-and-ui-test-friction` item 17); wait for smooth scroll to settle instead of using fixed delays.

## 3. The note composer and Compact now moved to shared components with no panel test

- **Status:** partly done (task `batch-b-ui`): the same test renders the panel at phone and desktop width in both themes with the real shared note composer and Compact now button and checks they show with no sideways overflow. Not yet covered: the pencil focus, Compact collapsing while a note is written, Enter to send, the two Escape presses and the compaction request body.
- **Category:** test coverage, verification gap
- **Symptom:** release `4f81eccf` (2026-12-09, task `shelf-swipe-actions-components`)
  replaced the panel's own pencil note composer and Compact now button with the new shared
  `web/components/expanding-composer/` and action button (now `web/components/button/`). No browser test
  exercises the context panel, so the migration shipped unchecked there. One behaviour changed
  on purpose: Escape while writing a note now folds the note instead of closing the panel.
  The same release's session shelf swipe (Rename and Archive) was tested only with
  synthetic touch `PointerEvent`s and has not been tried on a phone.
- **Evidence:** the release's checks were `web/chat/session/shelf.browser.test.mjs` and
  `web/admin/gallery/gallery.browser.test.mjs` only (ui_test job `8cbaac00`). The gallery
  test checks the component list, not the panel.
- **Code locations:** `noteButton()` and the Compact now button in
  `web/chat/controls/context-summary/context-summary.js`; the footer collapse rule
  `.context-panel-foot:has(> .expanding-composer.is-open) .context-compact` in
  `context-summary.css`; swipe handlers in `web/chat/session/shelf.js`.
- **Proposed fix:** a context panel browser test, at phone and desktop width in both themes,
  that: opens the pencil and asserts the field takes focus and Compact now collapses; sends a
  note with Enter and asserts the request body and that the composer folds; checks Escape
  folds the note and leaves the panel open, and a second Escape closes the panel; presses
  Compact now and asserts one compaction request. Ask the user to confirm the shelf swipe
  on a phone; if it fails there, record what the synthetic events missed.
- **Acceptance:** the test passes and fails when the footer collapse rule or the note
  `onSubmit` wiring is removed; the user confirms the shelf swipe on a device.
- **Release lane:** web UI (broker task with UI tests).
- **Pitfalls:** stub only the request function, not the components, so the test covers the
  shared code the panel uses.

Back to the [improvements list](README.md).
