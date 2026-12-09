# Context panel follow-ups

Follow-ups from the 2026-12-09 context-summary chat panel work (releases `1cd851c5`,
`c7956ed5`, `4db1220f`, `2069e9b0`).

## 1. Header total and bar label disagree with the used-only bar

- **Status:** open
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

- **Status:** open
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

Back to the [improvements list](README.md).
