---
status: roadmap
summary: Android app owns the left and right edge swipes (2026-12-03); waits on the Android app work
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
- **Waits for:** the APK work.
