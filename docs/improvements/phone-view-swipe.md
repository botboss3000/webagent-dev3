# Phone view swipe between the main page and the chat

Found 2026-12-07 in session "Mobile Swipe Navigation and URLs" after release job
`97d18740` (broker task `phone-chat-swipe-back-main`). That release made the phone
chat page keep the main page it was opened from in the address (`?main=<route>`,
beside `?session_id=`), and made a left-edge swipe on `#/chat` return to it
(`savedMainRoute()`, `phoneViewUrl()` and the left `trigger` drawer in
`web/shell/shell.js`). The items below finish that feature. All are UI lane
(`ui_test` check), and the user asked for all of them on 2026-12-07.

## 1. No test performs the phone view swipe

- **Status:** open
- **Category:** verification gap
- **Symptom:** `ui_test` job `97723969` passed, but no fixture swipes between the
  views, so the released behaviour is unverified.
- **Code locations:** `web/shell/shell.browser.test.mjs` (the pull-to-refresh test
  near line 786 shows how to dispatch `TouchEvent`s at 390x844 with touch).
- **Proposed fix:** a phone-width test: open `#/agents/<id>`, swipe in from the right
  edge, expect `#/chat` and `main=/agents/<id>`; swipe in from the left edge, expect
  `#/agents/<id>`; on a non-chat page the left edge still opens the sidebar
  (`body.menu-open`).
- **Acceptance:** the test fails against the code before job `97d18740` and passes now.
- **Pitfalls:** wait for `is-booting` to clear before swiping.

## 2. The view switch does not follow the finger

- **Status:** open
- **Category:** UX
- **Symptom:** the sidebar slides under the finger, but the page switch fires only
  after `edge_swipe.distance_px` (56 px) with nothing moving.
- **Code locations:** `trigger` handling in `onMove()`,
  `web/components/drawer-swipe/drawer-swipe.js`.
- **Proposed fix:** while a `trigger` swipe is under way, translate `#page-body`
  (the main panel) with the finger and fade it; on release past the distance fire
  the trigger, otherwise spring back. Alternative: a full two-page slide (both views
  rendered side by side) — much larger, not chosen.
- **Acceptance:** during a swipe the panel moves by the finger's offset; letting go
  short of the distance returns it to 0 with no route change.
- **Pitfalls:** clear the transform on every end path (end, cancel, second finger).

## 3. Swipe and chat-button breakpoints disagree

- **Status:** open
- **Category:** bug
- **Symptom:** between 801 and 900 px wide the edge swipes are active
  (`MOBILE = '(max-width: 900px)'` in `drawer-swipe.js`) but `shell:chat` toggles the
  chat column (`(min-width: 801px)` in `shell.js`), so a right-edge swipe hides the
  column instead of switching views.
- **Proposed fix:** make the swipe's phone query `(max-width: 800px)`, matching the shell.
- **Acceptance:** at 850 px no edge swipe fires; at 390 px both do.

## 4. Narrowing from desktop to phone loses the main page

- **Status:** open
- **Category:** bug
- **Symptom:** on desktop the hash is the main page and the chat is a column. When the
  window narrows to phone width there is no `?main=`, so leaving a later `#/chat`
  falls back to All sessions.
- **Proposed fix:** covered by `phoneViewUrl(true)`, which records the current route
  when switching to the chat; additionally, when `#/chat` is loaded with no `main`,
  keep the last non-chat route seen this page load and use it before `/sessions`.
- **Acceptance:** open `#/agents/x`, go to chat, reload, swipe back: lands on `#/agents/x`.

## 5. Picking a page from the sidebar opened over the chat

- **Status:** open
- **Category:** UX
- **Symptom:** the sidebar's links replace the hash, so from the chat they leave the
  chat and `main` keeps its old value.
- **Proposed fix:** when a sidebar link is chosen, set `main` to that route in the
  same address change, so a following right-edge swipe and left-edge swipe both pass
  through the chosen page.
- **Acceptance:** chat → sidebar → Wiki shows Wiki with `main=/wiki`.

Back to the [improvements list](README.md).
