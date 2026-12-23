---
status: planned
summary: Android app (scheduled 2026-12-23) - owns the left and right edge swipes, first-start server choice, installable test file
---

# Android app: own the edge swipes (2026-12-03)

On a phone, swiping in from the left edge opens the sidebar, and from the right edge opens the
chat or, in the chat, the session shelf (`web/components/edge-swipe.js`, zone in
`config/web/rubber-band.json` `edge_swipe`). In a browser the page claims the swipe and turns
off Chrome's swipe-back (`overscroll-behavior-x: none`), but Android's own system back gesture
and iOS's edge swipe can still take it first; a web page cannot override either.

- **Direction:** the Android app wrapper (APK) asks Android for the left and right edges with
  `View.setSystemGestureExclusionRects` over the app's content, so edge swipes reach the page.
  Android limits this to about 200 dp of height per edge; use it where the swipes matter (the
  middle of the screen) and keep back working everywhere else, plus the app's own back button.
- **iOS:** no web or wrapper override is planned; Safari's edge back stays.
- **The Android app (scheduled 2026-12-23).** Decided with the user: the app owns the edge swipes as above; at first
  start the user chooses between the server inside the phone and an existing server (`dev.webagent.live`); the work
  ends with an installable test file, checked in an emulator and handed to the user. No signing key and no store
  publishing.
