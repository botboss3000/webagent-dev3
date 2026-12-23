---
status: living
summary: Chat transcript scrolling: where a sent message lands, the send animation, following and snapping, the drawn window, the saved place per session, the scroll debug trace
covers: config/web/chat/chat-scroll.json, web/chat/core/transcript-*, web/chat/transcript/*
---

# Chat transcript scrolling

How the web chat transcript moves: where a sent message lands, how the view follows a
reply, how a reader's place is saved and restored, and how much of a long chat is drawn.
Every setting below lives in `config/web/chat/chat-scroll.json` (blocks `user_turn_anchor`
and `transcript_window`; each mount `common`, `desktop`, `mobile` can override any block).

## Modules

| File | Role |
| --- | --- |
| `web/chat/transcript/scroll.js` | Mounts the anchor and the window for one transcript and loads the config |
| `web/chat/core/transcript-anchor.js` | Landing a user message, the send animation, tail following, snapping |
| `web/chat/core/transcript-window.js` | Which messages are drawn; saving and restoring the reader's place |
| `web/chat/messages/messages.js` | `showTranscript` (open or redraw a session) and `addMessage` (one live message) call both |
| `web/chat/session/session.js` | `send()` arms the send animation before the message goes out |

## Landing a user message (anchor)

- A message arriving through `addMessage` with no drawn row for its id calls
  `anchor.published(message)`. Assistant messages only re-measure (`changed()`).
- A user message lands only when this composer just sent it (`armSend()`, valid 15 s, one
  arrival per send) or the reader is already following the end. A user message from
  elsewhere (another tab, the API, a delegation, an accepted steer) leaves a scrolled-up
  reader in place, so it neither moves the view nor clears the saved place.
- It lands on its own row, never on the newest user row; the same id delivered again, or
  a row that is not drawn, does not move the view.
- Landing puts the row `landing_gap_px` (62) below the header, keeping
  `header_clearance_px` (8). The hold lasts `focus_hold_ms` (6000) or while a run is
  active, re-landing every 300 ms and after layout changes. Reader input (wheel, touch,
  pointer, key) releases it and blocks a re-landing for `scroll_intent_ms` (2000).
- With no user row, or `enabled: false`, the view follows the end instead.

## Send animation

`user_turn_anchor.send_animation`: `enabled` (true), `duration_ms` (350), `easing`
(`ease-out`, or a `cubic-bezier(...)`), `max_glide_px` (600).

- Only a message this composer just sent animates. The view glides (requestAnimationFrame)
  to the same position an instant landing would use; the target is re-measured each frame,
  so a keyboard resize or newly drawn rows re-aim it.
- A reader further than `max_glide_px` from the target is moved to that distance first,
  then sees the last stretch glide.
- A copy of the bubble rises from the composer field's top to its slot, at the bubble's
  final left position and width (it moves only vertically); the real bubble is hidden
  until it lands. Without a measurable composer the real bubble fades in instead.
- During the flight the hold re-landing, the 300 ms tick and scroll-away release are
  paused; the flight ends with one exact landing. Reader input stops it where it is.
- Reduced motion or `enabled: false` keeps the instant landing. Opening or switching a
  session never animates.

## Following and snapping

- Within `tail_follow_distance_px` (24 shipped in `config/web/chat/chat-scroll.json`; 12 when unset) of the end the view follows new text.
- When the reader stops within `snap_distance_px` (100) of a user message, the view snaps
  onto it (`snap_enabled`; per-direction `up`/`down` blocks). A snapped message can snap
  again only after the reader moves `snap_rearm_distance_px` (500) away. The very top and
  bottom never snap.

## Drawn window and saved place

`transcript_window`: `enabled` (true), `messages_above` (30), `messages_below` (20),
`load_more_step` (20), `load_threshold_px` (600), `remember_position` (true).

- Only part of a long chat is drawn: `messages_above` and `messages_below` around the saved
  place or the newest message. Scrolling within `load_threshold_px` of either edge draws
  `load_more_step` more and trims the far side, keeping the first visible row in place. A
  chat opened by its tail asks the server for older pages.
- The place is saved per session in this browser's localStorage
  (`webagent.chat.position.<sessionId>`) as `seq:offset`: the first visible message and how
  many pixels of it are scrolled past (a plain `seq` is still read). It is saved 250 ms
  after scrolling stops, but only for the reader's own scrolling: a scroll within 2 s of
  wheel, touch, pointer or key input on the transcript (or one continuing while a save is
  pending). The chat's automatic scrolls (following a reply, landing a send, snapping) never
  move it. At the latest message the entry is cleared, and sending a message clears it.
- A pending save is written at once when the session is switched (before its rows are
  removed) and when the page is hidden or closed. A save that finds no drawn row keeps the
  earlier place.
- Opening a session lands the saved message at the top, scrolled by its offset (wherever
  it is, near the end too), and re-lands it at 100, 300, 700 and 1200 ms while images and
  groups settle, until the reader scrolls. With no saved place it opens at the newest
  message. A saved place older than the loaded history opens at the newest message, then
  older pages load (up to 50) until the place is reached and it lands there, unless the
  reader scrolls first.
- Redrawing the same session (a reconnect, undo, rewritten history) keeps unchanged rows
  and their scroll place; switching sessions resets the anchor.

## Diagnosing

Set `localStorage['webagent.debug.focus'] = '1'` and reload: the console logs every scroll
position write (`scrollTop`, `scrollTo`, `scrollIntoView` on a row) with the calling code,
each scroll event, focus changes, and removed rows that held a field. Remove the key after.

## Tests

`web/chat/core/transcript-anchor.test.cjs` and `web/chat/core/transcript-window.test.cjs`
(node tests, run by the full `ui_test` check).

---
Index: [docs/index.md](index.md)
